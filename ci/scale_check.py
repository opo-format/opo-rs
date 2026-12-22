#!/usr/bin/env python3
"""A small size test: `python3 -I ci/scale_check.py TARGET_DIR LIBRARY_BUILD`.

Generates a repeating building (3 floors of 7 x 3 cells: 156 walls, about 190 doors and windows,
6 stairs; see crates/opo-ifc/examples/scale/generate.py), writes it as IFC with `house_ifc` and
draws one floor's plan with `opo scene`, and fails when a step takes longer than its budget. The
budgets are about ten times what a quiet machine needs, so only a large slowdown trips them.
The files are written to a temporary folder and not kept.
"""
import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path

target, build = Path(sys.argv[1]), sys.argv[2]
here = Path(__file__).resolve().parent.parent
BUDGET_IFC, BUDGET_PLAN = 30.0, 10.0
bad = []
with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp)
    big = tmp / "tower.json"
    subprocess.run([sys.executable, "-I", str(here / "crates/opo-ifc/examples/scale/generate.py"), "3", "7", "3", str(big)], check=True)
    t = time.time()
    subprocess.run([str(target / "examples/house_ifc"), build, str(big), str(tmp / "tower.ifc")], check=True, stdout=subprocess.DEVNULL)
    ifc = time.time() - t
    size = (tmp / "tower.ifc").stat().st_size / 1e6
    print(f"IFC export of 3 floors: {ifc:.1f} s (budget {BUDGET_IFC:.0f} s), {size:.1f} MB")
    if ifc > BUDGET_IFC:
        bad.append("the IFC export is much slower than it was")
    d = json.loads(big.read_text())
    idx, walls = {}, []
    for i, w in enumerate(d["walls"]):
        if w["storey"] == 0:
            idx[i] = len(walls)
            walls.append({"folder": w["folder"], "values": w.get("values", {}), "inputs": w["inputs"]})
    objs = [{"folder": o["folder"], "values": o.get("values", {}), "wall": idx[o["wall"]], "at": o["at"]} for o in d["hosted"] if o["wall"] in idx]
    spec = tmp / "floor.json"
    spec.write_text(json.dumps({"root": build, "lod": "medium", "scale": 50, "walls": walls, "objects": objs,
                                "context": {"level_elevation": 0.0, "level_height": 3.0, "cut_height": 1.2}}))
    t = time.time()
    subprocess.run([str(target / "opo"), "scene", str(spec), "-o", str(tmp / "plan.svg")], check=True)
    plan = time.time() - t
    print(f"plan of one floor ({len(walls)} walls): {plan:.1f} s (budget {BUDGET_PLAN:.0f} s)")
    if plan > BUDGET_PLAN:
        bad.append("the plan is much slower than it was")
for b in bad:
    print("PROBLEM:", b)
sys.exit(1 if bad else 0)
