//! The opening an object needs in the slab of the floor above it (proposal 0068).

use std::path::PathBuf;

use opo_engine::{CutMode, Level, Library, Profile, SlabCut};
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

fn cut(v: Value) -> SlabCut {
    SlabCut::from_json(&v).unwrap()
}

/// The upper outline of the test door: two rectangles (2 x 1 and 0.95 x 1, apart).
fn auto_outline() -> Value {
    json!([
        [[0, 0], [2, 0], [2, 1], [0, 1]],
        [[2.05, 0], [3, 0], [3, 1], [2.05, 1]]
    ])
}

#[test]
fn no_setting_or_none_cuts_nothing_and_auto_gives_the_object_outline() {
    with_openings(|ev| {
        let none = ev.resolve_slab_opening(Level::Upper, None, 0.0).unwrap();
        assert!(none.outlines.is_empty() && none.warnings.is_empty());
        let off = cut(json!({"mode": "none"}));
        assert!(
            ev.resolve_slab_opening(Level::Upper, Some(&off), 0.0)
                .unwrap()
                .outlines
                .is_empty()
        );
        let auto = ev
            .resolve_slab_opening(Level::Upper, Some(&SlabCut::auto()), 0.05)
            .unwrap();
        assert_eq!(auto.outlines, ev.slab_opening(Level::Upper, 0.05).unwrap());
        assert!(auto.warnings.is_empty());
    });
}

#[test]
fn an_edited_cut_is_returned_exactly_and_never_changed() {
    with_openings(|ev| {
        // Edited: the first rectangle made 0.5 m longer, the second as it was.
        let edited = cut(json!({"mode": "edited", "auto_outline": auto_outline(),
            "outline": [[[0, 0], [2.5, 0], [2.5, 1], [0, 1]], [[2.6, 0], [3, 0], [3, 1], [2.6, 1]]]}));
        let r = ev
            .resolve_slab_opening(Level::Upper, Some(&edited), 0.1)
            .unwrap();
        assert_eq!(
            r.outlines, edited.outline,
            "stored outline, no clearance added"
        );
        // The part 2.5 .. 2.6 and 2.05 .. 2.6 do not matter; what the object needs is covered
        // except the strip 2.05 .. 2.6 between the new outlines? No: [2.05, 2.5] is covered.
        assert!(
            r.warnings.iter().all(|w| !w.contains("changed")),
            "same object: {:?}",
            r.warnings
        );
        assert!(
            r.warnings.iter().any(|w| w.contains("uncovered")),
            "{:?}",
            r.warnings
        );
    });
}

#[test]
fn an_edited_cut_that_covers_the_object_gives_no_warning() {
    with_openings(|ev| {
        let edited = cut(json!({"mode": "edited", "auto_outline": auto_outline(),
            "outline": [[[-0.1, -0.1], [3.1, -0.1], [3.1, 1.1], [-0.1, 1.1]]]}));
        let r = ev
            .resolve_slab_opening(Level::Upper, Some(&edited), 0.0)
            .unwrap();
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    });
}

#[test]
fn an_edited_cut_warns_when_the_object_changed_since() {
    with_openings(|ev| {
        // Edited from an automatic outline that was 1 m longer: the object has changed.
        let edited = cut(json!({"mode": "edited",
            "auto_outline": [[[0, 0], [3, 0], [3, 1], [0, 1]]],
            "outline": [[[-0.1, -0.1], [3.1, -0.1], [3.1, 1.1], [-0.1, 1.1]]]}));
        let r = ev
            .resolve_slab_opening(Level::Upper, Some(&edited), 0.0)
            .unwrap();
        assert!(
            r.warnings.iter().any(|w| w.contains("changed since")),
            "{:?}",
            r.warnings
        );
    });
}

#[test]
fn none_keeps_the_stored_outline_and_auto_may_not() {
    let kept = cut(json!({"mode": "none", "auto_outline": auto_outline(),
        "outline": [[[0, 0], [1, 0], [1, 1], [0, 1]]]}));
    assert_eq!(kept.mode, CutMode::None);
    assert_eq!(kept.outline.len(), 1);
    assert_eq!(kept.auto_outline.len(), 2);
    let err = SlabCut::from_json(&json!({"mode": "auto", "outline": [[[0, 0], [1, 0], [1, 1]]]}))
        .unwrap_err();
    assert!(err.to_string().contains("auto"), "{err}");
    let err = SlabCut::from_json(&json!({"mode": "edited"})).unwrap_err();
    assert!(err.to_string().contains("outline"), "{err}");
    assert!(SlabCut::from_json(&json!({"mode": "maybe"})).is_err());
}

#[test]
fn a_bulge_vertex_makes_an_exact_arc() {
    // A half circle: bulge 1 (a 180 degree sweep) from (1, 0) to (-1, 0), then a straight edge.
    let c = cut(
        json!({"mode": "edited", "auto_outline": [[[0, 0], [1, 0], [1, 1]]],
        "outline": [[[1, 0, 1], [-1, 0], [0, 0]]] }),
    );
    let Profile::Area { outer, .. } = &c.outline[0] else {
        panic!()
    };
    assert_eq!(outer.0.len(), 3);
    assert!(outer.0[0].degree == 2, "the bulge edge is an arc");
    let area = c.outline[0].area();
    assert!(
        (area - std::f64::consts::FRAC_PI_2).abs() < 1e-9,
        "half disc, got {area}"
    );
}
