#!/usr/bin/env python3
"""Read an IFC file with both of IfcOpenShell's geometry kernels and compare with the engine.

    python3 -I ci/kernel_volumes.py building.ifc [more.ifc ...]

For every element that carries a volume (Qto NetVolume, else GrossVolume, measured by the
engine) the volume of its mesh as IfcOpenShell reads it, with OpenCascade and with CGAL, must
match within 1 %; for every wall with a Qto Height the mesh must be that high, within 1 cm.
A reader that cuts a wall wrongly (an uncut wall 6 m high, or an empty shape) is a fault of
the file even if the file is valid: other programs may read it the same way. IfcOpenShell is
an outside checker only. Exits 1 on any difference.
"""
import sys

import ifcopenshell
import ifcopenshell.geom as geom
import ifcopenshell.util.element as element
import numpy as np

KERNELS = ("opencascade", "cgal")


def mesh_volume(v, t):
    a, b, c = v[t[:, 0]], v[t[:, 1]], v[t[:, 2]]
    return abs(np.einsum("ij,ij->i", a, np.cross(b, c)).sum() / 6)


def check(path):
    f = ifcopenshell.open(path)
    problems, compared = [], 0
    for e in f.by_type("IfcElement"):
        if e.is_a("IfcOpeningElement") or not e.Representation:
            continue
        q = {}
        for values in element.get_psets(e, qtos_only=True).values():
            q.update(values)
        want = q.get("NetVolume") or q.get("GrossVolume")
        if not want:
            continue
        for kernel in KERNELS:
            s = geom.settings()
            s.set("use-world-coords", True)
            try:
                shape = geom.create_shape(s, e, geometry_library=kernel).geometry
            except RuntimeError as err:
                problems.append(f"{kernel}: {e.is_a()} {e.Name}: {str(err)[:60]}")
                continue
            v = np.array(shape.verts).reshape(-1, 3)
            t = np.array(shape.faces, dtype=int).reshape(-1, 3)
            if len(t) == 0:
                problems.append(f"{kernel}: {e.is_a()} {e.Name}: no shape (engine volume {want:.4f} m3)")
                continue
            got = mesh_volume(v, t)
            compared += 1
            if abs(got - want) > max(0.01 * want, 1e-4):
                problems.append(
                    f"{kernel}: {e.is_a()} {e.Name}: engine volume {want:.4f} m3, read {got:.4f} m3"
                )
            height = q.get("Height")
            if e.is_a("IfcWall") and height and abs((v[:, 2].max() - v[:, 2].min()) - height) > 0.01:
                problems.append(
                    f"{kernel}: {e.Name}: engine height {height:.3f} m, read {v[:, 2].max() - v[:, 2].min():.3f} m"
                )
    return compared, problems


def main(paths):
    bad = 0
    for path in paths:
        compared, problems = check(path)
        for p in problems:
            print(f"{path}: {p}")
        print(f"{path}: {compared} volumes compared, {len(problems)} problem(s)")
        bad += len(problems)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
