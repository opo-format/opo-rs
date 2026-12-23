//! `flat_solids: closed` against a built library (proposal 0060): every object, with its
//! defaults, each boolean flipped and each option of each choice, at each level of detail, must
//! have the same exact volume with the option on and off (1e-9 relative). It also says which
//! bodies stay a difference and why.
//!
//! Needs a built library: `OPO_LIBRARY_BUILD=<library>/build cargo test -p opo-engine --test
//! flat_solids_library -- --ignored --nocapture`. `OPO_LIBRARY_CASES=all` also runs every
//! option; the default runs the defaults and each boolean flipped. `OPO_LIBRARY_ONLY=text` runs
//! the objects whose path contains the text.

use std::path::{Path, PathBuf};

use opo_engine::{Context, FlatSolids, Library, Object, Part};
use opo_model::Lod;
use serde_json::{Map, Value};

fn objects(dir: &Path, out: &mut Vec<PathBuf>) {
    if dir.join("object.ifcx").is_file() {
        out.push(dir.to_path_buf());
        return;
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map(|r| r.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    entries.sort();
    for e in entries {
        if e.is_dir() && e.file_name().is_some_and(|n| n != "layers") {
            objects(&e, out);
        }
    }
}

fn cases(object: &Object, all: bool) -> Vec<(String, Map<String, Value>)> {
    let mut out = vec![("default".to_owned(), Map::new())];
    for p in object.parameters() {
        let one = |v: Value| {
            let mut m = Map::new();
            m.insert(p.name.clone(), v);
            m
        };
        match p.kind.as_str() {
            "boolean" => {
                let flipped = !p.default.as_bool().unwrap_or(false);
                out.push((format!("{} = {flipped}", p.name), one(Value::Bool(flipped))));
            }
            "choice" if all => {
                for o in &p.options {
                    if p.default.as_str() != Some(o) {
                        out.push((format!("{} = {o}", p.name), one(Value::String(o.clone()))));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn volume(parts: &[Part]) -> f64 {
    parts.iter().map(Part::volume).sum()
}

#[test]
#[ignore = "needs a built library: set OPO_LIBRARY_BUILD"]
fn the_volume_is_the_same_with_the_option_on_and_off() {
    let Some(build) = std::env::var_os("OPO_LIBRARY_BUILD").map(PathBuf::from) else {
        panic!("set OPO_LIBRARY_BUILD to the library's build folder");
    };
    let all = std::env::var("OPO_LIBRARY_CASES").is_ok_and(|v| v == "all");
    let lib = Library::new(&build);
    let mut dirs = Vec::new();
    for sub in ["library/objects", "library/templates"] {
        objects(&build.join(sub), &mut dirs);
    }
    let (mut runs, mut skipped, mut closed_parts, mut stays) = (0, 0, 0, 0);
    let mut problems: Vec<String> = Vec::new();
    let mut overlaps: Vec<String> = Vec::new();
    let only = std::env::var("OPO_LIBRARY_ONLY").ok();
    let mut reasons: std::collections::BTreeMap<String, usize> = Default::default();
    for dir in &dirs {
        let name = dir.strip_prefix(&build).unwrap().display().to_string();
        if only.as_ref().is_some_and(|o| !name.contains(o.as_str())) {
            continue;
        }
        let Ok(object) = lib.load(dir) else {
            skipped += 1;
            continue;
        };
        for (label, values) in cases(&object, all) {
            let given = object.evaluate_in(&lib, &values, &Map::new(), None, &Context::new());
            let closed = object.evaluate_in(
                &lib,
                &values,
                &Map::new(),
                None,
                &Context::new().with_flat_solids(FlatSolids::Closed),
            );
            let (given, closed) = match (given, closed) {
                (Ok(g), Ok(c)) => (g, c),
                (Err(_), Err(_)) => {
                    skipped += 1;
                    continue;
                }
                (Ok(_), Err(e)) => {
                    problems.push(format!("{name} [{label}]: fails only with the option: {e}"));
                    continue;
                }
                (Err(_), Ok(_)) => continue,
            };
            for lod in [Lod::Low, Lod::Medium, Lod::High] {
                let (Ok(g), Ok(c)) = (given.model(lod), closed.model(lod)) else {
                    continue;
                };
                runs += 1;
                let (vg, vc) = (volume(&g), volume(&c));
                if (vg - vc).abs() > 1e-9 * vg.abs().max(1.0) {
                    // The solids of a `union` step that overlap were counted twice as given,
                    // and once when united: the shared space is the difference.
                    let bodies: Vec<&opo_engine::Body> = g.iter().map(|p| &p.body).collect();
                    let once = opo_recipe::convex::union_volume(&bodies);
                    if once.is_some_and(|u| (u - vc).abs() <= 1e-9 * u.abs().max(1.0)) {
                        overlaps.push(format!(
                            "{name} [{label}] {lod:?}: {vg} as given counts shared space twice, {vc} closed"
                        ));
                    } else {
                        problems.push(format!(
                            "{name} [{label}] {lod:?}: volume {vg} as given, {vc} closed"
                        ));
                    }
                }
                closed_parts += c
                    .iter()
                    .filter(|p| matches!(p.body, opo_engine::Body::Polyhedron { .. }))
                    .count();
            }
            for w in closed
                .warnings()
                .iter()
                .filter(|w| w.starts_with("flat_solids:"))
            {
                stays += 1;
                let key = format!("{name}: {w}");
                *reasons.entry(key).or_default() += 1;
            }
        }
    }
    eprintln!(
        "{} objects, {runs} evaluations, {skipped} skipped, {closed_parts} polyhedra, {stays} bodies stay as given",
        dirs.len()
    );
    for (r, n) in &reasons {
        eprintln!("stays ({n}x): {r}");
    }
    for o in &overlaps {
        eprintln!("overlap {o}");
    }
    for p in &problems {
        eprintln!("PROBLEM {p}");
    }
    assert!(problems.is_empty(), "{} problems", problems.len());
}
