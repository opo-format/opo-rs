//! `opo scene --view plan|ceiling`: a scene with slabs, coverings and objects placed in them,
//! drawn as a plan sheet (proposal 0049).
//!
//! The floor plan and the reflected ceiling plan of one scene lie exactly over each other: the
//! reader looks up at the ceiling as if it were see-through from above, so every object is at
//! the same x and the same y on both sheets and nothing is mirrored. Both sheets get one frame
//! (the extent of everything drawn on either), so they also have the same scale and origin.
//!
//! The ceiling sheet cuts the scene just below the ceiling's underside. It draws walls cut
//! there with their layer hatches, the ceiling's own grid as outlines (never a hatch), the
//! outline of every object placed in the ceiling and the hole it cuts, a line across each
//! opening of a wall (the head of a door or window below the cut), and, on request, the beams
//! above the ceiling dashed. Door swings and furniture are not drawn.

use std::path::PathBuf;

use opo_engine::{
    AreaPlacement, Context, Evaluated, Library, Object, Placement, Scene, SceneInput,
    build_scene_with,
};
use opo_model::LineClass;
use opo_recipe::joins::{difference_exact, union_exact};
use opo_recipe::{LineString, MultiPolygon, Polygon};
use opo_render::{PlanSheet, SheetLayer, SheetLines};
use serde_json::Value;

type V = serde_json::Map<String, Value>;

/// How far below the ceiling's underside the ceiling sheet is cut, when the cut is not given.
const BELOW_UNDERSIDE: f64 = 0.001;
/// Chords of a full circle when a curve is drawn as a polyline.
const SAMPLES: usize = 48;

/// What `opo scene` was asked besides the spec.
#[derive(Debug, Clone, Default)]
pub(crate) struct Options {
    /// `--view ceiling`: the reflected ceiling plan.
    pub ceiling: bool,
    /// `--view above`: the plan of the floor above, seen from above (proposal 0057).
    pub above: bool,
    /// `--view roof`: the roofs and what stands in them, seen from above.
    pub roof: bool,
    /// `--cut-height M`: where the sheet is cut, above the storey.
    pub cut_height: Option<f64>,
    /// `--beams`: draw the beams above the ceiling, dashed.
    pub beams: bool,
}

/// Whether the spec has slabs, coverings, objects placed in them or objects standing on the
/// floor, which only this drawing knows.
pub(crate) fn wants_sheet(spec: &Value, o: &Options) -> bool {
    o.ceiling
        || o.above
        || o.roof
        || spec
            .get("elements")
            .and_then(Value::as_array)
            .is_some_and(|e| !e.is_empty())
        || spec
            .get("objects")
            .and_then(Value::as_array)
            .is_some_and(|l| {
                l.iter().any(|o| {
                    o.get("element").is_some()
                        || (o.get("wall").is_none() && o.get("at").is_some_and(Value::is_array))
                })
            })
}

fn obj(v: Option<&Value>) -> V {
    match v {
        Some(Value::Object(m)) => m.clone(),
        _ => V::new(),
    }
}

fn class_of(name: Option<&str>) -> LineClass {
    match name {
        Some("cut") => LineClass::Cut,
        Some("hidden") => LineClass::Hidden,
        Some("overhead") => LineClass::Overhead,
        Some("annotation") => LineClass::Annotation,
        _ => LineClass::Projected,
    }
}

/// A curve as a polyline in plan.
fn polyline(c: &opo_recipe::exact::NurbsCurve) -> Vec<[f64; 2]> {
    if c.degree <= 1 {
        return c.points.iter().map(|p| [p[0], p[1]]).collect();
    }
    let (lo, hi) = (c.knots[c.degree], c.knots[c.points.len()]);
    (0..=SAMPLES)
        .map(|i| {
            let p = c.point_at(lo + (hi - lo) * i as f64 / SAMPLES as f64);
            [p[0], p[1]]
        })
        .collect()
}

/// The outlines of a profile as polylines: straight edges as they are, arcs and circles
/// drawn as chords (a profile with curved edges has no polygons).
fn profile_rings(p: &opo_recipe::exact::Profile) -> Vec<Vec<[f64; 2]>> {
    use opo_recipe::exact::Profile;
    if let Some(shape) = p.to_polygons() {
        return rings(&shape);
    }
    match p {
        Profile::Area { outer, holes } => std::iter::once(outer)
            .chain(holes)
            .map(|l| l.0.iter().flat_map(polyline).collect())
            .collect(),
        Profile::Union { of } => of.iter().flat_map(profile_rings).collect(),
        Profile::Difference { .. } => Vec::new(),
    }
}

/// A profile as polygons, its arcs and circles drawn as small chords (the plan of a round wall).
fn chord_polygons(p: &opo_recipe::exact::Profile) -> Option<MultiPolygon<f64>> {
    use opo_recipe::exact::Profile;
    const CHORDS: usize = 96;
    if let Some(shape) = p.to_polygons() {
        return Some(shape);
    }
    match p {
        Profile::Area { outer, holes } => Profile::Area {
            outer: outer.faceted(CHORDS),
            holes: holes.iter().map(|h| h.faceted(CHORDS)).collect(),
        }
        .to_polygons(),
        Profile::Union { of } => {
            let mut all = MultiPolygon(Vec::new());
            for q in of {
                all = union_exact(&all, &chord_polygons(q)?);
            }
            Some(all)
        }
        Profile::Difference { from, minus } => {
            let mut all = chord_polygons(from)?;
            for q in minus {
                all = difference_exact(&all, &chord_polygons(q)?);
            }
            Some(all)
        }
    }
}

/// The rings of a shape as closed polylines.
fn rings(shape: &MultiPolygon<f64>) -> Vec<Vec<[f64; 2]>> {
    shape
        .iter()
        .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
        .map(|r| r.coords().map(|c| [c.x, c.y]).collect())
        .collect()
}

fn polygon(points: &[[f64; 2]]) -> MultiPolygon<f64> {
    let mut ring: Vec<(f64, f64)> = points.iter().map(|p| (p[0], p[1])).collect();
    if let Some(first) = ring.first().copied() {
        ring.push(first);
    }
    MultiPolygon(vec![Polygon::new(LineString::from(ring), vec![])])
}

/// The convex hull of points in plan, counter-clockwise.
fn hull(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut out: Vec<[f64; 2]> = Vec::new();
    for pass in 0..2 {
        let start = out.len();
        let iter: Vec<[f64; 2]> = if pass == 0 {
            pts.clone()
        } else {
            pts.iter().rev().copied().collect()
        };
        for p in iter {
            while out.len() >= start + 2
                && cross(out[out.len() - 2], out[out.len() - 1], p) <= 1e-12
            {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// The solids of a body as straight-edged convex pieces (curves as chords).
fn pieces(body: &opo_recipe::exact::Body) -> Vec<opo_recipe::convex::Convex> {
    opo_recipe::convex::from_body(body)
        .or_else(|| opo_recipe::convex::from_body(&body.faceted(SAMPLES)))
        // A solid cut by another (a frame with an arched opening), or turned, as the overlap
        // check cuts it into pieces.
        .or_else(|| crate::audit::pieces(body))
        .unwrap_or_else(|| {
            eprintln!(
                "a solid is left out of the sheet: it is not made of solids this drawing can cut"
            );
            Vec::new()
        })
}

/// What a body covers in plan, seen from below: the part of it at or above `from` (all of it
/// when `None`).
fn footprint(body: &opo_recipe::exact::Body, from: Option<f64>) -> MultiPolygon<f64> {
    let mut out = MultiPolygon(Vec::new());
    for piece in pieces(body) {
        let piece = match from {
            Some(z) => match piece.clipped([0.0, 0.0, -1.0], -z) {
                Some(p) => p,
                None => continue,
            },
            None => piece,
        };
        let h = hull(piece.points().map(|p| [p[0], p[1]]).collect());
        if h.len() >= 3 {
            out = union_exact(&out, &polygon(&h));
        }
    }
    out
}

/// The two sides of an opening: a line across the wall at each end of its width (no sheet draws
/// them now: the wall above an opening is whole at the ceiling's cut).
fn jamb_lines(opening: &MultiPolygon<f64>) -> Vec<Vec<[f64; 2]>> {
    let pts: Vec<[f64; 2]> = opening
        .iter()
        .flat_map(|p| p.exterior().coords().map(|c| [c.x, c.y]))
        .collect();
    let h = hull(pts);
    if h.len() < 3 {
        return Vec::new();
    }
    // The longest edge gives the direction along the opening.
    let (mut best, mut d) = (0.0, [1.0, 0.0]);
    for i in 0..h.len() {
        let (a, b) = (h[i], h[(i + 1) % h.len()]);
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        if len > best {
            best = len;
            d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        }
    }
    let along = |p: &[f64; 2]| p[0] * d[0] + p[1] * d[1];
    let across = |p: &[f64; 2]| -p[0] * d[1] + p[1] * d[0];
    let (a0, a1) = h.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
        (lo.min(along(p)), hi.max(along(p)))
    });
    let (c0, c1) = h.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
        (lo.min(across(p)), hi.max(across(p)))
    });
    let at = |a: f64, c: f64| [a * d[0] - c * d[1], a * d[1] + c * d[0]];
    vec![vec![at(a0, c0), at(a0, c1)], vec![at(a1, c0), at(a1, c1)]]
}

/// What a set of solids covers in plan where the plane at `cut` meets them.
fn cut_shape(solids: Vec<opo_recipe::convex::Convex>, cut: f64) -> MultiPolygon<f64> {
    let mut shape = MultiPolygon(Vec::new());
    for s in solids {
        let Some(mut c) = s.section([0.0, 0.0, 1.0], cut) else {
            continue;
        };
        let (cx, cy) = (
            c.iter().map(|p| p[0]).sum::<f64>() / c.len() as f64,
            c.iter().map(|p| p[1]).sum::<f64>() / c.len() as f64,
        );
        c.sort_by(|a, b| {
            (a[1] - cy)
                .atan2(a[0] - cx)
                .total_cmp(&(b[1] - cy).atan2(b[0] - cx))
        });
        let ring: Vec<[f64; 2]> = c.iter().map(|p| [p[0], p[1]]).collect();
        shape = union_exact(&shape, &polygon(&ring));
    }
    shape
}

/// The plan of a stair that goes up from this floor and the plan of the same stair arriving from
/// the floor below (`"plan": "above"`) are one drawing: the flight going up to the break line,
/// then the stair coming from below. This is what the first covers: the hull of what it draws
/// solid, the cut and what lies below the cut.
fn cover_of(
    cut_parts: &[opo_engine::Part],
    flat: &impl Fn([f64; 3]) -> [f64; 3],
    h: f64,
) -> MultiPolygon<f64> {
    let mut pts: Vec<[f64; 2]> = Vec::new();
    let mut meshes = Vec::new();
    for part in cut_parts {
        let pcs = pieces(&part.body.mapped(flat));
        for p in rings(&cut_shape(pcs.clone(), h)).iter().flatten() {
            pts.push(*p);
        }
        meshes.extend(opo_recipe::solids::drawing_mesh(&pcs));
    }
    let refs: Vec<&opo_recipe::Solid> = meshes.iter().collect();
    for [a, b] in opo_recipe::derive::visible_edges_below(&refs, h) {
        pts.push(a);
        pts.push(b);
    }
    let hl = hull(pts);
    if hl.len() >= 3 {
        polygon(&hl)
    } else {
        MultiPolygon(Vec::new())
    }
}

/// The parts of `lines` inside `cover` (or outside it).
fn clip_lines(
    cover: &MultiPolygon<f64>,
    lines: Vec<Vec<[f64; 2]>>,
    inside: bool,
) -> Vec<Vec<[f64; 2]>> {
    use geo::BooleanOps;
    let ls: Vec<geo::LineString<f64>> = lines
        .into_iter()
        .filter(|l| l.len() >= 2)
        .map(|l| l.into_iter().map(|p| (p[0], p[1])).collect())
        .collect();
    cover
        .clip(&geo::MultiLineString(ls), !inside)
        .0
        .into_iter()
        .map(|l| l.coords().map(|c| [c.x, c.y]).collect())
        .collect()
}

/// Whether `cover` holds the point.
fn covers(cover: &MultiPolygon<f64>, p: [f64; 2]) -> bool {
    use geo::Intersects;
    cover.intersects(&geo::Point::new(p[0], p[1]))
}

fn extend(extent: &mut Option<[[f64; 2]; 2]>, p: [f64; 2]) {
    let e = extent.get_or_insert([p, p]);
    for i in 0..2 {
        e[0][i] = e[0][i].min(p[i]);
        e[1][i] = e[1][i].max(p[i]);
    }
}

/// The class of an element, by its IFC class.
#[derive(PartialEq, Clone, Copy)]
enum Kind {
    /// A slab, covering or roof: the ceiling (or the floor above, seen from below).
    Ceiling,
    /// A beam or member: drawn only when asked, dashed.
    Beam,
    /// Anything else (a column…): cut by the plane.
    Cut,
}

fn kind_of(class: &str) -> Kind {
    match class {
        "IfcSlab" | "IfcCovering" | "IfcRoof" | "IfcPlate" => Kind::Ceiling,
        "IfcBeam" | "IfcMember" => Kind::Beam,
        _ => Kind::Cut,
    }
}

fn evaluate<'a>(
    lib: &Library,
    types: &'a [Object],
    specs: &[Value],
    context: &Context,
) -> Result<Vec<Evaluated<'a>>, String> {
    types
        .iter()
        .zip(specs)
        .map(|(t, s)| {
            t.evaluate_in(
                lib,
                &obj(s.get("values")),
                &obj(s.get("inputs")),
                None,
                context,
            )
            .map_err(|e| e.to_string())
        })
        .collect()
}

/// `--view above`: the plan of the floor above, seen from above (proposal 0057). The spec's
/// `elements` that are slabs, coverings or roofs are the floor above, its top at `floor_z`
/// (metres above the base of the objects); its `objects` without `wall` or `element` are the
/// free objects (stairs) that arrive at it, each with `at` [x, y] and `angle`. Each object's
/// `plan_above` is drawn whole, solid seen through an opening and dashed under a slab.
fn floor_above(spec: &Value) -> Result<String, String> {
    use opo_check::{DirResolver, load_type};
    let root = PathBuf::from(spec.get("root").and_then(Value::as_str).unwrap_or("."));
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: root.clone(),
    };
    let lod = match spec.get("lod").and_then(Value::as_str).unwrap_or("medium") {
        "low" => opo_model::Lod::Low,
        "high" => opo_model::Lod::High,
        _ => opo_model::Lod::Medium,
    };
    let scale = spec.get("scale").and_then(Value::as_f64).unwrap_or(50.0);
    let floor_z = spec
        .get("floor_z")
        .and_then(Value::as_f64)
        .ok_or("--view above needs `floor_z` in the spec: the top of the floor above, in metres above the base of the stairs")?;
    let list = |k: &str| {
        spec.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    // The storey the objects stand in, as for every other view: a ramp or a stair takes its
    // rise from `level.height`, so it must be the same here as in the scene and the section.
    let context: Context = match spec.get("context") {
        Some(c) => serde_json::from_value(c.clone()).map_err(|e| format!("context: {e}"))?,
        None => Context::default(),
    };
    let level_context = |c: &Context| {
        let mut m = serde_json::Map::new();
        m.insert(
            "level".into(),
            serde_json::json!({ "elevation": c.level_elevation, "height": c.level_height }),
        );
        m.insert(
            "view".into(),
            serde_json::json!({ "cut_height": c.cut_height }),
        );
        m
    };
    let load = |o: &Value| -> Result<_, String> {
        let folder = o
            .get("folder")
            .and_then(Value::as_str)
            .ok_or("each entry needs a folder")?;
        let def = load_type(&root.join(folder))?;
        let input = opo_recipe::Input::new()
            .with_values(obj(o.get("values")))
            .with_inputs(obj(o.get("inputs")))
            .with_context(level_context(&context));
        let ev = opo_recipe::run(&def, &input, &resolver).map_err(|e| e.to_string())?;
        Ok((def, ev))
    };
    let mut slabs = Vec::new();
    for o in list("elements") {
        let (def, ev) = load(&o)?;
        if kind_of(&def.ifc.class) == Kind::Ceiling {
            slabs.push((def, ev));
        }
    }
    let mut objects = Vec::new();
    for o in list("objects") {
        if o.get("wall").is_some() || o.get("element").is_some() {
            continue;
        }
        let (def, ev) = load(&o)?;
        let at = match o.get("at").and_then(Value::as_array).map(Vec::as_slice) {
            Some([x, y]) => [x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)],
            None => [0.0, 0.0],
            _ => return Err("an object has `at` as [x, y]".into()),
        };
        let angle = o.get("angle").and_then(Value::as_f64).unwrap_or(0.0);
        objects.push((def, ev, at, angle));
    }
    let slab_refs: Vec<_> = slabs.iter().map(|(d, e)| (d, e)).collect();
    let placed: Vec<_> = objects
        .iter()
        .map(|(def, ev, at, angle)| opo_render::FloorObject {
            def,
            ev,
            at: *at,
            angle: *angle,
        })
        .collect();
    opo_render::floor_plan_above_svg(&slab_refs, &placed, floor_z, lod, scale)
        .map_err(|e| e.to_string())
}

/// Draw the sheet of the scene in `spec`: its floor plan, or with `o.ceiling` its reflected
/// ceiling plan. Returns the SVG.
pub(crate) fn scene_sheet(spec: &Value, o: &Options) -> Result<String, String> {
    if o.above {
        return floor_above(spec);
    }
    let root = PathBuf::from(spec.get("root").and_then(Value::as_str).unwrap_or("."));
    let lib = Library::new(&root);
    let lod = match spec.get("lod").and_then(Value::as_str).unwrap_or("medium") {
        "low" => opo_model::Lod::Low,
        "high" => opo_model::Lod::High,
        _ => opo_model::Lod::Medium,
    };
    let scale = spec.get("scale").and_then(Value::as_f64).unwrap_or(50.0);
    let mut context: Context = match spec.get("context") {
        Some(c) => serde_json::from_value(c.clone()).map_err(|e| format!("context: {e}"))?,
        None => Context::default(),
    };
    let list = |k: &str| {
        spec.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let folder = |w: &Value| -> Result<PathBuf, String> {
        Ok(root.join(
            w.get("folder")
                .and_then(Value::as_str)
                .ok_or("each entry needs a folder")?,
        ))
    };
    let load = |l: &[Value]| -> Result<Vec<Object>, String> {
        l.iter()
            .map(|w| lib.load(&folder(w)?).map_err(|e| e.to_string()))
            .collect()
    };
    let (area_specs, other_specs): (Vec<_>, Vec<_>) = list("objects")
        .into_iter()
        .partition(|o| o.get("element").is_some());
    // Objects in neither a wall nor an element stand on the floor: `at` [x, y], `angle`.
    let (free_specs, wall_object_specs): (Vec<_>, Vec<_>) = other_specs
        .into_iter()
        .partition(|o| o.get("wall").is_none() && o.get("at").is_some_and(Value::is_array));

    let element_specs = list("elements");
    let element_types = load(&element_specs)?;
    let elements = evaluate(&lib, &element_types, &element_specs, &context)?;
    // Where the sheet is cut. The ceiling sheet: just below the lowest underside among the
    // ceilings of the scene, unless given.
    let class_of_element = |e: &Evaluated<'_>| kind_of(&e.object().definition().ifc.class);
    let cut = if o.ceiling {
        match o.cut_height {
            Some(c) => c,
            None => {
                let lowest = elements
                    .iter()
                    .filter(|e| class_of_element(e) == Kind::Ceiling)
                    .filter_map(|e| e.provides().ok()?.get("bottom")?.as_f64())
                    .fold(f64::INFINITY, f64::min);
                if !lowest.is_finite() {
                    return Err(
                        "no ceiling in the scene gives its underside: add a ceiling element \
                         or give --cut-height"
                            .into(),
                    );
                }
                lowest - BELOW_UNDERSIDE
            }
        }
    } else {
        o.cut_height.unwrap_or(context.cut_height)
    };
    context.cut_height = cut;
    let wall_specs = list("walls");
    let wall_types = load(&wall_specs)?;
    let walls = evaluate(&lib, &wall_types, &wall_specs, &context)?;
    // Objects placed in walls (doors, windows).
    let wall_object_types = load(&wall_object_specs)?;
    let mut wall_objects = Vec::new();
    let mut wall_at = Vec::new();
    for (s, t) in wall_object_specs.iter().zip(&wall_object_types) {
        let wall = s
            .get("wall")
            .and_then(Value::as_u64)
            .ok_or("each object needs a wall")? as usize;
        let (host, wall2) = crate::hosting::wall_host(&walls, s, wall)?;
        wall_objects.push(
            t.evaluate_in(
                &lib,
                &obj(s.get("values")),
                &obj(s.get("inputs")),
                Some(&host),
                &context,
            )
            .map_err(|e| e.to_string())?,
        );
        let f = |k: &str| s.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let from = match s.get("from").and_then(Value::as_str) {
            None | Some("start") => opo_engine::Anchor::Start,
            Some("end") => opo_engine::Anchor::End,
            Some("vertex") => opo_engine::Anchor::Vertex(
                s.get("vertex")
                    .and_then(Value::as_u64)
                    .ok_or("an object placed `from: vertex` needs `vertex`")?
                    as usize,
            ),
            Some(other) => return Err(format!("`from` is start, end or vertex, not `{other}`")),
        };
        wall_at.push((wall, f("at"), f("height"), f("offset"), from, wall2));
    }
    let placements: Vec<_> = wall_objects
        .iter()
        .zip(&wall_at)
        .map(|(e, (wall, at, height, offset, from, wall2))| {
            let p = Placement::new(e, *wall, *at)
                .with_from(*from)
                .with_height(*height)
                .with_offset(*offset);
            match wall2 {
                Some(w2) => p.with_second_wall(*w2),
                None => p,
            }
        })
        .collect();
    // Objects placed in slabs and coverings (proposal 0048).
    let area_types = load(&area_specs)?;
    let mut area_objects = Vec::new();
    let mut area_at = Vec::new();
    let mut area_frames: Vec<Option<opo_engine::RoofFrame>> = Vec::new();
    for (s, t) in area_specs.iter().zip(&area_types) {
        let element =
            s.get("element")
                .and_then(Value::as_u64)
                .ok_or("`element` is the position of the host in `elements`")? as usize;
        let roof = elements.get(element).ok_or_else(|| {
            format!("an object names element {element}, which is not in the scene")
        })?;
        let mut host = roof.provides().map_err(|e| e.to_string())?;
        let frame = area_frame(s, roof, t)?;
        if let Some(f) = &frame {
            host.extend(f.provides());
        }
        let framed = frame.is_some();
        area_frames.push(frame);
        area_objects.push(evaluate_in_element(
            &lib, t, s, roof, &host, framed, &context,
        )?);
        let at = match (
            s.get("at").and_then(Value::as_array).map(Vec::as_slice),
            &area_frames[area_frames.len() - 1],
        ) {
            (_, Some(f)) => [f.origin[0], f.origin[1]],
            (Some([x, y]), None) => [x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)],
            (None, None) => [0.0, 0.0],
            _ => return Err("an object in an element has `at` as [x, y]".into()),
        };
        let angle = s.get("angle").and_then(Value::as_f64).unwrap_or(0.0);
        let lift = s.get("elevation").and_then(Value::as_f64).unwrap_or(0.0);
        area_at.push((element, at, angle, lift));
    }
    // Objects standing on the floor (fixtures, furniture, stairs): placed by `at` and `angle`.
    let free_types = load(&free_specs)?;
    let mut free_objects = Vec::new();
    let mut free_at = Vec::new();
    for (s, t) in free_specs.iter().zip(&free_types) {
        free_objects.push(
            t.evaluate_in(
                &lib,
                &obj(s.get("values")),
                &obj(s.get("inputs")),
                None,
                &context,
            )
            .map_err(|e| e.to_string())?,
        );
        let at = match s.get("at").and_then(Value::as_array).map(Vec::as_slice) {
            Some([x, y]) => [x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)],
            _ => return Err("an object on the floor has `at` as [x, y]".into()),
        };
        free_at.push((
            at,
            s.get("angle").and_then(Value::as_f64).unwrap_or(0.0),
            s.get("plan").and_then(Value::as_str) == Some("above"),
        ));
    }
    let free_refs: Vec<(&Evaluated<'_>, [f64; 2], f64, bool)> = free_objects
        .iter()
        .zip(&free_at)
        .map(|(e, (at, angle, above))| (e, *at, *angle, *above))
        .collect();
    let area_placements: Vec<_> = area_objects
        .iter()
        .zip(&area_at)
        .zip(&area_frames)
        .map(|((e, (element, at, angle, lift)), frame)| match frame {
            Some(f) => AreaPlacement::in_roof(e, *element, f.clone()).with_angle(*angle),
            None => AreaPlacement::new(e, *element, *at)
                .with_angle(*angle)
                .with_elevation(*lift),
        })
        .collect();
    let wall_refs: Vec<_> = walls.iter().collect();
    let element_refs: Vec<_> = elements.iter().collect();
    let scene = build_scene_with(
        &SceneInput::new(lod)
            .with_walls(&wall_refs)
            .with_objects(&placements)
            .with_others(&element_refs)
            .with_area_objects(&area_placements),
    )
    .map_err(|e| e.to_string())?;
    for (i, w) in scene.walls.iter().enumerate() {
        for n in &w.notes {
            let kind = if n.ends_with("does not fit") {
                "warning"
            } else {
                "note"
            };
            eprintln!("{kind}: wall {}: {n}", i + 1);
        }
    }
    let hosts: Vec<usize> = area_at.iter().map(|(e, _, _, _)| *e).collect();
    let area_refs: Vec<(&Evaluated<'_>, [f64; 2], f64)> = area_objects
        .iter()
        .zip(&area_at)
        .map(|(e, (_, at, angle, _))| (e, *at, *angle))
        .collect();
    let sheet = Drawn::new(
        &scene,
        &Inputs {
            walls: &walls,
            elements: &elements,
            wall_objects: &wall_objects,
            hosts: &hosts,
            area_objects: &area_refs,
            free_objects: &free_refs,
            lod,
            cut,
        },
        o,
    )?;
    Ok(sheet.svg(o.ceiling, scale))
}

/// What a sheet is drawn from, besides the scene.
#[derive(Clone, Copy)]
struct Inputs<'a> {
    walls: &'a [Evaluated<'a>],
    elements: &'a [Evaluated<'a>],
    /// The objects placed in walls, in the order of the scene's objects.
    wall_objects: &'a [Evaluated<'a>],
    /// The element each object placed in an element is in.
    hosts: &'a [usize],
    /// The objects placed in elements, with where each stands (`at`, `angle`).
    area_objects: &'a [(&'a Evaluated<'a>, [f64; 2], f64)],
    /// The objects standing on the floor, with where each stands (`at`, `angle`).
    /// The objects standing on the floor: where each stands and whether the plan shows it as
    /// seen from the floor above, down the stair (`"plan": "above"`).
    free_objects: &'a [(&'a Evaluated<'a>, [f64; 2], f64, bool)],
    lod: opo_model::Lod,
    cut: f64,
}

/// Everything the scene draws on either sheet.
struct Drawn<'a> {
    layers: Vec<SheetLayer<'a>>,
    /// What only the ceiling sheet draws: the ceiling's grid, the holes, the heads, the beams.
    ceiling: Vec<SheetLines>,
    /// What the floor plan draws of the objects in walls: their swings and opening lines.
    wall_lines: Vec<SheetLines>,
    /// The objects placed in ceilings, as lines of their own class.
    objects: Vec<SheetLines>,
    /// The texts of the objects on the floor (the numbers of the steps of a stair).
    texts: Vec<opo_render::SheetText>,
    extent: Option<[[f64; 2]; 2]>,
}

impl<'a> Drawn<'a> {
    fn new(scene: &Scene, i: &Inputs<'a>, o: &Options) -> Result<Drawn<'a>, String> {
        let Inputs {
            walls,
            elements,
            wall_objects,
            hosts,
            area_objects,
            free_objects,
            lod,
            cut,
        } = *i;
        if o.roof {
            // The roof plan: the roofs and the objects in them seen from above, as lines: the
            // eaves, ridges, hips and valleys, and the outline of a roof window, a chimney or a
            // pipe. What is cut at a floor does not belong to it.
            let n_in_walls = scene.objects.len() - hosts.len();
            let mut meshes: Vec<opo_recipe::Solid> = Vec::new();
            for e in scene.elements.iter().filter(|e| e.class == "IfcRoof") {
                meshes.extend(opo_recipe::solids::drawing_mesh(&pieces(&e.body)));
            }
            for so in &scene.objects[n_in_walls..] {
                for part in &so.parts {
                    meshes.extend(opo_recipe::solids::drawing_mesh(&pieces(&part.body)));
                }
            }
            let refs: Vec<&opo_recipe::Solid> = meshes.iter().collect();
            let lines: Vec<Vec<[f64; 2]>> = opo_recipe::derive::visible_edges_below(&refs, 1e6)
                .into_iter()
                .map(|[a, b]| vec![a, b])
                .collect();
            let mut extent = None;
            lines.iter().flatten().for_each(|p| extend(&mut extent, *p));
            return Ok(Drawn {
                layers: Vec::new(),
                ceiling: vec![SheetLines {
                    group: Some("roof".into()),
                    class: LineClass::Projected,
                    role: None,
                    polylines: lines,
                }],
                wall_lines: Vec::new(),
                objects: Vec::new(),
                texts: Vec::new(),
                extent,
            });
        }
        let mut layers = Vec::new();
        let mut texts: Vec<opo_render::SheetText> = Vec::new();
        let mut ceiling = Vec::new();
        // Slabs that make one floor have the same top, the same layers in the same order and
        // thicknesses, and an edge in common: the line along that joint is not drawn
        // (library#1011). For each slab: the outlines of the slabs it joins.
        let joined_with: Vec<Vec<MultiPolygon<f64>>> = {
            let zs_of = |body: &opo_recipe::exact::Body| -> Vec<f64> {
                pieces(body)
                    .iter()
                    .flat_map(|p| p.points().collect::<Vec<_>>())
                    .map(|p| p[2])
                    .collect()
            };
            let slabs: Vec<Option<(String, MultiPolygon<f64>)>> = scene
                .elements
                .iter()
                .map(|e| {
                    if e.class != "IfcSlab" || e.layers.is_empty() {
                        return None;
                    }
                    let mut all = MultiPolygon(Vec::new());
                    for l in &e.layers {
                        all = union_exact(&all, &l.footprint.to_polygons()?);
                    }
                    let top = e
                        .layers
                        .iter()
                        .flat_map(|l| zs_of(&l.body))
                        .fold(f64::NEG_INFINITY, f64::max);
                    let layers: Vec<String> = e
                        .layers
                        .iter()
                        .map(|l| {
                            let zs = zs_of(&l.body);
                            let lo = zs.iter().copied().fold(f64::INFINITY, f64::min);
                            let hi = zs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                            format!(
                                "{}:{:.4}:{:.4}",
                                l.material.as_deref().unwrap_or(""),
                                hi - lo,
                                lo
                            )
                        })
                        .collect();
                    Some((format!("{top:.4}|{}", layers.join(",")), all))
                })
                .collect();
            (0..slabs.len())
                .map(|i| {
                    let Some((k, _)) = &slabs[i] else {
                        return Vec::new();
                    };
                    (0..slabs.len())
                        .filter(|j| *j != i)
                        .filter_map(|j| slabs[j].as_ref().filter(|(kj, _)| kj == k))
                        .map(|(_, shape)| shape.clone())
                        .collect()
                })
                .collect()
        };
        let mut objects = Vec::new();
        let mut extent = None;
        // Walls, cut at the height of the sheet with their layer hatches.
        for (wi, (w, ev)) in scene.walls.iter().zip(walls).enumerate() {
            for (li, (profile, material)) in w.layers.iter().enumerate() {
                let Some(shape) = chord_polygons(profile).filter(|s| !s.0.is_empty()) else {
                    eprintln!(
                        "a layer of wall {wi} ({}) is left out of the plan: its outline cannot be drawn",
                        material.as_deref().unwrap_or("?")
                    );
                    continue;
                };
                layers.push(SheetLayer {
                    shape,
                    def: ev.object().definition(),
                    material: material.clone(),
                    element: wi,
                    layer: li,
                });
            }
        }
        let n_wall_objects = scene.objects.len() - hosts.len();
        // Where each area object is: its hole in its host.
        let mut holes: Vec<(usize, MultiPolygon<f64>)> = Vec::new();
        for (k, so) in scene.objects[n_wall_objects..].iter().enumerate() {
            // A curtain wall has the hole in its own grid (proposal 0059), not cut from outside.
            let in_curtain_wall = scene
                .elements
                .get(hosts[k])
                .is_some_and(|e| e.class == "IfcCurtainWall");
            if let Some(v) = so.void.as_ref().filter(|_| !in_curtain_wall) {
                let shape = footprint(v, None);
                if !shape.0.is_empty() {
                    holes.push((hosts[k], shape));
                }
            }
        }
        // The edges of the openings in the floor the plan stands on, seen from above (the stair
        // opening of a slab): the slab lies below the cut, so only its holes show.
        let mut floor_edges: Vec<SheetLines> = Vec::new();
        // What the floor the plan stands on covers (the slab minus its openings): a stair arriving
        // from below is hidden under it, and seen only through the openings.
        let mut floor_solid = MultiPolygon::<f64>(Vec::new());
        let mut floor_holes = MultiPolygon::<f64>(Vec::new());
        // The other elements of the scene.
        for (ei, (e, ev)) in scene.elements.iter().zip(elements).enumerate() {
            match kind_of(&e.class) {
                Kind::Ceiling => {
                    if !o.ceiling && e.class == "IfcSlab" {
                        let pcs = pieces(&e.body);
                        let top = pcs
                            .iter()
                            .flat_map(|p| p.points())
                            .map(|p| p[2])
                            .fold(f64::NEG_INFINITY, f64::max);
                        if top <= cut + 1e-6 && top >= -0.3 {
                            let fp = footprint(&e.body, None);
                            for poly in &fp.0 {
                                for r in poly.interiors() {
                                    let pts: Vec<[f64; 2]> =
                                        r.coords().map(|c| [c.x, c.y]).collect();
                                    floor_holes = union_exact(&floor_holes, &polygon(&pts));
                                }
                            }
                            floor_solid = union_exact(&floor_solid, &fp);
                            // The walls hide the slab's edge where they stand on it: only
                            // what lies outside them is drawn (a notch for a stair, a hole).
                            let mut walls_shape = MultiPolygon(Vec::new());
                            for l in layers.iter().filter(|l| l.element < walls.len()) {
                                walls_shape = union_exact(&walls_shape, &l.shape);
                            }
                            let under_wall = |p: [f64; 2]| {
                                !walls_shape.0.is_empty()
                                    && geo::Contains::contains(
                                        &walls_shape,
                                        &geo::Point::new(p[0], p[1]),
                                    )
                            };
                            let mut lines: Vec<Vec<[f64; 2]>> = Vec::new();
                            for poly in &footprint(&e.body, None).0 {
                                let rings =
                                    std::iter::once(poly.exterior()).chain(poly.interiors());
                                for ring in rings {
                                    let pts: Vec<[f64; 2]> =
                                        ring.coords().map(|c| [c.x, c.y]).collect();
                                    for w in pts.windows(2) {
                                        let len = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
                                        let n = ((len / 0.05).ceil() as usize).max(1);
                                        let mut run: Vec<[f64; 2]> = Vec::new();
                                        for k in 0..=n {
                                            let t = k as f64 / n as f64;
                                            let p = [
                                                w[0][0] + (w[1][0] - w[0][0]) * t,
                                                w[0][1] + (w[1][1] - w[0][1]) * t,
                                            ];
                                            if under_wall(p) {
                                                if run.len() >= 2 {
                                                    lines.push(vec![run[0], run[run.len() - 1]]);
                                                }
                                                run.clear();
                                            } else {
                                                run.push(p);
                                            }
                                        }
                                        if run.len() >= 2 {
                                            lines.push(vec![run[0], run[run.len() - 1]]);
                                        }
                                    }
                                }
                            }
                            lines.iter().flatten().for_each(|p| extend(&mut extent, *p));
                            if !lines.is_empty() {
                                floor_edges.push(SheetLines {
                                    group: Some(format!("floor-opening-{ei}")),
                                    class: LineClass::Projected,
                                    role: None,
                                    polylines: lines,
                                });
                            }
                        }
                    }
                    let mut drawn: Vec<(LineClass, Vec<Vec<[f64; 2]>>)> = Vec::new();
                    let hole_union = holes
                        .iter()
                        .filter(|(h, _)| *h == ei)
                        .fold(MultiPolygon(Vec::new()), |a, (_, s)| union_exact(&a, s));
                    let symbols = ev.plan_symbols(lod).map_err(|e| e.to_string())?;
                    for item in &symbols {
                        let class = class_of(item.class.as_deref());
                        let mut lines: Vec<Vec<[f64; 2]>> =
                            item.curves.iter().map(polyline).collect();
                        if let Some(area) = item.area.as_ref().and_then(|a| a.to_polygons()) {
                            // The hole cuts the grid: its lines end at the hole.
                            let area = if hole_union.0.is_empty() {
                                area
                            } else {
                                difference_exact(&area, &hole_union)
                            };
                            lines.extend(rings(&area));
                        }
                        drawn.push((class, lines));
                    }
                    if drawn.iter().all(|(_, l)| l.is_empty()) && e.layers.is_empty() {
                        // A roof with no plan of its own: its edges seen from above (eaves,
                        // ridges, hips, valleys, the lines where the planes meet).
                        let pcs = pieces(&e.body);
                        let mesh = opo_recipe::solids::drawing_mesh(&pcs);
                        let lines: Vec<Vec<[f64; 2]>> = mesh
                            .map(|m| opo_recipe::derive::visible_edges_below(&[&m], 1e6))
                            .unwrap_or_default()
                            .into_iter()
                            .map(|[a, b]| vec![a, b])
                            .collect();
                        if lines.is_empty() {
                            eprintln!(
                                "{}: nothing of it can be drawn in plan: it has no solid made of straight-edged pieces",
                                e.class
                            );
                        }
                        drawn.push((LineClass::Projected, lines));
                    } else if drawn.iter().all(|(_, l)| l.is_empty()) {
                        // No plan of its own: the outline of what is left of its layers.
                        let mut all = MultiPolygon(Vec::new());
                        for l in &e.layers {
                            if let Some(s) = l.footprint.to_polygons() {
                                all = union_exact(&all, &s);
                            }
                        }
                        drawn.push((LineClass::Projected, rings(&all)));
                    }
                    if let Some(others) = joined_with.get(ei).filter(|o| !o.is_empty()) {
                        // Drop the pieces of line that lie along an edge of a slab that makes
                        // one floor with this one.
                        let on_edge = |p: [f64; 2]| {
                            others.iter().any(|o| {
                                o.iter().any(|poly| {
                                    std::iter::once(poly.exterior())
                                        .chain(poly.interiors())
                                        .any(|r| {
                                            r.lines().any(|l| {
                                                let (ax, ay) = (l.start.x, l.start.y);
                                                let (dx, dy) = (l.end.x - ax, l.end.y - ay);
                                                let len2 = dx * dx + dy * dy;
                                                if len2 == 0.0 {
                                                    return false;
                                                }
                                                let t = (((p[0] - ax) * dx + (p[1] - ay) * dy)
                                                    / len2)
                                                    .clamp(0.0, 1.0);
                                                (p[0] - ax - t * dx).hypot(p[1] - ay - t * dy)
                                                    < 1e-6
                                            })
                                        })
                                })
                            })
                        };
                        for (_, lines) in drawn.iter_mut() {
                            let mut kept: Vec<Vec<[f64; 2]>> = Vec::new();
                            for l in lines.iter() {
                                for w in l.windows(2) {
                                    let mid =
                                        [(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0];
                                    if !(on_edge(w[0]) && on_edge(w[1]) && on_edge(mid)) {
                                        kept.push(vec![w[0], w[1]]);
                                    }
                                }
                            }
                            *lines = kept;
                        }
                    }
                    for (class, polylines) in drawn {
                        for l in &polylines {
                            l.iter().for_each(|p| extend(&mut extent, *p));
                        }
                        ceiling.push(SheetLines {
                            group: Some(format!("ceiling-{ei}")),
                            class,
                            role: None,
                            polylines,
                        });
                    }
                }
                Kind::Beam => {
                    let shape = footprint(&e.body, None);
                    if o.beams {
                        ceiling.push(SheetLines {
                            group: Some(format!("beam-{ei}")),
                            class: LineClass::Overhead,
                            role: None,
                            polylines: rings(&shape),
                        });
                    }
                }
                Kind::Cut => {
                    // Cut by the plane: what the solids cover at that height, hatched.
                    for part in &e.layers {
                        let solids = part.trimmed.clone().unwrap_or_else(|| pieces(&part.body));
                        let shape = cut_shape(solids, cut);
                        if !shape.0.is_empty() {
                            layers.push(SheetLayer {
                                shape,
                                def: ev.object().definition(),
                                material: part.material.clone(),
                                element: walls.len() + ei,
                                layer: part.layer,
                            });
                        }
                    }
                }
            }
        }
        // The holes in the ceiling.
        for (k, (_, shape)) in holes.iter().enumerate() {
            ceiling.push(SheetLines {
                group: Some(format!("hole-{k}")),
                class: LineClass::Projected,
                role: None,
                polylines: rings(shape),
            });
        }
        // The objects placed in ceilings, by their own plan symbols, or where they have none by
        // their outline seen from below.
        // A door or window in a curtain wall is not a ceiling object: on the floor plan its
        // plan symbols (the swing, the leaf) are drawn as in a wall, solid.
        let mut curtain_wall_lines: Vec<SheetLines> = Vec::new();
        for (k, so) in scene.objects[n_wall_objects..].iter().enumerate() {
            if !o.ceiling
                && scene
                    .elements
                    .get(hosts[k])
                    .is_some_and(|e| e.class == "IfcCurtainWall")
            {
                let (ev, _, _) = area_objects[k];
                for (n, sym) in so.symbols.iter().enumerate() {
                    let mut lines: Vec<Vec<[f64; 2]>> = sym.curves.iter().map(polyline).collect();
                    match (
                        sym.area.as_ref().and_then(|a| a.to_polygons()),
                        &sym.material,
                    ) {
                        (Some(shape), Some(_)) if !shape.0.is_empty() => {
                            // Hatched as in a wall (a door leaf).
                            shape
                                .0
                                .iter()
                                .flat_map(|p| p.exterior().0.iter())
                                .for_each(|c| extend(&mut extent, [c.x, c.y]));
                            layers.push(SheetLayer {
                                shape,
                                def: ev.object().definition(),
                                material: sym.material.clone(),
                                element: walls.len() + elements.len() + wall_objects.len() + k,
                                layer: 1000 + n,
                            });
                        }
                        (Some(shape), _) => lines.extend(rings(&shape)),
                        _ => {}
                    }
                    lines.iter().flatten().for_each(|p| extend(&mut extent, *p));
                    curtain_wall_lines.push(SheetLines {
                        group: Some(format!("curtain-wall-object-{k}")),
                        class: class_of(sym.class.as_deref()),
                        role: sym.role.clone(),
                        polylines: lines,
                    });
                }
                continue;
            }
            let mut groups: Vec<(LineClass, Vec<Vec<[f64; 2]>>)> = Vec::new();
            // The object's own reflected ceiling symbol (`rcp.<lod>`), turned and moved to
            // where it stands; without one, its plan symbols.
            let (ev, at, angle) = area_objects[k];
            let (sin, cos) = angle.to_radians().sin_cos();
            let flat = |q: [f64; 3]| {
                [
                    at[0] + q[0] * cos - q[1] * sin,
                    at[1] + q[0] * sin + q[1] * cos,
                    q[2],
                ]
            };
            let mut own = ev.rcp_symbols(lod).map_err(|e| e.to_string())?;
            for d in &mut own {
                d.curves = d.curves.iter().map(|c| c.mapped(&flat)).collect();
                d.area = d.area.take().map(|x| x.mapped(&flat));
            }
            let symbols = if own.is_empty() { &so.symbols } else { &own };
            for s in symbols {
                let mut lines: Vec<Vec<[f64; 2]>> = s.curves.iter().map(polyline).collect();
                if let Some(a) = &s.area {
                    lines.extend(profile_rings(a));
                }
                groups.push((class_of(s.class.as_deref()), lines));
            }
            if groups.iter().all(|(_, l)| l.is_empty()) {
                let mut all = MultiPolygon(Vec::new());
                for p in &so.parts {
                    all = union_exact(&all, &footprint(&p.body, Some(cut)));
                }
                groups = vec![(LineClass::Projected, rings(&all))];
            }
            for (class, polylines) in groups {
                polylines
                    .iter()
                    .flatten()
                    .for_each(|p| extend(&mut extent, *p));
                objects.push(SheetLines {
                    group: Some(format!("object-{k}")),
                    class,
                    role: None,
                    polylines,
                });
            }
        }
        // A door or window in a curtain wall (proposal 0059) is drawn on the floor plan as in a
        // wall: the parts the plane cuts, hatched.
        if !o.ceiling {
            for (k, so) in scene.objects[n_wall_objects..].iter().enumerate() {
                if !scene
                    .elements
                    .get(hosts[k])
                    .is_some_and(|e| e.class == "IfcCurtainWall")
                {
                    continue;
                }
                let (ev, _, _) = area_objects[k];
                let def = ev.object().definition();
                let h = ev.plan_cut_height(lod).unwrap_or(cut);
                for (n, part) in so.plan_cut.iter().enumerate() {
                    let shape = cut_shape(pieces(&part.body), h);
                    if !shape.0.is_empty() {
                        for p in rings(&shape).iter().flatten() {
                            extend(&mut extent, *p);
                        }
                        layers.push(SheetLayer {
                            shape,
                            def,
                            material: part.material.clone(),
                            element: walls.len() + elements.len() + wall_objects.len() + k,
                            layer: n,
                        });
                    }
                }
            }
        }
        // The sides of the openings of walls, which the ceiling sheet draws (the head of a door
        // or window below the cut), and on the floor plan the objects themselves: the plan
        // of each door or window, its swing, and the parts the plane cuts.
        let mut wall_lines = curtain_wall_lines;
        wall_lines.extend(floor_edges);
        for (j, so) in scene.objects[..n_wall_objects].iter().enumerate() {
            // What the floor plan draws of the object: its cut parts, its areas and its
            // curves. Both sheets have one frame, so the ceiling sheet is as wide as these.
            let def = wall_objects[j].object().definition();
            let element = walls.len() + elements.len() + j;
            let h = wall_objects[j].plan_cut_height(lod).unwrap_or(cut);
            let mut mine: Vec<SheetLayer<'a>> = Vec::new();
            for (k, part) in so.plan_cut.iter().enumerate() {
                let shape = cut_shape(pieces(&part.body), h);
                if !shape.0.is_empty() {
                    mine.push(SheetLayer {
                        shape,
                        def,
                        material: part.material.clone(),
                        element,
                        layer: k,
                    });
                }
            }
            // An object wholly above the cut (an exit sign over a door) is seen above the plane:
            // its lines are dashed, as for any overhead object.
            let above_cut = !so.parts.is_empty()
                && so.parts.iter().all(|p| {
                    opo_recipe::chord::bounds(&p.body).is_some_and(|(lo, _)| lo[2] >= h + 1e-6)
                });
            let mut drawn = Vec::new();
            for (k, s) in so.symbols.iter().enumerate() {
                let area = s.area.as_ref().and_then(|a| a.to_polygons());
                let mut lines: Vec<Vec<[f64; 2]>> = s.curves.iter().map(polyline).collect();
                match (area, &s.material) {
                    (Some(shape), Some(_)) if !shape.0.is_empty() => mine.push(SheetLayer {
                        shape,
                        def,
                        material: s.material.clone(),
                        element,
                        layer: 1000 + k,
                    }),
                    (Some(shape), _) => lines.extend(rings(&shape)),
                    _ => {}
                }
                drawn.push(SheetLines {
                    group: Some(format!("wall-object-{j}")),
                    class: if above_cut {
                        LineClass::Overhead
                    } else {
                        class_of(s.class.as_deref())
                    },
                    role: s.role.clone(),
                    polylines: lines,
                });
            }
            for l in &mine {
                for p in rings(&l.shape).iter().flatten() {
                    extend(&mut extent, *p);
                }
            }
            for l in &drawn {
                l.polylines
                    .iter()
                    .flatten()
                    .for_each(|p| extend(&mut extent, *p));
            }
            let jambs = so
                .void
                .as_ref()
                .map(|v| jamb_lines(&footprint(v, None)))
                .unwrap_or_default();
            jambs.iter().flatten().for_each(|p| extend(&mut extent, *p));
            if o.ceiling {
                // The wall above a door or window is whole at the ceiling's cut: nothing of the
                // opening shows, so its sides are not drawn.
                let _ = jambs;
            } else {
                layers.extend(mine);
                wall_lines.extend(drawn);
            }
        }
        // Objects standing on the floor: what the plane cuts of them, hatched, and their plan
        // symbols, turned and moved to where they stand. Only the floor plan draws them.
        if !o.ceiling {
            // A stair that goes up from this floor and the same stair arriving from below, one
            // above the other: the first is drawn inside its cover (up to the break line), the
            // second outside it, so nothing is drawn twice.
            let partner = |j: usize| -> Option<usize> {
                let (ev, at, angle, above) = &free_objects[j];
                free_objects.iter().position(|(e2, at2, angle2, above2)| {
                    above2 != above
                        && e2.object().definition().object.id == ev.object().definition().object.id
                        && (at2[0] - at[0]).abs() < 1e-6
                        && (at2[1] - at[1]).abs() < 1e-6
                        && (angle2 - angle).abs() < 1e-6
                })
            };
            let covers_of: Vec<Option<MultiPolygon<f64>>> = (0..free_objects.len())
                .map(|j| {
                    let (ev, at, angle, above) = &free_objects[j];
                    if *above || partner(j).is_none() {
                        return None;
                    }
                    let (sin, cos) = angle.to_radians().sin_cos();
                    let flat = |q: [f64; 3]| {
                        [
                            at[0] + q[0] * cos - q[1] * sin,
                            at[1] + q[0] * sin + q[1] * cos,
                            q[2],
                        ]
                    };
                    let parts = ev.plan_cut(lod).ok()?;
                    let h = ev.plan_cut_height(lod).unwrap_or(cut);
                    Some(cover_of(&parts, &flat, h))
                })
                .collect();
            for (j, (ev, at, angle, above)) in free_objects.iter().enumerate() {
                // Where this object is drawn: inside the cover of the stair going up, or outside it.
                let only: Option<(&MultiPolygon<f64>, bool)> = if *above {
                    partner(j)
                        .and_then(|p| covers_of[p].as_ref())
                        .map(|c| (c, false))
                } else {
                    covers_of[j].as_ref().map(|c| (c, true))
                };
                // The edges of the floor's openings are hidden where the flight going up from
                // this floor covers them.
                if !*above && let Some(c) = covers_of[j].as_ref() {
                    for sl in wall_lines.iter_mut().filter(|l| {
                        l.group
                            .as_deref()
                            .is_some_and(|g| g.starts_with("floor-opening-"))
                    }) {
                        sl.polylines = clip_lines(c, std::mem::take(&mut sl.polylines), false);
                    }
                }
                let (sin, cos) = angle.to_radians().sin_cos();
                let flat = |q: [f64; 3]| {
                    [
                        at[0] + q[0] * cos - q[1] * sin,
                        at[1] + q[0] * sin + q[1] * cos,
                        q[2],
                    ]
                };
                let def = ev.object().definition();
                let element = walls.len() + elements.len() + wall_objects.len() + j;
                // The plan of the floor the object stands on, or, for a stair that arrives at
                // this floor, what is seen down the opening (proposal 0057).
                let (cut_parts, h, symbols, projects, plan_texts) = if *above {
                    let pa = ev.plan_above(lod).map_err(|e| e.to_string())?;
                    (
                        pa.cut,
                        pa.cut_height.unwrap_or(cut),
                        pa.symbols,
                        ev.plan_above_projects(lod),
                        pa.texts,
                    )
                } else {
                    (
                        ev.plan_cut(lod).map_err(|e| e.to_string())?,
                        ev.plan_cut_height(lod).unwrap_or(cut),
                        ev.plan_symbols(lod).map_err(|e| e.to_string())?,
                        ev.plan_projects(lod),
                        ev.plan_texts(lod).map_err(|e| e.to_string())?,
                    )
                };
                // Hidden under the floor slab, but only where the slab has an opening the stair is
                // seen through: a slab with no opening there is left alone.
                let under_floor: Option<&MultiPolygon<f64>> =
                    (*above && !floor_holes.0.is_empty() && {
                        use geo::Intersects;
                        floor_holes.intersects(&cover_of(&cut_parts, &flat, h))
                    })
                    .then_some(&floor_solid);
                for t in &plan_texts {
                    let q = flat([t.at[0], t.at[1], 0.0]);
                    if only.is_some_and(|(c, inside)| covers(c, [q[0], q[1]]) != inside) {
                        continue;
                    }
                    if under_floor.is_some_and(|f| covers(f, [q[0], q[1]])) {
                        continue;
                    }
                    extend(&mut extent, [q[0], q[1]]);
                    texts.push(opo_render::SheetText {
                        value: t.value.clone(),
                        at: [q[0], q[1]],
                        height_mm: t.height_mm,
                    });
                }
                for (k, part) in cut_parts.iter().enumerate() {
                    let mut shape = cut_shape(pieces(&part.body.mapped(&flat)), h);
                    if let Some((c, false)) = only {
                        shape = difference_exact(&shape, c);
                    }
                    if let Some(f) = under_floor {
                        shape = difference_exact(&shape, f);
                    }
                    if !shape.0.is_empty() {
                        layers.push(SheetLayer {
                            shape,
                            def,
                            material: part.material.clone(),
                            element,
                            layer: k,
                        });
                    }
                }
                // What lies below the cut, seen from above (the steps under the break line of a
                // stair), as thin lines: the same edges the plan of the object itself draws.
                if projects {
                    let meshes: Vec<opo_recipe::Solid> = cut_parts
                        .iter()
                        .filter_map(|part| {
                            opo_recipe::solids::drawing_mesh(&pieces(&part.body.mapped(&flat)))
                        })
                        .collect();
                    let refs: Vec<&opo_recipe::Solid> = meshes.iter().collect();
                    let mut lines: Vec<Vec<[f64; 2]>> =
                        opo_recipe::derive::visible_edges_below(&refs, h)
                            .into_iter()
                            .map(|[a, b]| vec![a, b])
                            .collect();
                    if let Some((c, inside)) = only {
                        lines = clip_lines(c, lines, inside);
                    }
                    if let Some(f) = under_floor {
                        lines = clip_lines(f, lines, false);
                    }
                    lines.iter().flatten().for_each(|p| extend(&mut extent, *p));
                    if !lines.is_empty() {
                        wall_lines.push(SheetLines {
                            group: Some(format!("free-object-{j}")),
                            class: LineClass::Projected,
                            role: None,
                            polylines: lines,
                        });
                    }
                }
                for (k, s) in symbols.iter().enumerate() {
                    let curves: Vec<_> = s.curves.iter().map(|c| c.mapped(&flat)).collect();
                    let mut lines: Vec<Vec<[f64; 2]>> = curves.iter().map(polyline).collect();
                    if let Some(a) = s.area.as_ref().map(|a| a.mapped(&flat)) {
                        match (&s.material, a.to_polygons()) {
                            (Some(_), Some(shape)) if !shape.0.is_empty() => {
                                layers.push(SheetLayer {
                                    shape,
                                    def,
                                    material: s.material.clone(),
                                    element,
                                    layer: 1000 + k,
                                });
                            }
                            _ => lines.extend(profile_rings(&a)),
                        }
                    }
                    if let Some((c, inside)) = only {
                        lines = clip_lines(c, lines, inside);
                    }
                    if let Some(f) = under_floor {
                        lines = clip_lines(f, lines, false);
                    }
                    lines.iter().flatten().for_each(|p| extend(&mut extent, *p));
                    wall_lines.push(SheetLines {
                        group: Some(format!("free-object-{j}")),
                        class: class_of(s.class.as_deref()),
                        role: s.role.clone(),
                        polylines: lines,
                    });
                }
            }
        }
        for l in &layers {
            for p in rings(&l.shape).iter().flatten() {
                extend(&mut extent, *p);
            }
        }
        Ok(Drawn {
            layers,
            ceiling,
            wall_lines,
            objects,
            texts,
            extent,
        })
    }

    fn svg(self, ceiling: bool, scale: f64) -> String {
        let (mut under, mut lines) = (Vec::new(), Vec::new());
        if ceiling {
            // The walls hide the grid and the objects behind them, so those are drawn first.
            under.extend(self.ceiling);
            under.extend(self.objects);
        } else {
            // A plan with nothing cut in it (a roof or a slab on its own) is the thing seen from
            // above, not an empty sheet.
            if self.layers.is_empty() && self.wall_lines.is_empty() && self.objects.is_empty() {
                lines.extend(self.ceiling);
            }
            // On the floor plan the ceiling is above the cut: what is placed in it shows dashed.
            lines.extend(self.objects.into_iter().map(|mut l| {
                l.class = LineClass::Overhead;
                l
            }));
            lines.extend(self.wall_lines);
        }
        opo_render::plan_sheet_svg(
            &PlanSheet {
                under,
                layers: self.layers,
                lines,
                extent: self.extent,
                texts: self.texts,
            },
            scale,
        )
    }
}

/// Evaluate the object of a scene entry placed in an element (a slab, a covering or a roof):
/// with the values the element gives it and, when it reads `host.top_max` or `host.top_min`
/// and stands where `at` puts it (not in a face of a pitched roof), those two measured under
/// its footprint (proposal 0075).
pub(crate) fn evaluate_in_element<'a>(
    lib: &opo_engine::Library,
    object: &'a opo_engine::Object,
    spec: &Value,
    roof: &Evaluated<'_>,
    host: &serde_json::Map<String, Value>,
    framed: bool,
    context: &Context,
) -> Result<Evaluated<'a>, String> {
    let (values, inputs) = (obj(spec.get("values")), obj(spec.get("inputs")));
    if framed {
        return object
            .evaluate_in(lib, &values, &inputs, Some(host), context)
            .map_err(|e| e.to_string());
    }
    let at = match spec.get("at").and_then(Value::as_array).map(Vec::as_slice) {
        Some([x, y]) => [x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)],
        _ => [0.0, 0.0],
    };
    let angle = spec.get("angle").and_then(Value::as_f64).unwrap_or(0.0);
    object
        .evaluate_over(lib, &values, &inputs, roof, host, at, angle, context)
        .map_err(|e| e.to_string())
}

/// The frame of an object in a face of a pitched roof (proposal 0061), from the keys `face`
/// (the edge number), `face_at` (a point in plan, `[x, y]`), `up` and `along` of its entry in
/// the scene; `None` for an object that has no face (it stands where `at` puts it).
pub(crate) fn area_frame(
    spec: &Value,
    roof: &Evaluated<'_>,
    object: &opo_engine::Object,
) -> Result<Option<opo_engine::RoofFrame>, String> {
    use opo_engine::RoofFace;
    let face = spec.get("face").and_then(Value::as_u64).map(|n| n as usize);
    let face_at = match spec
        .get("face_at")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([x, y]) => Some([x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)]),
        None => None,
        _ => return Err("`face_at` is a point [x, y] in the plan of the roof".into()),
    };
    let face = match (face, face_at) {
        (None, None) => return Ok(None),
        (Some(n), None) => RoofFace::Edge(n),
        (None, Some(p)) => RoofFace::At(p),
        (Some(n), Some(p)) => RoofFace::Both(n, p),
    };
    let num = |k: &str| spec.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let vertical = object
        .definition()
        .host
        .as_ref()
        .and_then(|h| h.extra.get("direction"))
        .and_then(|d| d.as_str())
        == Some("vertical");
    let wall = object
        .definition()
        .host
        .as_ref()
        .and_then(|h| h.extra.get("frame"))
        .and_then(|d| d.as_str())
        == Some("wall");
    opo_engine::roof_frame(roof, face, num("up"), num("along"), vertical)
        .map(|f| Some(if wall { f.with_wall_axes() } else { f }))
        .map_err(|e| e.to_string())
}
