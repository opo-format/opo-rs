//! Slabs cut by the objects that pass through them (proposal 0068).
//!
//! A scene element (a slab) may name the objects that open it: `"opened_by": [{"object": K,
//! "level": "upper"|"lower", "clearance": 0.05}]`, K being the place of a free object in
//! `objects`. That object's `slab_cut` setting for the level (`{"upper": {"mode": …}}`, schema
//! `slab-cut.json`) says what is cut: the object's own outline, the outline the user edited, or
//! nothing. [`resolve`] adds the outlines to the slab's `holes` before the scene is built and
//! prints the warnings (they never stop anything). Nothing else in the scene changes, and a
//! scene without `opened_by` is left as it is.

use opo_engine::{Level, Library, Profile, SlabCut};
use serde_json::{Map, Value, json};

use crate::audit::{OVERLAP, points, shared};

/// Where a placed object's own plan coordinates go: `at`, `angle` (degrees) and `elevation`.
struct Pose {
    at: [f64; 2],
    sin: f64,
    cos: f64,
    lift: f64,
}

impl Pose {
    fn of(o: &Value) -> Option<Pose> {
        let at = o.get("at")?.as_array()?;
        let (x, y) = (at.first()?.as_f64()?, at.get(1)?.as_f64()?);
        let angle = o.get("angle").and_then(Value::as_f64).unwrap_or(0.0);
        let (sin, cos) = angle.to_radians().sin_cos();
        Some(Pose {
            at: [x, y],
            sin,
            cos,
            lift: o.get("elevation").and_then(Value::as_f64).unwrap_or(0.0),
        })
    }

    fn point(&self, q: [f64; 3]) -> [f64; 3] {
        [
            self.at[0] + q[0] * self.cos - q[1] * self.sin,
            self.at[1] + q[0] * self.sin + q[1] * self.cos,
            q[2] + self.lift,
        ]
    }
}

fn obj(v: Option<&Value>) -> Map<String, Value> {
    match v {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

/// One loop as a curve value (`start` and `segments` of lines and arcs): a curve that is an
/// arc is written as one arc per span (each under a quarter turn), through its middle.
fn loop_value(l: &opo_engine::Loop, pose: &Pose) -> Value {
    let xy = |p: [f64; 3]| {
        let q = pose.point([p[0], p[1], 0.0]);
        json!([q[0], q[1]])
    };
    let mut segments = Vec::new();
    let mut start = Value::Null;
    for c in &l.0 {
        if start.is_null() {
            start = xy(c.points[0]);
        }
        if c.degree == 1 && c.points.len() == 2 {
            segments.push(json!({"line": {"to": xy(c.points[1])}}));
            continue;
        }
        let spans: Vec<(f64, f64)> = (c.degree..c.points.len())
            .filter(|&i| c.knots[i + 1] > c.knots[i] + 1e-12)
            .map(|i| (c.knots[i], c.knots[i + 1]))
            .collect();
        for (a, b) in spans {
            segments.push(
                json!({"arc": {"through": xy(c.point_at((a + b) / 2.0)), "to": xy(c.point_at(b))}}),
            );
        }
    }
    json!({"start": start, "segments": segments, "closed": true})
}

/// The holes of an outline, placed. A union of straight-edged areas is merged first (holes in a
/// slab must not overlap); a union with arcs keeps its members, which only touch.
fn hole_values(p: &Profile, pose: &Pose, out: &mut Vec<Value>) {
    match p {
        Profile::Area { outer, .. } => out.push(loop_value(outer, pose)),
        Profile::Union { of } => match p.to_polygons() {
            Some(m) => {
                for poly in &m.0 {
                    let pts: Vec<Value> = poly
                        .exterior()
                        .0
                        .iter()
                        .rev()
                        .skip(1)
                        .map(|c| {
                            let q = pose.point([c.x, c.y, 0.0]);
                            json!([q[0], q[1]])
                        })
                        .collect();
                    out.push(json!(pts));
                }
            }
            None => of.iter().for_each(|m| hole_values(m, pose, out)),
        },
        Profile::Difference { from, .. } => hole_values(from, pose, out),
    }
}

/// Add to every element's `holes` what the objects that open it cut, and warn. See the module.
pub fn resolve(j: &mut Value) -> Result<(), String> {
    let jobs: Vec<(usize, Vec<Value>)> = j
        .get("elements")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    let l = e.get("opened_by")?.as_array()?.clone();
                    (!l.is_empty()).then_some((i, l))
                })
                .collect()
        })
        .unwrap_or_default();
    if jobs.is_empty() {
        return Ok(());
    }
    let root = std::path::PathBuf::from(j.get("root").and_then(Value::as_str).unwrap_or("."));
    let lib = Library::new(&root);
    let context: opo_engine::Context = match j.get("context") {
        Some(c) => serde_json::from_value(c.clone()).map_err(|e| format!("context: {e}"))?,
        None => Default::default(),
    };
    let objects: Vec<Value> = j
        .get("objects")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let load = |o: &Value| -> Result<opo_engine::Object, String> {
        let folder = o
            .get("folder")
            .and_then(Value::as_str)
            .ok_or("each object needs a folder")?;
        lib.load(&root.join(folder)).map_err(|e| e.to_string())
    };
    for (ei, list) in jobs {
        let mut added: Vec<Value> = Vec::new();
        // The outlines in the file's coordinates, for the checks below: (loop points).
        let mut hole_polys: Vec<geo::Polygon<f64>> = Vec::new();
        let mut openers: Vec<usize> = Vec::new();
        for spec in &list {
            let k =
                spec.get("object").and_then(Value::as_u64).ok_or(
                    "`opened_by` entries need `object`: the place of the object in `objects`",
                )? as usize;
            let o = objects
                .get(k)
                .ok_or_else(|| format!("opened_by names object {k}, which is not in the scene"))?;
            let pose = Pose::of(o)
                .ok_or_else(|| format!("object {k} opens a slab, so it needs `at` as [x, y]"))?;
            let (level, key) = match spec.get("level").and_then(Value::as_str) {
                Some("upper") => (Level::Upper, "upper"),
                Some("lower") => (Level::Lower, "lower"),
                _ => return Err("`opened_by` entries need `level`: upper or lower".to_owned()),
            };
            let clearance = spec.get("clearance").and_then(Value::as_f64).unwrap_or(0.0);
            let cut = match o.get("slab_cut").and_then(|c| c.get(key)) {
                Some(v) => Some(SlabCut::from_json(v).map_err(|e| format!("object {k}: {e}"))?),
                None => None,
            };
            let t = load(o)?;
            let ev = t
                .evaluate_in(
                    &lib,
                    &obj(o.get("values")),
                    &obj(o.get("inputs")),
                    None,
                    &context,
                )
                .map_err(|e| e.to_string())?;
            let r = ev
                .resolve_slab_opening(level, cut.as_ref(), clearance)
                .map_err(|e| format!("object {k}: {e}"))?;
            for w in &r.warnings {
                eprintln!("warning: object {k}: {w}");
            }
            if !r.outlines.is_empty() {
                openers.push(k);
            }
            for p in &r.outlines {
                hole_values(p, &pose, &mut added);
                if let Some(m) = p.faceted(48).mapped(&|q| pose.point(q)).to_polygons() {
                    hole_polys.extend(m.0);
                }
            }
        }
        if added.is_empty() {
            continue;
        }
        let el = &mut j["elements"][ei];
        let inputs = el
            .as_object_mut()
            .ok_or("an element is an object")?
            .entry("inputs")
            .or_insert_with(|| json!({}));
        let holes = inputs
            .as_object_mut()
            .ok_or("`inputs` is an object")?
            .entry("holes")
            .or_insert_with(|| json!([]));
        holes
            .as_array_mut()
            .ok_or("`holes` is a list")?
            .extend(added);
        check_slab(
            j,
            ei,
            &lib,
            &root,
            &context,
            &objects,
            &openers,
            &hole_polys,
        )?;
    }
    Ok(())
}

/// Warnings (c) and (d) of proposal 0068, with the slab as the scene builds it: an opener that
/// shares space with the slab that is left, and another object that stands on the slab with
/// part of its base over a hole.
#[allow(clippy::too_many_arguments)]
fn check_slab(
    j: &Value,
    ei: usize,
    lib: &Library,
    root: &std::path::Path,
    context: &opo_engine::Context,
    objects: &[Value],
    openers: &[usize],
    holes: &[geo::Polygon<f64>],
) -> Result<(), String> {
    use geo::{Area, BooleanOps};
    let e = &j["elements"][ei];
    let folder = e
        .get("folder")
        .and_then(Value::as_str)
        .ok_or("each element needs a folder")?;
    let t = lib.load(&root.join(folder)).map_err(|e| e.to_string())?;
    let ev = t
        .evaluate_in(
            lib,
            &obj(e.get("values")),
            &obj(e.get("inputs")),
            None,
            context,
        )
        .map_err(|e| e.to_string())?;
    let slab: Vec<opo_engine::Part> = ev
        .model(opo_model::Lod::High)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|p| p.kind() == "solid")
        .collect();
    let mut slab_top = f64::MIN;
    for p in &slab {
        let mut pts = Vec::new();
        if points(&p.body, &mut pts) {
            for q in pts {
                slab_top = slab_top.max(q[2]);
            }
        }
    }
    let hole_area = geo::MultiPolygon(holes.to_vec());
    for (k, o) in objects.iter().enumerate() {
        if o.get("wall").is_some() || o.get("element").is_some() {
            continue;
        }
        let Some(pose) = Pose::of(o) else { continue };
        let opens = openers.contains(&k);
        let t = lib
            .load(&root.join(o.get("folder").and_then(Value::as_str).unwrap_or("")))
            .map_err(|e| e.to_string())?;
        let oev = t
            .evaluate_in(
                lib,
                &obj(o.get("values")),
                &obj(o.get("inputs")),
                None,
                context,
            )
            .map_err(|e| e.to_string())?;
        let lift = [
            [pose.cos, -pose.sin, 0.0, pose.at[0]],
            [pose.sin, pose.cos, 0.0, pose.at[1]],
            [0.0, 0.0, 1.0, pose.lift],
        ];
        let parts: Vec<opo_engine::Part> = oev
            .model(opo_model::Lod::High)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|p| p.kind() == "solid")
            .collect();
        let mut together = 0.0;
        for p in &parts {
            let body = p.body.transformed(&lift);
            if opens {
                for sp in &slab {
                    if let Some(v) = shared(&sp.body, &body)
                        && v > OVERLAP
                    {
                        together += v;
                    }
                }
            } else {
                // The part's base: the points within 2 cm of its lowest, as a hull in plan.
                let mut pts = Vec::new();
                if !points(&body, &mut pts) || pts.is_empty() {
                    continue;
                }
                let low = pts.iter().map(|q| q[2]).fold(f64::MAX, f64::min);
                if (low - slab_top).abs() > 0.02 {
                    continue;
                }
                let base: Vec<geo::Point<f64>> = pts
                    .iter()
                    .filter(|q| q[2] < low + 0.02)
                    .map(|q| geo::Point::new(q[0], q[1]))
                    .collect();
                use geo::ConvexHull;
                let hull = geo::MultiPoint(base).convex_hull();
                let over = hull.intersection(&hole_area).unsigned_area();
                if over > 1e-4 {
                    eprintln!(
                        "warning: object {k} stands on the slab (element {ei}) with {over:.3} m² of its base over the cut: the slab under it is gone"
                    );
                    break;
                }
            }
        }
        if together > 0.0 {
            eprintln!(
                "warning: object {k} shares {:.1} cm³ with the slab that is left around its cut (element {ei}): the cut is too small for it",
                together * 1e6
            );
        }
    }
    Ok(())
}
