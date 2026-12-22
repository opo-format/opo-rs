//! A door that stands free, not in a wall (opo-rs#118, "later" list): written as an `IfcDoor`
//! with its solids and no opening.

use std::path::PathBuf;

use opo_engine::{Context, Library};
use opo_ifc::Free;
use serde_json::Map;

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

#[test]
fn a_free_door_is_an_ifc_door_without_an_opening() {
    let lib = Library::new(&fixtures());
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let none = Map::new();
    let ev = door_t
        .evaluate_in(&lib, &none, &none, None, &Context::default())
        .unwrap();
    let free = [Free::new(&ev, [1.0, 2.0])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    let n = |e: &str| f.matches(&format!("={e}(")).count();
    assert_eq!(n("IFCDOOR"), 1, "{f}");
    assert_eq!(n("IFCOPENINGELEMENT"), 0);
    assert_eq!(n("IFCRELVOIDSELEMENT"), 0);
    assert_eq!(n("IFCRELFILLSELEMENT"), 0);
    assert!(n("IFCEXTRUDEDAREASOLID") + n("IFCFACETEDBREP") + n("IFCBOOLEANRESULT") >= 1);
    assert_eq!(n("IFCDOORTYPE"), 1);
}

#[test]
fn a_free_opening_is_an_opening_element_that_voids_nothing() {
    let lib = Library::new(&fixtures());
    let opening_t = lib
        .load(&fixtures().join("library/templates/IfcOpeningElement"))
        .unwrap();
    let none = Map::new();
    let ev = opening_t
        .evaluate_in(&lib, &none, &none, None, &Context::default())
        .unwrap();
    let free = [Free::new(&ev, [0.0, 0.0])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    let n = |e: &str| f.matches(&format!("={e}(")).count();
    assert_eq!(n("IFCOPENINGELEMENT"), 1, "{f}");
    assert_eq!(n("IFCRELVOIDSELEMENT"), 0);
}
