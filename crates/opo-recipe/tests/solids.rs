//! Added and subtracted solids (proposal 0047): the numbers of the proposal's conformance
//! cases on a slab and a wall, the refusals, and what a list does to layer solids.

use opo_model::TypeDefinition;
use opo_recipe::exact::{Body, Exact};
use opo_recipe::{Evaluation, Input, NoNesting, run};
use serde_json::{Value as Json, json};

/// A slab 6 × 4 × 0.2 m from z = 0 up (its body and one layer solid, the upper 0.1 m), with the
/// slot `solids`. With `wall`, the body of a wall 5 × 0.2 × 3 m with an opening 1 × 2.1 m
/// through it (the recipe cuts the opening itself), and the same for the layer.
fn object(wall: bool) -> TypeDefinition {
    let recipe = if wall {
        json!([
            {"id": "body", "op": "difference", "args": {
                "a": "box([0, -0.1, 0], [5, 0.1, 3])", "b": "box([2, -0.2, 0], [3, 0.2, 2.1])"}},
            {"id": "layer", "op": "difference", "args": {
                "a": "box([0, 0, 0], [5, 0.1, 3])", "b": "box([2, -0.2, 0], [3, 0.2, 2.1])"}}
        ])
    } else {
        json!([
            {"id": "body", "op": "box", "args": {"min": "[0, 0, 0]", "max": "[6, 4, 0.2]"}},
            {"id": "layer", "op": "for_each", "args": {
                "items": "[{m: \"lower\", z0: 0, z1: 0.1}, {m: \"upper\", z0: 0.1, z1: 0.2}]",
                "as": "l", "index": "i", "do": "box([0, 0, l.z0], [6, 4, l.z1])"}}
        ])
    };
    let item = |step: &str, role: Option<&str>| {
        let mut i = json!({"geometry": step, "material": "\"concrete\""});
        if let Some(r) = role {
            i["role"] = json!(r);
        }
        i
    };
    let a = json!({
        "opo::object": {"id": "opo-format.org/test/solids", "name": "Solids", "version": "0.1.0",
                        "opo": "0.1", "license": "CC0-1.0", "author": "a", "description": "d",
                        "references": []},
        "opo::parameters": [],
        "opo::rules": {"derived": [{"name": "core_index", "expr": "2"}]},
        "opo::slots": [{"name": "solids", "type": "solid_list", "default": []}],
        "opo::recipe": recipe,
        "opo::representations": [{"id": "model.medium", "context": "model", "lod": "medium",
            "source": "authored", "ifc": {"context": "Body", "targetView": "MODEL_VIEW"},
            "items": [item("body", None), item("layer", Some("layer_solid"))]}],
        "opo::ifc": {"class": "IfcSlab"}
    });
    TypeDefinition::from_attributes(a.as_object().unwrap()).unwrap()
}

fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Json {
    serde_json::to_value(Body::cuboid(lo, hi)).unwrap()
}

fn entry(op: &str, lo: [f64; 3], hi: [f64; 3]) -> Json {
    json!({"op": op, "solid": cuboid(lo, hi)})
}

fn go(def: &TypeDefinition, list: Json) -> Evaluation {
    let mut input = Input::default();
    input.inputs.insert("solids".into(), list);
    run(def, &input, &NoNesting).unwrap()
}

/// The mesh volume and the exact volume of a step, and the number of solids.
fn measure(ev: &Evaluation, step: &str) -> (usize, f64, f64) {
    let items = ev.items(step).unwrap();
    let mesh: f64 = items
        .iter()
        .filter_map(|g| g.solid())
        .map(|s| s.volume())
        .sum();
    let exact: f64 = items
        .iter()
        .filter_map(|g| match &g.exact {
            Some(Exact::Body { body }) => Some(body.volume()),
            _ => None,
        })
        .sum();
    (items.len(), mesh, exact)
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} is not {b}");
}

const SUB: ([f64; 3], [f64; 3]) = ([1.0, 1.0, -0.1], [2.0, 2.0, 0.4]);
const ADD: ([f64; 3], [f64; 3]) = ([3.0, 1.0, 0.2], [3.5, 1.5, 0.3]);

#[test]
fn a_slab_with_a_subtract_and_an_add_has_the_volume_of_the_proposal() {
    let ev = go(
        &object(false),
        json!([entry("subtract", SUB.0, SUB.1), entry("add", ADD.0, ADD.1)]),
    );
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
    let (n, mesh, exact) = measure(&ev, "body");
    assert_eq!(n, 1, "one solid, not one per entry");
    near(mesh, 4.625);
    near(exact, 4.625);
}

#[test]
fn the_other_order_gives_the_same_body() {
    let ev = go(
        &object(false),
        json!([entry("add", ADD.0, ADD.1), entry("subtract", SUB.0, SUB.1)]),
    );
    let (n, mesh, exact) = measure(&ev, "body");
    assert_eq!(n, 1);
    near(mesh, 4.625);
    near(exact, 4.625);
}

#[test]
fn no_list_an_empty_list_and_no_slot_input_give_the_same_object() {
    let def = object(false);
    let plain = run(&def, &Input::default(), &NoNesting).unwrap();
    let empty = go(&def, json!([]));
    let null = go(&def, Json::Null);
    for step in ["body", "layer"] {
        assert_eq!(plain.items(step).unwrap(), empty.items(step).unwrap());
        assert_eq!(plain.items(step).unwrap(), null.items(step).unwrap());
    }
    assert!(empty.warnings.is_empty());
}

#[test]
fn a_subtract_that_misses_and_an_add_wholly_inside_change_nothing() {
    let def = object(false);
    let plain = run(&def, &Input::default(), &NoNesting).unwrap();
    let ev = go(
        &def,
        json!([
            entry("subtract", [10.0, 10.0, 0.0], [11.0, 11.0, 1.0]),
            // Only touches the underside.
            entry("subtract", [1.0, 1.0, -1.0], [2.0, 2.0, 0.0]),
            entry("add", [1.0, 1.0, 0.05], [2.0, 2.0, 0.15]),
        ]),
    );
    // A subtract that misses removes nothing, in silence; an add that adds nothing says so, as
    // nothing drawn may vanish without a word (proposal 0058).
    assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
    assert!(
        ev.warnings[0].contains("entry 3 (add): the solid lies wholly inside the body"),
        "{:?}",
        ev.warnings
    );
    for step in ["body", "layer"] {
        assert_eq!(
            plain.items(step).unwrap(),
            ev.items(step).unwrap(),
            "{step}"
        );
    }
}

#[test]
fn an_add_that_a_later_subtract_takes_away_completely_is_reported() {
    let def = object(false);
    let plain = run(&def, &Input::default(), &NoNesting).unwrap();
    let ev = go(
        &def,
        json!([
            entry("add", [1.0, 1.0, 0.2], [2.0, 2.0, 0.4]),
            entry("subtract", [0.5, 0.5, 0.1], [2.5, 2.5, 0.5]),
        ]),
    );
    assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
    assert!(
        ev.warnings[0].contains("entry 1 (add): the entries after it take all of it away"),
        "{:?}",
        ev.warnings
    );
    // The subtract works on the slab too: the body is the slab less the cutter.
    assert!(ev.items("body").unwrap() != plain.items("body").unwrap());
}

#[test]
fn a_later_solid_works_on_the_result_of_the_earlier_ones() {
    // A block on the slab, then a cutter through the block and the slab together.
    let ev = go(
        &object(false),
        json!([
            entry("add", [3.0, 1.0, 0.2], [4.0, 2.0, 0.7]),
            entry("subtract", [3.5, 1.5, 0.1], [4.5, 2.5, 0.5]),
        ]),
    );
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
    let (n, mesh, exact) = measure(&ev, "body");
    assert_eq!(n, 1);
    // 4.8 + 0.5 less 0.1 (the cutter in the slab) and 0.075 (the cutter in the block).
    near(mesh, 5.125);
    near(exact, 5.125);
}

#[test]
fn an_add_that_overlaps_the_body_is_counted_once() {
    // A block sunk 0.1 m into the slab and standing 0.1 m above it: 0.5 × 0.5 × 0.2 in all, of
    // which 0.025 is in the slab already.
    let ev = go(
        &object(false),
        json!([entry("add", [3.0, 1.0, 0.1], [3.5, 1.5, 0.3])]),
    );
    let (_, mesh, exact) = measure(&ev, "body");
    near(mesh, 4.8 + 0.025);
    near(exact, 4.8 + 0.025);
}

#[test]
fn a_subtract_after_an_add_takes_the_add_back() {
    let ev = go(
        &object(false),
        json!([entry("add", ADD.0, ADD.1), entry("subtract", ADD.0, ADD.1)]),
    );
    let (_, mesh, exact) = measure(&ev, "body");
    near(mesh, 4.8);
    near(exact, 4.8);
}

#[test]
fn an_add_in_a_hole_an_earlier_subtract_made_fills_it() {
    let ev = go(
        &object(false),
        json!([
            entry("subtract", SUB.0, SUB.1),
            entry("add", [1.0, 1.0, 0.0], [2.0, 2.0, 0.2])
        ]),
    );
    let (_, mesh, exact) = measure(&ev, "body");
    near(mesh, 4.8);
    near(exact, 4.8);
}

#[test]
fn layer_solids_follow_the_subtracts_and_the_core_layer_takes_the_adds() {
    let def = object(false);
    let ev = go(
        &def,
        json!([entry("subtract", SUB.0, SUB.1), entry("add", ADD.0, ADD.1)]),
    );
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
    // Two layers of 0.1 m, the second the core: each loses the hole's 1 × 1 × 0.1, the core
    // gains the block, one part of its material, not a third layer.
    let per_layer: Vec<f64> = ev
        .items("layer")
        .unwrap()
        .iter()
        .map(|g| g.solid().unwrap().volume())
        .collect();
    assert_eq!(per_layer.len(), 2);
    near(per_layer[0], 2.3);
    near(per_layer[1], 2.3 + 0.025);
    // So the layers add up to the body.
    near(per_layer.iter().sum::<f64>(), measure(&ev, "body").1);
    let exact: f64 = ev
        .items("layer")
        .unwrap()
        .iter()
        .filter_map(|g| match &g.exact {
            Some(Exact::Body { body }) => Some(body.volume()),
            _ => None,
        })
        .sum();
    near(exact, 4.625);
    // The material still comes from the `for_each` item of each layer.
    assert!(ev.items("layer").unwrap().iter().all(|g| g.each.is_some()));
}

#[test]
fn a_wall_with_an_opening_and_a_subtract_has_both_cuts() {
    let def = object(true);
    // The wall: 5 × 0.2 × 3 = 3, less the opening 1 × 0.2 × 2.1 = 0.42.
    let plain = run(&def, &Input::default(), &NoNesting).unwrap();
    near(measure(&plain, "body").1, 2.58);
    // A niche 0.5 wide, 0.1 deep and 0.5 high in the face, away from the opening.
    let ev = go(
        &def,
        json!([entry("subtract", [0.5, -0.1, 1.0], [1.0, 0.0, 1.5])]),
    );
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
    let (n, mesh, exact) = measure(&ev, "body");
    assert_eq!(n, 1);
    near(mesh, 2.58 - 0.025);
    near(exact, 2.58 - 0.025);
    // A cutter across the opening takes only what is left of the wall there.
    let ev = go(
        &def,
        json!([entry("subtract", [1.5, -0.3, 1.5], [2.5, 0.3, 2.5])]),
    );
    let (_, mesh, exact) = measure(&ev, "body");
    // Wall at x 1.5..2 (0.5 wide), z 1.5..2.5 (the opening goes up to 2.1): 0.5 × 0.2 × 1.0 =
    // 0.1; x 2..2.5 above 2.1: 0.5 × 0.2 × 0.4 = 0.04.
    near(mesh, 2.58 - 0.14);
    near(exact, 2.58 - 0.14);
}

#[test]
fn an_open_solid_is_reported_with_its_position_and_the_body_is_as_before() {
    let def = object(false);
    let plain = run(&def, &Input::default(), &NoNesting).unwrap();
    let mut open = cuboid([1.0, 1.0, -0.1], [2.0, 2.0, 0.4]);
    // Move one edge so the outline does not close.
    open["outer"][3]["points"][0][0] = json!(1.2);
    open["outer"][3]["points"][1][0] = json!(1.2);
    let ev = go(
        &def,
        json!([
            entry("add", ADD.0, ADD.1),
            {"op": "subtract", "solid": open},
            entry("subtract", [10.0, 10.0, 0.0], [11.0, 11.0, 1.0]),
        ]),
    );
    assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
    assert!(
        ev.warnings[0].starts_with("solids: entry 2 (subtract):")
            && ev.warnings[0].contains("not closed")
            && ev.warnings[0].ends_with("the entry is left out"),
        "{:?}",
        ev.warnings
    );
    // The rest of the list is applied: the add is there, the open subtract is not.
    near(measure(&ev, "body").1, 4.8 + 0.025);
    // Alone, the open solid leaves the body untouched.
    let only = go(&def, json!([{"op": "subtract", "solid": open}]));
    assert_eq!(only.warnings.len(), 1);
    assert_eq!(plain.items("body").unwrap(), only.items("body").unwrap());
}

#[test]
fn solids_the_engine_cannot_use_are_refused_not_meshed() {
    let def = object(false);
    let circle = serde_json::to_value(Body::Extrusion {
        outer: opo_recipe::exact::Loop::circle([1.0, 1.0], 0.3, -0.1),
        holes: vec![],
        direction: [0.2, 0.0, 0.5],
    })
    .unwrap();
    let ev = go(&def, json!([{"op": "subtract", "solid": circle}]));
    assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
    assert!(
        ev.warnings[0].contains("entry 1 (subtract)") && ev.warnings[0].contains("right cylinder")
    );
    near(measure(&ev, "body").1, 4.8);
}

#[test]
fn a_subtract_that_takes_everything_is_refused() {
    let def = object(false);
    let ev = go(
        &def,
        json!([entry("subtract", [-1.0, -1.0, -1.0], [7.0, 5.0, 1.0])]),
    );
    assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
    assert!(ev.warnings[0].contains("entry 1 (subtract)"));
    near(measure(&ev, "body").1, 4.8);
}

#[test]
fn a_union_of_boxes_is_one_solid_of_the_list() {
    let both = json!({"kind": "union", "of": [cuboid([1.0, 1.0, -0.1], [2.0, 2.0, 0.4]),
                                              cuboid([3.0, 1.0, -0.1], [4.0, 2.0, 0.4])]});
    let ev = go(&object(false), json!([{"op": "subtract", "solid": both}]));
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
    near(measure(&ev, "body").1, 4.8 - 0.4);
    near(measure(&ev, "body").2, 4.8 - 0.4);
}

#[test]
fn a_cone_wedge_cuts_the_body_exactly_and_is_drawn_as_facets() {
    let def = object(false);
    // The space above the cone z = 0.1 - 0.1 r, a quarter turn from +x to +y about the z axis
    // through the corner of the body.
    let pts = [
        [0.0, 0.0, 0.1],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
    ];
    let wedge = serde_json::to_value(Body::Revolution {
        outer: opo_recipe::exact::Loop::polygon(&pts),
        holes: vec![],
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        angle: 90.0,
        rise: 0.0,
    })
    .unwrap();
    let ev = go(&def, json!([{"op": "subtract", "solid": wedge}]));
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
    // Removed: the quarter disc of radius 1 under the plane z = 0.2, above the cone.
    let removed = 0.1 * std::f64::consts::FRAC_PI_4 + 0.1 * std::f64::consts::PI / 6.0;
    let (_, mesh, exact) = measure(&ev, "body");
    assert!((exact - (4.8 - removed)).abs() < 1e-9, "{exact}");
    // The drawing has facets inside the cone: a little more is left.
    assert!(mesh > exact && mesh - exact < 2e-3, "{mesh} {exact}");
}
