//! The opening an object needs in the slab of the floor above it (proposal 0068).

use std::path::PathBuf;

use opo_engine::{Level, Library, Profile};
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

/// The example door with an upper opening (a 2 x 1 rectangle with a 0.4 x 0.2 well that is
/// kept as a hole) and, if asked, a lower one that is a circle of 0.5 m radius.
fn door_with_openings() -> Vec<u8> {
    let path = fixtures().join("examples/door/single-swing-door/object.ifcx");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let attrs = &mut doc["data"][1]["attributes"];
    let recipe = attrs["opo::recipe"].as_array_mut().unwrap();
    recipe.push(json!({"id": "open_a", "op": "rectangle", "plane": "xy",
        "args": {"min": "[0, 0]", "max": "[2, 1]"}}));
    recipe.push(json!({"id": "open_b", "op": "rectangle", "plane": "xy",
        "args": {"min": "[2.05, 0]", "max": "[3, 1]"}}));
    recipe.push(json!({"id": "open_upper", "op": "union", "plane": "xy",
        "args": {"items": "[open_a, open_b]"}}));
    recipe.push(json!({"id": "open_lower", "op": "circle", "plane": "xy",
        "args": {"center": "[0, 0]", "radius": "0.5"}}));
    attrs["opo::host"]["slab_opening"] = json!({"upper": "open_upper", "lower": "open_lower"});
    serde_json::to_vec(&doc).unwrap()
}

fn with_openings<T>(f: impl FnOnce(&opo_engine::Evaluated) -> T) -> T {
    let lib = Library::new(&fixtures());
    let door = lib.load_bytes("door.ifcx", &door_with_openings()).unwrap();
    let ev = door.evaluate(&lib, &Map::new(), &Map::new(), None).unwrap();
    f(&ev)
}

fn corners(p: &Profile) -> usize {
    match p {
        Profile::Area { outer, .. } => outer.0.len(),
        _ => 0,
    }
}

#[test]
fn an_object_without_an_opening_gives_none() {
    let lib = Library::new(&fixtures());
    let path = fixtures().join("examples/door/single-swing-door/object.ifcx");
    let door = lib
        .load_bytes("door.ifcx", &std::fs::read(path).unwrap())
        .unwrap();
    let ev = door.evaluate(&lib, &Map::new(), &Map::new(), None).unwrap();
    assert!(ev.slab_opening(Level::Upper, 0.0).unwrap().is_empty());
}

#[test]
fn the_clearance_grows_the_outline_with_square_corners_and_joins_what_touches() {
    with_openings(|ev| {
        let plain = ev.slab_opening(Level::Upper, 0.0).unwrap();
        assert_eq!(
            plain.len(),
            1,
            "the union of the two is one region of two rectangles"
        );
        let grown = ev.slab_opening(Level::Upper, 0.05).unwrap();
        assert_eq!(
            grown.len(),
            1,
            "they touch after 0.05 m each side: one outline"
        );
        assert_eq!(
            corners(&grown[0]),
            4,
            "square corners: four sides, no rounding"
        );
    });
}

#[test]
fn arcs_stay_arcs() {
    with_openings(|ev| {
        let lower = ev.slab_opening(Level::Lower, 0.1).unwrap();
        assert_eq!(lower.len(), 1);
        // A circle grown by 0.1 is a circle: a few curves, not dozens of lines.
        assert!(corners(&lower[0]) <= 4);
    });
}

#[test]
fn a_negative_clearance_is_refused() {
    with_openings(|ev| assert!(ev.slab_opening(Level::Upper, -0.1).is_err()));
}
