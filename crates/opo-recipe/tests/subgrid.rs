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
            "overrides": "edits",
            "widths": "{boundary: 0.1, mullion: 0.05, transom: 0.05, bar: 0.02}"
        }},
        {"id": "frames", "op": "for_each", "args": {"items": "g.segments", "as": "s",
            "do": "box([min(s.start[1], s.end[1]), -0.05, min(s.start[3], s.end[3])], [max(s.start[1], s.end[1]) + 0.01, 0.05, max(s.start[3], s.end[3]) + 0.01])"}},
        {"id": "panels", "op": "for_each", "args": {"items": "cells_with_component(g)", "as": "c",
            "do": "box([c.panel_outline[1][1], -0.01, c.panel_outline[1][3]], [c.panel_outline[3][1], 0.01, c.panel_outline[3][3]])"}}
    ])
}

/// The grid, the frames placed and the panels placed.
fn go(edits: serde_json::Value) -> (Value, usize, usize) {
    go_with(3.3, V, edits)
}

fn go_with(top: f64, v: &str, edits: serde_json::Value) -> (Value, usize, usize) {
    let mut input = Input::default();
    input.inputs.insert("edits".into(), edits);
    let ev = run(&object(recipe(top, v)), &input, &NoNesting).unwrap();
    (
        ev.geometry["g"].clone(),
        ev.items("frames").unwrap().len(),
        ev.items("panels").unwrap().len(),
    )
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

fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    match v {
        Value::Context(c) => &c[k],
        _ => panic!(),
    }
}

fn num(v: &Value, k: &str) -> f64 {
    get(v, k).as_number().unwrap()
}

fn find<'a>(g: &'a Value, list_name: &str, id: &str) -> &'a Value {
    list(g, list_name)
        .iter()
        .find(|x| get(x, "id") == &Value::String(id.into()))
        .unwrap_or_else(|| panic!("{id}"))
}

fn point(v: &Value) -> Vec<f64> {
    match v {
        Value::List(l) => l.iter().map(|n| n.as_number().unwrap()).collect(),
        _ => panic!(),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn grid_in_c11() -> serde_json::Value {
    json!({"cell": "c1.1", "grid": {
        "u": {"pattern": [{"size": 2}], "distribution": "count"},
        "v": {"pattern": [1.5], "distribution": "positions"}}})
}

#[test]
fn a_two_by_two_grid_in_one_cell() {
    let (g, frames, panels) = go(json!([grid_in_c11()]));
    let cells = list(&g, "cells");
    assert_eq!(cells.len(), 12);
    let parent = find(&g, "cells", "c1.1");
    assert_eq!(get(parent, "subdivided"), &Value::Bool(true));
    let parts: Vec<String> = list(parent, "parts")
        .iter()
        .map(|p| match p {
            Value::String(s) => s.clone(),
            _ => panic!(),
        })
        .collect();
    assert_eq!(parts, ["c1.1/c0.0", "c1.1/c1.0", "c1.1/c0.1", "c1.1/c1.1"]);
    // Main cells keep their places; the sub-cells follow them.
    assert_eq!(get(&cells[5], "id"), &Value::String("c1.1".into()));
    assert_eq!(get(&cells[8], "id"), &Value::String("c1.1/c0.0".into()));
    let mut area = 0.0;
    for (id, w, h) in [
        ("c1.1/c0.0", 0.75, 1.5),
        ("c1.1/c1.0", 0.75, 1.5),
        ("c1.1/c0.1", 0.75, 0.9),
        ("c1.1/c1.1", 0.75, 0.9),
    ] {
        let c = find(&g, "cells", id);
        assert!(
            close(num(c, "width"), w) && close(num(c, "height"), h),
            "{id}"
        );
        assert_eq!(get(c, "parent"), &Value::String("c1.1".into()));
        assert_eq!(get(c, "subdivided"), &Value::Bool(false));
        area += num(c, "area");
    }
    assert!(close(area, 3.6));
    assert_eq!(get(parent, "parent"), &Value::Null);
    // Four inner segments after the 22 of the main grid.
    assert_eq!(list(&g, "segments").len(), 26);
    for (id, at, lo, hi, dir) in [
        ("c1.1/v1.0", 2.25, 0.9, 2.4, "v"),
        ("c1.1/v1.1", 2.25, 2.4, 3.3, "v"),
        ("c1.1/h1.0", 2.4, 1.5, 2.25, "u"),
        ("c1.1/h1.1", 2.4, 2.25, 3.0, "u"),
    ] {
        let sg = find(&g, "segments", id);
        assert_eq!(get(sg, "cls"), &Value::String("bar".into()));
        assert_eq!(get(sg, "line_cls"), &Value::String("division".into()));
        assert_eq!(get(sg, "parent"), &Value::String("c1.1".into()));
        assert_eq!(get(sg, "direction"), &Value::String(dir.into()));
        let (a, b) = (point(get(sg, "start")), point(get(sg, "end")));
        // On a wall along +x: u is x, v is z.
        let (along, across) = if dir == "v" { (2, 0) } else { (0, 2) };
        assert!(close(a[across], at) && close(b[across], at), "{id}");
        assert!(close(a[along], lo) && close(b[along], hi), "{id}");
    }
    assert_eq!((frames, panels), (26, 11));
    assert!(list(&g, "unused_overrides").is_empty());
    // The 22 main segments are unchanged.
    let (plain, f0, p0) = go(json!([]));
    assert_eq!((f0, p0), (22, 7 + 1));
    for sg in list(&plain, "segments") {
        let Value::String(id) = get(sg, "id") else {
            panic!()
        };
        assert_eq!(find(&g, "segments", id), sg);
    }
}

#[test]
fn a_sub_cell_can_be_empty() {
    let (g, frames, panels) = go(json!([grid_in_c11(), {"cell": "c1.1/c0.1", "component": null}]));
    assert_eq!(panels, 10);
    assert_eq!(frames, 26);
    assert_eq!(
        get(find(&g, "cells", "c1.1/c0.1"), "empty"),
        &Value::Bool(true)
    );
    assert!(list(&g, "unused_overrides").is_empty());
}

#[test]
fn a_grid_over_a_merged_cell() {
    let (g, frames, panels) = go(json!([
        {"remove": "h1.1"},
        {"cell": "c1.0", "grid": {
            "u": {"pattern": [{"size": 3}], "distribution": "count"},
            "v": {"pattern": [{"size": 1}], "distribution": "count"}}}
    ]));
    assert_eq!(list(&g, "cells").len(), 10);
    assert_eq!(list(&g, "segments").len(), 23);
    assert_eq!(panels, 9);
    assert_eq!(frames, 23);
    for id in ["c1.0/c0.0", "c1.0/c1.0", "c1.0/c2.0"] {
        let c = find(&g, "cells", id);
        assert!(close(num(c, "width"), 0.5) && close(num(c, "height"), 3.3));
        assert!(close(num(c, "area"), 1.65));
    }
    for id in ["c1.0/v1.0", "c1.0/v2.0"] {
        assert!(close(num(find(&g, "segments", id), "length"), 3.3), "{id}");
    }
}

#[test]
fn invalid_sub_grids_are_unused_and_change_nothing() {
    let grid = grid_in_c11()["grid"].clone();
    let (g, frames, panels) = go(json!([
        {"cell": "c1.1", "grid": grid, "component": "door"},
        {"cell": "c1.1/c0.0", "grid": grid},
        {"cell": "c9.9", "grid": grid},
        {"cell": "c1.1", "grid": grid, "values": {"a": 1}},
        {"cell": "c1.1", "grid": {"u": {"pattern": [{"size": 2}], "distribution": "count"}}},
        {"cell": "c1.1", "grid": {
            "u": {"pattern": [{"size": 0.1}], "distribution": "count"},
            "v": {"pattern": [1.5], "distribution": "positions"}}}
    ]));
    assert_eq!(list(&g, "cells").len(), 8);
    assert_eq!(list(&g, "segments").len(), 22);
    assert_eq!(list(&g, "unused_overrides").len(), 6);
    assert_eq!((frames, panels), (22, 8));
    // Not on an empty cell, nor on a sub-cell of a sub-grid already laid.
    let (g, _, _) = go(json!([
        {"cell": "c1.1", "component": null},
        {"cell": "c1.1", "grid": grid},
        {"cell": "c0.0", "grid": grid},
        {"cell": "c0.0/c0.0", "grid": grid}
    ]));
    assert_eq!(list(&g, "unused_overrides").len(), 2);
}

#[test]
fn the_last_edit_on_a_cell_wins() {
    let (g, _, panels) = go(json!([grid_in_c11(), {"cell": "c1.1", "component": "door"}]));
    assert_eq!(
        get(find(&g, "cells", "c1.1"), "subdivided"),
        &Value::Bool(false)
    );
    assert_eq!(
        get(find(&g, "cells", "c1.1"), "component"),
        &Value::String("door".into())
    );
    assert_eq!(list(&g, "cells").len(), 8);
    assert_eq!(list(&g, "segments").len(), 22);
    assert_eq!(panels, 8);
    let (g, _, panels) = go(json!([{"cell": "c1.1", "component": "door"}, grid_in_c11()]));
    assert_eq!(
        get(find(&g, "cells", "c1.1"), "subdivided"),
        &Value::Bool(true)
    );
    assert_eq!(list(&g, "cells").len(), 12);
    assert_eq!(panels, 11);
    // A later grid replaces an earlier one, and the edits on its parts go unused.
    let other = json!({"cell": "c1.1", "grid": {
        "u": {"pattern": [{"size": 3}], "distribution": "count"},
        "v": {"pattern": [{"size": 1}], "distribution": "count"}}});
    let (g, _, _) = go(json!([grid_in_c11(), {"cell": "c1.1/c0.0", "cls": "x"}, other]));
    assert_eq!(list(&g, "cells").len(), 8 + 3);
    assert_eq!(list(&g, "unused_overrides").len(), 1);
    // A sub-cell edit before the grid edit is read against the cells of that moment.
    let (g, _, _) = go(json!([{"cell": "c1.1/c0.0", "cls": "x"}, grid_in_c11()]));
    assert_eq!(list(&g, "unused_overrides").len(), 1);
}

#[test]
fn bars_stop_at_the_frame_and_panels_are_inset() {
    let (g, _, _) = go(json!([grid_in_c11()]));
    // The bar c1.1/v1.0 (0.02 wide) runs from the transom at 0.9 (0.05) to the bar at 2.4 on
    // its line (continuous mullions run through: no trim at the inner crossing).
    let v10 = find(&g, "segments", "c1.1/v1.0");
    assert!(close(num(v10, "trim_start"), 0.025), "frame below");
    assert!(
        close(num(v10, "trim_end"), 0.0),
        "continuous through the crossing"
    );
    let v11 = find(&g, "segments", "c1.1/v1.1");
    assert!(close(num(v11, "trim_start"), 0.0));
    assert!(
        close(num(v11, "trim_end"), 0.05),
        "the boundary member above (0.1 wide)"
    );
    // The transom pieces stop short of the mullion by half its width, and of the frame.
    let h10 = find(&g, "segments", "c1.1/h1.0");
    assert!(
        close(num(h10, "trim_start"), 0.025),
        "mullion c1 on the left"
    );
    assert!(
        close(num(h10, "trim_end"), 0.01),
        "half the width of the continuous bar"
    );
    // The panel of a sub-cell is inset by half the widths of the members round it.
    let c = find(&g, "cells", "c1.1/c0.0");
    let ins: Vec<f64> = list(c, "insets")
        .iter()
        .map(|x| x.as_number().unwrap())
        .collect();
    assert!(
        close(ins[0], 0.025) && close(ins[1], 0.01) && close(ins[2], 0.01) && close(ins[3], 0.025)
    );
    assert_eq!(list(c, "segments").len(), 4);
}

#[test]
fn rows_of_different_heights_in_one_wall() {
    // Proposal 0031 test 6: two sections up the wall, four columns.
    let v = "{sections: [{length: 3.3, pattern: [{size: 0.9, cls: \"spandrel\"}, {size: 2.4, cls: \"vision\"}], distribution: \"fixed\"}, {length: 2.4, pattern: [{size: 0.9, cls: \"spandrel\"}, {size: 1.5, cls: \"vision\"}], distribution: \"fixed\"}]}";
    let (g, _, _) = go_with(5.7, v, json!([]));
    assert_eq!(list(&g, "cells").len(), 16);
    assert_eq!(list(&g, "segments").len(), 40);
    let at: Vec<f64> = list(&g, "lines")
        .iter()
        .filter(|l| get(l, "direction") == &Value::String("u".into()))
        .map(|l| num(l, "at"))
        .collect();
    assert_eq!(at.len(), 5);
    for (a, b) in at.iter().zip([0.0, 0.9, 3.3, 4.2, 5.7]) {
        assert!(close(*a, b));
    }
    let cls: Vec<Value> = list(&g, "lines")
        .iter()
        .filter(|l| get(l, "direction") == &Value::String("u".into()))
        .map(|l| get(l, "cls").clone())
        .collect();
    let want: Vec<Value> = ["border", "division", "break", "division", "border"]
        .iter()
        .map(|x| Value::String((*x).into()))
        .collect();
    assert_eq!(cls, want);
    // Sections that do not add up are refused, naming the grid step.
    let bad = v.replace("length: 2.4", "length: 2.0");
    let mut input = Input::default();
    input.inputs.insert("edits".into(), json!([]));
    let err = run(&object(recipe(5.7, &bad)), &input, &NoNesting)
        .unwrap_err()
        .to_string();
    assert!(err.contains("layout is invalid"), "{err}");
}
