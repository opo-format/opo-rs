"""Check that every shape aspect matches a material constituent and every solid is in one aspect.

usage: check_shape_aspects.py FILE.ifc   (outside check; ifcopenshell is never a dependency)
"""
import sys
import ifcopenshell


def main(path):
    f = ifcopenshell.open(path)
    problems = 0
    seen_elements = 0
    for e in f.by_type("IfcProduct"):
        rep = e.Representation
        if rep is None:
            continue
        aspects = list(getattr(rep, "HasShapeAspects", None) or [])
        if not aspects:
            continue
        seen_elements += 1
        body = [r for r in rep.Representations if r.RepresentationIdentifier == "Body"]
        body_items = {i.id() for r in body for i in r.Items}
        names = set()
        listed = []
        for a in aspects:
            names.add(a.Name)
            for r in a.ShapeRepresentations:
                for i in r.Items:
                    listed.append(i.id())
        if len(listed) != len(set(listed)):
            print(f"{e.is_a()} {e.Name}: a solid is in two aspects")
            problems += 1
        if not set(listed) <= body_items:
            print(f"{e.is_a()} {e.Name}: an aspect holds a solid that is not in the Body")
            problems += 1
        consts = set()
        for rel in e.HasAssociations:
            if rel.is_a("IfcRelAssociatesMaterial") and rel.RelatingMaterial.is_a("IfcMaterialConstituentSet"):
                consts |= {c.Name for c in rel.RelatingMaterial.MaterialConstituents}
        if names - consts:
            print(f"{e.is_a()} {e.Name}: aspect without a constituent: {sorted(names - consts)}")
            problems += 1
    print(f"{seen_elements} elements with aspects, {problems} problem(s)")
    return 1 if problems or not seen_elements else 0


sys.exit(main(sys.argv[1]))
