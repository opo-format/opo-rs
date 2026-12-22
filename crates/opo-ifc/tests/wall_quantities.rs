//! Wall quantities measured from the solid (proposal 0021): the conformance cases of
//! `joins/wall-quantities.json`, written by the IFC writer.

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

/// The quantity sets of each wall, in file order: for each wall, its quantities by name.
fn wall_quantities(f: &str) -> Vec<Map<String, Value>> {
    let line = |id: &str| -> Option<&str> {
        f.lines()
            .find(|l| l.starts_with(&format!("{id}=")))
            .map(|l| &l[id.len() + 1..])
    };
    let refs = |s: &str| -> Vec<String> {
        s.split([',', '(', ')'])
            .filter(|p| p.starts_with('#'))
            .map(str::to_string)
            .collect()
    };
    // Each wall's element quantity sets, through the relations that define it.
    let walls: Vec<&str> = f
        .lines()
        .filter(|l| l.contains("=IFCWALL("))
        .filter_map(|l| l.split('=').next())
        .collect();
    walls
        .iter()
        .map(|w| {
            let mut out = Map::new();
            for rel in f
                .lines()
                .filter(|l| l.contains("=IFCRELDEFINESBYPROPERTIES("))
            {
                let r = refs(rel);
                let Some((set, related)) = r.split_last() else {
                    continue;
                };
                if !related.iter().any(|x| x == w) {
                    continue;
                }
                let Some(body) = line(set) else { continue };
                if !body.starts_with("IFCELEMENTQUANTITY(") {
                    continue;
                }
                for q in refs(body) {
                    let Some(q) = line(&q) else { continue };
                    let Some((_, rest)) = q.split_once("('") else {
                        continue;
                    };
                    let Some((name, rest)) = rest.split_once('\'') else {
                        continue;
                    };
                    let value = rest
                        .trim_start_matches(",$,$,")
                        .split(',')
                        .next()
                        .and_then(|v| v.parse::<f64>().ok());
                    if let Some(v) = value {
                        out.insert(name.to_string(), json!(v));
                    }
                }
            }
            out
        })
        .collect()
}

/// Run the cases of one file of the form of `joins/wall-quantities.json`: walls of the file's
/// `wall` fixture with its `values` (a case's `values` on top) along each wall's `path`,
/// openings of its `opening` fixture placed `at` the distance of their centre (a
/// `recess_depth` makes a niche), and for each wall the quantities expected (`null`: not
/// written).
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
                let mut v = values.clone();
                v.extend(object(&w["values"]));
                wall_t
                    .evaluate_in(&lib, &v, &object(&json!({"path": w["path"]})), None, &ctx)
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
                }
                for k in ["predefined_type", "recess_depth", "recess_side"] {
                    if let Some(x) = o.get(k) {
                        v.insert(k.into(), x.clone());
                    }
                }
                let w = o["wall"].as_u64().unwrap() as usize;
                let ev = opening_t
                    .evaluate_in(
                        &lib,
                        &v,
                        &Map::new(),
                        Some(&walls[w].provides().unwrap()),
                        &ctx,
                    )
                    .unwrap_or_else(|e| panic!("{id}: {e}"));
                (ev, w, o["at"].as_f64().unwrap())
            })
            .collect();
        let ws: Vec<_> = walls.iter().map(Wall::new).collect();
        let hosted: Vec<_> = openings
            .iter()
            .map(|(ev, w, at)| Hosted::new(Placement::new(ev, *w, *at)))
            .collect();
        let f = opo_ifc::write_all(&ws, &hosted, &[], &opo_ifc::Options::default())
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        let got = wall_quantities(&f);
        let want = case["expected"]["walls"].as_array().unwrap();
        assert_eq!(got.len(), want.len(), "{id}: walls");
        for (w, (have, want)) in got.iter().zip(want).enumerate() {
            for (name, want) in want.as_object().unwrap() {
                let have = have.get(name).and_then(Value::as_f64);
                match want.as_f64() {
                    None => assert!(have.is_none(), "{id}: wall {w}: {name} {have:?}"),
                    Some(x) => {
                        let have = have.unwrap_or_else(|| panic!("{id}: wall {w}: no {name}"));
                        assert!(
                            (have - x).abs() <= tol * x.abs().max(1.0),
                            "{id}: wall {w}: {name} {have}, want {x}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn wall_quantities_follow_the_conformance_cases() {
    run_cases("wall-quantities.json");
}

/// The quantities of the one wall of a file.
fn only_wall(f: &str) -> Map<String, Value> {
    let mut all = wall_quantities(f);
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn top_line_wall(values: Value, inputs: Value) -> String {
    let fixtures = spec().join("conformance/fixtures");
    let lib = Library::new(&fixtures);
    let wall = lib
        .load(&fixtures.join("examples/walls/top-line-wall"))
        .unwrap();
    let options = opo_ifc::Options::default();
    let w = wall
        .evaluate_in(
            &lib,
            &object(&values),
            &object(&inputs),
            None,
            &options.context,
        )
        .unwrap();
    opo_ifc::write(&[&w], &[], &options).unwrap()
}

#[test]
fn side_areas_follow_top_and_bottom_lines() {
    // The gable of proposal 0019: 3 m at the ends, 4.5 m in the middle, 6 m long.
    let q = only_wall(&top_line_wall(
        json!({}),
        json!({"path": [[0, 0], [6, 0]], "top_line": [[0, 3], [3, 4.5], [6, 3]]}),
    ));
    assert!(
        (q["GrossSideArea"].as_f64().unwrap() - 22.5).abs() < 1e-9,
        "{q:?}"
    );
    assert!(
        (q["NetSideArea"].as_f64().unwrap() - 22.5).abs() < 1e-9,
        "{q:?}"
    );
    // The same on a ramp from 0 to 1 m: 22.5 - 3 m2.
    let q = only_wall(&top_line_wall(
        json!({}),
        json!({"path": [[0, 0], [6, 0]], "top_line": [[0, 3], [3, 4.5], [6, 3]],
               "bottom_line": [[0, 0], [6, 1]]}),
    ));
    assert!(
        (q["GrossSideArea"].as_f64().unwrap() - 19.5).abs() < 1e-9,
        "{q:?}"
    );
    // The fixture spells the footprint areas as older templates did (`FootPrint`).
    let foot = q["GrossFootPrintArea"].as_f64().unwrap();
    assert!((foot - 6.0 * 0.23).abs() < 1e-9, "{q:?}");
}

#[test]
fn openings_above_each_other_and_what_is_left_out() {
    // Under a top face sloped across the wall the middle surface is not yet measured: no side
    // areas, rather than an approximation (proposal 0021, §4).
    let q = only_wall(&top_line_wall(
        json!({"layers": [{"material": "concrete_block", "thickness": 0.2,
                           "function": "structure", "core": true}],
               "top_mode": "unconnected", "unconnected_height": 4, "top_face_on": true,
               "top_face_height": 3, "top_face_slope_across": 30}),
        json!({"path": [[0, 0], [5, 0]], "top_line": []}),
    ));
    assert!(
        !q.contains_key("GrossSideArea") && !q.contains_key("NetSideArea"),
        "{q:?}"
    );
    assert!(q.contains_key("GrossFootPrintArea"), "{q:?}");

    // Two openings one above the other, 1.5 m high each, take the whole height together: the
    // plan loses 1 x 0.2 m2, the middle surface 2 x 1.5 m2.
    let fixtures = spec().join("conformance/fixtures");
    let lib = Library::new(&fixtures);
    let ctx = Context::default();
    let wall_t = lib
        .load(&fixtures.join("library/templates/IfcWall"))
        .unwrap();
    let opening_t = lib
        .load(&fixtures.join("library/templates/IfcOpeningElement"))
        .unwrap();
    let values = object(&json!({
        "layers": [{"material": "reinforced_concrete", "thickness": 0.2}],
        "top_mode": "unconnected", "unconnected_height": 3.0
    }));
    let wall = wall_t
        .evaluate_in(
            &lib,
            &values,
            &object(&json!({"path": [[0, 0], [5, 0]]})),
            None,
            &ctx,
        )
        .unwrap();
    let low = opening_t
        .evaluate_in(
            &lib,
            &object(&json!({"width": 1.0, "height": 1.5, "sill_height": 0.0})),
            &Map::new(),
            Some(&wall.provides().unwrap()),
            &ctx,
        )
        .unwrap();
    let high = opening_t
        .evaluate_in(
            &lib,
            &object(&json!({"width": 1.0, "height": 1.5, "sill_height": 1.5})),
            &Map::new(),
            Some(&wall.provides().unwrap()),
            &ctx,
        )
        .unwrap();
    let hosted = [
        Hosted::new(Placement::new(&low, 0, 2.5)),
        Hosted::new(Placement::new(&high, 0, 2.5)),
    ];
    let f = opo_ifc::write_all(
        &[Wall::new(&wall)],
        &hosted,
        &[],
        &opo_ifc::Options::default(),
    )
    .unwrap();
    let q = only_wall(&f);
    assert!(
        (q["NetFootprintArea"].as_f64().unwrap() - 0.8).abs() < 1e-9,
        "{q:?}"
    );
    assert!(
        (q["NetSideArea"].as_f64().unwrap() - 12.0).abs() < 1e-9,
        "{q:?}"
    );
}
