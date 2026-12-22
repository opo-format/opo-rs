//! A loft through sections that fan out (proposal 0027, winders) builds at every level of
//! detail as an exact loft body and is written as an advanced B-rep, never as a mesh.

use std::path::PathBuf;

use opo_engine::{Body, Context, Library};
use opo_ifc::Free;
use opo_model::Lod;
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

#[test]
fn winders_build_exactly_and_are_written_as_an_advanced_brep() {
    let lib = Library::new(&fixtures());
    let object = lib
        .load(&fixtures().join("examples/loft/exact-twisted"))
        .unwrap();
    let ev = object
        .evaluate_in(
            &lib,
            &map(json!({"winders": 3})),
            &Map::new(),
            None,
            &Context::default(),
        )
        .unwrap();
    for lod in [Lod::Low, Lod::Medium, Lod::High] {
        let parts = ev.model(lod).unwrap_or_else(|e| panic!("{lod:?}: {e}"));
        assert_eq!(parts.len(), 1);
        assert!(matches!(parts[0].body, Body::Loft { .. }));
        // 3 wedges of 0.5 x 1.2 x 1.2 x sin 30 degrees, 0.25 m deep.
        assert!((parts[0].body.volume() - 0.27).abs() < 1e-12);
    }
    let options = opo_ifc::Options::default();
    let walls: Vec<opo_ifc::Wall<'_, '_>> = Vec::new();
    let free = vec![Free::new(&ev, [0.0, 0.0])];
    let f = opo_ifc::write_all(&walls, &[], &free, &options).unwrap();
    assert!(f.contains("IFCADVANCEDBREP("), "{f}");
    assert!(f.contains("IFCBSPLINESURFACEWITHKNOTS(1,1,"));
    assert!(f.contains("'AdvancedBrep'"));
    assert!(!f.contains("IFCTRIANGULATEDFACESET"));
}
