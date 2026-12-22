//! A member swept round a bend is mitred (proposal 0008) and written as IFC with its true
//! elliptical faces: the pieces are exact bodies cut by the mitre planes (decision 0029).

use std::path::PathBuf;

use opo_engine::Library;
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

#[test]
fn a_round_member_with_a_bend_is_written_with_its_mitre() {
    let lib = Library::new(&fixtures());
    let beam = lib
        .load(&fixtures().join("library/templates/IfcBeam"))
        .unwrap();
    let ev = beam
        .evaluate(
            &lib,
            &map(json!({"profile_kind": "circle"})),
            &map(json!({"path": [[0, 0, 1], [3, 0, 1], [3, 2, 1]]})),
            None,
        )
        .unwrap();
    let free = [opo_ifc::Free::new(&ev, [0.0, 0.0])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    assert!(
        f.contains("IFCBOOLEANRESULT(.DIFFERENCE."),
        "the mitre cuts"
    );
    assert!(f.contains("IFCBEAM("));
}
