#!/usr/bin/env python3
"""Pictures of the example pavilion: 3D views (plans and sections: drawings.py).

    python3 -I pictures.py OPO_BINARY BUILD_DIR PAVILION.json PAVILION.ifc OUT_DIR

The 3D views are drawn from the IFC file with a depth buffer. IfcOpenShell, shapely, numpy and
Pillow are outside tools only.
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
    centre = np.array([11.0, 5.0, 4.0])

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


render(-35, 30, "3d-south-east")
render(145, 30, "3d-north-west")
render(-35, 60, "3d-no-roof", hide=("IfcRoof",))
print("pictures in", OUT)
