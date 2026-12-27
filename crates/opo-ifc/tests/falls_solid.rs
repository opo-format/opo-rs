//! A roof that falls to drains is written as one faceted solid (proposal 0064): exact, no mesh,
//! no layer solids in 3D (layers are the material layer set, decisions 0028 and 0031).

use std::path::PathBuf;

use opo_engine::{Context, Library};
use opo_ifc::Free;
use serde_json::{Map, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn ifc_of(case: &str) -> String {
    let lib = Library::new(&fixtures());
    let roof = lib
        .load(&fixtures().join("examples/roofs/falls-solid"))
        .unwrap();
    let values = json!({ "case": case }).as_object().unwrap().clone();
    let ev = roof
        .evaluate_in(&lib, &values, &Map::new(), None, &Context::default())
        .unwrap();
    opo_ifc::write_all(
        &[],
        &[],
        &[Free::new(&ev, [0.0, 0.0])],
        &opo_ifc::Options::default(),
    )
    .unwrap()
}

#[test]
fn one_drain_is_a_faceted_solid_of_nine_faces() {
    let f = ifc_of("centre");
    assert!(f.contains("=IFCROOF("), "an IfcRoof");
    assert!(f.contains("=IFCFACETEDBREP("), "a faceted solid");
    assert!(!f.contains("IFCBSPLINESURFACE"), "no curved faces");
    // The roof body has four sloping faces, four sides and the underside.
    assert_eq!(f.matches("=IFCFACEOUTERBOUND(").count(), 9, "{f}");
}

#[test]
fn a_roof_with_a_hole_has_a_bound_for_the_hole_in_each_face_it_cuts() {
    let f = ifc_of("hole");
    assert!(f.contains("=IFCFACETEDBREP("));
    assert!(f.contains("=IFCFACEBOUND("), "the hole is an inner loop");
}
