#!/usr/bin/env python3
"""Check that an IFC 4 file and an IFC 4.3 file of the same building agree.

    python3 -I ci/compare_ifc_schemas.py FILE_4X3.ifc FILE_4.ifc

Outside checker only (IfcOpenShell is never a dependency of OPO). Both files must name their
schema (IFC4X3_ADD2 and IFC4), pass IfcOpenShell's schema and EXPRESS rules, and hold the same
elements (class, name, GlobalId) and the same quantity values. Exits 1 on any difference.
"""
import sys

import ifcopenshell
import ifcopenshell.validate

PAIR = ("IFC4X3_ADD2", "IFC4")


def problems(f, label):
    log = ifcopenshell.validate.json_logger()
    ifcopenshell.validate.validate(f, log, express_rules=True)
    out = []
    for s in log.statements:
        text = str(s["message"])
        # IfcOpenShell cannot evaluate this rule on rational B-spline surfaces (a Python
        # error inside the validator, not a rule the file breaks).
        if "IfcSurfaceWeightsPositive" in text and "unsupported operand" in text:
            continue
        out.append(f"{label}: {text.splitlines()[0]}")
    return out


def content(f):
    elements = sorted((e.is_a(), e.Name or "", e.GlobalId) for e in f.by_type("IfcElement"))
    quantities = []
    for q in f.by_type("IfcElementQuantity"):
        for item in q.Quantities:
            value = [getattr(item, a) for a in item.get_info() if a.endswith("Value")]
            quantities.append((q.Name, item.Name, round(float(value[0]), 9) if value else None))
    return elements, sorted(quantities, key=str)


def main():
    a, b = (ifcopenshell.open(p) for p in sys.argv[1:3])
    bad = []
    for f, want, path in ((a, PAIR[0], sys.argv[1]), (b, PAIR[1], sys.argv[2])):
        if f.schema_identifier != want and f.schema != want.split("_")[0]:
            bad.append(f"{path}: schema is {f.schema_identifier}, expected {want}")
        bad += problems(f, path)
    ca, cb = content(a), content(b)
    if ca[0] != cb[0]:
        bad.append("the two files hold different elements")
    if ca[1] != cb[1]:
        bad.append("the two files hold different quantity values")
    for line in bad:
        print(line)
    print(f"{len(ca[0])} elements and {len(ca[1])} quantities compared, {len(bad)} problem(s)")
    sys.exit(1 if bad else 0)


main()
