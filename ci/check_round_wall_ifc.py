#!/usr/bin/env python3
"""Mesh every wall of an IFC file with IfcOpenShell, each in its own process with a time limit.

    python3 -I ci/check_round_wall_ifc.py round-wall.ifc [SECONDS]

A wall that takes longer than the limit (default 60 s) or fails to mesh is an error: a solid
that OpenCascade cannot finish is not one an exported file may hold. IfcOpenShell is an outside
checker only. Exits 1 on any problem.
"""
import subprocess
import sys

CHILD = """
import sys, ifcopenshell, ifcopenshell.geom as g
f = ifcopenshell.open(sys.argv[1])
w = [x for x in f.by_type('IfcWall')][int(sys.argv[2])]
s = g.create_shape(g.settings(), w)
print(len(s.geometry.faces) // 3)
"""


def main():
    import ifcopenshell

    path = sys.argv[1]
    limit = float(sys.argv[2]) if len(sys.argv) > 2 else 60.0
    walls = ifcopenshell.open(path).by_type("IfcWall")
    bad = 0
    for i, w in enumerate(walls):
        try:
            r = subprocess.run([sys.executable, "-I", "-c", CHILD, path, str(i)],
                               capture_output=True, text=True, timeout=limit)
        except subprocess.TimeoutExpired:
            print(f"FAIL {w.Name}: not meshed in {limit:.0f} s")
            bad += 1
            continue
        if r.returncode != 0:
            print(f"FAIL {w.Name}: IfcOpenShell failed ({r.returncode}) {r.stderr.strip()[-200:]}")
            bad += 1
        else:
            print(f"ok {w.Name}: {r.stdout.strip()} triangles")
    sys.exit(1 if bad else 0)


main()
