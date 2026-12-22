//! `opo fingerprint` and `opo changes`: tell which objects of a library changed between two
//! builds (a library pull request, or a new engine), in 3D and in plan, and by how much.
//!
//! `fingerprint` measures every object at its defaults and at each option alone (the same
//! variants as `opo audit`), at the medium level of detail: the volume and box of the model,
//! the volume of each part, the box and the line length of the plan. It is quick (no overlap
//! measuring) and writes one JSON file. `changes` compares two such files, so that the "before"
//! can come from another engine or another library commit than the "after".

use std::collections::BTreeMap;
use std::path::Path;

use opo_engine::Library;
use opo_model::Lod;
use serde_json::{Value, json};

use crate::audit::{bounds, curve_points, name, plan_box, variants};

/// Differences smaller than this are rounding: 0.5 mm in a box or length, and 1 cm³ of volume.
const LENGTH: f64 = 5e-4;
const VOLUME: f64 = 1e-6;

/// Write the fingerprint of every built object (or of `only`) as JSON.
pub fn fingerprint(root: &Path, only: &[String]) -> Result<Value, String> {
    let built = root.join("library/objects");
    let mut ids: Vec<String> = std::fs::read_dir(&built)
        .map_err(|e| format!("{}: {e}", built.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|i| only.is_empty() || only.contains(i))
        .collect();
    ids.sort();
    // Objects are measured on several threads, each with its own library.
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: Vec<Vec<(String, Value)>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let lib = Library::new(root);
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let Some(id) = ids.get(i) else { break };
                        mine.push((id.clone(), one_object(&lib, &built, id)));
                    }
                    mine
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let objects: BTreeMap<String, Value> = done.into_iter().flatten().collect();
    Ok(json!({ "objects": objects }))
}

/// The fingerprint of one object: one entry per variant.
fn one_object(lib: &Library, built: &Path, id: &str) -> Value {
    let obj = match lib.load(&built.join(id)) {
        Ok(o) => o,
        Err(e) => return json!({ "error": e.to_string() }),
    };
    let mut vs = BTreeMap::new();
    for (variant, values) in variants(&obj) {
        let ev = match obj.evaluate(lib, &values, &serde_json::Map::new(), None) {
            Ok(e) => e,
            Err(e) => {
                vs.insert(variant, json!({ "error": e.to_string() }));
                continue;
            }
        };
        let mut entry = serde_json::Map::new();
        match ev.model(Lod::Medium) {
            Ok(parts) => {
                let mut by_part: BTreeMap<String, f64> = BTreeMap::new();
                let mut lo = [f64::MAX; 3];
                let mut hi = [f64::MIN; 3];
                let mut boxed = false;
                for p in &parts {
                    *by_part.entry(name(p)).or_default() += p.body.volume();
                    if let Some((l, h)) = bounds(&p.body) {
                        boxed = true;
                        for i in 0..3 {
                            lo[i] = lo[i].min(l[i]);
                            hi[i] = hi[i].max(h[i]);
                        }
                    }
                }
                entry.insert("volume".into(), json!(by_part.values().sum::<f64>()));
                entry.insert("parts".into(), json!(by_part));
                if boxed {
                    entry.insert("box".into(), json!([lo, hi]));
                }
            }
            Err(e) => {
                entry.insert("model_error".into(), json!(e.to_string()));
            }
        }
        if let Some(b) = plan_box(&ev, Lod::Medium) {
            entry.insert("plan_box".into(), json!(b));
        }
        if let Ok(items) = ev.plan_symbols(Lod::Medium) {
            let mut len = 0.0;
            for item in &items {
                for c in &item.curves {
                    len += curve_points(c)
                        .windows(2)
                        .map(|w| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt())
                        .sum::<f64>();
                }
            }
            entry.insert("plan_length".into(), json!(len));
        }
        vs.insert(variant, Value::Object(entry));
    }
    json!(vs)
}

fn nums(v: &Value) -> Vec<f64> {
    match v {
        Value::Array(a) => a.iter().flat_map(nums).collect(),
        Value::Number(n) => n.as_f64().into_iter().collect(),
        _ => Vec::new(),
    }
}

/// How far apart two numbers lists are: the largest difference.
fn spread(a: &Value, b: &Value) -> f64 {
    let (x, y) = (nums(a), nums(b));
    if x.len() != y.len() {
        return f64::INFINITY;
    }
    x.iter()
        .zip(&y)
        .fold(0.0, |m, (p, q)| f64::max(m, (p - q).abs()))
}

/// What differs between two variants of one object, in words; empty when they are the same.
fn differences(a: &Value, b: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if a.get("error") != b.get("error") || a.get("model_error") != b.get("model_error") {
        out.push("an error appeared or went".into());
        return out;
    }
    let (va, vb) = (
        a["volume"].as_f64().unwrap_or(0.0),
        b["volume"].as_f64().unwrap_or(0.0),
    );
    if (va - vb).abs() > VOLUME {
        let pct = if va.abs() > 1e-12 {
            format!("{:+.1} %", (vb - va) / va * 100.0)
        } else {
            "new volume".into()
        };
        out.push(format!("3D volume {va:.4} to {vb:.4} m3 ({pct})"));
    }
    let (pa, pb) = (
        a["parts"].as_object().cloned().unwrap_or_default(),
        b["parts"].as_object().cloned().unwrap_or_default(),
    );
    for k in pa
        .keys()
        .chain(pb.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        match (
            pa.get(k).and_then(Value::as_f64),
            pb.get(k).and_then(Value::as_f64),
        ) {
            (Some(_), None) => out.push(format!("part {k} removed")),
            (None, Some(_)) => out.push(format!("part {k} added")),
            (Some(x), Some(y)) if (x - y).abs() > VOLUME && (va - vb).abs() <= VOLUME => {
                out.push(format!("part {k} {x:.5} to {y:.5} m3"))
            }
            _ => {}
        }
    }
    if let (Some(x), Some(y)) = (a.get("box"), b.get("box")) {
        let d = spread(x, y);
        if d > LENGTH {
            out.push(format!(
                "3D box moved or resized by up to {:.1} mm",
                d * 1000.0
            ));
        }
    } else if a.get("box").is_some() != b.get("box").is_some() {
        out.push("3D box appeared or went".into());
    }
    match (a.get("plan_box"), b.get("plan_box")) {
        (Some(x), Some(y)) => {
            let d = spread(x, y);
            if d > LENGTH {
                out.push(format!(
                    "plan box moved or resized by up to {:.1} mm",
                    d * 1000.0
                ));
            }
        }
        (None, None) => {}
        _ => out.push("plan appeared or went".into()),
    }
    let (la, lb) = (
        a["plan_length"].as_f64().unwrap_or(0.0),
        b["plan_length"].as_f64().unwrap_or(0.0),
    );
    if (la - lb).abs() > LENGTH {
        out.push(format!("plan lines {la:.3} to {lb:.3} m"));
    }
    out
}

/// Compare two fingerprints; the report is Markdown. Returns the report and the number of
/// existing objects that changed.
pub fn compare(before: &Value, after: &Value) -> (String, usize) {
    let empty = serde_json::Map::new();
    let (ob, oa) = (
        before["objects"].as_object().unwrap_or(&empty),
        after["objects"].as_object().unwrap_or(&empty),
    );
    let mut changed = Vec::new();
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    for (id, vb) in ob {
        let Some(va) = oa.get(id) else {
            removed.push(id.clone());
            continue;
        };
        let (vb, va) = (
            vb.as_object().unwrap_or(&empty),
            va.as_object().unwrap_or(&empty),
        );
        let mut lines: Vec<(String, String)> = Vec::new();
        for (variant, b) in vb {
            match va.get(variant) {
                None => lines.push((variant.clone(), "variant removed".into())),
                Some(a) => {
                    let d = differences(b, a);
                    if !d.is_empty() {
                        lines.push((variant.clone(), d.join("; ")));
                    }
                }
            }
        }
        if lines.is_empty() {
            continue;
        }
        let total = vb.len();
        changed.push((id.clone(), lines, total));
    }
    for id in oa.keys() {
        if !ob.contains_key(id) {
            added.push(id.clone());
        }
    }
    let mut md = String::new();
    if changed.is_empty() {
        md.push_str("No existing object changes, at its defaults or at any single option, in 3D or in plan.\n");
    } else {
        md.push_str(&format!(
            "**{} existing object(s) change** (at defaults and at each option alone, medium detail):\n\n",
            changed.len()
        ));
        md.push_str("| Object | Variants changed | What changes (first) |\n|---|---|---|\n");
        for (id, lines, total) in &changed {
            let first = lines
                .iter()
                .find(|(v, _)| v == "default")
                .or_else(|| lines.first())
                .unwrap();
            md.push_str(&format!(
                "| {id} | {} of {total} | {}: {} |\n",
                lines.len(),
                first.0,
                first.1
            ));
        }
        md.push_str("\n<details><summary>Every changed variant</summary>\n\n");
        for (id, lines, _) in &changed {
            md.push_str(&format!("**{id}**\n\n"));
            for (v, d) in lines.iter().take(30) {
                md.push_str(&format!("- {v}: {d}\n"));
            }
            if lines.len() > 30 {
                md.push_str(&format!("- … and {} more\n", lines.len() - 30));
            }
            md.push('\n');
        }
        md.push_str("</details>\n");
    }
    if !added.is_empty() {
        md.push_str(&format!(
            "\nNew objects (not changes): {}\n",
            added.join(", ")
        ));
    }
    if !removed.is_empty() {
        md.push_str(&format!("\nRemoved objects: {}\n", removed.join(", ")));
    }
    (md, changed.len() + removed.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_fingerprints_report_nothing() {
        let f = json!({"objects": {"a": {"default": {"volume": 1.0, "plan_length": 2.0,
            "box": [[0,0,0],[1,1,1]], "parts": {"x/y": 1.0}}}}});
        let (md, n) = compare(&f, &f);
        assert_eq!(n, 0);
        assert!(md.starts_with("No existing object changes"));
    }

    #[test]
    fn a_bigger_part_is_reported_with_its_size() {
        let a = json!({"objects": {"a": {"default": {"volume": 1.0, "parts": {"x/y": 1.0}}}}});
        let b = json!({"objects": {"a": {"default": {"volume": 1.1, "parts": {"x/y": 1.1}}}}});
        let (md, n) = compare(&a, &b);
        assert_eq!(n, 1);
        assert!(md.contains("+10.0 %"), "{md}");
    }

    #[test]
    fn new_objects_are_not_changes() {
        let a = json!({"objects": {}});
        let b = json!({"objects": {"n": {"default": {"volume": 1.0}}}});
        let (md, n) = compare(&a, &b);
        assert_eq!(n, 0);
        assert!(md.contains("New objects"));
    }

    #[test]
    fn rounding_is_not_a_change() {
        let a = json!({"objects": {"a": {"default": {"volume": 1.0, "box": [[0,0,0],[1,1,1]]}}}});
        let b = json!({"objects": {"a": {"default": {"volume": 1.0000001, "box": [[0,0,0],[1.0001,1,1]]}}}});
        assert_eq!(compare(&a, &b).1, 0);
    }
}
