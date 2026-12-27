#!/usr/bin/env python3
"""Check the IFC files that `opo ifc-objects` wrote for the library's objects.

    python3 -I ci/validate_library_ifc.py RUN_LOG OUT_DIR

IfcOpenShell (with pytest, which its express rules use) is an outside checker only: nothing in OPO depends on it. For every file
it runs the EXPRESS rules and then checks that each element has a name, a shape, a material
(or parts) and a property set; for the objects' own files the IFC volume must match the
engine's `.vol` within 2 %. Exits 1 on any problem not listed in KNOWN.
"""
import glob
import os
import re
import sys

import ifcopenshell
import ifcopenshell.geom
import ifcopenshell.util.element as element
import ifcopenshell.util.shape
import ifcopenshell.validate

# Known gaps, each tracked by an issue (none today). Add a name when a gap is found and filed.
KNOWN_WRITE_FAILURES = {}
# Known problems of the files, each tracked by an issue: (file name starts with, text in the
# message, why). Remove a line when it is fixed, so the check catches it coming back.
KNOWN_PROBLEMS = []
# Messages that come from IfcOpenShell's own rule code failing, not from the file.
CHECKER_BUGS = ("IfcSurfaceWeightsPositive",)
# Volume differences allowed: IfcOpenShell meshes curved faces coarsely.
VOLUME_TOLERANCE = 0.02


def main(log, out):
    problems = []

    def report(message):
        name = message.split(":")[0]
        if any(name.startswith(n) and w in message for n, w, _ in KNOWN_PROBLEMS):
            return
        problems.append(message)

    for line in open(log):
        m = re.match(r"FAIL (\S+)", line)
        if m and m.group(1) not in KNOWN_WRITE_FAILURES:
            problems.append(line.strip())
    settings = ifcopenshell.geom.settings()
    settings.set("use-world-coords", True)
    for path in sorted(glob.glob(os.path.join(out, "*.ifc"))):
        name = os.path.basename(path)[:-4]
        try:
            f = ifcopenshell.open(path)
        except Exception as e:  # noqa: BLE001
            report(f"{name}: cannot open: {e}")
            continue
        logger = ifcopenshell.validate.json_logger()
        ifcopenshell.validate.validate(f, logger, express_rules=True)
        for s in logger.statements:
            text = str(s.get("message", "")).replace("\n", " ")
            if any(b in text for b in CHECKER_BUGS):
                continue
            report(f"{name}: {text[:160]}")
        # A space (a parking bay) is no IfcElement but is an object of the library too.
        elements = [
            e
            for e in f.by_type("IfcElement") + f.by_type("IfcSpace")
            if not e.is_a("IfcOpeningElement")
        ]
        if not elements:
            report(f"{name}: no element")
        for e in elements:
            who = f"{name}: {e.is_a()} '{e.Name}'"
            if not e.Name:
                report(f"{who} has no name")
            # A space written with a short attribute list puts its predefined type in the
            # composition type's place: both must be where IFC has them.
            if e.is_a("IfcSpace") and (e.CompositionType != "ELEMENT" or e.PredefinedType is None):
                report(f"{who} has composition type {e.CompositionType}, predefined type {e.PredefinedType}")
            if not e.Representation and not e.IsDecomposedBy:
                report(f"{who} has no shape")
            if not e.is_a("IfcSpace") and not element.get_materials(e) and not e.IsDecomposedBy:
                report(f"{who} has no material")
            if not element.get_psets(e):
                report(f"{who} has no property set")
        vol = path[:-4] + ".vol"
        walls = any(e.is_a("IfcWall") for e in elements)
        if os.path.exists(vol) and not walls:
            want = float(open(vol).read())
            got = 0.0
            for e in elements:
                if e.is_a("IfcWall") or not e.Representation:
                    continue
                got += ifcopenshell.util.shape.get_volume(
                    ifcopenshell.geom.create_shape(settings, e).geometry
                )
            if want > 1e-6 and abs(got - want) > VOLUME_TOLERANCE * want:
                report(f"{name}: volume {got:.5f} m3, the engine's is {want:.5f}")
    for p in problems:
        print(p)
    print(f"{len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1], sys.argv[2]))
