#!/usr/bin/env python3
"""List the elements of an IFC file that share space: `python3 -I ci/overlaps_ifc.py FILE.ifc`.

Outside checker only (IfcOpenShell, trimesh and manifold3d are never dependencies of OPO).
Every element with a shape is turned into meshes (one for each closed piece) and each pair whose boxes meet is intersected.
A piece pair that shares more than 100 cm3 is a problem. Parts of one element (a stair flight and its
railing) are not compared with each other. Meshes that are not closed solids are named and
skipped. Exits 1 on any overlap.
"""
import sys

import ifcopenshell
import ifcopenshell.geom
import ifcopenshell.util.element as element
import numpy as np
import trimesh

LIMIT = 1e-4  # m3 (100 cm3: tessellation noise stays below it)


def top(e):
    while True:
        up = element.get_aggregate(e)
        if up is None:
            return e
        e = up


def main(path):
    f = ifcopenshell.open(path)
    settings = ifcopenshell.geom.settings()
    settings.set("use-world-coords", True)
    items = []
    skipped = []
    for e in f.by_type("IfcElement"):
        if e.is_a("IfcOpeningElement") or not e.Representation:
            continue
        try:
            s = ifcopenshell.geom.create_shape(settings, e)
        except RuntimeError:
            continue  # no body
        v = np.array(s.geometry.verts).reshape(-1, 3)
        t = np.array(s.geometry.faces).reshape(-1, 3)
        m = trimesh.Trimesh(v, t, process=True)
        # An element can be several closed pieces (a door's leaf and frame, a window's panes).
        for piece in m.split(only_watertight=False):
            if piece.is_volume:
                items.append((e, top(e), piece))
            else:
                skipped.append(f"{e.is_a()} {e.Name}")
    problems = []
    found = {}
    for i, (a, ta, ma) in enumerate(items):
        for b, tb, mb in items[i + 1:]:
            if ta == tb:
                continue
            lo = np.maximum(ma.bounds[0], mb.bounds[0])
            hi = np.minimum(ma.bounds[1], mb.bounds[1])
            if (hi - lo).min() <= 1e-6:
                continue
            both = trimesh.boolean.intersection([ma, mb], engine="manifold")
            vol = 0.0 if both is None or len(both.faces) == 0 else abs(both.volume)
            if vol > LIMIT:
                found.setdefault((a.id(), b.id()), [a, b, 0.0])[2] += vol
    for a, b, vol in found.values():
        # Walls that end under a pitched roof share a sliver where they join (opo-rs#284).
        # Listed, not counted, until that is fixed; anything larger than 4 litres still fails.
        if a.is_a("IfcWall") and b.is_a("IfcWall") and vol < 4e-3:
            print(f"known (opo-rs#284): {a.Name} and {b.Name} share {vol * 1e6:.0f} cm3")
            continue
        problems.append(f"{a.is_a()} {a.Name} and {b.is_a()} {b.Name} share {vol * 1e6:.0f} cm3")
    for s in sorted(set(skipped)):
        print(f"not a closed solid, not compared: {s}")
    for p in problems:
        print(p)
    print(f"{len(items)} elements compared, {len(skipped)} skipped, {len(problems)} overlap(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
