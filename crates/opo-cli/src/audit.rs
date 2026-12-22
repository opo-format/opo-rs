//! `opo audit`: build every object of a built library at each of its choices and levels of
//! detail, and look for solids that overlap (two parts, or a part and the wall it stands in).
//! Parts that float free of the rest, parts with no volume and hardware and posts set into their host are
//! reported as warnings.

use std::path::Path;

use opo_engine::{Body, Library, Part, Placement, build_scene};
use opo_model::Lod;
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

/// The volume two solids share, or `None` when it cannot be measured.
fn shared(a: &Body, b: &Body) -> Option<f64> {
    let cut = |a: &Body, b: &Body| Body::Difference {
        from: Box::new(a.clone()),
        minus: vec![b.clone()],
    };
    if let Ok(left) = cut(a, b).exact_volume() {
        return Some(a.volume() - left);
    }
    let (fa, fb) = (a.faceted(32), b.faceted(32));
    cut(&fa, &fb).exact_volume().ok().map(|l| fa.volume() - l)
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
    (0..=16)
        .map(|k| c.point_at(t0 + (t1 - t0) * k as f64 / 16.0))
        .collect()
}

/// The points round an area, curves sampled (what a difference cuts out does not count).
fn profile_points(p: &opo_engine::Profile, out: &mut Vec<[f64; 3]>) {
    use opo_engine::Profile;
    match p {
        Profile::Area { outer, .. } => outer.0.iter().for_each(|c| out.extend(curve_points(c))),
        Profile::Union { of } => of.iter().for_each(|x| profile_points(x, out)),
        Profile::Difference { from, .. } => profile_points(from, out),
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
            profile_points(area, &mut pts);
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
/// With `sizes`, build only each length at half and twice its default instead.
/// With `plans`, also compare each plan with the 3D model (warnings only: a plan may show
/// clearances, swings and simplified shapes on purpose).
pub fn run(root: &Path, only: &[String], plans: bool, sizes: bool) -> Result<bool, String> {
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
    for id in &ids {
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
}
