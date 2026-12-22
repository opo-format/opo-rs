#!/usr/bin/env python3
"""Pictures of the example house: plans, sections and 3D views.

    python3 -I pictures.py OPO_BINARY BUILD_DIR HOUSE.json HOUSE.ifc OUT_DIR

Plans and sections come from `opo scene` and `opo section`, so walls, slabs and the roof have
their layers hatched. Whatever those commands do not draw (stair, furniture, sanitary ware,
the curtain wall, room names) is added from the IFC file. The 3D views are drawn from the IFC
file with a depth buffer. IfcOpenShell, shapely, numpy and Pillow are outside tools only; the
SVG is turned into PNG by Chromium (Playwright).
"""
import json
import math
import os
import subprocess
import sys

import ifcopenshell
import ifcopenshell.geom
import numpy as np
from PIL import Image, ImageDraw
from shapely.geometry import Polygon
from shapely.ops import unary_union

OPO, BUILD, HOUSE, IFC, OUT = sys.argv[1:6]
os.makedirs(OUT, exist_ok=True)
house = json.load(open(HOUSE))
SKIP_PLAN = ("IfcWall", "IfcSlab", "IfcRoof", "IfcDoor", "IfcWindow", "IfcOpeningElement", "IfcSpace")


# ---- the IFC geometry --------------------------------------------------------------------
f = ifcopenshell.open(IFC)
settings = ifcopenshell.geom.settings()
settings.set("use-world-coords", True)
meshes = []  # (class, name, vertices, faces)
for e in f.by_type("IfcElement"):
    if e.is_a("IfcOpeningElement") or not e.Representation:
        continue
    try:
        s = ifcopenshell.geom.create_shape(settings, e)
    except RuntimeError:
        continue
    meshes.append((e.is_a(), e.Name, np.array(s.geometry.verts).reshape(-1, 3),
                   np.array(s.geometry.faces).reshape(-1, 3)))


def cross2(a, b):
    return a[0] * b[1] - a[1] * b[0]


def below(cls_ok, axis, value, side):
    """Triangles of the wanted classes wholly on one side of a plane, projected on the plane."""
    keep = [i for i in range(3) if i != axis]
    out = []
    for cls, _, v, t in meshes:
        if not cls_ok(cls):
            continue
        for tri in t:
            p = v[tri]
            ok = p[:, axis].max() <= value + 1e-9 if side < 0 else p[:, axis].min() >= value - 1e-9
            if ok:
                q = p[:, keep]
                if abs(cross2(q[1] - q[0], q[2] - q[0])) > 1e-9:
                    out.append(Polygon(q))
    merged = unary_union(out) if out else None
    return [] if merged is None else list(getattr(merged, "geoms", [merged]))


def cut(cls_ok, axis, value):
    """The section of the wanted classes by a plane, as polygons in the plane's two axes."""
    from shapely.geometry import LineString
    from shapely.ops import polygonize
    keep = [i for i in range(3) if i != axis]
    polys = []
    for cls, _, v, t in meshes:
        if not cls_ok(cls):
            continue
        segs = []
        for tri in t:
            p = v[tri]
            d = p[:, axis] - value
            pts = []
            for i in range(3):
                a, b = d[i], d[(i + 1) % 3]
                if (a < 0) != (b < 0):
                    u = a / (a - b)
                    pts.append(p[i] + u * (p[(i + 1) % 3] - p[i]))
            if len(pts) == 2:
                segs.append(LineString([tuple(np.round(q[keep], 5)) for q in pts]))
        if segs:
            polys += [g for g in polygonize(unary_union(segs)) if g.area > 1e-6]
    return polys


def path_of(poly):
    def ring(r):
        return "M" + " L".join(f"{x:.4f} {-y:.4f}" for x, y in r.coords) + " Z"
    return " ".join([ring(poly.exterior)] + [ring(i) for i in poly.interiors])


def area_of(room):
    p = Polygon(room["outline"], room.get("holes") or None)
    return p


# ---- plans -------------------------------------------------------------------------------
def spec_plan(storey):
    """Walls that stand on the storey or run up through it, and the doors and windows in them
    that are on this storey (a window above the floor of the second storey has a height of 3 m)."""
    idx, walls = {}, []
    z = house["storeys"][storey]["elevation"]
    for i, w in enumerate(house["walls"]):
        if w["storey"] == storey or storey in w.get("spans", []):
            idx[i] = len(walls)
            v = dict(w.get("values", {}))
            if w["storey"] == storey:
                v.pop("base_offset", None)            # evaluated on its own storey here
            else:
                v["base_offset"] = house["storeys"][w["storey"]]["elevation"] - z   # runs up from below
            walls.append({"folder": w["folder"], "values": v, "inputs": w["inputs"]})
    objs = [{"folder": o["folder"], "values": o.get("values", {}), "wall": idx[o["wall"]], "at": o["at"]}
            for o in house["hosted"]
            if o["wall"] in idx and (1 if o.get("height", 0.0) >= 3.0 or house["walls"][o["wall"]]["storey"] == 1 else 0) == storey]
    return {"root": BUILD, "lod": "medium", "scale": 50, "walls": walls, "objects": objs,
            "context": {"level_elevation": z, "level_height": 3.0, "cut_height": 1.2 if storey == 0 else 4.2}}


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


def plan(storey, name, title):
    spec = os.path.join(OUT, f"_{name}.json")
    json.dump(spec_plan(storey), open(spec, "w"))
    svg = os.path.join(OUT, f"{name}.svg")
    subprocess.check_call([OPO, "scene", spec, "-o", svg])
    os.remove(spec)
    g = ['<g font-family="Helvetica, Arial, sans-serif">']
    if storey == 0:
        wanted = lambda c: c not in SKIP_PLAN
        for p in below(wanted, 2, 1.2, -1):
            g.append(f'<path d="{path_of(p)}" fill="#8a8a8a" fill-opacity="0.16" stroke="none"/>')
        for p in cut(wanted, 2, 1.2):
            g.append(f'<path d="{path_of(p)}" fill="#fff" stroke="#000" stroke-width="0.02"/>')
    else:
        wanted = lambda c: c not in SKIP_PLAN and c not in ("IfcStair", "IfcStairFlight", "IfcCurtainWall", "IfcMember", "IfcPlate")
        # Only what stands on the first floor: meshes whose lowest point is above 2.9 m.
        keep = [(c, n, v, t) for c, n, v, t in meshes if wanted(c) and v[:, 2].min() > 2.9]
        for c, n, v, t in keep:
            polys = [Polygon(v[tri][:, :2]) for tri in t if abs(cross2(v[tri][1, :2] - v[tri][0, :2], v[tri][2, :2] - v[tri][0, :2])) > 1e-9]
            for p in unary_union(polys).geoms if hasattr(unary_union(polys), "geoms") else [unary_union(polys)]:
                g.append(f'<path d="{path_of(p)}" fill="#8a8a8a" fill-opacity="0.16" stroke="#000" stroke-width="0.015"/>')
        for r in house["free"]:
            if r["name"] == "First floor slab":
                for hole in [r["opening"]]:
                    pts = " L".join(f"{x:.3f} {-y:.3f}" for x, y in hole)
                    g.append(f'<path d="M{pts} Z" fill="none" stroke="#000" stroke-width="0.015" stroke-dasharray="0.08 0.05"/>')
                    g.append('<text x="1.0" y="-6.1" font-size="0.17" fill="#000">stair opening</text>')
    for r in house["rooms"]:
        if r["storey"] != storey:
            continue
        p = area_of(r)
        c = p.representative_point()
        g.append(f'<text x="{c.x:.3f}" y="{-c.y:.3f}" font-size="0.24" text-anchor="middle" fill="#a00">{r["name"]} {r["long_name"]}</text>')
        g.append(f'<text x="{c.x:.3f}" y="{-c.y + 0.28:.3f}" font-size="0.2" text-anchor="middle" fill="#a00">{p.area:.1f} m²</text>')
    g.append("</g>")
    inject(svg, "\n".join(g))
    svg_to_png(svg, os.path.join(OUT, f"{name}.png"), 1500)


# ---- sections ----------------------------------------------------------------------------
def spec_section():
    walls = []
    for w in house["walls"]:
        v = dict(w.get("values", {}))
        if w["storey"] == 1:
            v["base_offset"] = 3.0
            if v.get("top_mode") != "unconnected":
                v.update({"top_mode": "unconnected", "unconnected_height": 3.0})
        walls.append({"folder": w["folder"], "values": v, "inputs": w["inputs"]})
    els = []
    for fr in house["free"]:
        if "Slab" in fr["folder"] or "roof" in fr["folder"]:
            v = dict(fr.get("values", {}))
            v["elevation_offset"] = {"Ground floor slab": 0.0, "First floor slab": 3.0, "Roof": 6.0}[fr["name"]]
            els.append({"folder": fr["folder"], "values": v, "inputs": fr["inputs"]})
    return {"root": BUILD, "lod": "medium", "scale": 50, "walls": walls, "elements": els,
            "context": {"level_elevation": 0.0, "level_height": 3.0}}


def section(axis, at, name):
    spec = os.path.join(OUT, f"_{name}.json")
    json.dump(spec_section(), open(spec, "w"))
    svg = os.path.join(OUT, f"{name}.svg")
    subprocess.check_call([OPO, "section", spec, "--axis", axis, "--at", str(at), "-o", svg],
                          stderr=subprocess.DEVNULL)
    os.remove(spec)
    # The section is seen towards +x (u = -y) or +y (u = x); v = z. SVG: (u, -v).
    a = 0 if axis == "x" else 1
    others = lambda c: c in ("IfcStair", "IfcStairFlight", "IfcRailing", "IfcFurniture", "IfcSanitaryTerminal",
                             "IfcCurtainWall", "IfcMember", "IfcPlate")
    g = ['<g stroke="#000" stroke-width="0.02" fill="#e6e6e6">']
    for p in cut(others, a, at):
        pts = []
        for ring in [p.exterior] + list(p.interiors):
            pts.append("M" + " L".join(f"{(-x if axis == 'x' else x):.4f} {-z:.4f}" for x, z in ring.coords) + " Z")
        g.append(f'<path d="{" ".join(pts)}"/>')
    g.append("</g>")
    inject(svg, "\n".join(g))
    svg_to_png(svg, os.path.join(OUT, f"{name}.png"), 1300)


def stair_run(name):
    """A section along the stair (y = 6.2 m) drawn from the IFC file: every element, no hatches."""
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    from matplotlib.patches import Polygon as MP
    fig, ax = plt.subplots(figsize=(11, 7), dpi=120)
    for cls, _, v, t in meshes:
        pass
    colours = {c: tuple(x / 255 for x in COLOURS.get(c, (160, 160, 160))) for c in COLOURS}
    for cls in COLOURS:
        for p in cut(lambda c, cls=cls: c == cls, 1, 6.2):
            ax.add_patch(MP(np.array(p.exterior.coords), fc=colours[cls], ec="k", lw=0.5))
    ax.set_xlim(-1, 11)
    ax.set_ylim(-0.6, 8.3)
    ax.set_aspect("equal")
    ax.set_xlabel("x (m)")
    ax.set_ylabel("z (m)")
    ax.set_title("Section along the stair (y = 6.2 m), from the IFC file")
    fig.savefig(os.path.join(OUT, name + ".png"), bbox_inches="tight")


# ---- 3D, with a depth buffer ------------------------------------------------------------
COLOURS = {"IfcWall": (222, 214, 196), "IfcSlab": (170, 170, 170), "IfcRoof": (150, 76, 66),
           "IfcDoor": (120, 80, 45), "IfcWindow": (130, 175, 205), "IfcStair": (200, 160, 100),
           "IfcStairFlight": (200, 160, 100), "IfcRailing": (60, 60, 60), "IfcCurtainWall": (140, 200, 220),
           "IfcMember": (90, 100, 115), "IfcPlate": (150, 205, 225), "IfcFurniture": (200, 150, 130),
           "IfcSanitaryTerminal": (230, 230, 235)}
GLASS = ("IfcWindow", "IfcPlate")


def render(yaw, pitch, name, hide=(), size=(1500, 1100), cutaway=None):
    W, H = size
    cy, sy, cp, sp = math.cos(math.radians(yaw)), math.sin(math.radians(yaw)), math.cos(math.radians(pitch)), math.sin(math.radians(pitch))
    centre = np.array([5.0, 3.5, 3.0])

    def project(v):
        p = v - centre
        x = cy * p[:, 0] - sy * p[:, 1]
        y0 = sy * p[:, 0] + cy * p[:, 1]
        depth = y0 * cp - p[:, 2] * sp          # towards the viewer: smaller = nearer
        up = y0 * sp + p[:, 2] * cp
        return np.stack([x, up, depth], 1)

    allv = np.vstack([v for c, _, v, t in meshes if c not in hide])
    pv = project(allv)
    scale = min(W / (np.ptp(pv[:, 0]) * 1.08), H / (np.ptp(pv[:, 1]) * 1.08))
    ox, oy = (pv[:, 0].max() + pv[:, 0].min()) / 2, (pv[:, 1].max() + pv[:, 1].min()) / 2
    light = np.array([-0.35, -0.55, 0.75]); light /= np.linalg.norm(light)
    z = np.full((H, W), np.inf)
    img = np.full((H, W, 3), 255.0)
    ident = np.zeros((H, W), np.int32)
    n_id = 0
    order = sorted(range(len(meshes)), key=lambda i: meshes[i][0] in GLASS)
    glass_layers = []
    for i in order:
        cls, _, v, t = meshes[i]
        if cls in hide:
            continue
        n_id += 1
        pv = project(v)
        sx = (pv[:, 0] - ox) * scale + W / 2
        sy_ = H / 2 - (pv[:, 1] - oy) * scale
        base = np.array(COLOURS.get(cls, (160, 160, 160)), float)
        tri3 = v[t]
        nrm = np.cross(tri3[:, 1] - tri3[:, 0], tri3[:, 2] - tri3[:, 0])
        nrm /= np.maximum(np.linalg.norm(nrm, axis=1, keepdims=True), 1e-12)
        shade = 0.5 + 0.5 * np.abs(nrm @ light)
        for k, tri in enumerate(t):
            xs, ys, ds = sx[tri], sy_[tri], pv[tri, 2]
            x0, x1 = int(max(math.floor(xs.min()), 0)), int(min(math.ceil(xs.max()), W - 1))
            y0, y1 = int(max(math.floor(ys.min()), 0)), int(min(math.ceil(ys.max()), H - 1))
            if x0 > x1 or y0 > y1:
                continue
            den = (ys[1] - ys[2]) * (xs[0] - xs[2]) + (xs[2] - xs[1]) * (ys[0] - ys[2])
            if abs(den) < 1e-9:
                continue
            gx, gy = np.meshgrid(np.arange(x0, x1 + 1) + 0.5, np.arange(y0, y1 + 1) + 0.5)
            a = ((ys[1] - ys[2]) * (gx - xs[2]) + (xs[2] - xs[1]) * (gy - ys[2])) / den
            b = ((ys[2] - ys[0]) * (gx - xs[2]) + (xs[0] - xs[2]) * (gy - ys[2])) / den
            c = 1 - a - b
            inside = (a >= -1e-4) & (b >= -1e-4) & (c >= -1e-4)
            d = a * ds[0] + b * ds[1] + c * ds[2]
            sub = z[y0:y1 + 1, x0:x1 + 1]
            win = inside & (d < sub)
            if not win.any():
                continue
            col = np.clip(base * shade[k], 0, 255)
            if cls in GLASS:
                # glass: blend over what is behind it, and let what is behind it show
                img[y0:y1 + 1, x0:x1 + 1][win] = img[y0:y1 + 1, x0:x1 + 1][win] * 0.45 + col * 0.55
            else:
                img[y0:y1 + 1, x0:x1 + 1][win] = col
                sub[win] = d[win]
                ident[y0:y1 + 1, x0:x1 + 1][win] = n_id
    # outlines where the element changes or the depth jumps
    edge = np.zeros((H, W), bool)
    edge[:, 1:] |= ident[:, 1:] != ident[:, :-1]
    edge[1:, :] |= ident[1:, :] != ident[:-1, :]
    img[edge] = img[edge] * 0.35
    Image.fromarray(img.clip(0, 255).astype(np.uint8)).save(os.path.join(OUT, f"{name}.png"))


plan(0, "plan-ground", "Ground floor")
plan(1, "plan-first", "First floor")
section("x", 3.5, "section-stair")
section("x", 6.2, "section-cross")
stair_run("section-stair-run")
render(-35, 30, "3d-south-east")
render(145, 30, "3d-north-west")
render(-35, 55, "3d-no-roof", hide=("IfcRoof",))
print("pictures in", OUT)
