#!/usr/bin/env python3
"""Check the colours and the mass unit of an IFC file written by OPO.

    python3 -I ci/check_material_colours.py building.ifc [...]

Every IfcMaterial that has a colour must have an IfcSurfaceStyle with a rendering, reached
through an IfcMaterialDefinitionRepresentation, and the file must name its mass unit as a kilo
gram, so that a weight reads back in kilograms. At least one material must be coloured.
"""
import sys

import ifcopenshell
import ifcopenshell.util.unit as unit


def check(path):
    f = ifcopenshell.open(path)
    problems = []
    coloured = 0
    for d in f.by_type("IfcMaterialDefinitionRepresentation"):
        found = False
        for rep in d.Representations:
            for item in rep.Items:
                for style in item.Styles:
                    for s in getattr(style, "Styles", ()):
                        if s.is_a("IfcSurfaceStyleRendering"):
                            c = s.SurfaceColour
                            if all(0.0 <= v <= 1.0 for v in (c.Red, c.Green, c.Blue)):
                                found = True
        if not found:
            problems.append(f"{d.RepresentedMaterial.Name}: no surface colour")
        else:
            coloured += 1
    if not coloured:
        problems.append("no coloured material")
    mass = [u for u in f.by_type("IfcSIUnit") if u.UnitType == "MASSUNIT"]
    if len(mass) != 1 or (mass[0].Prefix, mass[0].Name) != ("KILO", "GRAM"):
        problems.append("the mass unit is not written as kilogram")
    elif abs(unit.calculate_unit_scale(f) - 1.0) > 1e-12:
        problems.append("the length unit is not the metre")
    for p in problems:
        print(f"{path}: {p}")
    print(f"{path}: {coloured} coloured material(s), {len(problems)} problem(s)")
    return len(problems)


if __name__ == "__main__":
    sys.exit(1 if sum(check(p) for p in sys.argv[1:]) else 0)
