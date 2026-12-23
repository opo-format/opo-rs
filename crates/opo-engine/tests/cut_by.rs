//! Roofs that cut each other by name (proposal 0062). Needs the built library: set
//! `OPO_LIBRARY_BUILD` to its `build` folder; without it the tests do nothing.

use std::path::PathBuf;

use opo_engine::{Context, CutItem, Library, evaluate_cut_items};
use serde_json::{Map, Value, json};

fn build() -> Option<PathBuf> {
    std::env::var_os("OPO_LIBRARY_BUILD").map(PathBuf::from)
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn roof_values() -> Map<String, Value> {
    map(json!({"form": "gable", "slope_mode": "angle", "slope": 30.0}))
}

#[test]
fn a_roof_named_as_cutter_ends_under_the_other_exactly_as_with_its_numbers() {
    let Some(build) = build() else { return };
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    let ctx = Context::default();
    let high = map(json!({"boundary": [[0, 0], [10, 0], [10, 6], [0, 6]]}));
    let low = map(json!({"boundary": [[6, 0], [16, 0], [16, 6], [6, 6]]}));
    // The high roof stands 3 m higher (its own z is above the low one's).
    let item = |inputs: Map<String, Value>, cut_by: Vec<usize>, z: f64| CutItem {
        object: &roof,
        values: roof_values(),
        inputs,
        cut_by,
        context: {
            let mut c = ctx;
            c.level_elevation = z;
            c
        },
        z,
    };
    // By name, the cutter listed second: it is still evaluated first.
    let named = evaluate_cut_items(
        &lib,
        &[
            item(low.clone(), vec![1], 0.0),
            item(high.clone(), vec![], 3.0),
        ],
    )
    .unwrap();
    // With the numbers pasted in.
    let top = named[1].value("top_surface").unwrap();
    let top = top
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            Value::Array(
                s.as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .map(|(i, n)| json!(n.as_f64().unwrap() + if i % 3 == 2 { 3.0 } else { 0.0 }))
                    .collect(),
            )
        })
        .collect();
    let mut pasted_in = low.clone();
    pasted_in.insert("cut_by".into(), Value::Array(top));
    let pasted = roof
        .evaluate_in(&lib, &roof_values(), &pasted_in, None, &ctx)
        .unwrap();
    // The plan area each slope loses under the other roof.
    let cut =
        |e: &opo_engine::Evaluated<'_>| e.value("sum(trim_removed)").unwrap().as_f64().unwrap();
    assert!(cut(&named[0]) > 1.0, "{}", cut(&named[0]));
    assert!((cut(&named[0]) - cut(&pasted)).abs() < 1e-9);
    assert!(named[0].warnings().is_empty());
}

#[test]
fn numbers_and_names_together_warn_and_the_names_win() {
    let Some(build) = build() else { return };
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    let mut low = map(json!({"boundary": [[6, 0], [16, 0], [16, 6], [6, 6]]}));
    low.insert("cut_by".into(), json!([[0, 0, 9, 1, 0, 9, 1, 1, 9]]));
    let items = [
        CutItem {
            object: &roof,
            values: roof_values(),
            inputs: low,
            cut_by: vec![1],
            context: Context::default(),
            z: 0.0,
        },
        CutItem {
            object: &roof,
            values: roof_values(),
            inputs: map(json!({"boundary": [[0, 0], [10, 0], [10, 6], [0, 6]]})),
            cut_by: vec![],
            context: Context::default(),
            z: 0.0,
        },
    ];
    let r = evaluate_cut_items(&lib, &items).unwrap();
    assert!(r[0].warnings().iter().any(|w| w.contains("names win")));
}

#[test]
fn a_missing_cutter_warns_and_the_roof_is_drawn_uncut_and_a_cycle_is_an_error() {
    let Some(build) = build() else { return };
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    let item = |cut_by: Vec<usize>| CutItem {
        object: &roof,
        values: roof_values(),
        inputs: map(json!({"boundary": [[0, 0], [10, 0], [10, 6], [0, 6]]})),
        cut_by,
        context: Context::default(),
        z: 0.0,
    };
    let r = evaluate_cut_items(&lib, &[item(vec![7])]).unwrap();
    assert!(r[0].warnings().iter().any(|w| w.contains("does not exist")));
    let e = evaluate_cut_items(&lib, &[item(vec![1]), item(vec![0])]).unwrap_err();
    assert!(e.0.contains("cut each other"), "{e}");
}
