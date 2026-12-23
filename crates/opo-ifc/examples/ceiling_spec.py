"""Scene spec of one storey's ceiling plan from a house_ifc spec: python3 ceiling_spec.py SPEC.json STOREY BUILD OUT.json

Walls of the storey, the ceilings in `free` (class covering) and the `area_hosted` objects in
them; draw it with `opo scene OUT.json --view ceiling -o ceiling.svg`.
"""
import json
import sys

spec, storey, build, out = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]
d = json.load(open(spec))
elev = d["storeys"][storey]["elevation"]
walls = [{"folder": w["folder"], "values": w.get("values", {}), "inputs": w["inputs"]}
         for w in d["walls"] if w.get("storey", 0) == storey]
ceil = {i: n for n, i in enumerate(i for i, f in enumerate(d["free"])
                                   if "ceiling" in f["folder"] and f.get("storey", 0) == storey)}
elements = [{"folder": d["free"][i]["folder"], "values": d["free"][i].get("values", {}),
             "inputs": d["free"][i]["inputs"]} for i in ceil]
objects = [{"folder": o["folder"], "values": o.get("values", {}), "element": ceil[o["host"]],
            "at": o["at"], **({"angle": o["angle"]} if "angle" in o else {})}
           for o in d.get("area_hosted", []) if o["host"] in ceil]
json.dump({"root": build, "lod": "medium", "scale": 50, "walls": walls, "elements": elements,
           "objects": objects, "context": {"level_elevation": elev, "level_height": 3.0}},
          open(out, "w"))
print(len(walls), "walls,", len(elements), "ceilings,", len(objects), "objects")
