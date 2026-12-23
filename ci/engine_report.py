#!/usr/bin/env python3
"""Draw every library object with two builds of `opo` and list the drawings that differ.

    python3 -I ci/engine_report.py OLD_OPO NEW_OPO LIBRARY_BUILD [OUT.md]

The views are the plan, the sections along x and y and the elevation. A drawing counts as
changed when its lines differ; the report gives the share of the line length that is not in
both drawings. It only reports: the exit code is 0 unless a build of opo cannot be run.
"""
import concurrent.futures as cf
import pathlib
import re
import subprocess
import sys

VIEWS = {
    "plan": ["--view", "plan"],
    "section x": ["--view", "section", "--axis", "x"],
    "section y": ["--view", "section", "--axis", "y"],
    "elevation": ["--view", "elevation"],
}


def draw(opo, root, obj, args):
    try:
        r = subprocess.run([opo, "render", str(obj), "--root", str(root), *args, "-o", "/dev/stdout"],
                           capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired:
        return "TIMEOUT"
    return r.stdout if r.returncode == 0 else "ERROR " + r.stderr.strip()[-120:]


def segments(svg):
    """Rounded line segments (to 0.5 mm) of every path in a drawing, with their lengths."""
    segs = {}
    for d in re.findall(r'<path d="([^"]*)"', svg):
        for part in re.split(r"(?=M)", d):
            nums = [float(v) for v in re.findall(r"-?\d+\.?\d*(?:e-?\d+)?", part)]
            pts = list(zip(nums[0::2], nums[1::2]))
            for a, b in zip(pts, pts[1:]):
                key = tuple(sorted([(round(a[0], 3), round(a[1], 3)), (round(b[0], 3), round(b[1], 3))]))
                segs[key] = ((a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2) ** 0.5
    return segs


def compare(a, b):
    """(share of line length in only one drawing, metres in only one)."""
    if a == b:
        return None
    if a.startswith(("ERROR", "TIMEOUT")) or b.startswith(("ERROR", "TIMEOUT")):
        return (1.0, 0.0, "error" if a != b else "")
    sa, sb = segments(a), segments(b)
    only = sum(v for k, v in sa.items() if k not in sb) + sum(v for k, v in sb.items() if k not in sa)
    total = sum(sa.values()) + sum(sb.values())
    return (only / total if total else 0.0, only, "")


def main():
    old, new, root = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3])
    out = sys.argv[4] if len(sys.argv) > 4 else None
    objects = sorted(p for p in (root / "library" / "objects").iterdir() if p.is_dir())
    jobs = [(o, v, a) for o in objects for v, a in VIEWS.items()]
    changed = []
    with cf.ThreadPoolExecutor(max_workers=4) as ex:
        futs = {ex.submit(lambda j=j: (draw(old, root, j[0], j[2]), draw(new, root, j[0], j[2]))): j for j in jobs}
        for f in cf.as_completed(futs):
            o, v, _ = futs[f]
            res = compare(*f.result())
            if res:
                changed.append((o.name, v, *res))
    changed.sort()
    names = sorted({c[0] for c in changed})
    lines = [f"## Drawings that differ between the two builds of opo",
             f"{len(changed)} of {len(jobs)} drawings differ, in {len(names)} of {len(objects)} objects "
             f"(views: {', '.join(VIEWS)}).", ""]
    if changed:
        lines += ["| object | view | lines only in one | metres |", "|---|---|---|---|"]
        for o, v, share, m, note in changed:
            lines.append(f"| {o} | {v} | {share:.1%} {note} | {m:.2f} |")
    text = "\n".join(lines) + "\n"
    print(text)
    if out:
        pathlib.Path(out).write_text(text)


main()
