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
import ifcopenshell.util.placement
import numpy as np
import trimesh

LIMIT = 1e-4  # m3 (100 cm3: tessellation noise stays below it)
# No allowance: the casings, surrounds and sill boards in a wall along an arc are scribed to the wall by the
# engine (opo-rs#385, #410), and no piece of one shares more than LIMIT with it.


def top(e):
    while True:
        up = element.get_aggregate(e)
        if up is None:
            return e
        e = up


def mesh_of(shape):
    geometry = getattr(shape, "geometry", shape)  # a product's shape, or an item's geometry
    v = np.array(geometry.verts).reshape(-1, 3)
    t = np.array(geometry.faces).reshape(-1, 3)
    return trimesh.Trimesh(v, t, process=True)


def part_meshes(e, settings):
    """The meshes of an element's parts, as (name, mesh), by its shape aspects; None if it has none."""
    aspects = list(getattr(e.Representation, "HasShapeAspects", None) or [])
    if not aspects:
        return None
    # An item's geometry is in the element's own frame: put it in the world by the placement.
    placement = ifcopenshell.util.placement.get_local_placement(e.ObjectPlacement)
    parts = []
    for a in aspects:
        meshes = [
            mesh_of(ifcopenshell.geom.create_shape(settings, i))
            for r in a.ShapeRepresentations
            for i in r.Items
        ]
        if meshes:
            mesh = trimesh.util.concatenate(meshes)
            mesh.apply_transform(placement)
            parts.append((a.Name, mesh))
    return parts


def cut_parts(e, parts, settings):
    """The parts of an element with its openings taken out of each (the parts' items carry none:
    a ceiling with an opening for a light). A part that cannot be cut stays as it is."""
    cutters = [
        mesh_of(ifcopenshell.geom.create_shape(settings, r.RelatedOpeningElement))
        for r in e.HasOpenings
    ]
    cut = []
    for name, mesh in parts:
        try:
            for c in cutters:
                mesh = trimesh.boolean.difference([mesh, c], engine="manifold")
        except (RuntimeError, ValueError):
            pass
        cut.append((name, mesh))
    return cut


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


def element_items(e, plain, settings, skipped):
    """The closed pieces of one element as (element, top, piece, part name)."""
    try:
        s = ifcopenshell.geom.create_shape(settings, e)
    except RuntimeError:
        return []  # no body
    m = with_openings(e, plain, settings)
    named = None
    if m is None:
        named = part_meshes(e, settings)
        m = mesh_of(s)
        if named and e.HasOpenings:
            named = cut_parts(e, named, settings)
    # An element can be several closed pieces (a door's leaf and frame, a window's panes).
    # Parts the IFC names are compared by name, so a board can be told from a frame.
    items = []
    for name, mesh in named or [(None, m)]:
        for piece in mesh.split(only_watertight=False):
            if piece.is_volume:
                items.append((e, top(e), piece, name))
            elif piece.is_watertight and piece.volume < 0:
                continue  # a closed void inside a hollow solid (a cistern's cavity), not a solid
            else:
                skipped.append(f"{e.is_a()} {e.Name}")
    return items


def shared(ia, ib):
    """The volume the pieces of two elements share, counted over every pair of their pieces."""
    total = 0.0
    for a, ta, ma, na in ia:
        for b, tb, mb, nb in ib:
            if ta == tb:
                continue
            lo = np.maximum(ma.bounds[0], mb.bounds[0])
            hi = np.minimum(ma.bounds[1], mb.bounds[1])
            if (hi - lo).min() <= 1e-6:
                continue
            both = trimesh.boolean.intersection([ma, mb], engine="manifold")
            total += 0.0 if both is None or len(both.faces) == 0 else abs(both.volume)
    return total


def main(path, fine=False):
    f = ifcopenshell.open(path)
    settings = ifcopenshell.geom.settings()
    settings.set("use-world-coords", True)
    plain = ifcopenshell.geom.settings()
    plain.set("use-world-coords", True)
    if fine:
        # A curved face meshed twice (the wall's, the board scribed to it) differs by the
        # meshing tolerance over the whole face: a large board on a curved wall needs a finer one.
        for st in (settings, plain):
            st.set("mesher-linear-deflection", 1e-4)
            st.set("mesher-angular-deflection", 0.01)
    plain.set("disable-opening-subtractions", True)
    items = []
    skipped = []
    for e in f.by_type("IfcElement"):
        if e.is_a("IfcOpeningElement") or not e.Representation:
            continue
        items.extend(element_items(e, plain, settings, skipped))
    problems = []
    found = {}
    for i, (a, ta, ma, na) in enumerate(items):
        for b, tb, mb, nb in items[i + 1:]:
            if ta == tb:
                continue
            lo = np.maximum(ma.bounds[0], mb.bounds[0])
            hi = np.minimum(ma.bounds[1], mb.bounds[1])
            if (hi - lo).min() <= 1e-6:
                continue
            both = trimesh.boolean.intersection([ma, mb], engine="manifold")
            vol = 0.0 if both is None or len(both.faces) == 0 else abs(both.volume)
            if vol > LIMIT:
                found.setdefault((a.id(), b.id()), [a, b, 0.0])[2] += vol
    if not fine:
        # A curved face meshed twice (the wall's, a board scribed to it) differs by the meshing
        # tolerance over the whole face, and a big board adds up to a few cm3 over the limit.
        # A pair over the limit is measured again, alone, with a finer mesh.
        fine_settings = ifcopenshell.geom.settings()
        fine_settings.set("use-world-coords", True)
        fine_plain = ifcopenshell.geom.settings()
        fine_plain.set("use-world-coords", True)
        fine_plain.set("disable-opening-subtractions", True)
        for st in (fine_settings, fine_plain):
            st.set("mesher-linear-deflection", 1e-4)
            st.set("mesher-angular-deflection", 0.01)
        again = {}

        def fine_items(e):
            if e.id() not in again:
                again[e.id()] = element_items(e, fine_plain, fine_settings, [])
            return again[e.id()]

        for pair in found.values():
            pair[2] = shared(fine_items(pair[0]), fine_items(pair[1]))
    for a, b, vol in found.values():
        if vol > LIMIT:
            problems.append(f"{a.is_a()} {a.Name} and {b.is_a()} {b.Name} share {vol * 1e6:.0f} cm3")
    for s in sorted(set(skipped)):
        print(f"not a closed solid, not compared: {s}")
    for p in problems:
        print(p)
    print(f"{len(items)} elements compared, {len(skipped)} skipped, {len(problems)} overlap(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1], "--fine" in sys.argv[2:]))
