#!/usr/bin/env python3
"""Cut every library object at several places and fail if a section cannot be drawn.

    python3 -I ci/section_check.py OPO LIBRARY_BUILD

Each object is cut along x and along y at 10%, 30%, 50%, 70% and 90% of its plan, not only
through the middle, because faults tend to sit off-centre. Each door and window is also cut in
three wall types at four places along the wall. Each object is also put in a scene as a free object and cut with
`opo section`, which must not leave any part out. A section fails when `opo` refuses or takes
over two minutes; a hosted section also fails when it draws nothing. A cut that misses the body
(a plan view also holds door swings) is not a failure.
"""
import concurrent.futures as cf
import pathlib
import re
import subprocess
import sys

HOSTS = ["wall-block", "wall-brick-cavity", "wall-stud-partition"]


def draw(opo, root, args):
    try:
        r = subprocess.run([opo, "render", *args, "--root", str(root), "-o", "/dev/stdout"],
                           capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired:
        return None, "took over two minutes"
    if r.returncode:
        return None, r.stderr.strip()[-200:]
    return r.stdout, None


def object_jobs(opo, root, obj):
    svg, err = draw(opo, root, [str(obj), "--view", "plan"])
    if err:
        return [(f"{obj.name} plan", err)]
    x0, y0, w, h = map(float, re.search(r'viewBox="([^"]*)"', svg).group(1).split())
    found = []
    for axis, low, span in (("x", x0, w), ("y", -(y0 + h), h)):
        for share in (0.1, 0.3, 0.5, 0.7, 0.9):
            args = [str(obj), "--view", "section", "--axis", axis, "--at", f"{low + span * share:.4f}"]
            s, e = draw(opo, root, args)
            what = f"{obj.name} section {axis} at {share:.0%}"
            if e:
                found.append((what, e))
    return found


def hosted_jobs(opo, root, obj):
    found = []
    for host in HOSTS:
        for axis in "xy":
            for at in (0.0, 0.45, 1.3, 2.5):
                args = [str(obj), "--view", "section", "--axis", axis,
                        "--in", str(root / "library" / "objects" / host), "--at", str(at)]
                s, e = draw(opo, root, args)
                what = f"{obj.name} in {host}, section {axis} at {at} m"
                if e:
                    found.append((what, e))
                elif "<path" not in s:
                    found.append((what, "draws nothing"))
    return found


def free_jobs(opo, root, obj):
    """The object as a free object in a scene: `opo section` says which parts it leaves out."""
    import json
    import tempfile
    spec = {"name": "check", "storeys": [{"name": "G", "elevation": 0}], "walls": [],
            "objects": [{"folder": f"library/objects/{obj.name}", "at": [0, 0]}]}
    found = []
    with tempfile.TemporaryDirectory() as tmp:
        path = pathlib.Path(tmp) / "spec.json"
        path.write_text(json.dumps(spec))
        for axis in "xy":
            for at in (0.0, 0.15):
                try:
                    r = subprocess.run([opo, "section", str(path), "--axis", axis, "--at", str(at)],
                                       capture_output=True, text=True, timeout=120, cwd=root)
                except subprocess.TimeoutExpired:
                    found.append((f"{obj.name} as a free object, {axis} at {at}", "took over two minutes"))
                    continue
                what = f"{obj.name} as a free object, section {axis} at {at} m"
                if r.returncode:
                    found.append((what, r.stderr.strip()[-200:]))
                for line in r.stderr.splitlines():
                    if "left out of the section" in line:
                        found.append((what, line))
    return found


def main():
    opo, root = str(pathlib.Path(sys.argv[1]).resolve()), pathlib.Path(sys.argv[2]).resolve()
    objects = sorted(p for p in (root / "library" / "objects").iterdir() if p.is_dir())
    jobs = [(object_jobs, o) for o in objects]
    jobs += [(hosted_jobs, o) for o in objects if re.match(r"(door|window)-", o.name)]
    jobs += [(free_jobs, o) for o in objects]
    failures = []
    with cf.ThreadPoolExecutor(max_workers=4) as ex:
        for found in ex.map(lambda j: j[0](opo, root, j[1]), jobs):
            failures += found
    print(f"{len(jobs)} objects cut, {len(failures)} sections failed")
    for what, why in sorted(failures):
        print(f"  {what}: {why}")
    sys.exit(1 if failures else 0)


main()
