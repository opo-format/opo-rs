//! Supports behind the panels (proposal 0030): the test cases of the proposal on a straight wall
//! of 6 m, 3.3 m high.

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
            {"name": "edits", "type": "overrides", "default": []}
        ]),
    );
    attrs.insert(
        "opo::recipe".into(),
        json!([{"id": "g", "op": "grid", "args": {
            "surface": "surface",
            "u": "{pattern: [{size: 1.5, flexible: true}], distribution: \"best_division\"}",
            "v": "{pattern: [{size: 3.3, flexible: true}], distribution: \"best_division\"}",
            "supports": "support_rules",
            "overrides": "edits"
        }}]),
    );
    TypeDefinition::from_attributes(&attrs).unwrap()
}

fn grid(surface: serde_json::Value, rules: serde_json::Value, edits: serde_json::Value) -> Value {
    let mut input = Input::default();
    input.inputs.insert("surface".into(), surface);
    input.inputs.insert("support_rules".into(), rules);
    input.inputs.insert("edits".into(), edits);
    run(&object(), &input, &NoNesting).unwrap().geometry["g"].clone()
}

fn straight() -> serde_json::Value {
    json!({"baseline": [[0, 0], [6, 0]], "base": 0, "top": 3.3})
}

fn upright() -> serde_json::Value {
    json!({"direction": "upright", "layout": {"pattern": [{"size": 1.2}], "distribution": "max_spacing"}})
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

fn num(v: &Value) -> f64 {
    v.as_number().unwrap()
}

fn nums(v: &Value) -> Vec<f64> {
    match v {
        Value::List(l) => l.iter().map(num).collect(),
        _ => panic!(),
    }
}

fn near(a: &[f64], b: &[f64]) {
    assert_eq!(a.len(), b.len(), "{a:?} vs {b:?}");
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() < 1e-9, "{a:?} vs {b:?}");
    }
}

fn ats(g: &Value) -> Vec<f64> {
    list(g, "supports")
        .iter()
        .map(|s| num(field(s, "at")))
        .collect()
}

fn ids(g: &Value) -> Vec<String> {
    list(g, "supports")
        .iter()
        .map(|s| match field(s, "id") {
            Value::String(x) => x.clone(),
            _ => panic!(),
        })
        .collect()
}

#[test]
fn uprights_every_1_2_m_or_less() {
    let g = grid(straight(), json!([upright()]), json!([]));
    let s = list(&g, "supports");
    assert_eq!(ids(&g), ["s0.0", "s0.1", "s0.2", "s0.3"]);
    near(&ats(&g), &[1.2, 2.4, 3.6, 4.8]);
    near(&pt(field(&s[0], "path"), 0), &[1.2, 0.0, 0.0]);
    near(&pt(field(&s[0], "path"), 1), &[1.2, 0.0, 3.3]);
    near(&[num(field(&s[0], "length"))], &[3.3]);
    near(&[num(field(&s[0], "turn"))], &[0.0]);
    near(&nums(field(&s[0], "depth_axis")), &[0.0, -1.0, 0.0]);
    assert!(list(&g, "unused_supports").is_empty());
}

fn with(rule: serde_json::Value, k: &str, v: serde_json::Value) -> serde_json::Value {
    let mut r = rule;
    r[k] = v;
    r
}

#[test]
fn with_only_the_start_or_the_end() {
    let start = grid(
        straight(),
        json!([with(upright(), "ends", json!("start"))]),
        json!([]),
    );
    near(&ats(&start), &[0.0, 1.2, 2.4, 3.6, 4.8]);
    let end = grid(
        straight(),
        json!([with(upright(), "ends", json!("end"))]),
        json!([]),
    );
    near(&ats(&end), &[1.2, 2.4, 3.6, 4.8, 6.0]);
    let both = grid(
        straight(),
        json!([with(upright(), "ends", json!("both"))]),
        json!([]),
    );
    near(&ats(&both), &[0.0, 1.2, 2.4, 3.6, 4.8, 6.0]);
    // Anything else is an invalid rule.
    let bad = grid(
        straight(),
        json!([with(upright(), "ends", json!("middle"))]),
        json!([]),
    );
    assert!(ids(&bad).is_empty());
}

#[test]
fn with_the_ends() {
    let g = grid(
        straight(),
        json!([with(upright(), "ends", json!(true))]),
        json!([]),
    );
    assert_eq!(list(&g, "supports").len(), 6);
    near(&ats(&g), &[0.0, 1.2, 2.4, 3.6, 4.8, 6.0]);
}

#[test]
fn behind_and_in_front_of_the_surface() {
    let g = grid(
        straight(),
        json!([with(upright(), "offset_across", json!(0.12))]),
        json!([]),
    );
    for s in list(&g, "supports") {
        near(&[pt(field(s, "path"), 0)[1]], &[0.12]);
        near(&[pt(field(s, "path"), 1)[1]], &[0.12]);
    }
    let g = grid(
        straight(),
        json!([with(upright(), "offset_across", json!(-0.05))]),
        json!([]),
    );
    near(
        &[pt(field(&list(&g, "supports")[0], "path"), 0)[1]],
        &[-0.05],
    );
}

fn pt(path: &Value, k: usize) -> Vec<f64> {
    match path {
        Value::List(l) => nums(&l[k]),
        _ => panic!(),
    }
}

#[test]
fn shifted_along_and_dropped_outside_the_run() {
    let g = grid(
        straight(),
        json!([with(upright(), "offset_along", json!(0.1))]),
        json!([]),
    );
    near(&ats(&g), &[1.3, 2.5, 3.7, 4.9]);
    let g = grid(
        straight(),
        json!([with(upright(), "offset_along", json!(1.3))]),
        json!([]),
    );
    near(&ats(&g), &[2.5, 3.7, 4.9]);
    assert_eq!(ids(&g), ["s0.0", "s0.1", "s0.2"]);
    let g = grid(
        straight(),
        json!([with(upright(), "offset_along", json!(-1.3))]),
        json!([]),
    );
    near(&ats(&g), &[1.1, 2.3, 3.5]);
}

#[test]
fn turn_of_the_profile() {
    let depth = |turn: f64| {
        let g = grid(
            straight(),
            json!([with(upright(), "turn", json!(turn))]),
            json!([]),
        );
        nums(field(&list(&g, "supports")[0], "depth_axis"))
    };
    near(&depth(90.0), &[1.0, 0.0, 0.0]);
    near(&depth(-90.0), &[-1.0, 0.0, 0.0]);
    near(&depth(360.0), &[0.0, -1.0, 0.0]);
}

fn level() -> serde_json::Value {
    json!({"direction": "level", "layout": {"pattern": [{"size": 3}], "distribution": "count"}})
}

#[test]
fn level_members() {
    let g = grid(straight(), json!([level()]), json!([]));
    let s = list(&g, "supports");
    assert_eq!(s.len(), 2);
    near(&ats(&g), &[1.1, 2.2]);
    near(&pt(field(&s[0], "path"), 0), &[0.0, 0.0, 1.1]);
    near(&pt(field(&s[0], "path"), 1), &[6.0, 0.0, 1.1]);
    near(&[num(field(&s[1], "length"))], &[6.0]);
    let g = grid(
        straight(),
        json!([with(level(), "turn", json!(90))]),
        json!([]),
    );
    near(
        &nums(field(&list(&g, "supports")[0], "depth_axis")),
        &[0.0, 0.0, -1.0],
    );
}

#[test]
fn a_level_member_stops_short_of_the_ends_of_its_run() {
    let g = grid(
        straight(),
        json!([with(level(), "inset", json!(0.4))]),
        json!([]),
    );
    let s = list(&g, "supports");
    near(&pt(field(&s[0], "path"), 0), &[0.4, 0.0, 1.1]);
    near(&pt(field(&s[0], "path"), 1), &[5.6, 0.0, 1.1]);
    near(&[num(field(&s[0], "length"))], &[5.2]);
    let g = grid(
        straight(),
        json!([with(level(), "inset", json!(3.5))]),
        json!([]),
    );
    assert!(list(&g, "supports").is_empty());
}

#[test]
fn two_rules() {
    let g = grid(straight(), json!([upright(), level()]), json!([]));
    assert_eq!(ids(&g), ["s0.0", "s0.1", "s0.2", "s0.3", "s1.0", "s1.1"]);
    let rules: Vec<f64> = list(&g, "supports")
        .iter()
        .map(|s| num(field(s, "rule")))
        .collect();
    near(&rules, &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn two_runs_restart_the_layout_and_numbers_run_on() {
    let surface = json!({"baseline": [[0, 0], [6, 0], [6, 3]], "base": 0, "top": 3.3});
    let g = grid(surface, json!([upright()]), json!([]));
    assert_eq!(list(&g, "supports").len(), 6);
    near(&ats(&g), &[1.2, 2.4, 3.6, 4.8, 1.0, 2.0]);
    assert_eq!(ids(&g)[4], "s0.4");
    let runs: Vec<f64> = list(&g, "supports")
        .iter()
        .map(|s| num(field(s, "run")))
        .collect();
    near(&runs, &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
    near(
        &pt(field(&list(&g, "supports")[5], "path"), 0),
        &[6.0, 2.0, 0.0],
    );
}

#[test]
fn invalid_rules_are_unused() {
    let bad_layout = json!({"direction": "upright", "layout": {"pattern": [{"size": 1.2}], "distribution": "best_division"}});
    let bad_dir = with(upright(), "direction", json!("diagonal"));
    let bad_turn = with(upright(), "turn", json!("a lot"));
    let g = grid(
        straight(),
        json!([bad_dir, bad_layout, bad_turn]),
        json!([]),
    );
    assert!(list(&g, "supports").is_empty());
    assert_eq!(list(&g, "unused_supports").len(), 3);
}

#[test]
fn edits_by_id() {
    let edits = json!([
        {"support": "s0.1", "component": null},
        {"support": "s0.9", "component": null},
        {"support": "s0.2", "component": "x/y", "values": {"a": 1}},
        {"support": "s0.3", "component": null, "values": {"a": 1}}
    ]);
    let g = grid(straight(), json!([upright()]), edits);
    assert_eq!(ids(&g), ["s0.0", "s0.2", "s0.3"]);
    assert_eq!(list(&g, "unused_overrides").len(), 2);
    assert_eq!(
        field(&list(&g, "supports")[1], "component"),
        &Value::String("x/y".into())
    );
}
