//! `opo audit`: build every object of a built library at each of its choices and levels of
//! detail, and look for solids that overlap (two parts, or a part and the wall it stands in).
//! Parts that float free of the rest, parts with no volume and hardware and posts set into their host are
//! reported as warnings.

use std::path::Path;

use opo_engine::{Body, Library, Part, Placement, build_scene};
use opo_model::Lod;
use opo_recipe::convex::{self, Convex};
use serde_json::{Map, Value, json};

type Bounds = ([f64; 3], [f64; 3]);

/// Overlaps smaller than this (m³) are rounding.
const OVERLAP: f64 = 1e-7;
/// A post of a guard may be set this far (m³) into a step, and any two parts may share this
/// much (5 cm³) where they join.
const SET_IN: f64 = 2e-5;
const JOINT: f64 = 5e-6;
/// Parts closer than this (m) touch.
const TOUCH: f64 = 1e-6;

fn points(b: &Body, out: &mut Vec<[f64; 3]>) -> bool {
    match b {
        Body::Extrusion {
            outer, direction, ..
        } => {
            for c in &outer.faceted(24).0 {
                for p in &c.points {
                    out.push(*p);
                    out.push([
                        p[0] + direction[0],
                        p[1] + direction[1],
                        p[2] + direction[2],
                    ]);
                }
            }
            true
        }
        Body::Loft { sections } => {
            sections.iter().for_each(|s| out.extend(s.iter().copied()));
            true
        }
        Body::Union { of } => of.iter().all(|x| points(x, out)),
        Body::Difference { from, .. } => points(from, out),
        _ => false,
    }
}

/// The box around a body; `None` for a body with no known extent (a revolution).
fn bounds(b: &Body) -> Option<Bounds> {
    let mut v = Vec::new();
    if !points(b, &mut v) || v.is_empty() {
        return None;
    }
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for p in v {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    Some((lo, hi))
}

/// How far apart two boxes are (negative: they overlap).
fn gap(a: &Bounds, b: &Bounds) -> f64 {
    (0..3).fold(f64::MIN, |g, i| g.max(a.0[i] - b.1[i]).max(b.0[i] - a.1[i]))
}

/// The convex pieces of a solid (a difference is cut piece by piece; a curved edge is cut
/// into chords), or `None` for a body that cannot be cut up.
fn pieces(b: &Body) -> Option<Vec<Convex>> {
    match b {
        Body::Difference { from, minus } => {
            let mut left = pieces(from)?;
            for m in minus {
                for c in pieces(m)? {
                    left = left.iter().flat_map(|p| p.minus(&c)).collect();
                }
            }
            Some(left)
        }
        Body::Union { of } => {
            let mut all = Vec::new();
            for x in of {
                all.extend(pieces(x)?);
            }
            Some(all)
        }
        _ => convex::from_body(b).or_else(|| convex::from_body(&b.faceted(32))),
    }
}

/// The volume two solids share, or `None` when it cannot be measured. Pieces of a union that
/// overlap each other are counted twice, so a measure by pieces can read too much.
fn shared(a: &Body, b: &Body) -> Option<f64> {
    let cut = |a: &Body, b: &Body| Body::Difference {
        from: Box::new(a.clone()),
        minus: vec![b.clone()],
    };
    if let Ok(left) = cut(a, b).exact_volume() {
        return Some(a.volume() - left);
    }
    let (pa, pb) = (pieces(a)?, pieces(b)?);
    let boxes = |p: &[Convex]| p.iter().map(Convex::bounds).collect::<Vec<_>>();
    let (ba, bb) = (boxes(&pa), boxes(&pb));
    let mut total = 0.0;
    for (i, x) in pa.iter().enumerate() {
        for (j, y) in pb.iter().enumerate() {
            if (0..3).any(|k| ba[i][0][k] >= bb[j][1][k] || bb[j][0][k] >= ba[i][1][k]) {
                continue;
            }
            if let Some(m) = x.meet(y) {
                total += m.volume();
            }
        }
    }
    Some(total)
}

fn name(p: &Part) -> String {
    format!(
        "{}/{}",
        p.part.clone().unwrap_or_default(),
        p.material.clone().unwrap_or_default()
    )
}

/// The ways an object is built: its defaults, and each choice and flipped switch alone.
fn variants(obj: &opo_engine::Object) -> Vec<(String, Map<String, Value>)> {
    let mut out = vec![("default".to_string(), Map::new())];
    for p in obj.parameters() {
        for o in &p.options {
            out.push((
                format!("{}={o}", p.name),
                Map::from_iter([(p.name.clone(), json!(o))]),
            ));
        }
        if p.kind == "boolean" || p.kind == "bool" {
            let flipped = !p.default.as_bool().unwrap_or(false);
            out.push((
                format!("{}={flipped}", p.name),
                Map::from_iter([(p.name.clone(), json!(flipped))]),
            ));
        }
    }
    out
}

/// Each length at half and at twice its default (kept within its limits), one at a time: the
/// extremes of a realistic size.
fn size_variants(obj: &opo_engine::Object) -> Vec<(String, Map<String, Value>)> {
    let mut out = Vec::new();
    for p in &obj.definition().parameters {
        let Some(d) = p.default.as_f64().filter(|d| *d > 0.0) else {
            continue;
        };
        if serde_json::to_value(p.kind).ok() != Some(json!("length")) {
            continue;
        }
        for (label, k) in [("x0.5", 0.5), ("x2", 2.0)] {
            let mut v = d * k;
            if let Some(l) = &p.limits {
                v = v
                    .max(l.min.unwrap_or(f64::MIN))
                    .min(l.max.unwrap_or(f64::MAX));
            }
            if (v - d).abs() > 1e-9 {
                out.push((
                    format!("{}={label}", p.name),
                    Map::from_iter([(p.name.clone(), json!(v))]),
                ));
            }
        }
    }
    out
}

/// Findings for the parts of one model: `(is_error, finding)`.
fn check_parts(parts: &[Part], base: &Value) -> Vec<(bool, Value)> {
    let mut out = Vec::new();
    let add = |kind: &str, extra: Value| {
        let mut f = base.clone();
        f["kind"] = json!(kind);
        if let (Some(m), Some(e)) = (f.as_object_mut(), extra.as_object()) {
            m.extend(e.clone());
        }
        f
    };
    let solids: Vec<(&Part, Option<Bounds>)> = parts
        .iter()
        .filter(|p| p.kind() == "solid")
        .map(|p| (p, bounds(&p.body)))
        .collect();
    for (p, _) in &solids {
        let v = p.volume();
        if !v.is_finite() || v <= 1e-9 {
            out.push((false, add("empty-part", json!({ "part": name(p) }))));
        }
    }
    for a in 0..solids.len() {
        for b in a + 1..solids.len() {
            let (Some(ba), Some(bb)) = (&solids[a].1, &solids[b].1) else {
                continue;
            };
            if gap(ba, bb) > -1e-7 {
                continue;
            }
            if let Some(v) = shared(&solids[a].0.body, &solids[b].0.body)
                && v > OVERLAP
            {
                let f = json!({
                    "a": name(solids[a].0), "b": name(solids[b].0), "m3": v,
                    "a_box": [ba.0, ba.1], "b_box": [bb.0, bb.1],
                });
                // Hardware (hinges, handles, spindles) is set into the part it is fixed to, a
                // guard's post is set into the step it stands on, and the joints of small
                // fittings touch: those are warnings, not errors.
                let fitting = |p: &Part| {
                    p.part
                        .as_deref()
                        .is_some_and(|n| n == "Hardware" || n.starts_with("Handle"))
                };
                // Parts that are fixed into what they hang on: a guard post, a hinge, a
                // bracket, a valve.
                let set_into = |p: &Part| {
                    p.part.as_deref().is_some_and(|n| {
                        ["Railing", "Hinge", "Bracket", "Valve"]
                            .iter()
                            .any(|k| n.starts_with(k))
                    })
                };
                let (pa, pb) = (solids[a].0, solids[b].0);
                let set_in = fitting(pa)
                    || fitting(pb)
                    || ((set_into(pa) || set_into(pb)) && v <= SET_IN)
                    || v <= JOINT;
                let kind = if set_in { "set-in-overlap" } else { "overlap" };
                out.push((!set_in, add(kind, f)));
            }
        }
    }
    // Groups of parts that touch: more than one group means a part floats.
    let known: Vec<usize> = (0..solids.len())
        .filter(|&i| solids[i].1.is_some())
        .collect();
    let mut group: Vec<usize> = (0..solids.len()).collect();
    for &a in &known {
        for &b in &known {
            let (Some(ba), Some(bb)) = (&solids[a].1, &solids[b].1) else {
                continue;
            };
            if a < b && gap(ba, bb) <= TOUCH {
                let (from, to) = (group[b], group[a]);
                for g in group.iter_mut().filter(|g| **g == from) {
                    *g = to;
                }
            }
        }
    }
    let mut groups = std::collections::BTreeMap::<usize, Vec<String>>::new();
    for &a in &known {
        groups.entry(group[a]).or_default().push(name(solids[a].0));
    }
    if groups.len() > 1 {
        let mut all: Vec<Vec<String>> = groups.into_values().collect();
        all.sort_by_key(Vec::len);
        let f = json!({ "groups": all.len(), "smallest": all[0] });
        out.push((false, add("floating", f)));
    }
    out
}

/// Walls the hosted objects are tried in: `(label, wall id, inputs, placement at, second wall)`.
/// Straight, along an arc, under a sloped top, round a corner and near a T join, and two
/// openings close together.
fn scene_walls() -> Vec<(&'static str, Value, Vec<f64>, bool)> {
    let arc = json!({"type": "path", "segments": [
        {"arc": {"start": [4.0, 0.0], "end": [0.0, 4.0], "center": [0.0, 0.0], "ccw": true}}]});
    vec![
        (
            "straight",
            json!({"path": [[0.0, 0.0], [6.0, 0.0]]}),
            vec![2.5],
            true,
        ),
        (
            "t-join",
            json!({"path": [[0.0, 0.0], [6.0, 0.0]]}),
            vec![2.0],
            true,
        ),
        (
            "near-end",
            json!({"path": [[0.0, 0.0], [6.0, 0.0]]}),
            vec![1.5],
            true,
        ),
        (
            "two-close",
            json!({"path": [[0.0, 0.0], [8.0, 0.0]]}),
            vec![2.5, 4.4],
            true,
        ),
        (
            "sloped-top",
            json!({"path": [[0.0, 0.0], [6.0, 0.0]], "top_line": [[0.0, 2.8], [6.0, 4.2]]}),
            vec![2.5],
            true,
        ),
        (
            "corner",
            json!({"path": [[0.0, 0.0], [6.0, 0.0], [6.0, 4.0]]}),
            vec![4.5],
            true,
        ),
        ("arc", json!({"path": arc}), vec![3.1], false),
    ]
}

/// The object as drawn, and with each way of flipping it (hinge side, swing side, both).
fn flip_variants(obj: &opo_engine::Object) -> Vec<(String, Map<String, Value>)> {
    let mut out = vec![("default".to_string(), Map::new())];
    let Some(flip) = obj.definition().host.as_ref().and_then(|h| h.flip.as_ref()) else {
        return out;
    };
    let second = |axis: &str| {
        flip.get(axis)
            .and_then(|a| a.get("values"))
            .and_then(Value::as_array)
            .and_then(|v| v.get(1))
            .cloned()
    };
    let (x, y) = (second("x"), second("y"));
    for (label, fx, fy) in [
        ("flip x", &x, &None),
        ("flip y", &None, &y),
        ("flip x and y", &x, &y),
    ] {
        if (fx.is_some() || fy.is_some())
            && (label != "flip x and y" || (x.is_some() && y.is_some()))
        {
            let mut f = Map::new();
            if let Some(v) = fx {
                f.insert("x".into(), v.clone());
            }
            if let Some(v) = fy {
                f.insert("y".into(), v.clone());
            }
            out.push((
                label.to_string(),
                Map::from_iter([("flip".to_string(), Value::Object(f))]),
            ));
        }
    }
    out
}

/// Hosted objects in walls of several kinds: the opening is cut, no part stands in the wall
/// that is left, and (in straight walls) the object's parts touch the wall at both sides and
/// the head, so nothing floats in its opening.
fn scenes(lib: &Library, built: &Path, ids: &[&String], report: &mut impl FnMut((bool, Value))) {
    for wall in ["wall-block", "wall-brick-cavity", "wall-stud-partition"] {
        let Ok(w) = lib.load(&built.join(wall)) else {
            continue;
        };
        for (label, inputs, ats, straight) in scene_walls() {
            let Some(inputs) = inputs.as_object() else {
                continue;
            };
            let wev = match w.evaluate(lib, &Map::new(), inputs, None) {
                Ok(e) => e,
                Err(e) => {
                    report((
                        false,
                        json!({"kind": "scene-wall-error", "wall": wall, "scene": label, "message": e.to_string()}),
                    ));
                    continue;
                }
            };
            let provides = match wev.provides() {
                Ok(p) => p,
                Err(e) => {
                    report((
                        false,
                        json!({"kind": "scene-wall-error", "wall": wall, "scene": label, "message": e.to_string()}),
                    ));
                    continue;
                }
            };
            // A second wall butts into the first at 3.4 m.
            let t_wall = (label == "t-join")
                .then(|| {
                    let p = json!({"path": [[3.4, 0.0], [3.4, 4.0]]});
                    w.evaluate(lib, &Map::new(), p.as_object()?, None).ok()
                })
                .flatten();
            for id in ids {
                // Surface-mounted and pocket doors have no jambs in the opening; a garage door
                // does not fit twice in a wall that short.
                let skip_touch = id.as_str() == "door-sliding";
                if (id.as_str() == "door-sliding" && label == "arc")
                    || (id.as_str() == "door-garage" && label == "two-close")
                {
                    continue;
                }
                let Ok(o) = lib.load(&built.join(id.as_str())) else {
                    continue;
                };
                for (variant, values) in flip_variants(&o) {
                    let base =
                        json!({ "id": id, "variant": variant, "wall": wall, "scene": label });
                    let oev = match o.evaluate(lib, &values, &Map::new(), Some(&provides)) {
                        Ok(e) => e,
                        Err(e) => {
                            let mut f = base;
                            f["kind"] = json!("scene-evaluate-error");
                            f["message"] = json!(e.to_string());
                            report((false, f));
                            continue;
                        }
                    };
                    let placements: Vec<Placement> =
                        ats.iter().map(|at| Placement::new(&oev, 0, *at)).collect();
                    let walls: Vec<&opo_engine::Evaluated> = match &t_wall {
                        Some(t) => vec![&wev, t],
                        None => vec![&wev],
                    };
                    let scene = match build_scene(&walls, &placements, Lod::High) {
                        Ok(s) => s,
                        Err(e) => {
                            let mut f = base;
                            f["kind"] = json!("scene-error");
                            f["message"] = json!(e.to_string());
                            report((false, f));
                            continue;
                        }
                    };
                    if straight && label == "straight" {
                        // The section across the wall must be the 3D wall cut by the same
                        // plane, along the whole opening (the cut is the exact void, not
                        // its box).
                        for k in 0..=40 {
                            let at = 2.5 - 0.8 + 0.04 * k as f64 + 0.0123;
                            let slab = Body::cuboid([at, -1.0, -1.0], [at + 1e-3, 1.0, 6.0]);
                            let Some(v) = shared(&scene.walls[0].body, &slab) else {
                                continue;
                            };
                            let in_3d = v / 1e-3;
                            let in_section: f64 = scene.walls[0]
                                .section(at + 5e-4)
                                .iter()
                                .map(|(p, _)| p.area())
                                .sum();
                            if (in_3d - in_section).abs() > 1e-3 {
                                let mut f = base.clone();
                                f["kind"] = json!("section-differs-from-model");
                                f["at"] = json!(at);
                                f["model_m2"] = json!(in_3d);
                                f["section_m2"] = json!(in_section);
                                report((true, f));
                            }
                        }
                    }
                    for obj in &scene.objects {
                        let solids: Vec<&Part> =
                            obj.parts.iter().filter(|p| p.kind() == "solid").collect();
                        // Trim laid flat on a curved wall face stands in it by the sag of the arc.
                        let trim = |p: &Part| {
                            p.part.as_deref().is_some_and(|n| {
                                [
                                    "Casing",
                                    "Surround",
                                    "Sill",
                                    "Architrave",
                                    "Trim",
                                    "Cover",
                                    "Track",
                                ]
                                .iter()
                                .any(|k| n.starts_with(k))
                            })
                        };
                        for p in solids.iter().filter(|p| straight || !trim(p)) {
                            if let Some(v) = shared(&scene.walls[0].body, &p.body)
                                && v > OVERLAP
                            {
                                let mut f = base.clone();
                                f["kind"] = json!("part-in-wall");
                                f["part"] = json!(name(p));
                                f["m3"] = json!(v);
                                report((true, f));
                            }
                        }
                        if !straight || skip_touch || solids.is_empty() {
                            continue;
                        }
                        // Touching: the parts moved 1 mm towards a side of the opening reach
                        // into the wall there.
                        let low = id.starts_with("window-") || id.starts_with("opening-");
                        for (side, d) in [
                            ("left", [-1e-3, 0.0, 0.0]),
                            ("right", [1e-3, 0.0, 0.0]),
                            ("head", [0.0, 0.0, 1e-3]),
                            ("sill", [0.0, 0.0, -1e-3]),
                        ] {
                            if (side == "sill" && !low)
                                || (side == "left" && id.as_str() == "door-pocket")
                            {
                                continue;
                            }
                            let hit = solids
                                .iter()
                                .filter_map(|p| {
                                    let moved =
                                        p.body.mapped(&|q| [q[0] + d[0], q[1] + d[1], q[2] + d[2]]);
                                    shared(&scene.walls[0].body, &moved)
                                })
                                .fold(f64::MIN, f64::max);
                            if hit <= 1e-9 {
                                let mut f = base.clone();
                                f["kind"] = json!("not-touching-wall");
                                f["side"] = json!(side);
                                report((false, f));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The plan-view box (x, y) of points.
fn xy_box(pts: impl Iterator<Item = [f64; 3]>) -> Option<[f64; 4]> {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut any = false;
    for p in pts {
        any = true;
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    any.then_some(b)
}

fn curve_points(c: &opo_engine::NurbsCurve) -> Vec<[f64; 3]> {
    let (t0, t1) = (c.knots[c.degree], c.knots[c.points.len()]);
    (0..=64)
        .map(|k| c.point_at(t0 + (t1 - t0) * k as f64 / 64.0))
        .collect()
}

/// Points along the outer boundaries of a profile that is not all straight lines (a difference
/// counts as its first profile: a box that may be a little too big, for a warning).
fn profile_points(p: &opo_engine::Profile) -> Vec<[f64; 3]> {
    use opo_engine::Profile;
    match p {
        Profile::Area { outer, .. } => outer.0.iter().flat_map(curve_points).collect(),
        Profile::Union { of } => of.iter().flat_map(profile_points).collect(),
        Profile::Difference { from, .. } => profile_points(from),
    }
}

/// Where an object's plan reaches (x, y) at a level of detail: what is cut from the 3D and
/// the symbols that are not swings or opening lines. `None` when there is no plan.
fn plan_box(ev: &opo_engine::Evaluated, lod: Lod) -> Option<[f64; 4]> {
    let mut pts: Vec<[f64; 3]> = Vec::new();
    for part in ev.plan_cut(lod).ok()? {
        if let Some((lo, hi)) = bounds(&part.body) {
            pts.push(lo);
            pts.push(hi);
        }
    }
    for item in ev.plan_symbols(lod).ok()? {
        if matches!(item.role.as_deref(), Some("swing" | "opening")) {
            continue;
        }
        for c in &item.curves {
            pts.extend(curve_points(c));
        }
        if let Some(area) = &item.area {
            match area.to_polygons() {
                Some(mp) => {
                    for poly in &mp.0 {
                        pts.extend(poly.exterior().coords().map(|c| [c.x, c.y, 0.0]));
                    }
                }
                // An area with a curved edge (a round table top): its outer boundary.
                None => pts.extend(profile_points(area)),
            }
        }
    }
    xy_box(pts.into_iter())
}

/// The plan must reach as far as the 3D model does in x and y, and no further (1 cm).
fn check_plan(
    ev: &opo_engine::Evaluated,
    parts: &[Part],
    lod: Lod,
    base: &Value,
) -> Vec<(bool, Value)> {
    let solids = parts.iter().filter(|p| p.kind() == "solid");
    let model = xy_box(
        solids
            .filter_map(|p| bounds(&p.body))
            .flat_map(|(a, b)| [a, b]),
    );
    let (Some(model), Some(plan)) = (model, plan_box(ev, lod)) else {
        return Vec::new();
    };
    let off: Vec<f64> = (0..4).map(|i| plan[i] - model[i]).collect();
    // plan min above model min, or plan max below model max: the plan stops short.
    let short = off[0] > 0.01 || off[1] > 0.01 || -off[2] > 0.01 || -off[3] > 0.01;
    let beyond = -off[0] > 0.01 || -off[1] > 0.01 || off[2] > 0.01 || off[3] > 0.01;
    let mut out = Vec::new();
    if short || beyond {
        let mut f = base.clone();
        f["kind"] = json!(if short { "plan-short" } else { "plan-beyond" });
        f["model"] = json!(model);
        f["plan"] = json!(plan);
        out.push((false, f));
    }
    out
}

/// Audit the built objects under `root/library/objects` (all, or those named).
/// With `in_scenes`, instead try the hosted objects in walls of several kinds ([`scenes`]).
/// With `sizes`, build only each length at half and twice its default instead.
/// With `plans`, also compare each plan with the 3D model (warnings only: a plan may show
/// clearances, swings and simplified shapes on purpose).
pub fn run(
    root: &Path,
    only: &[String],
    plans: bool,
    sizes: bool,
    in_scenes: bool,
) -> Result<bool, String> {
    let built = root.join("library/objects");
    let lib = Library::new(root);
    let mut ids: Vec<String> = std::fs::read_dir(&built)
        .map_err(|e| format!("{}: {e}", built.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|i| only.is_empty() || only.contains(i))
        .collect();
    ids.sort();
    let (mut errors, mut warnings) = (0, 0);
    let mut report = |(is_error, f): (bool, Value)| {
        if is_error {
            errors += 1;
        } else {
            warnings += 1;
        }
        println!("{} {f}", if is_error { "error" } else { "warning" });
    };
    for id in ids.iter().filter(|_| !in_scenes) {
        let obj = lib
            .load(&built.join(id))
            .map_err(|e| format!("{id}: {e}"))?;
        for (variant, values) in if sizes {
            size_variants(&obj)
        } else {
            variants(&obj)
        } {
            let base = json!({ "id": id, "variant": variant });
            let ev = match obj.evaluate(&lib, &values, &Map::new(), None) {
                Ok(e) => e,
                Err(e) => {
                    let mut f = base;
                    f["kind"] = json!("evaluate-error");
                    f["message"] = json!(e.to_string());
                    report((true, f));
                    continue;
                }
            };
            for (lod, label) in [
                (Lod::Low, "low"),
                (Lod::Medium, "medium"),
                (Lod::High, "high"),
            ] {
                let mut b = base.clone();
                b["lod"] = json!(label);
                match ev.model(lod) {
                    Ok(parts) => {
                        if plans {
                            check_plan(&ev, &parts, lod, &b)
                                .into_iter()
                                .for_each(&mut report);
                        }
                        check_parts(&parts, &b).into_iter().for_each(&mut report)
                    }
                    Err(e) => {
                        b["kind"] = json!("model-error");
                        b["message"] = json!(e.to_string());
                        report((true, b));
                    }
                }
            }
        }
    }
    if in_scenes {
        let hosted: Vec<&String> = ids
            .iter()
            .filter(|i| {
                (i.starts_with("window-") || i.starts_with("door-") || i.starts_with("opening-"))
                    && i.as_str() != "window-roof"
            })
            .collect();
        scenes(&lib, &built, &hosted, &mut report);
        println!(
            "audited {} hosted objects in scenes: {errors} errors, {warnings} warnings",
            hosted.len()
        );
        return Ok(errors == 0);
    }
    // Hosted objects stand in a wall at their defaults: none of their parts may share space
    // with the wall that is left after the opening is cut.
    let hosted: Vec<&String> = ids
        .iter()
        .filter(|i| i.starts_with("window-") || i.starts_with("door-") || i.starts_with("opening-"))
        .collect();
    for wall in ["wall-block", "wall-brick-cavity", "wall-stud-partition"] {
        let Ok(w) = lib.load(&built.join(wall)) else {
            continue;
        };
        let path = Map::from_iter([("path".to_string(), json!([[0.0, 0.0], [6.0, 0.0]]))]);
        let Ok(wev) = w.evaluate(&lib, &Map::new(), &path, None) else {
            continue;
        };
        let Ok(provides) = wev.provides() else {
            continue;
        };
        for id in &hosted {
            let Ok(o) = lib.load(&built.join(id.as_str())) else {
                continue;
            };
            let Ok(oev) = o.evaluate(&lib, &Map::new(), &Map::new(), Some(&provides)) else {
                continue;
            };
            let Ok(scene) = build_scene(&[&wev], &[Placement::new(&oev, 0, 2.5)], Lod::High) else {
                continue;
            };
            for p in scene.objects[0]
                .parts
                .iter()
                .filter(|p| p.kind() == "solid")
            {
                if let Some(v) = shared(&scene.walls[0].body, &p.body)
                    && v > OVERLAP
                {
                    let f = json!({ "kind": "part-in-wall", "id": id, "wall": wall, "part": name(p), "m3": v });
                    report((true, f));
                }
            }
        }
    }
    println!(
        "audited {} objects: {errors} errors, {warnings} warnings",
        ids.len()
    );
    Ok(errors == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_boxes_that_share_space_are_found() {
        let a = Body::cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        let b = Body::cuboid([0.5, 0.0, 0.0], [1.5, 1.0, 1.0]);
        let c = Body::cuboid([1.0, 0.0, 0.0], [2.0, 1.0, 1.0]);
        let v = shared(&a, &b).unwrap();
        assert!((v - 0.5).abs() < 1e-9, "{v}");
        // Boxes that only touch share nothing, and their boxes are 0 apart.
        assert!(shared(&a, &c).unwrap().abs() < 1e-9);
        assert!(gap(&bounds(&a).unwrap(), &bounds(&c).unwrap()).abs() < 1e-12);
        assert!(gap(&bounds(&a).unwrap(), &bounds(&b).unwrap()) < 0.0);
    }

    #[test]
    fn a_wall_with_an_opening_can_be_measured() {
        // A wall with a hole through it (a difference cannot be cut from) and a box that
        // stands 1 cm in it.
        let wall = Body::Difference {
            from: Box::new(Body::cuboid([0.0, 0.0, 0.0], [4.0, 0.3, 3.0])),
            minus: vec![Body::cuboid([1.0, -1.0, 0.0], [2.0, 1.0, 2.0])],
        };
        let frame = Body::cuboid([0.99, 0.0, 0.0], [1.0, 0.3, 2.0]);
        let v = shared(&wall, &frame).unwrap();
        assert!((v - 0.01 * 0.3 * 2.0).abs() < 1e-9, "{v}");
        let clear = Body::cuboid([1.0, 0.0, 0.0], [2.0, 0.3, 2.0]);
        assert!(shared(&wall, &clear).unwrap().abs() < 1e-9);
    }

    #[test]
    fn a_part_that_floats_is_a_warning_and_an_overlap_an_error() {
        let part = |lo: [f64; 3], hi: [f64; 3]| Part {
            body: Body::cuboid(lo, hi),
            material: None,
            part: Some("P".into()),
            category: None,
        };
        let base = json!({ "id": "t" });
        let touching = [
            part([0.0; 3], [1.0; 3]),
            part([1.0, 0.0, 0.0], [2.0, 1.0, 1.0]),
        ];
        assert!(check_parts(&touching, &base).is_empty());
        let apart = [
            part([0.0; 3], [1.0; 3]),
            part([2.0, 0.0, 0.0], [3.0, 1.0, 1.0]),
        ];
        let f = check_parts(&apart, &base);
        assert!(f.len() == 1 && !f[0].0 && f[0].1["kind"] == "floating");
        let over = [
            part([0.0; 3], [1.0; 3]),
            part([0.5, 0.0, 0.0], [1.5, 1.0, 1.0]),
        ];
        let f = check_parts(&over, &base);
        assert!(f.len() == 1 && f[0].0 && f[0].1["kind"] == "overlap");
    }

    /// A round area (a table top) reaches its whole circle in plan, not nothing.
    #[test]
    fn a_circle_area_gives_its_whole_box() {
        let top = opo_engine::Profile::Area {
            outer: opo_engine::Loop::circle([0.0, 0.8], 0.8, 0.0),
            holes: Vec::new(),
        };
        assert!(top.to_polygons().is_none(), "a circle is not made of lines");
        let b = xy_box(profile_points(&top).into_iter()).unwrap();
        for (got, want) in b.iter().zip([-0.8, 0.0, 0.8, 1.6]) {
            assert!((got - want).abs() < 1e-9, "box {b:?}");
        }
    }

    /// A union counts every part; a difference its first.
    #[test]
    fn a_union_counts_every_part() {
        let disc = |x: f64| opo_engine::Profile::Area {
            outer: opo_engine::Loop::circle([x, 0.0], 0.5, 0.0),
            holes: Vec::new(),
        };
        let both = opo_engine::Profile::Union {
            of: vec![disc(0.0), disc(2.0)],
        };
        let b = xy_box(profile_points(&both).into_iter()).unwrap();
        assert!(
            (b[0] + 0.5).abs() < 1e-9 && (b[2] - 2.5).abs() < 1e-9,
            "box {b:?}"
        );
        let cut = opo_engine::Profile::Difference {
            from: Box::new(disc(0.0)),
            minus: vec![disc(2.0)],
        };
        let b = xy_box(profile_points(&cut).into_iter()).unwrap();
        assert!((b[2] - 0.5).abs() < 1e-9, "box {b:?}");
    }
}
