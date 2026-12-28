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
    warn_unknown_names(j);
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
        // A curtain wall drawn as a vertical face (a gable or a sloping top) is one straight
        // run along the face's horizontal direction; the hole is clear of its sloping edges.
        let face = surface
            .and_then(|s| s.get("face"))
            .and_then(Value::as_array);
        let mut face_poly: Option<Vec<[f64; 2]>> = None;
        // Where the wall's own base is: a hosted object stands on it, not on the storey level.
        let mut base_z = surface
            .and_then(|s| s.get("base"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        // A baseline of lines and arcs (proposal 0069): the runs as the grid made them.
        let mut curve: Option<Vec<CurveRun>> = None;
        let pts: Vec<[f64; 2]> = if let Some(f) = face {
            let (start, end, flat, z0) =
                face_run(f).map_err(|e| format!("{name}: curtain wall {k}: {e}"))?;
            face_poly = Some(flat);
            base_z = z0;
            vec![start, end]
        } else if surface
            .and_then(|s| s.get("baseline"))
            .is_some_and(Value::is_object)
        {
            curve =
                Some(curve_runs(&host_ev).map_err(|e| format!("{name}: curtain wall {k}: {e}"))?);
            Vec::new()
        } else {
            let base = surface
                .and_then(|s| s.get("baseline"))
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    format!("{name}: curtain wall {k} has no baseline or face in its surface")
                })?;
            base.iter()
                .filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?]))
                .collect()
        };
        let mut outline = outline;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for q in &outline {
            lo = lo.min(q[0]);
            hi = hi.max(q[0]);
        }
        const TOL: f64 = 1e-3;
        // On an arc the pane is the chord between two posts, and the hole's `u` is the developed
        // length: spread the opening by arc / chord about the object's place, so that it is as
        // wide on the pane as the object is (proposal 0069 §5, second stage).
        let mut k_scale = 1.0;
        let mut found = None;
        let mut start = 0.0;
        if let Some(runs) = &curve {
            let mut in_arc = false;
            for r in runs {
                if lo >= r.start - TOL && hi <= r.start + r.len + TOL {
                    found = Some((r.p0, r.dir, r.start));
                    k_scale = r.k;
                    break;
                }
                in_arc |= r.k != 1.0 && hi > r.start + TOL && lo < r.start + r.len - TOL;
            }
            if found.is_none() && in_arc {
                return Err(format!(
                    "{name}: its opening ({lo:.3} to {hi:.3} m along the baseline) crosses a post of an arc of curtain wall {k}: on an arc a door or window must lie wholly inside one bay (proposal 0069). Move it along the wall or use a smaller bay"
                ));
            }
            if k_scale != 1.0 {
                for q in &mut outline {
                    q[0] = u + (q[0] - u) / k_scale;
                }
                lo = u + (lo - u) / k_scale;
                hi = u + (hi - u) / k_scale;
            }
        } else {
            let runs = pts.len().saturating_sub(1);
            for (i, w) in pts.windows(2).enumerate() {
                let len = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
                if lo >= start - TOL && hi <= start + len + TOL {
                    found = Some((
                        w[0],
                        [(w[1][0] - w[0][0]) / len, (w[1][1] - w[0][1]) / len],
                        start,
                    ));
                    // A corner post stands at each end of the run that is not the wall's own
                    // end. Its size is not known here: the mullion depth stands for it (a
                    // corner post is at least as deep). The hole is not moved; the object is
                    // only reported.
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
        }
        let Some((p0, dir, s0)) = found else {
            return Err(format!(
                "{name}: its opening ({lo:.3} to {hi:.3} m along the baseline) is not within one straight run of curtain wall {k}: it passes a corner or the end of the run, or the wall is curved"
            ));
        };
        if let Some(poly) = &face_poly {
            // The head must clear a sloping edge by the width of the wall's own member there.
            // A frame moved inside the outline (proposal 0065) takes the width of the frame, not
            // its half: the clear distance counts it from where the frame really is.
            let margin = host_ev
                .value("max(mw, tw) + inset_top")
                .or_else(|_| host_ev.value("max(mw, tw)"))
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(0.05);
            let (upper, lower) = sloping_edge_clearance(poly, &outline);
            if let Some(d) = lower.filter(|d| *d < 0.0) {
                return Err(format!(
                    "{name}: its foot goes {:.3} m below the lower edge of curtain wall {k}, whose base rises there: raise the object (a window's sill height) or move it along the wall",
                    -d
                ));
            }
            if let Some(d) = upper.filter(|d| *d < margin) {
                let how = if d < 0.0 {
                    format!("goes {:.3} m past", -d)
                } else {
                    format!("comes within {d:.3} m of")
                };
                return Err(format!(
                    "{name}: its head {how} the sloping edge of curtain wall {k}, which needs {margin:.3} m clear for its own frame: lower the object or move it along the wall"
                ));
            }
        }
        let at = [
            p0[0] + dir[0] * (u - s0) * k_scale,
            p0[1] + dir[1] * (u - s0) * k_scale,
        ];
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
        o.insert("elevation".into(), json!(base_z));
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

/// One run of a baseline of lines and arcs as the grid laid it out (proposal 0069): where it
/// starts along the baseline (developed), its developed length, its first point in plan, its
/// direction in plan and `k`, the scale of the pane on it (chord over arc length: 1 on a straight
/// run). A bay of an arc is a run of its own: its flat pane.
struct CurveRun {
    start: f64,
    len: f64,
    p0: [f64; 2],
    dir: [f64; 2],
    k: f64,
}

/// The runs of the host's grid, from the cells of its first row.
fn curve_runs(host: &opo_engine::Evaluated<'_>) -> Result<Vec<CurveRun>, String> {
    let cells = host
        .value("g.cells")
        .map_err(|_| "its grid has no cells to place the object in".to_string())?;
    // Per cell of the first row: column, first and second corner in plan, arc length, chord.
    type Bay = (usize, [f64; 2], [f64; 2], f64, f64);
    let mut row0: Vec<Bay> = Vec::new();
    for c in cells.as_array().ok_or("its cells are not a list")? {
        if c.get("row").and_then(Value::as_f64) != Some(0.0) {
            continue;
        }
        let xy = |i: usize| -> Option<[f64; 2]> {
            let p = c.get("outline")?.get(i)?;
            Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?])
        };
        let (Some(a), Some(b)) = (xy(0), xy(1)) else {
            continue;
        };
        let col = c.get("column").and_then(Value::as_f64).unwrap_or(0.0) as usize;
        let arc = c.get("arc_length").and_then(Value::as_f64).unwrap_or(0.0);
        let chord = c.get("chord").and_then(Value::as_f64).unwrap_or(0.0);
        row0.push((col, a, b, arc, chord));
    }
    row0.sort_by_key(|r| r.0);
    let mut out: Vec<CurveRun> = Vec::new();
    let mut start = 0.0;
    for (_, a, b, arc, chord) in row0 {
        let d = [b[0] - a[0], b[1] - a[1]];
        let l = d[0].hypot(d[1]);
        if l < 1e-9 || arc < 1e-9 {
            start += arc;
            continue;
        }
        let dir = [d[0] / l, d[1] / l];
        let straight = chord == 0.0;
        // A straight bay that continues the straight run before it joins it.
        if straight {
            if let Some(last) = out.last_mut().filter(|r| {
                r.k == 1.0
                    && (r.dir[0] * dir[0] + r.dir[1] * dir[1]) > 1.0 - 1e-9
                    && (r.start + r.len - start).abs() < 1e-6
            }) {
                last.len += arc;
                start += arc;
                continue;
            }
        }
        out.push(CurveRun {
            start,
            len: arc,
            p0: a,
            dir,
            k: if straight { 1.0 } else { l / arc },
        });
        start += arc;
    }
    Ok(out)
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

/// The start and end in plan of an upright face and the face's polygon in its own plane.
type FaceRun = ([f64; 2], [f64; 2], Vec<[f64; 2]>, f64);

/// A vertical face `[[x, y, z], ...]` as a straight run: the start and end of its lowest
/// horizontal extent in plan, and the polygon in the plane of the face (u along the run from the
/// start, v up from the lowest corner) and the z of the lowest corner, which is the wall's own
/// base where a hosted object stands. A leaning or a horizontal face is refused.
fn face_run(face: &[Value]) -> Result<FaceRun, String> {
    let p: Vec<[f64; 3]> = face
        .iter()
        .filter_map(|q| {
            Some([
                q.get(0)?.as_f64()?,
                q.get(1)?.as_f64()?,
                q.get(2)?.as_f64()?,
            ])
        })
        .collect();
    if p.len() < 3 {
        return Err("a face has at least three corners".into());
    }
    // The normal by Newell's method.
    let mut n = [0.0f64; 3];
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if len < 1e-9 {
        return Err("the face has no area".into());
    }
    if (n[2] / len).abs() > 1e-6 {
        return Err("it is not an upright face (it leans or is horizontal): doors and windows are only supported in upright faces".into());
    }
    // u is horizontal in the plane (as the grid takes it), v is up.
    let un = (n[0] * n[0] + n[1] * n[1]).sqrt();
    let u = [-n[1] / un, n[0] / un];
    let flat: Vec<[f64; 2]> = p
        .iter()
        .map(|q| {
            [
                (q[0] - p[0][0]) * u[0] + (q[1] - p[0][1]) * u[1],
                q[2] - p[0][2],
            ]
        })
        .collect();
    let (u0, u1) = flat
        .iter()
        .fold((f64::MAX, f64::MIN), |m, q| (m.0.min(q[0]), m.1.max(q[0])));
    let v0 = flat.iter().fold(f64::MAX, |m, q| m.min(q[1]));
    let start = [p[0][0] + u[0] * u0, p[0][1] + u[1] * u0];
    let end = [p[0][0] + u[0] * u1, p[0][1] + u[1] * u1];
    let flat = flat.iter().map(|q| [q[0] - u0, q[1] - v0]).collect();
    Ok((start, end, flat, p[0][2] + v0))
}

/// The smallest distances from the corners of `outline` to the sloping edges of the convex
/// polygon `poly` (edges that are neither horizontal nor vertical): to the upper ones (a roof
/// line or a gable) and to the lower ones (a base that rises). A corner outside the polygon
/// counts as a negative distance. None where there is no such edge.
fn sloping_edge_clearance(poly: &[[f64; 2]], outline: &[[f64; 2]]) -> (Option<f64>, Option<f64>) {
    let area: f64 = (0..poly.len())
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    let orient = if area >= 0.0 { 1.0 } else { -1.0 };
    let (mut upper, mut lower): (Option<f64>, Option<f64>) = (None, None);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = (dx * dx + dy * dy).sqrt();
        if l < 1e-9 || dx.abs() < 1e-6 || dy.abs() < 1e-6 {
            continue;
        }
        // The inside is above a lower edge: the polygon runs left to right along it.
        let is_lower = orient * dx > 0.0;
        for q in outline {
            // Distance inside the polygon: positive to the left of the edge for a CCW polygon.
            let d = orient * (dx * (q[1] - a[1]) - dy * (q[0] - a[0])) / l;
            let slot = if is_lower { &mut lower } else { &mut upper };
            *slot = Some(slot.map_or(d, |m: f64| m.min(d)));
        }
    }
    (upper, lower)
}

/// Says on standard error, for every object of a scene, the values and inputs it was given
/// that it does not declare (a misspelt name is ignored, so it must not pass in silence). The
/// curtain walls and objects hosted in them say it themselves with their other warnings.
fn warn_unknown_names(j: &Value) {
    let root = std::path::PathBuf::from(j.get("root").and_then(Value::as_str).unwrap_or("."));
    let lib = opo_engine::Library::new(&root);
    let obj = |v: Option<&Value>| match v {
        Some(Value::Object(m)) => m.clone(),
        _ => Default::default(),
    };
    let hosts: Vec<u64> = j
        .get("objects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|o| o.get("curtain_wall").and_then(Value::as_u64))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    for kind in ["walls", "elements", "objects", "areas"] {
        for (i, spec) in j
            .get(kind)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if (kind == "elements" && hosts.contains(&(i as u64)))
                || (kind == "objects" && spec.get("curtain_wall").is_some())
            {
                continue;
            }
            let Some(folder) = spec.get("folder").and_then(Value::as_str) else {
                continue;
            };
            let Ok(t) = lib.load(&root.join(folder)) else {
                continue;
            };
            for w in t.unknown_names(&obj(spec.get("values")), &obj(spec.get("inputs"))) {
                if seen.insert(w.clone()) {
                    eprintln!("warning: {w}");
                }
            }
        }
    }
}

/// The host values for an object in a wall (proposal 0004) and, when it names a second wall
/// with `wall2` (proposal 0072), for an object at the corner of the two: the values come from
/// [`opo_engine::corner_hosts`] and the second wall's number is returned.
pub fn wall_host(
    walls: &[opo_engine::Evaluated],
    o: &Value,
    wall: usize,
) -> Result<(serde_json::Map<String, Value>, Option<usize>), String> {
    let first = walls
        .get(wall)
        .ok_or_else(|| format!("an object names wall {wall}, which is not in the scene"))?;
    let Some(wall2) = o.get("wall2").and_then(Value::as_u64).map(|w| w as usize) else {
        return Ok((first.provides().map_err(|e| e.to_string())?, None));
    };
    let second = walls
        .get(wall2)
        .ok_or_else(|| format!("an object names wall {wall2}, which is not in the scene"))?;
    if wall2 == wall {
        return Err(
            "a corner object needs two different walls: wall and wall2 are the same".into(),
        );
    }
    let others: Vec<&opo_engine::Evaluated> = walls
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != wall && *i != wall2)
        .map(|(_, w)| w)
        .collect();
    let ch = opo_engine::corner_hosts(first, second, &others).map_err(|e| e.to_string())?;
    Ok((ch.host, Some(wall2)))
}
