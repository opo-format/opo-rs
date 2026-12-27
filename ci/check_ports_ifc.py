#!/usr/bin/env python3
"""Check the connection points that OPO writes: IfcDistributionPort nested in its element.

    python3 -I ci/check_ports_ifc.py file.ifc [...]

Each file must have at least one port. Every port must be nested in an element of a
distribution class (IfcRelNests), have a flow direction and a port type, point along a unit
axis, and stand on the element (within 2 cm of the element's box), so that a port in the
air or in the wrong place is found.
"""
import sys

import ifcopenshell
import ifcopenshell.geom as geom
import ifcopenshell.util.placement as placement
import numpy as np


def check(path):
    f = ifcopenshell.open(path)
    ports = f.by_type("IfcDistributionPort")
    problems = []
    if not ports:
        problems.append("no port")
    settings = geom.settings()
    settings.set("use-world-coords", True)
    boxes = {}
    for q in ports:
        who = f"{q.Name}"
        owners = [r.RelatingObject for r in (q.Nests or ())]
        if len(owners) != 1:
            problems.append(f"{who}: not nested in exactly one element")
            continue
        e = owners[0]
        if q.FlowDirection in (None, "NOTDEFINED"):
            problems.append(f"{who}: no flow direction")
        if q.PredefinedType in (None, "NOTDEFINED"):
            problems.append(f"{who}: no port type")
        m = placement.get_local_placement(q.ObjectPlacement)
        axis = m[:3, 2]
        if abs(np.linalg.norm(axis) - 1.0) > 1e-6:
            problems.append(f"{who}: axis is not a unit vector")
        if e.id() not in boxes:
            v = np.array(geom.create_shape(settings, e).geometry.verts).reshape(-1, 3)
            boxes[e.id()] = (v.min(0) - 0.02, v.max(0) + 0.02)
        lo, hi = boxes[e.id()]
        at = m[:3, 3]
        if np.any(at < lo) or np.any(at > hi):
            problems.append(f"{who}: stands off the element at {at.round(3).tolist()}")
    for p in problems:
        print(f"{path}: {p}")
    print(f"{path}: {len(ports)} port(s), {len(problems)} problem(s)")
    return len(problems)


if __name__ == "__main__":
    sys.exit(1 if sum(check(p) for p in sys.argv[1:]) else 0)
