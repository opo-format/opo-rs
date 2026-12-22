#!/usr/bin/env python3
"""List the elements of an IFC file that share space: `python3 -I ci/overlaps_ifc.py FILE.ifc`.

Outside checker only (IfcOpenShell, trimesh and manifold3d are never dependencies of OPO).
Every element with a shape is turned into meshes (one for each closed piece) and each pair whose boxes meet is intersected.
A piece pair that shares more than 100 cm3 is a problem. Parts of one element (a stair flight and its
railing) are not compared with each other. Meshes that are not closed solids are named and
skipped. Exits 1 on any overlap.
"""
import sys

import ifcopenshell
import ifcopenshell.geom
import ifcopenshell.util.element as element
import numpy as np
import trimesh

LIMIT = 1e-4  # m3 (100 cm3: tessellation noise stays below it)
# The casings and sill boards of a door or window are flat boards; in a wall that runs along an
# arc the wall's faces curve away from them (8 cm at 90 cm from the middle in a wall of radius
# 5 m) and the boards stand in the wall. Accepted up to this much (3,000 cm3: the arched double
# door in the wall of radius 5.25 m shares 2,735 cm3) until the engine scribes trim to a curved
# wall (opo-rs issue "Scribe trim boards to curved walls"). Only for a piece that is a board
# (the IFC carries no part names): at most BOARD_THICKNESS thick, as an oriented box, and at
# most BOARD_VOLUME in volume, and a strip or a hollow band, so not a pane of glass. A frame, leaf, sash or glass pane is never one, so it must
# not overlap the wall at all.
CURVED_WALL_TRIM = 3e-3
BOARD_THICKNESS = 0.02  # m
BOARD_VOLUME = 1e-2  # m3
BOARD_WIDTH = 0.12  # m


def top(e):
    while True:
        up = element.get_aggregate(e)
        if up is None:
            return e
        e = up


def on_arc(e):
    """Whether an element's shape has an arc in it (a wall along an arc)."""
    f = e.file
    return any(x.is_a("IfcArcIndex") or x.is_a("IfcCircle") for x in f.traverse(e.Representation))


def is_board(piece):
    """Whether a closed piece of a door or window can be a casing or sill board.

    Thin and small, and either a strip (no wider than BOARD_WIDTH) or a hollow band (a casing
    round an arch, which fills little of its box). A glass pane is thin too, but it is a solid
    plate wider than a strip, so it never passes.
    """
    t = sorted(piece.bounding_box_oriented.primitive.extents)
    volume = abs(piece.volume)
    if t[0] > BOARD_THICKNESS or volume > BOARD_VOLUME:
        return False
    return t[1] <= BOARD_WIDTH or volume / (t[0] * t[1] * t[2]) < 0.3


def mesh_of(shape):
    v = np.array(shape.geometry.verts).reshape(-1, 3)
    t = np.array(shape.geometry.faces).reshape(-1, 3)
    return trimesh.Trimesh(v, t, process=True)


def with_openings(e, plain, settings):
    """The element with each of its openings taken out one at a time, as IFC defines it.

    IfcOpenShell fuses all the openings of an element into one solid before it subtracts them,
    and drops a notch that touches the main opening along a line only (a round window and the
    notch for its sill board). The wall is taken without openings and cut by each in turn.
    """
    openings = [r.RelatedOpeningElement for r in (e.HasOpenings or [])]
    if len(openings) < 2:
        return None
    try:
        m = mesh_of(ifcopenshell.geom.create_shape(plain, e))
        for o in openings:
            m = trimesh.boolean.difference([m, mesh_of(ifcopenshell.geom.create_shape(settings, o))], engine="manifold")
        return m
    except (RuntimeError, ValueError):
        return None


def main(path):
    f = ifcopenshell.open(path)
    settings = ifcopenshell.geom.settings()
    settings.set("use-world-coords", True)
    plain = ifcopenshell.geom.settings()
    plain.set("use-world-coords", True)
    plain.set("disable-opening-subtractions", True)
    items = []
    skipped = []
    for e in f.by_type("IfcElement"):
        if e.is_a("IfcOpeningElement") or not e.Representation:
            continue
        try:
            s = ifcopenshell.geom.create_shape(settings, e)
        except RuntimeError:
            continue  # no body
        m = with_openings(e, plain, settings)
        if m is None:
            m = mesh_of(s)
        # An element can be several closed pieces (a door's leaf and frame, a window's panes).
        for piece in m.split(only_watertight=False):
            if piece.is_volume:
                items.append((e, top(e), piece))
            else:
                skipped.append(f"{e.is_a()} {e.Name}")
    problems = []
    found = {}
    for i, (a, ta, ma) in enumerate(items):
        for b, tb, mb in items[i + 1:]:
            if ta == tb:
                continue
            lo = np.maximum(ma.bounds[0], mb.bounds[0])
            hi = np.minimum(ma.bounds[1], mb.bounds[1])
            if (hi - lo).min() <= 1e-6:
                continue
            both = trimesh.boolean.intersection([ma, mb], engine="manifold")
            vol = 0.0 if both is None or len(both.faces) == 0 else abs(both.volume)
            if vol > LIMIT:
                # Overlap of a board of a door or window with a wall along an arc is kept apart.
                for wall, other, piece in ((a, b, mb), (b, a, ma)):
                    if wall.is_a("IfcWall") and other.is_a() in ("IfcDoor", "IfcWindow") and on_arc(wall) and is_board(piece):
                        found.setdefault((a.id(), b.id()), [a, b, 0.0, 0.0])[3] += vol
                        break
                else:
                    found.setdefault((a.id(), b.id()), [a, b, 0.0, 0.0])[2] += vol
    for a, b, vol, boards in found.values():
        if boards:
            wall, other = (a, b) if a.is_a("IfcWall") else (b, a)
            if boards <= CURVED_WALL_TRIM:
                print(f"accepted (trim on a wall along an arc): {other.is_a()} {other.Name} in {wall.Name}, {boards * 1e6:.0f} cm3")
            else:
                vol += boards
        if vol > 0:
            problems.append(f"{a.is_a()} {a.Name} and {b.is_a()} {b.Name} share {vol * 1e6:.0f} cm3")
    for s in sorted(set(skipped)):
        print(f"not a closed solid, not compared: {s}")
    for p in problems:
        print(p)
    print(f"{len(items)} elements compared, {len(skipped)} skipped, {len(problems)} overlap(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
