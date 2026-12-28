#!/usr/bin/env python3
"""Plans and sections of the example pavilion, drawn by `opo scene` and `opo section`.

    python3 -I drawings.py OPO_BINARY BUILD_DIR PAVILION.json OUT_DIR

Every wall, door, window, slab, roof, stair, lift, guard, column and beam of the pavilion goes
into the scene as it does for the example house, so the engine draws their layers, hatches,
stair steps, numbers and arrows. Nothing is added from the IFC file. The SVG is turned into
PNG by Chromium (Playwright), an outside tool only.

Sections: through the hall's west end through the stair's centre and the lift (x = 3.61), the rotunda (x = 22.5), and two long ones
across the hall and the covered link, at y = 7.5 and through the rotunda's centre at y = 9.96.
"""
import json
import os
import subprocess
import sys

OPO, BUILD, HOUSE, OUT = sys.argv[1:5]
os.makedirs(OUT, exist_ok=True)
d = json.load(open(HOUSE))
E = [s["elevation"] for s in d["storeys"]]


def lift(inputs, dz):
    """A path with heights above its storey, raised to heights above the ground."""
    i = json.loads(json.dumps(inputs))
    if isinstance(i.get("path"), list) and i["path"] and isinstance(i["path"][0], list):
        i["path"] = [[*p[:2], p[2] + dz] if len(p) > 2 else p for p in i["path"]]
    return i


def spec_plan(S):
    """The plan of storey S: its walls and the walls running up through it, with their doors
    and windows, the slab of that storey, and what stands on it. The stair and the lift that
    come up from below are seen from above."""
    z = E[S]
    walls, idx = [], {}
    for k, w in enumerate(d["walls"]):
        if w["storey"] == S or S in w.get("spans", []):
            v = dict(w.get("values", {}))
            if w["storey"] == S:
                v.pop("base_offset", None)
            else:
                v["base_offset"] = E[w["storey"]] - z
            idx[k] = len(walls)
            walls.append({"folder": w["folder"], "values": v, "inputs": w["inputs"]})

    def storey_of(o):
        return 1 if o.get("height", 0.0) >= E[1] - 1e-6 else d["walls"][o["wall"]]["storey"]

    hosted = [{"folder": o["folder"], "values": o.get("values", {}), "wall": idx[o["wall"]], "at": o["at"],
               **({"height": o["height"]} if "height" in o else {})}
              for o in d["hosted"] if o["wall"] in idx and storey_of(o) == S]
    els, objs = [], []
    for f in d["free"]:
        c = f["folder"].split("/")[-1]
        if c in ("covering-suspended-ceiling", "roof-pitched"):
            continue
        if c == "IfcSlab":
            if (f.get("storey") or 0) == S and (f.get("level") is None or abs(f["level"] - z) < 1e-6):
                v = dict(f.get("values", {}))
                v["elevation_offset"] = 0.0
                els.append({"folder": f["folder"], "values": v, "inputs": f["inputs"]})
            continue
        above = c in ("stair-spiral", "transport-lift") and S == 1
        if (f.get("storey") or 0) != S and not above:
            continue
        o = {"folder": f["folder"], "values": f.get("values", {}), "inputs": f.get("inputs", {}),
             "at": f.get("at", [0, 0]), "angle": f.get("rotation", 0.0)}
        if above:
            o["plan"] = "above"
        objs.append(o)
    return {"root": BUILD, "lod": "medium", "scale": 50, "walls": walls, "objects": hosted + objs,
            "elements": els, "context": {"level_elevation": z, "level_height": 3.6, "cut_height": 1.5}}


def spec_section():
    """The whole building: walls, openings, slabs, roof and everything free, at their heights."""
    walls = [{"folder": w["folder"], "values": dict(w.get("values", {})), "inputs": w["inputs"]}
             for w in d["walls"]]
    hosted = [{"folder": o["folder"], "values": o.get("values", {}), "wall": o["wall"], "at": o["at"],
               **({"height": o["height"]} if "height" in o else {})} for o in d["hosted"]]
    els, objs = [], []
    for f in d["free"]:
        c = f["folder"].split("/")[-1]
        if c in ("IfcSlab", "roof-pitched", "covering-suspended-ceiling"):
            v = dict(f.get("values", {}))
            if c != "covering-suspended-ceiling":
                v["elevation_offset"] = f["level"] if f.get("level") is not None else E[f.get("storey") or 0]
            els.append({"folder": f["folder"], "values": v, "inputs": f["inputs"]})
        else:
            dz = E[f.get("storey") or 0]
            o = {"folder": f["folder"], "values": f.get("values", {}), "inputs": lift(f.get("inputs", {}), dz),
                 "at": f.get("at", [0, 0]), "angle": f.get("rotation", 0.0)}
            if "path" not in f.get("inputs", {}) and dz:
                o["elevation"] = dz  # objects without a path stand at their storey
            objs.append(o)
    return {"root": BUILD, "lod": "medium", "scale": 50, "walls": walls, "objects": hosted + objs,
            "elements": els, "context": {"level_elevation": 0.0, "level_height": 3.6}}


def svg_to_png(svg, png, width):
    js = os.path.join(OUT, "_svg2png.js")
    open(js, "w").write("""
const { chromium } = require('playwright'); const fs = require('fs');
(async () => { const [i, o, w] = process.argv.slice(2);
  const b = await chromium.launch(); const p = await b.newPage({viewport: {width: +w, height: 1000}});
  const s = fs.readFileSync(i, 'utf8').replace(/width="[^"]*mm" height="[^"]*mm"/, 'width="100%"');
  await p.setContent('<body style="margin:0;background:#fff">' + s + '</body>');
  await (await p.$('svg')).screenshot({path: o, timeout: 120000}); await b.close(); })();
""")
    env = dict(os.environ, NODE_PATH=subprocess.check_output(["npm", "root", "-g"]).decode().strip())
    subprocess.check_call(["node", js, svg, png, str(width)], env=env)
    os.remove(js)


def inject(svg_path, extra):
    s = open(svg_path).read()
    i = s.rindex("</svg>")
    open(svg_path, "w").write(s[:i] + extra + s[i:])


def ring_area(r):
    return sum(r[k][0] * r[(k + 1) % len(r)][1] - r[(k + 1) % len(r)][0] * r[k][1] for k in range(len(r))) / 2


def room_labels(storey):
    """The name and area of each room of the storey, as SVG text in the scene's metres."""
    g = ['<g font-family="Helvetica, Arial, sans-serif">']
    for r in d["rooms"]:
        if r["storey"] != storey:
            continue
        o = r["outline"]
        a = ring_area(o)
        cx = sum((o[k][0] + o[(k + 1) % len(o)][0]) * (o[k][0] * o[(k + 1) % len(o)][1] - o[(k + 1) % len(o)][0] * o[k][1]) for k in range(len(o))) / (6 * a)
        cy = sum((o[k][1] + o[(k + 1) % len(o)][1]) * (o[k][0] * o[(k + 1) % len(o)][1] - o[(k + 1) % len(o)][0] * o[k][1]) for k in range(len(o))) / (6 * a)
        area = abs(a) - sum(abs(ring_area(h)) for h in r.get("holes") or [])
        g.append(f'<text x="{cx:.3f}" y="{-cy:.3f}" font-size="0.24" text-anchor="middle" fill="#a00">{r["name"]} {r["long_name"]}</text>')
        g.append(f'<text x="{cx:.3f}" y="{-cy + 0.28:.3f}" font-size="0.2" text-anchor="middle" fill="#a00">{area:.1f} m²</text>')
    g.append("</g>")
    return "\n".join(g)


def draw(name, spec, *command, storey=None):
    path = os.path.join(OUT, f"_{name}.json")
    json.dump(spec, open(path, "w"))
    svg = os.path.join(OUT, f"{name}.svg")
    subprocess.check_call([OPO, command[0], path, *command[1:], "-o", svg], stderr=subprocess.DEVNULL)
    os.remove(path)
    if storey is not None:
        inject(svg, room_labels(storey))
    svg_to_png(svg, os.path.join(OUT, f"{name}.png"), 1500)


draw("plan-ground", spec_plan(0), "scene", storey=0)
draw("plan-gallery", spec_plan(1), "scene", storey=1)
sec = spec_section()
draw("section-hall-west", sec, "section", "--axis", "x", "--at", "3.61")
draw("section-rotunda", sec, "section", "--axis", "x", "--at", "22.5")
draw("section-long", sec, "section", "--axis", "y", "--at", "7.5")
draw("section-link-rotunda", sec, "section", "--axis", "y", "--at", "9.96")
print("drawings in", OUT)
