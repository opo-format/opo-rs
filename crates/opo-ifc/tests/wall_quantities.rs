//! Wall quantities measured from the solid (proposal 0021): the cases of
//! `joins/wall-quantities.json` and `joins/wall-quantities-densities.json`. Each wall's six quantities are read back from the IFC file the
//! writer makes; `null` in a case means the writer does not write that quantity.

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Hosted, Wall};
use serde_json::{Map, Value, json};

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn object(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// The values of the quantities of one name, in file order.
fn quantity(f: &str, names: &[&str]) -> Vec<f64> {
    names
        .iter()
        .flat_map(|name| {
            let head = format!("('{name}',$,$,");
            f.lines()
                .filter_map(|l| l.split_once(&head))
                .filter_map(|(_, r)| r.split(',').next()?.parse().ok())
                .collect::<Vec<f64>>()
        })
        .collect()
}

#[test]
fn wall_quantities_follow_the_conformance_cases() {
    run_cases("wall-quantities.json");
}

/// Weights by layer with two densities (proposal 0021, test 7): a door takes its share from
/// each layer, a niche from the front only from the front layer.
#[test]
fn wall_weights_with_two_densities_follow_the_conformance_cases() {
    run_cases("wall-quantities-densities.json");
}

/// The cases of one file of the form of `joins/wall-quantities.json`.
fn run_cases(name: &str) {
    let file = spec().join("conformance/joins").join(name);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    let dir = file.parent().unwrap();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let wall_t = lib.load(&dir.join(doc["wall"].as_str().unwrap())).unwrap();
    let opening_t = lib
        .load(&dir.join(doc["opening"].as_str().unwrap()))
        .unwrap();
    let ctx = Context::default();
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let mut values = object(&doc["values"]);
        values.extend(object(&case["values"]));
        let walls: Vec<_> = case["walls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| {
                wall_t
                    .evaluate_in(
                        &lib,
                        &values,
                        &object(&json!({"path": w["path"]})),
                        None,
                        &ctx,
                    )
                    .unwrap_or_else(|e| panic!("{id}: {e}"))
            })
            .collect();
        let openings: Vec<_> = case["openings"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|o| {
                let mut v = object(&json!({
                    "width": o["width"], "height": o["height"], "sill_height": o["sill"]
                }));
                if o.get("recess_depth").is_some() {
                    v.insert("predefined_type".into(), json!("RECESS"));
                    v.insert("recess_depth".into(), o["recess_depth"].clone());
                    v.insert("recess_side".into(), o["recess_side"].clone());
                }
                let host = &walls[o["wall"].as_u64().unwrap() as usize];
                let ev = opening_t
                    .evaluate_in(&lib, &v, &Map::new(), Some(&host.provides().unwrap()), &ctx)
                    .unwrap_or_else(|e| panic!("{id}: {e}"));
                (
                    ev,
                    o["wall"].as_u64().unwrap() as usize,
                    o["at"].as_f64().unwrap(),
                )
            })
            .collect();
        let wall_refs: Vec<_> = walls.iter().map(Wall::new).collect();
        let hosted: Vec<_> = openings
            .iter()
            .map(|(ev, _, at)| Hosted::new(Placement::new(ev, 0, *at)))
            .collect();
        let f = opo_ifc::write_all(&wall_refs, &hosted, &[], &opo_ifc::Options::default())
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        for (i, want) in case["expected"]["walls"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            for (name, want) in want.as_object().unwrap() {
                let spelled = [name.as_str(), &name.replace("Footprint", "FootPrint")];
                let got = quantity(&f, &spelled);
                let got = got.get(i).copied();
                match (want.as_f64(), got) {
                    (Some(w), Some(g)) => assert!(
                        (g - w).abs() <= tol * w.abs().max(1.0),
                        "{id}: wall {i} {name}: want {w}, got {g}"
                    ),
                    (None, None) => {}
                    (w, g) => panic!("{id}: wall {i} {name}: want {w:?}, got {g:?}"),
                }
            }
        }
    }
}
