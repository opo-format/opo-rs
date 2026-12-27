//! Slabs cut by the objects that pass through them (proposal 0068): the cut itself is
//! [`opo_engine::resolve_slab_cuts`]; this adds the two checks that need the audit's geometry.

use opo_engine::{
    Library,
    slab_cut::{Pose, obj},
};
use serde_json::Value;

use crate::audit::{OVERLAP, points, shared};

/// Add to every element's `holes` what the objects that open it cut, and warn.
pub fn resolve(j: &mut Value) -> Result<(), String> {
    let r = opo_engine::resolve_slab_cuts(j)?;
    for w in &r.warnings {
        eprintln!("{w}");
    }
    if r.cuts.is_empty() {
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
    for cut in &r.cuts {
        check_slab(
            j,
            cut.element,
            &lib,
            &root,
            &context,
            &objects,
            &cut.openers,
            &cut.holes,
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
