//! Slabs cut by the objects that pass through them (proposal 0068).
//!
//! A scene element (a slab) may name the objects that open it: `"opened_by": [{"object": K,
//! "level": "upper"|"lower", "clearance": 0.05}]`, K being the place of a free object in
//! `objects`. That object's `slab_cut` setting for the level (`{"upper": {"mode": …}}`, schema
//! `slab-cut.json`) says what is cut: the object's own outline, the outline the user edited, or
//! nothing. [`resolve`] adds the outlines to the slab's `holes` before the scene is built and
//! prints the warnings (they never stop anything). Nothing else in the scene changes, and a
//! scene without `opened_by` is left as it is.

use serde_json::{Map, Value, json};

use crate::{Level, Library, Profile, SlabCut};

/// Where a placed object's own plan coordinates go: `at`, `angle` (degrees) and `elevation`.
pub struct Pose {
    /// Where the object stands in plan.
    pub at: [f64; 2],
    /// Sine of its turn.
    pub sin: f64,
    /// Cosine of its turn.
    pub cos: f64,
    /// Its elevation.
    pub lift: f64,
}

impl Pose {
    /// The pose an object of a scene gives itself (`at`, `angle`, `elevation`), if it has `at`.
    pub fn of(o: &Value) -> Option<Pose> {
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

    /// A point of the object's own coordinates, placed in the scene.
    pub fn point(&self, q: [f64; 3]) -> [f64; 3] {
        [
            self.at[0] + q[0] * self.cos - q[1] * self.sin,
            self.at[1] + q[0] * self.sin + q[1] * self.cos,
            q[2] + self.lift,
        ]
    }
}

/// A JSON object, or an empty one for anything else.
pub fn obj(v: Option<&Value>) -> Map<String, Value> {
    match v {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

/// One loop as a curve value (`start` and `segments` of lines and arcs): a curve that is an
/// arc is written as one arc per span (each under a quarter turn), through its middle.
fn loop_value(l: &crate::Loop, pose: &Pose) -> Value {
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

/// What [`resolve_slab_cuts`] did to one element.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ElementCut {
    /// The place of the element in the scene's `elements`.
    pub element: usize,
    /// The places in `objects` of the objects that cut it.
    pub openers: Vec<usize>,
    /// The outlines added to its holes, in the scene's coordinates (for checks).
    pub holes: Vec<geo::Polygon<f64>>,
}

/// What [`resolve_slab_cuts`] found.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SlabCuts {
    /// What was said about the cuts (a changed object, an opening the outline does not cover…),
    /// each one line, ready to show. They never stop anything.
    pub warnings: Vec<String>,
    /// The elements that got holes.
    pub cuts: Vec<ElementCut>,
}

/// Add to the `holes` of every element of a scene what the objects that open it cut
/// (proposal 0068): the element names them in `opened_by`, each object says in `slab_cut` what
/// is cut (its own outline, the outline the user edited, or nothing). A scene without
/// `opened_by` is left as it is. Applications that draw or export a scene call this first.
pub fn resolve_slab_cuts(j: &mut Value) -> Result<SlabCuts, String> {
    let mut result = SlabCuts::default();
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
        return Ok(result);
    }
    let root = std::path::PathBuf::from(j.get("root").and_then(Value::as_str).unwrap_or("."));
    let lib = Library::new(&root);
    let context: crate::Context = match j.get("context") {
        Some(c) => serde_json::from_value(c.clone()).map_err(|e| format!("context: {e}"))?,
        None => Default::default(),
    };
    let objects: Vec<Value> = j
        .get("objects")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let load = |o: &Value| -> Result<crate::Object, String> {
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
                result.warnings.push(format!("warning: object {k}: {w}"));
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
        result.cuts.push(ElementCut {
            element: ei,
            openers,
            holes: hole_polys,
        });
    }
    Ok(result)
}
