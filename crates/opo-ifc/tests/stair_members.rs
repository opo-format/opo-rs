//! A stair given as several pieces becomes one `IfcStair` (opo-rs#548): its own solids are the
//! first flight, more flights are `IfcStairFlight`s, flat landings are `IfcSlab`s (`LANDING`).

use std::path::PathBuf;

use opo_engine::{Context, Library, Object};
use opo_ifc::{Free, Member};
use serde_json::Map;

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn count(f: &str, entity: &str) -> usize {
    f.matches(&format!("={entity}(")).count()
}

fn stair(lib: &Library) -> Object {
    lib.load(&fixtures().join("library/templates/IfcStair"))
        .unwrap()
}

#[test]
fn flights_and_a_landing_given_as_members_are_one_stair() {
    let lib = Library::new(&fixtures());
    let object = stair(&lib);
    let eval = || {
        object
            .evaluate_in(&lib, &Map::new(), &Map::new(), None, &Context::default())
            .unwrap()
    };
    let (first, second) = (eval(), eval());
    let landing = opo_recipe::exact::Body::cuboid([2.0, 0.0, 1.0], [3.0, 1.0, 1.1]);
    let free = [Free::new(&first, [0.0, 0.0]).with_members(vec![
        Member::Landing {
            solids: vec![landing],
            name: None,
        },
        Member::Flight {
            object: &second,
            at: [3.0, 0.0],
            rotation: 0.0,
            height: 1.1,
        },
    ])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    assert_eq!(
        count(&f, "IFCSTAIR"),
        1,
        "one stair, not one for each piece"
    );
    assert_eq!(count(&f, "IFCSTAIRFLIGHT"), 2);
    assert_eq!(count(&f, "IFCSLAB"), 1);
    assert!(f.contains(",.LANDING.);"));
    assert!(
        f.lines()
            .any(|l| l.contains("=IFCSLAB(") && l.contains("'Landing 1'"))
    );
    assert!(
        f.lines()
            .any(|l| l.contains("=IFCSTAIRFLIGHT(") && l.contains("'Flight 2'"))
    );
    assert_eq!(
        count(&f, "IFCRELAGGREGATES"),
        4,
        "project, site, building, and the stair with its three pieces"
    );
}

#[test]
fn without_members_nothing_changes() {
    let lib = Library::new(&fixtures());
    let object = stair(&lib);
    let ev = object
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let free = [Free::new(&ev, [0.0, 0.0])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    // The template names a decomposition: its own flight, as before.
    assert_eq!(count(&f, "IFCSTAIRFLIGHT"), 1);
    assert_eq!(count(&f, "IFCSLAB"), 0);
    assert_eq!(count(&f, "IFCRELAGGREGATES"), 4);
}
