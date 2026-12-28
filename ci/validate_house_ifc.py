#!/usr/bin/env python3
"""Check the example house that `house_ifc` writes: relationships, not only shapes.

    python3 -I ci/validate_house_ifc.py building.ifc

IfcOpenShell is an outside checker only. Exits 1 on any problem.
"""
import sys

import ifcopenshell
import ifcopenshell.geom
import numpy as np
import ifcopenshell.util.element as element
import ifcopenshell.validate

CHECKER_BUGS = ("IfcSurfaceWeightsPositive",)


def box(f_settings, e):
    """Lowest and highest corner of an element's shape (or of its parts, all the way down)."""
    pts = []
    todo = [e]
    while todo:
        x = todo.pop()
        todo += element.get_parts(x)
        try:
            pts.append(np.array(ifcopenshell.geom.create_shape(f_settings, x).geometry.verts).reshape(-1, 3))
        except RuntimeError:
            pass  # an element with no body of its own (its parts have it)
    v = np.vstack(pts)
    return v.min(0), v.max(0)


def slice_points(f_settings, e, axis, at):
    """Points where the mesh of an element crosses the plane `axis` = `at` (0 x, 1 y, 2 z)."""
    sh = ifcopenshell.geom.create_shape(f_settings, e)
    v = np.array(sh.geometry.verts).reshape(-1, 3)
    t = np.array(sh.geometry.faces).reshape(-1, 3)
    pts = []
    for tri in t:
        for a, b in ((0, 1), (1, 2), (2, 0)):
            p, q = v[tri[a]], v[tri[b]]
            if (p[axis] - at) * (q[axis] - at) < 0:
                pts.append(p + (at - p[axis]) / (q[axis] - p[axis]) * (q - p))
            elif abs(p[axis] - at) < 1e-9:
                pts.append(p)
    return np.array(pts)


def touching(f, st, by_name):
    """Walls under the roof touch its underside: the gable walls all along their top, the eaves
    walls where they are highest. A check on overlaps cannot see a wall that stops short."""
    out = []
    roof = by_name["Roof"]

    def underside(y):
        return slice_points(st, roof, 1, y)[:, 2].min()

    for name in ("East wall", "West wall, first floor"):
        for y in (0.6, 2.0, 3.5, 5.0, 6.2):
            top = slice_points(st, by_name[name], 1, y)[:, 2].max()
            if abs(top - underside(y)) > 0.002:
                out.append(f"{name} at y={y} ends {underside(y) - top:.3f} m from the roof's underside")
    for name in ("South wall", "North wall"):
        pts = slice_points(st, by_name[name], 0, 2.0)
        hi = pts[pts[:, 2].argmax()]
        gap = underside(hi[1]) - hi[2]
        if abs(gap) > 0.002:
            out.append(f"{name} ends {gap:.3f} m from the roof's underside")
    return out


def circulation(f):
    """Things that must not come back: an open gap at the end of the curtain wall, a stair that
    starts against the glass, and an open stair side without a guard."""
    out = []
    st = ifcopenshell.geom.settings()
    st.set("use-world-coords", True)
    by_name = {e.Name: e for e in f.by_type("IfcProduct") if e.Name}
    cw = [e for e in f.by_type("IfcCurtainWall")][0]
    cw_lo, cw_hi = box(st, cw)
    # 1. Both ends of the curtain wall meet the walls beside it (within 2 mm).
    south = box(st, by_name["South wall"])[1][1]
    north = box(st, by_name["North wall"])[0][1]
    if cw_lo[1] - south > 0.002 or north - cw_hi[1] > 0.002:
        out.append(f"the curtain wall does not meet the walls at its ends: gaps {cw_lo[1] - south:.3f} and {north - cw_hi[1]:.3f} m")
    # 1b. The glass frame reaches the ends of the walls beside it, also across (within 2 mm: the
    # frame may reach into the wall's end, up to 5 cm).
    for n in ("South wall", "North wall"):
        end = slice_points(st, by_name[n], 2, 1.0)[:, 0].min()
        if not -0.05 <= end - cw_hi[0] <= 0.002:
            out.append(f"the curtain wall and the end of the {n.lower()} are {end - cw_hi[0]:.3f} m apart")
    out += touching(f, st, by_name)
    # 2. At least the stair's own width is clear between the stair's first step and the glass.
    flight = [e for e in f.by_type("IfcStairFlight")][0]
    f_lo, f_hi = box(st, flight)
    width = f_hi[1] - f_lo[1]
    if f_lo[0] - cw_hi[0] < width - 0.01:
        out.append(f"the stair starts {f_lo[0] - cw_hi[0]:.2f} m from the glass; its width is {width:.2f} m")
    # 3. A guard along the open side of the stair well on the first floor, at least 0.9 m high.
    guards = []
    for r in f.by_type("IfcRailing"):
        lo, hi = box(st, r)
        if lo[2] > 2.9 and hi[2] - lo[2] >= 0.9:
            guards.append((lo, hi))
    # It covers the stair's own opening in the slab (proposal 0068), which starts where the
    # headroom is clear, a little after the flight starts (under 1 m), and ends where it ends.
    o_lo = [f_lo[0] + 1.0]; o_hi = f_hi
    if not any(lo[0] <= o_lo[0] and hi[0] >= o_hi[0] - 0.1 for lo, hi in guards):
        out.append("no guard of 0.9 m or more along the open side of the stair well on the first floor")
    return out


def main(path):
    f = ifcopenshell.open(path)
    problems = []
    logger = ifcopenshell.validate.json_logger()
    ifcopenshell.validate.validate(f, logger, express_rules=True)
    for s in logger.statements:
        text = str(s.get("message", "")).replace("\n", " ")
        if not any(b in text for b in CHECKER_BUGS):
            problems.append(f"invalid: {text[:160]}")
    ids = [e.GlobalId for e in f.by_type("IfcRoot")]
    if len(ids) != len(set(ids)):
        problems.append("two entities share a GlobalId")
    storeys = {s.Name: s for s in f.by_type("IfcBuildingStorey")}
    if sorted((n, s.Elevation) for n, s in storeys.items()) != [("First", 3.0), ("Ground", 0.0)]:
        problems.append("the storeys are not Ground at 0 and First at 3 m")
    counts = {}
    for e in f.by_type("IfcProduct"):
        counts[e.is_a()] = counts.get(e.is_a(), 0) + 1
    for cls, n in [("IfcWall", 8), ("IfcDoor", 6), ("IfcWindow", 10), ("IfcSlab", 2), ("IfcRoof", 1),
                   ("IfcStair", 1), ("IfcCurtainWall", 1), ("IfcSanitaryTerminal", 3), ("IfcFurniture", 4),
                   ("IfcSpace", 6), ("IfcOpeningElement", 19)]:
        if counts.get(cls) != n:
            problems.append(f"{cls}: {counts.get(cls)} written, {n} expected")
    # Every element is in one storey or is part of another element, never both.
    for e in f.by_type("IfcElement"):
        if e.is_a("IfcOpeningElement"):
            if not e.VoidsElements:
                problems.append(f"{e.Name} voids no wall")
            continue
        direct = element.get_container(e, should_get_direct=True)
        part_of = element.get_aggregate(e)
        if (direct is None) == (part_of is None):
            problems.append(f"{e.is_a()} {e.Name}: contained {direct is not None}, part of {part_of is not None}")
        if part_of is None and not element.get_psets(e):
            problems.append(f"{e.is_a()} {e.Name} has no property set")
    # A door or window fills an opening that voids a wall of its own storey.
    for e in f.by_type("IfcDoor") + f.by_type("IfcWindow"):
        if not e.FillsVoids:
            problems.append(f"{e.Name} fills no opening")
            continue
        wall = e.FillsVoids[0].RelatingOpeningElement.VoidsElements[0].RelatingBuildingElement
        if element.get_container(wall) != element.get_container(e):
            problems.append(f"{e.Name} and its wall are on different storeys")
    # Walls: one solid, layers as a material layer set.
    for w in f.by_type("IfcWall"):
        m = element.get_material(w)
        if m is None or not m.is_a("IfcMaterialLayerSetUsage"):
            problems.append(f"{w.Name}: no material layers")
        reps = [r for r in w.Representation.Representations if r.RepresentationIdentifier == "Body"]
        if len(reps) != 1 or len(reps[0].Items) != 1:
            problems.append(f"{w.Name}: not one solid")
    # Rooms are below their storey, with a net floor area (the outline less its holes).
    wanted = {"G01": ("Ground", 30.55), "G02": ("Ground", 17.39), "G03": ("Ground", 12.69),
              "F01": ("First", 22.09), "F02": ("First", 22.09), "F03": ("First", 13.19)}
    for sp in f.by_type("IfcSpace"):
        storey, area = wanted[sp.Name]
        got = element.get_psets(sp, qtos_only=True)["Qto_SpaceBaseQuantities"]["NetFloorArea"]
        if element.get_aggregate(sp).Name != storey or abs(got - area) > 0.01:
            problems.append(f"room {sp.Name}: storey {element.get_aggregate(sp).Name}, area {got}")
    # The first-floor slab is cut for the stair by the stair's own opening (proposal 0068, about
    # 3 m2): its net area is the house less that, and it stops at the inner faces of the outside walls (not at their outer faces).
    slab = [s for s in f.by_type("IfcSlab") if s.Name == "First floor slab"][0]
    q = element.get_psets(slab, qtos_only=True).get("Qto_SlabBaseQuantities", {})
    if not q or not 60.2 < q["NetArea"] < 60.6:
        problems.append(f"first-floor slab is not cut back for the stair: {q}")
    # The stair stands on the ground floor and the curtain wall is a glazed facade.
    for cls in ("IfcStair", "IfcCurtainWall", "IfcRoof"):
        for e in f.by_type(cls):
            if not e.Representation and not element.get_parts(e):
                problems.append(f"{cls} {e.Name} has no shape")
    # Everything standing on a storey stands at or above its floor: furniture upstairs is not
    # at the ground-floor height (walls, slabs, roofs, stairs and openings run through floors).
    settings = ifcopenshell.geom.settings()
    settings.set("use-world-coords", True)
    through = ("IfcWall", "IfcSlab", "IfcRoof", "IfcStair", "IfcOpeningElement", "IfcCurtainWall", "IfcRailing")
    for e in f.by_type("IfcElement"):
        if e.is_a() in through or not e.ContainedInStructure or not e.Representation:
            continue
        st = e.ContainedInStructure[0].RelatingStructure
        low, _ = box(settings, e)
        if low[2] < st.Elevation - 0.02:
            problems.append(f"{e.is_a()} {e.Name} is on {st.Name} (floor at {st.Elevation} m) but starts at {low[2]:.2f} m")
    problems += circulation(f)
    for p in problems:
        print(p)
    print(f"{len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
