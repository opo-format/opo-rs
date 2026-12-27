//! Doors and windows hosted in a curtain wall (proposal 0059).
//!
//! A scene object with `"curtain_wall": K` (the place of a curtain wall in `elements`) and `at`
//! (a distance along the wall's baseline, in metres) is hosted in it. [`resolve`] rewrites such
//! an object before the scene is built: the curtain wall gets a hole of the object's main
//! opening (its `holes` input, proposal 0029), and the object becomes an object placed in the
//! element at the point of the baseline, turned to the run. Nothing else in the scene changes.

use serde_json::{Value, json};

/// Rewrite the objects hosted in a curtain wall (see the module). A scene without such an
/// object is left as it is.
pub fn resolve(j: &mut Value) -> Result<(), String> {
    let hosted: Vec<usize> = j
        .get("objects")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .enumerate()
                .filter(|(_, o)| o.get("curtain_wall").is_some())
                .map(|(i, _)| i)
                .collect()
        })
        .unwrap_or_default();
    if hosted.is_empty() {
        return Ok(());
    }
    let root = std::path::PathBuf::from(j.get("root").and_then(Value::as_str).unwrap_or("."));
    let lib = opo_engine::Library::new(&root);
    let context: opo_engine::Context = match j.get("context") {
        Some(c) => serde_json::from_value(c.clone()).map_err(|e| format!("context: {e}"))?,
        None => Default::default(),
    };
    let obj = |v: Option<&Value>| match v {
        Some(Value::Object(m)) => m.clone(),
        _ => Default::default(),
    };
    // Outlines found so far, by curtain wall: (name of the object, outline).
    let mut seen: Vec<(usize, String, Vec<[f64; 2]>)> = Vec::new();
    for oi in hosted {
        let o = j["objects"][oi].clone();
        let name = o
            .get("folder")
            .and_then(Value::as_str)
            .ok_or("each object needs a folder")?
            .to_owned();
        let k = o
            .get("curtain_wall")
            .and_then(Value::as_u64)
            .ok_or("`curtain_wall` is the place of the curtain wall in `elements`")?
            as usize;
        let host_spec = j
            .get("elements")
            .and_then(|e| e.get(k))
            .cloned()
            .ok_or_else(|| format!("{name}: curtain wall {k} is not in the scene"))?;
        let host_folder = host_spec
            .get("folder")
            .and_then(Value::as_str)
            .ok_or("each element needs a folder")?;
        let host_type = lib
            .load(&root.join(host_folder))
            .map_err(|e| e.to_string())?;
        // The host's values do not depend on the holes: evaluate it as it stands.
        let host_ev = host_type
            .evaluate_in(
                &lib,
                &obj(host_spec.get("values")),
                &obj(host_spec.get("inputs")),
                None,
                &context,
            )
            .map_err(|e| e.to_string())?;
        let provides = host_ev.provides().map_err(|e| e.to_string())?;
        if provides.is_empty() {
            return Err(format!(
                "{name}: {host_folder} is not a host (it provides no values)"
            ));
        }
        let t = lib.load(&root.join(&name)).map_err(|e| e.to_string())?;
        let classes = &t
            .definition()
            .host
            .as_ref()
            .map(|h| h.hosts.clone())
            .unwrap_or_default();
        if !classes.iter().flatten().any(|c| c == "IfcCurtainWall") {
            return Err(format!("{name} does not list IfcCurtainWall in its hosts"));
        }
        let ev = t
            .evaluate_in(
                &lib,
                &obj(o.get("values")),
                &obj(o.get("inputs")),
                Some(&provides),
                &context,
            )
            .map_err(|e| e.to_string())?;
        say(&name, &ev);
        let u = o.get("at").and_then(Value::as_f64).ok_or_else(|| {
            format!("{name}: `at` is the distance along the curtain wall's baseline")
        })?;
        // The object's z is its own (a window's `sill_height`): no lift of the placement.
        if o.get("height")
            .and_then(Value::as_f64)
            .is_some_and(|h| h != 0.0)
        {
            return Err(format!(
                "{name}: an object in a curtain wall stands at its own height (a window's sill height); `height` is not used"
            ));
        }
        let height = 0.0;
        let outline = ev
            .curtain_hole(u, height)
            .map_err(|e| format!("{name}: {e}"))?;
        // The run the hole lies in: one straight piece of the baseline.
        let surface = host_spec.get("inputs").and_then(|i| i.get("surface"));
        if surface.is_some_and(|s| s.get("face").is_some()) {
            return Err(format!(
                "{name}: curtain wall {k} is drawn as a face (a gable or a sloping top): doors and windows are not supported in such a wall yet"
            ));
        }
        let base = surface
            .and_then(|s| s.get("baseline"))
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{name}: curtain wall {k} has no baseline in its surface"))?;
        let pts: Vec<[f64; 2]> = base
            .iter()
            .filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?]))
            .collect();
        let (lo, hi) = outline
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| {
                (a.min(q[0]), b.max(q[0]))
            });
        const TOL: f64 = 1e-3;
        let (mut start, mut found) = (0.0, None);
        let runs = pts.len().saturating_sub(1);
        for (i, w) in pts.windows(2).enumerate() {
            let len = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
            if lo >= start - TOL && hi <= start + len + TOL {
                found = Some((
                    w[0],
                    [(w[1][0] - w[0][0]) / len, (w[1][1] - w[0][1]) / len],
                    start,
                ));
                // A corner post stands at each end of the run that is not the wall's own end.
                // Its size is not known here: the mullion depth stands for it (a corner post
                // is at least as deep). The hole is not moved; the object is only reported.
                let post = host_ev
                    .value("max(md, mw)")
                    .ok()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.1);
                for (gap, interior) in [(lo - start, i > 0), (start + len - hi, i + 1 < runs)] {
                    if interior && gap < post {
                        eprintln!(
                            "warning: {name}: its opening comes within {gap:.3} m of a corner post of curtain wall {k} (the post is about {post:.3} m): the frame may run into the post. Move the object along the wall."
                        );
                    }
                }
                break;
            }
            start += len;
        }
        let Some((p0, dir, s0)) = found else {
            return Err(format!(
                "{name}: its opening ({lo:.3} to {hi:.3} m along the baseline) is not within one straight run of curtain wall {k}: it passes a corner or the end of the run, or the wall is curved"
            ));
        };
        let at = [p0[0] + dir[0] * (u - s0), p0[1] + dir[1] * (u - s0)];
        let angle = dir[1].atan2(dir[0]).to_degrees();
        // Two hosted objects may not overlap.
        for (other, other_name, other_outline) in &seen {
            if *other == k && overlap(&outline, other_outline) {
                return Err(format!(
                    "{name} (at {u} m) and {other_name} overlap in curtain wall {k}"
                ));
            }
        }
        seen.push((k, name.clone(), outline.clone()));
        // The hole joins the curtain wall's own; the object is placed in the element.
        let hole = json!({"id": format!("hosted-{oi}"), "outline": outline});
        let inputs = j["elements"][k]
            .as_object_mut()
            .ok_or("an element is an object")?
            .entry("inputs")
            .or_insert_with(|| json!({}));
        let holes = inputs
            .as_object_mut()
            .ok_or("inputs is an object")?
            .entry("holes")
            .or_insert_with(|| json!([]));
        holes.as_array_mut().ok_or("`holes` is a list")?.push(hole);
        // A hosted object puts grid lines at its sides and head, unless the scene says not (so
        // every pane is a rectangle).
        let element = j["elements"][k]
            .as_object_mut()
            .ok_or("an element is an object")?;
        let values = element
            .entry("values")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or("values is an object")?;
        values.entry("lines_at_holes").or_insert(json!(true));
        let o = j["objects"][oi]
            .as_object_mut()
            .ok_or("an object is an object")?;
        o.remove("curtain_wall");
        o.remove("height");
        o.insert("element".into(), json!(k));
        o.insert("at".into(), json!(at));
        o.insert("angle".into(), json!(angle));
    }
    // What the curtain walls say about their holes (a fire stop that runs on behind one).
    let mut hosts: Vec<usize> = seen.iter().map(|(k, _, _)| *k).collect();
    hosts.sort_unstable();
    hosts.dedup();
    for k in hosts {
        let spec = j["elements"][k].clone();
        let folder = spec.get("folder").and_then(Value::as_str).unwrap_or("?");
        let t = lib.load(&root.join(folder)).map_err(|e| e.to_string())?;
        let ev = t
            .evaluate_in(
                &lib,
                &obj(spec.get("values")),
                &obj(spec.get("inputs")),
                None,
                &context,
            )
            .map_err(|e| e.to_string())?;
        say(folder, &ev);
    }
    Ok(())
}

/// Whether two outlines share area (by their polygons).
fn overlap(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    use geo::{Area, BooleanOps};
    let poly = |p: &[[f64; 2]]| {
        geo::MultiPolygon(vec![geo::Polygon::new(
            geo::LineString::from(p.iter().map(|q| (q[0], q[1])).collect::<Vec<_>>()),
            vec![],
        )])
    };
    poly(a).intersection(&poly(b)).unsigned_area() > 1e-6
}

/// What an evaluated object says about itself on standard error: its warnings and every check
/// of its rules that does not hold (the frame deeper than the wall, a fire stop behind a hole).
fn say(name: &str, ev: &opo_engine::Evaluated<'_>) {
    for w in ev.warnings() {
        eprintln!("warning: {name}: {w}");
    }
    for c in ev.object().definition().checks() {
        if matches!(ev.value(&c.expr), Ok(Value::Bool(false))) {
            eprintln!(
                "{}: {name}: {}",
                if matches!(c.severity, opo_model::Severity::Error) {
                    "error"
                } else {
                    "warning"
                },
                c.message
            );
        }
    }
}
