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

#[test]
fn parts_named_flight_1_and_flight_2_are_two_flights() {
    let lib = Library::new(&fixtures());
    let path = fixtures().join("library/templates/IfcStair/object.ifcx");
    let text = std::fs::read_to_string(path).unwrap();
    // The template's one solid, named as two flights, a landing and a handrail.
    let items = "\"items\": [\n              {\n                \"geometry\": \"body\",\n                \"material\": \"material\"\n              }\n            ]";
    let at = text.find("\"id\": \"model.high\"").unwrap();
    let from = at + text[at..].find(items).unwrap();
    let four = ["Flight 2", "Flight 1", "Landing", "Handrail"]
        .map(|p| {
            format!("{{\"geometry\": \"body\", \"material\": \"material\", \"part\": \"{p}\"}}")
        })
        .join(",");
    let edited = format!(
        "{}\"items\": [{four}]{}",
        &text[..from],
        &text[from + items.len()..]
    );
    let stair = lib.load_bytes("stair", edited.as_bytes()).unwrap();
    let ev = stair
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let free = [Free::new(&ev, [0.0, 0.0])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    assert_eq!(count(&f, "IFCSTAIR"), 1);
    assert_eq!(
        count(&f, "IFCSTAIRFLIGHT"),
        2,
        "one flight for each numbered part"
    );
    let names: Vec<&str> = ["'Flight 1'", "'Flight 2'"]
        .into_iter()
        .filter(|n| {
            f.lines()
                .any(|l| l.contains("=IFCSTAIRFLIGHT(") && l.contains(n))
        })
        .collect();
    assert_eq!(names.len(), 2, "named by their numbers, not by their order");
    assert_eq!(count(&f, "IFCSLAB"), 1);
    assert_eq!(count(&f, "IFCRAILING"), 1);
}

#[test]
fn flight_parts_with_a_suffix_and_landing_parts_with_one_name_are_grouped() {
    let lib = Library::new(&fixtures());
    let path = fixtures().join("library/templates/IfcStair/object.ifcx");
    let text = std::fs::read_to_string(path).unwrap();
    let items = "\"items\": [\n              {\n                \"geometry\": \"body\",\n                \"material\": \"material\"\n              }\n            ]";
    let at = text.find("\"id\": \"model.high\"").unwrap();
    let from = at + text[at..].find(items).unwrap();
    // Flight 1 in two solids, flight 2 in two, a landing in two, and `Flight 3b`, which is
    // no numbered flight.
    let names = [
        "Flight 1",
        "Flight 1 Treads",
        "Flight 2 Risers",
        "Flight 2: Stringers",
        "Landing",
        "Landing",
        "Flight 3b",
    ];
    let parts = names
        .map(|p| {
            format!("{{\"geometry\": \"body\", \"material\": \"material\", \"part\": \"{p}\"}}")
        })
        .join(",");
    let edited = format!(
        "{}\"items\": [{parts}]{}",
        &text[..from],
        &text[from + items.len()..]
    );
    let stair = lib.load_bytes("stair", edited.as_bytes()).unwrap();
    let ev = stair
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let free = [Free::new(&ev, [0.0, 0.0])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    // Flights 1 and 2, and a third flight for the part that has no number; one landing.
    assert_eq!(count(&f, "IFCSTAIRFLIGHT"), 3);
    assert_eq!(
        count(&f, "IFCSLAB"),
        1,
        "the two landing parts are one landing"
    );
}
