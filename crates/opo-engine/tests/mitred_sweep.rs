//! A sweep with a bend is mitred (proposal 0008); its pieces have exact bodies (decision
//! 0029), so a bent rail builds at every level of detail and is written as IFC.

use std::path::PathBuf;

use opo_engine::{Body, Library};
use opo_model::Lod;
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn has_cutter(b: &Body) -> bool {
    match b {
        Body::Difference { .. } => true,
        Body::Union { of } => of.iter().any(has_cutter),
        _ => false,
    }
}

#[test]
fn a_bent_member_builds_at_every_level_of_detail() {
    for values in [json!({}), json!({"profile_kind": "circle"})] {
        let lib = Library::new(&fixtures());
        let beam = lib
            .load(&fixtures().join("library/templates/IfcBeam"))
            .unwrap();
        let inputs = map(json!({"path": [[0, 0, 1], [3, 0, 1], [3, 2, 1]]}));
        let ev = beam.evaluate(&lib, &map(values), &inputs, None).unwrap();
        for lod in [Lod::Low, Lod::Medium, Lod::High] {
            let parts = ev.model(lod).unwrap_or_else(|e| panic!("{lod:?}: {e}"));
            assert!(!parts.is_empty());
        }
        let parts = ev.model(Lod::Medium).unwrap();
        assert!(parts.iter().any(|p| has_cutter(&p.body)), "a mitred piece");
    }
}
