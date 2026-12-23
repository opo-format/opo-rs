//! The evaluation option `flat_solids` (proposal 0060) through the engine: a difference or
//! union of flat-faced solids comes back as closed polyhedra, one for each connected piece, with
//! the material of the item; the default changes nothing.

use std::path::PathBuf;

use opo_engine::{Body, Context, FlatSolids, Library, Part};
use opo_model::Lod;
use serde_json::{Map, Value, json};

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn model(mode: &str, flat: FlatSolids) -> (Vec<Part>, Vec<String>) {
    let root = spec().join("conformance/fixtures");
    let lib = Library::new(&root);
    let object = lib.load(&root.join("examples/solids/flat-solids")).unwrap();
    let values: Map<String, Value> = json!({ "mode": mode }).as_object().unwrap().clone();
    let ev = object
        .evaluate_in(
            &lib,
            &values,
            &Map::new(),
            None,
            &Context::new().with_flat_solids(flat),
        )
        .unwrap();
    (ev.model(Lod::Medium).unwrap(), ev.warnings().to_vec())
}

#[test]
fn closed_hands_over_one_polyhedron_with_inner_loops() {
    let (parts, warnings) = model("hole", FlatSolids::Closed);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(parts.len(), 1);
    let Body::Polyhedron { faces } = &parts[0].body else {
        panic!("{:?}", parts[0].body)
    };
    assert_eq!(faces.len(), 10);
    assert_eq!(faces.iter().map(|f| f.inner.len()).sum::<usize>(), 2);
    assert!((parts[0].volume() - 3.0).abs() < 1e-9);
    assert_eq!(parts[0].material.as_deref(), Some("reinforced_concrete"));
}

#[test]
fn a_cut_that_splits_gives_parts_with_the_same_material_in_order() {
    let (parts, _) = model("slot", FlatSolids::Closed);
    assert_eq!(parts.len(), 2);
    assert!((parts[0].volume() - 1.0).abs() < 1e-9);
    assert!((parts[1].volume() - 1.5).abs() < 1e-9);
    assert_eq!(parts[0].material, parts[1].material);
    assert_eq!(parts[0].category, parts[1].category);
}

#[test]
fn a_union_step_is_one_solid_and_touching_boxes_stay_two() {
    let (parts, _) = model("shared", FlatSolids::Closed);
    assert_eq!(parts.len(), 1);
    assert!(matches!(parts[0].body, Body::Polyhedron { .. }));
    let (parts, _) = model("edge_touch", FlatSolids::Closed);
    assert_eq!(parts.len(), 2);
}

#[test]
fn a_curved_cutter_stays_a_difference_and_the_evaluation_says_why() {
    let (parts, warnings) = model("round", FlatSolids::Closed);
    assert!(matches!(parts[0].body, Body::Difference { .. }));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("\"round\""), "{warnings:?}");
    assert!(warnings[0].contains("curved"), "{warnings:?}");
}

#[test]
fn nothing_left_stays_as_it_is_without_a_warning() {
    let (closed, warnings) = model("empty", FlatSolids::Closed);
    let (given, _) = model("empty", FlatSolids::AsGiven);
    assert!(warnings.is_empty());
    assert_eq!(closed, given);
}

#[test]
fn as_given_is_the_default_and_changes_nothing() {
    for mode in ["corner", "roof", "hole", "shared", "round", "top", "slot"] {
        let (given, w) = model(mode, FlatSolids::AsGiven);
        assert!(w.is_empty(), "{mode}: {w:?}");
        // The default context is the same as an explicit `as_given`.
        let root = spec().join("conformance/fixtures");
        let lib = Library::new(&root);
        let object = lib.load(&root.join("examples/solids/flat-solids")).unwrap();
        let values: Map<String, Value> = json!({ "mode": mode }).as_object().unwrap().clone();
        let plain = object
            .evaluate(&lib, &values, &Map::new(), None)
            .unwrap()
            .model(Lod::Medium)
            .unwrap();
        assert_eq!(plain, given, "{mode}");
        assert!(
            !given
                .iter()
                .any(|p| matches!(p.body, Body::Polyhedron { .. })),
            "{mode}"
        );
    }
}

#[test]
fn closed_has_the_volume_of_as_given_for_every_case() {
    for mode in [
        "corner",
        "roof",
        "hole",
        "shared",
        "round",
        "top",
        "slot",
        "empty",
        "corner_holes",
        "edge_touch",
        "corner_touch",
    ] {
        let sum = |p: &[Part]| p.iter().map(Part::volume).sum::<f64>();
        let (g, _) = model(mode, FlatSolids::AsGiven);
        let (c, _) = model(mode, FlatSolids::Closed);
        let (vg, vc) = (sum(&g), sum(&c));
        assert!(
            (vg - vc).abs() <= 1e-9 * vg.abs().max(1.0),
            "{mode}: {vg} against {vc}"
        );
    }
}
