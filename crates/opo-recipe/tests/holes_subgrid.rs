//! Holes over a grid inside one cell (proposals 0029 and 0031).

//! A grid inside one cell and rows of different heights (proposal 0031).
//!
//! The wall of the proposal: 6 m long, 4 columns of 1.5 m, rows 0 to 0.9 and 0.9 to 3.3.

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

fn object(recipe: serde_json::Value) -> TypeDefinition {
    let dir = spec_dir().join("conformance/fixtures/library/templates/IfcOpeningElement");
    let obj = load_object_dir(&dir).unwrap();
    let c = compose(std::slice::from_ref(&obj.base)).unwrap();
    let mut attrs = c.node(c.type_node().unwrap()).unwrap().attributes.clone();
    attrs.insert("opo::recipe".into(), recipe);
    TypeDefinition::from_attributes(&attrs).unwrap()
}

const U: &str = "{pattern: [{size: 4}], distribution: \"count\"}";
const V: &str = "{pattern: [{size: 0.9, cls: \"spandrel\"}, {size: 2.4, cls: \"vision\"}], distribution: \"fixed\"}";

fn recipe(top: f64, v: &str) -> serde_json::Value {
    json!([
        {"id": "g", "op": "grid", "args": {
            "surface": format!("{{baseline: [[0, 0], [6, 0]], base: 0, top: {top}}}"),
            "u": U, "v": v,
            "overrides": "edits", "holes": "hl",
            "widths": "{boundary: 0.1, mullion: 0.05, transom: 0.05, bar: 0.02}"
        }},
        {"id": "frames", "op": "for_each", "args": {"items": "g.segments", "as": "s",
            "do": "box([min(s.start[1], s.end[1]), -0.05, min(s.start[3], s.end[3])], [max(s.start[1], s.end[1]) + 0.01, 0.05, max(s.start[3], s.end[3]) + 0.01])"}},
        {"id": "panels", "op": "for_each", "args": {"items": "cells_with_component(g)", "as": "c",
            "do": "box([c.panel_outline[1][1], -0.01, c.panel_outline[1][3]], [c.panel_outline[3][1], 0.01, c.panel_outline[3][3]])"}}
    ])
}

fn list<'a>(v: &'a Value, k: &str) -> &'a Vec<Value> {
    match v {
        Value::Context(c) => match &c[k] {
            Value::List(l) => l,
            _ => panic!("{k}"),
        },
        _ => panic!(),
    }
}
fn num(v: &Value, k: &str) -> f64 {
    get(v, k).as_number().unwrap()
}
fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    match v {
        Value::Context(c) => &c[k],
        _ => panic!(),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn go(edits: serde_json::Value, holes: serde_json::Value) -> Value {
    let mut input = Input::default();
    input.inputs.insert("edits".into(), edits);
    input.inputs.insert("hl".into(), holes);
    let ev = run(&object(recipe(3.3, V)), &input, &NoNesting).unwrap();
    ev.geometry["g"].clone()
}

fn find<'a>(g: &'a Value, name: &str, id: &str) -> &'a Value {
    list(g, name)
        .iter()
        .find(|x| get(x, "id") == &Value::String(id.into()))
        .unwrap_or_else(|| panic!("{id}"))
}

fn grid_in_c11() -> serde_json::Value {
    json!({"cell": "c1.1", "grid": {
        "u": {"pattern": [{"size": 2}], "distribution": "count"},
        "v": {"pattern": [1.5], "distribution": "positions"}}})
}

/// Holes cut the sub-cells and the inner lines of a grid inside a cell like any other cell and
/// segment (proposals 0029 and 0031). The sub-grid of `c1.1` (u 1.5 to 3, v 0.9 to 3.3) has two
/// columns and a line at v = 2.4.
#[test]
fn a_hole_cuts_sub_cells_and_inner_lines() {
    let g = go(
        json!([grid_in_c11()]),
        json!([{"outline": [[1.8, 1.2], [2.7, 1.2], [2.7, 2.2], [1.8, 2.2]]}]),
    );
    let open = |id: &str| num(find(&g, "cells", id), "open_area");
    assert!(close(open("c1.1"), 0.9));
    assert!(close(open("c1.1/c0.0"), 0.45));
    assert!(close(open("c1.1/c1.0"), 0.45));
    assert!(close(open("c1.1/c0.1"), 0.0));
    assert!(close(open("c1.1/c1.1"), 0.0));
    let runs = |id: &str| list(find(&g, "segments", id), "runs").len();
    // The vertical inner line at u = 2.25 loses v 1.2 to 2.2.
    assert_eq!(runs("c1.1/v1.0"), 2);
    assert_eq!(runs("c1.1/v1.1"), 1);
    assert_eq!(runs("c1.1/h1.0"), 1);
    let r = list(find(&g, "segments", "c1.1/v1.0"), "runs");
    assert!(close(num(&r[0], "to"), 1.2) && close(num(&r[1], "from"), 2.2));
    let cells = list(&list(&g, "holes")[0], "cells");
    assert_eq!(cells.len(), 3);
}

/// A hole that is a sub-cell empties it and the edit of that sub-cell is returned.
#[test]
fn a_hole_that_is_a_sub_cell_empties_it() {
    let g = go(
        json!([grid_in_c11(), {"cell": "c1.1/c0.0", "component": "door"}]),
        json!([{"outline": [[1.5, 0.9], [2.25, 0.9], [2.25, 2.4], [1.5, 2.4]]}]),
    );
    let c = find(&g, "cells", "c1.1/c0.0");
    assert_eq!(get(c, "empty"), &Value::Bool(true));
    assert!(list(c, "pieces").is_empty());
    assert!(close(num(c, "open_area"), 0.75 * 1.5));
    assert_eq!(list(&g, "unused_overrides").len(), 1);
    // Members on its edge are kept.
    assert!(
        list(&g, "segments")
            .iter()
            .all(|s| !list(s, "runs").is_empty())
    );
}
