//! Supports cut at openings (proposals 0030 and 0029): each support has `runs`, the parts of it
//! that are not open. A wall of 6 m, 3.3 m high; the values are worked out by hand.

use std::path::PathBuf;

use opo_feel::Value;
use opo_ifcx::{compose, load_object_dir};
use opo_model::TypeDefinition;
use opo_recipe::{Input, NoNesting, run};
use serde_json::json;

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn object() -> TypeDefinition {
    let dir = spec_dir().join("conformance/fixtures/library/templates/IfcOpeningElement");
    let obj = load_object_dir(&dir).unwrap();
    let c = compose(std::slice::from_ref(&obj.base)).unwrap();
    let mut attrs = c.node(c.type_node().unwrap()).unwrap().attributes.clone();
    attrs.insert(
        "opo::slots".into(),
        json!([
            {"name": "surface", "type": "surface", "default": {"baseline": [[0, 0], [6, 0]], "base": 0, "top": 3.3}},
            {"name": "support_rules", "type": "supports", "default": []},
            {"name": "openings", "type": "holes", "default": []}
        ]),
    );
    attrs.insert(
        "opo::recipe".into(),
        json!([{"id": "g", "op": "grid", "args": {
            "surface": "surface",
            "u": "{pattern: [{size: 1.5, flexible: true}], distribution: \"best_division\"}",
            "v": "{pattern: [{size: 3.3, flexible: true}], distribution: \"best_division\"}",
            "supports": "support_rules",
            "holes": "openings"
        }}]),
    );
    TypeDefinition::from_attributes(&attrs).unwrap()
}

fn grid(rules: serde_json::Value, holes: serde_json::Value) -> Value {
    let mut input = Input::default();
    input.inputs.insert("support_rules".into(), rules);
    input.inputs.insert("openings".into(), holes);
    run(&object(), &input, &NoNesting).unwrap().geometry["g"].clone()
}

fn upright() -> serde_json::Value {
    json!({"direction": "upright", "layout": {"pattern": [{"size": 1.2}], "distribution": "max_spacing"}})
}

fn rect(u0: f64, u1: f64, v0: f64, v1: f64) -> serde_json::Value {
    json!({"outline": [[u0, v0], [u1, v0], [u1, v1], [u0, v1]]})
}

fn field<'a>(v: &'a Value, k: &str) -> &'a Value {
    match v {
        Value::Context(c) => &c[k],
        _ => panic!("not a context"),
    }
}

fn list<'a>(v: &'a Value, k: &str) -> &'a Vec<Value> {
    match field(v, k) {
        Value::List(l) => l,
        _ => panic!("{k}"),
    }
}

/// `[from, to]` of every run of support `i`.
fn spans(g: &Value, i: usize) -> Vec<[f64; 2]> {
    list(&list(g, "supports")[i], "runs")
        .iter()
        .map(|r| {
            [
                field(r, "from").as_number().unwrap(),
                field(r, "to").as_number().unwrap(),
            ]
        })
        .collect()
}

fn near(a: &[[f64; 2]], b: &[[f64; 2]]) {
    assert_eq!(a.len(), b.len(), "{a:?} vs {b:?}");
    for (x, y) in a.iter().zip(b) {
        assert!(
            (x[0] - y[0]).abs() < 1e-9 && (x[1] - y[1]).abs() < 1e-9,
            "{a:?} vs {b:?}"
        );
    }
}

#[test]
fn without_holes_every_support_has_one_whole_run() {
    let g = grid(json!([upright()]), json!([]));
    for i in 0..4 {
        near(&spans(&g, i), &[[0.0, 3.3]]);
    }
}

#[test]
fn a_door_cuts_the_upright_it_stands_under() {
    let g = grid(json!([upright()]), json!([rect(2.0, 3.0, 0.0, 2.1)]));
    near(&spans(&g, 1), &[[2.1, 3.3]]);
    near(&spans(&g, 0), &[[0.0, 3.3]]);
    let run = &list(&list(&g, "supports")[1], "runs")[0];
    assert!((field(run, "length").as_number().unwrap() - 1.2).abs() < 1e-9);
    // The support itself does not change.
    assert!(
        (field(&list(&g, "supports")[1], "length")
            .as_number()
            .unwrap()
            - 3.3)
            .abs()
            < 1e-9
    );
}

#[test]
fn a_hole_all_the_way_up_leaves_no_run_and_keeps_the_support() {
    let g = grid(json!([upright()]), json!([rect(2.0, 3.0, -0.5, 3.8)]));
    assert_eq!(list(&g, "supports").len(), 4);
    assert!(spans(&g, 1).is_empty());
}

#[test]
fn a_hole_in_the_middle_splits_the_support() {
    let g = grid(json!([upright()]), json!([rect(2.2, 2.6, 1.0, 2.0)]));
    near(&spans(&g, 1), &[[0.0, 1.0], [2.0, 3.3]]);
}

#[test]
fn a_support_on_the_edge_of_a_hole_is_kept() {
    let g = grid(json!([upright()]), json!([rect(2.4, 3.0, 0.0, 2.1)]));
    near(&spans(&g, 1), &[[0.0, 3.3]]);
}

#[test]
fn a_level_member_is_cut_along_the_baseline() {
    let rule = json!({"direction": "level", "layout": {"pattern": [{"size": 3}], "distribution": "count"}});
    let g = grid(json!([rule]), json!([rect(2.0, 3.0, 0.0, 2.1)]));
    near(&spans(&g, 0), &[[0.0, 2.0], [3.0, 6.0]]);
    near(&spans(&g, 1), &[[0.0, 6.0]]);
}

#[test]
fn the_cut_does_not_depend_on_the_offset_across() {
    let mut rule = upright();
    rule["offset_across"] = json!(0.12);
    let g = grid(json!([rule]), json!([rect(2.0, 3.0, 0.0, 2.1)]));
    near(&spans(&g, 1), &[[2.1, 3.3]]);
    let run = &list(&list(&g, "supports")[1], "runs")[0];
    let path = match field(run, "path") {
        Value::List(p) => p.clone(),
        _ => panic!(),
    };
    let start: Vec<f64> = match &path[0] {
        Value::List(p) => p.iter().map(|x| x.as_number().unwrap()).collect(),
        _ => panic!(),
    };
    assert!((start[1] - 0.12).abs() < 1e-9 && (start[2] - 2.1).abs() < 1e-9);
}
