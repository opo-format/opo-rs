//! A `grid` step inside a recipe: class rules, overrides, widths and members placed with
//! `for_each` over its segments and cells (proposal 0001 §2).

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

/// The IfcOpeningElement fixture with its recipe replaced.
fn object(recipe: serde_json::Value) -> TypeDefinition {
    let dir = spec_dir().join("conformance/fixtures/library/templates/IfcOpeningElement");
    let obj = load_object_dir(&dir).unwrap();
    let c = compose(std::slice::from_ref(&obj.base)).unwrap();
    let mut attrs = c.node(c.type_node().unwrap()).unwrap().attributes.clone();
    attrs.insert("opo::recipe".into(), recipe);
    TypeDefinition::from_attributes(&attrs).unwrap()
}

fn recipe() -> serde_json::Value {
    json!([
        {"id": "g", "op": "grid", "args": {
            "surface": "{baseline: [[0, 0], [3, 0]], base: 0, top: 3}",
            "u": "{pattern: [{size: 1, flexible: true}], distribution: \"best_division\"}",
            "v": "{pattern: [{size: 0.8, cls: \"spandrel\"}, {size: 2.2, flexible: true, cls: \"vision\"}], distribution: \"best_division\"}",
            "classes": {"segment": "if segment.direction = \"u\" and segment.line_cls = \"division\" then \"sill\" else segment.cls"},
            "overrides": "edits",
            "widths": "{boundary: 0.1, mullion: 0.05, sill: 0.05}"
        }},
        {"id": "frames", "op": "for_each", "args": {"items": "g.segments", "as": "s",
            "do": "box([min(s.start[1], s.end[1]) - 0.025, -0.05, min(s.start[3], s.end[3]) - 0.025], [max(s.start[1], s.end[1]) + 0.025, 0.05, max(s.start[3], s.end[3]) + 0.025])"}},
        {"id": "panels", "op": "for_each", "args": {"items": "g.cells", "as": "c",
            "do": "box([c.panel_outline[1][1], -0.01, c.panel_outline[1][3]], [c.panel_outline[3][1], 0.01, c.panel_outline[3][3]])"}}
    ])
}

fn grid_value(input: &Input) -> Value {
    let ev = run(&object(recipe()), input, &NoNesting).unwrap();
    ev.geometry["g"].clone()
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

#[test]
fn grid_step_feeds_for_each() {
    let mut input = Input::default();
    input.inputs.insert("edits".into(), json!([]));
    let g = grid_value(&input);
    // 3 columns, 2 rows (spandrel 0.8, vision 2.2).
    assert_eq!(list(&g, "cells").len(), 6);
    assert_eq!(list(&g, "segments").len(), 3 * 3 + 4 * 2);
    let sills = list(&g, "segments")
        .iter()
        .filter(|s| get(s, "cls") == &Value::String("sill".into()))
        .count();
    assert_eq!(sills, 3, "the class rule renames the middle transoms");
    let ev = run(&object(recipe()), &input, &NoNesting).unwrap();
    assert_eq!(ev.items("frames").unwrap().len(), 17);
    assert_eq!(ev.items("panels").unwrap().len(), 6);
    // Panels are inset by half the member widths: the first cell starts at 0.05, 0.05.
    let first = &list(&g, "cells")[0];
    assert_eq!(
        get(first, "insets"),
        &Value::List(
            vec![0.05, 0.025, 0.025, 0.05]
                .into_iter()
                .map(Value::Number)
                .collect()
        )
    );
}

#[test]
fn overrides_reach_the_grid() {
    let mut input = Input::default();
    input.inputs.insert(
        "edits".into(),
        json!([{"remove": "h1.1"}, {"remove": "nope"}]),
    );
    let g = grid_value(&input);
    assert_eq!(list(&g, "cells").len(), 5);
    assert_eq!(list(&g, "unused_overrides").len(), 1);
}

#[test]
fn surface_points_and_overrides_slots() {
    let dir = spec_dir().join("conformance/fixtures/library/templates/IfcOpeningElement");
    let obj = load_object_dir(&dir).unwrap();
    let c = compose(std::slice::from_ref(&obj.base)).unwrap();
    let mut attrs = c.node(c.type_node().unwrap()).unwrap().attributes.clone();
    attrs.insert(
        "opo::slots".into(),
        json!([
            {"name": "surface", "type": "surface", "default": {"baseline": [[0, 0], [2, 0]], "base": 0, "top": 2}},
            {"name": "corners", "type": "points", "count": 4, "default": [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]]},
            {"name": "overrides", "type": "overrides", "default": [{"remove": "v1.0"}]}
        ]),
    );
    attrs.insert(
        "opo::recipe".into(),
        json!([{"id": "g", "op": "grid", "args": {
            "surface": "surface",
            "u": "{pattern: [{size: 2}], distribution: \"count\"}",
            "v": "{pattern: [{size: 1}], distribution: \"count\"}",
            "overrides": "overrides"
        }}]),
    );
    let def = TypeDefinition::from_attributes(&attrs).unwrap();
    let ev = run(&def, &Input::default(), &NoNesting).unwrap();
    assert_eq!(
        list(&ev.geometry["g"], "cells").len(),
        1,
        "the override merged the two cells"
    );

    let mut input = Input::default();
    input.inputs.insert("corners".into(), json!([[0, 0, 0]]));
    let err = run(&def, &input, &NoNesting).unwrap_err().to_string();
    assert!(err.contains("needs 4 points"), "{err}");
}

// An empty cell in a grid (proposal 0028): `{cell, component: null}`.

/// The test recipe with the panels placed only in the cells that are not empty.
fn skipping_recipe() -> serde_json::Value {
    let mut r = recipe();
    r[2]["args"]["items"] = json!("cells_with_component(g)");
    r
}

/// Run the grid with these edits: the grid, and the number of frames and panels placed.
fn with_edits(edits: serde_json::Value) -> (Value, usize, usize) {
    let mut input = Input::default();
    input.inputs.insert("edits".into(), edits);
    let ev = run(&object(skipping_recipe()), &input, &NoNesting).unwrap();
    (
        ev.geometry["g"].clone(),
        ev.items("frames").unwrap().len(),
        ev.items("panels").unwrap().len(),
    )
}

fn empty_flags(g: &Value) -> Vec<bool> {
    list(g, "cells")
        .iter()
        .map(|c| get(c, "empty") == &Value::Bool(true))
        .collect()
}

fn cell_ids(g: &Value) -> Vec<String> {
    list(g, "cells")
        .iter()
        .map(|c| match get(c, "id") {
            Value::String(s) => s.clone(),
            _ => panic!(),
        })
        .collect()
}

#[test]
fn an_empty_cell_stays_in_the_grid_and_gets_no_panel() {
    let (plain, frames0, panels0) = with_edits(json!([]));
    let (g, frames, panels) = with_edits(json!([{"cell": "c1.1", "component": null}]));
    assert_eq!(list(&g, "cells").len(), 6);
    assert_eq!(empty_flags(&g), [false, false, false, false, true, false]);
    assert_eq!(panels, panels0 - 1);
    // Its frame stays: the segments are not changed.
    assert_eq!(frames, frames0);
    assert_eq!(list(&g, "segments").len(), list(&plain, "segments").len());
    assert!(list(&g, "unused_overrides").is_empty());
    // The cell keeps its id, size and outline; the list of cells keeps its order.
    assert_eq!(cell_ids(&g), cell_ids(&plain));
    let c = &list(&g, "cells")[4];
    assert_eq!(get(c, "width"), &Value::Number(1.0));
    assert!((get(c, "height").as_number().unwrap() - 2.2).abs() < 1e-9);
}

#[test]
fn an_empty_cell_on_the_border_leaves_the_frame_in_place() {
    let (_, frames0, panels0) = with_edits(json!([]));
    let (g, frames, panels) = with_edits(json!([{"cell": "c0.1", "component": null}]));
    assert!(empty_flags(&g)[3]);
    assert_eq!((frames, panels), (frames0, panels0 - 1));
}

#[test]
fn a_later_edit_on_the_same_cell_wins() {
    let (_, _, panels0) = with_edits(json!([]));
    let (g, _, panels) = with_edits(json!([
        {"cell": "c2.0", "component": null},
        {"cell": "c2.0", "component": "opo-format.org/test/door"}
    ]));
    assert_eq!(panels, panels0, "the second edit gives a component back");
    assert!(empty_flags(&g).iter().all(|e| !e));
    let (g, _, panels) = with_edits(json!([
        {"cell": "c2.0", "component": "opo-format.org/test/door"},
        {"cell": "c2.0", "component": null}
    ]));
    assert_eq!(panels, panels0 - 1);
    assert!(empty_flags(&g)[2]);
}

#[test]
fn an_edit_is_read_against_the_merged_cells() {
    let (_, _, panels0) = with_edits(json!([]));
    // h1.1 merges c1.0 and c1.1 into c1.0.
    let (g, _, panels) = with_edits(json!([
        {"remove": "h1.1"},
        {"cell": "c1.0", "component": null}
    ]));
    assert_eq!(list(&g, "cells").len(), 5);
    assert!(empty_flags(&g)[1]);
    assert_eq!(panels, panels0 - 2);
    // The id of the cell that disappeared is unused.
    let (g, _, panels) = with_edits(json!([
        {"remove": "h1.1"},
        {"cell": "c1.1", "component": null}
    ]));
    assert!(empty_flags(&g).iter().all(|e| !e));
    assert_eq!(list(&g, "unused_overrides").len(), 1);
    assert_eq!(panels, panels0 - 1);
    // The merge is applied first, wherever its edit stands in the list.
    let (g, _, _) = with_edits(json!([
        {"cell": "c1.1", "component": null},
        {"remove": "h1.1"}
    ]));
    assert!(empty_flags(&g).iter().all(|e| !e));
    assert_eq!(list(&g, "unused_overrides").len(), 1);
}

#[test]
fn an_id_that_does_not_exist_is_returned() {
    let (_, _, panels0) = with_edits(json!([]));
    let (g, _, panels) = with_edits(json!([{"cell": "c9.9", "component": null}]));
    assert!(empty_flags(&g).iter().all(|e| !e));
    assert_eq!(panels, panels0);
    assert_eq!(list(&g, "unused_overrides").len(), 1);
}

#[test]
fn an_empty_cell_with_values_or_a_segment_without_a_component_is_invalid() {
    let (_, frames0, panels0) = with_edits(json!([]));
    let (g, frames, panels) = with_edits(json!([
        {"cell": "c1.1", "component": null, "values": {"face": 0.1}},
        {"segment": "v1.0", "component": null}
    ]));
    assert!(empty_flags(&g).iter().all(|e| !e));
    assert_eq!((frames, panels), (frames0, panels0));
    assert_eq!(list(&g, "unused_overrides").len(), 2);
}

#[test]
fn a_recipe_that_does_not_skip_places_nothing_for_a_null_component() {
    // `instance` with a null component places nothing.
    let r = json!([{"id": "none", "op": "instance", "args": {"object": "null"}}]);
    let ev = run(&object(r), &Input::default(), &NoNesting).unwrap();
    assert!(ev.items("none").unwrap().is_empty());
}

#[test]
fn an_application_reads_the_cells_of_a_step_by_its_id() {
    // library#304: `g.cells` is readable from outside the recipe, empty cells included, so an
    // application need not work the ids out from the panels it gets back.
    let mut input = Input::default();
    input
        .inputs
        .insert("edits".into(), json!([{"cell": "c1.1", "component": null}]));
    let ev = run(&object(recipe()), &input, &NoNesting).unwrap();
    let ids = ev.eval("for c in g.cells return c.id").unwrap();
    let ids: Vec<String> = match ids {
        Value::List(l) => l
            .into_iter()
            .map(|v| match v {
                Value::String(s) => s,
                other => panic!("{other:?}"),
            })
            .collect(),
        other => panic!("{other:?}"),
    };
    assert_eq!(ids.len(), 6, "the empty cell is listed too");
    assert!(ids.contains(&"c1.1".to_string()), "{ids:?}");
    // Its place and size on the wall: 1 m wide, 2.2 m high, above the 0.8 m spandrel row.
    let cell = ev
        .eval("for c in g.cells return if c.id = \"c1.1\" then {x: c.origin[1], z: c.origin[3], width: c.width, height: c.height, empty: c.empty} else null")
        .unwrap();
    let Value::List(l) = cell else { panic!() };
    let Some(Value::Context(c)) = l.into_iter().find(|v| matches!(v, Value::Context(_))) else {
        panic!()
    };
    assert_eq!(c["x"], Value::Number(1.0));
    assert_eq!(c["z"], Value::Number(0.8));
    assert_eq!(c["width"], Value::Number(1.0));
    assert_eq!(c["height"], Value::Number(2.2));
    assert_eq!(c["empty"], Value::Bool(true));
    // A derived value or parameter of the same name as a step is not hidden by it.
    assert!(ev.eval("nope").is_err());
}
