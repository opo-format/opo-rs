//! Parts below an element: curtain wall members and panels, stair flights and landings
//! (opo-rs#118).

use std::path::PathBuf;

use opo_engine::{Context, Library, Object};
use opo_ifc::Free;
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

fn written(lib: &Library, object: &Object) -> String {
    let ev = object
        .evaluate_in(lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let free = [Free::new(&ev, [0.0, 0.0])];
    opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap()
}

#[test]
fn a_curtain_wall_has_its_members_and_panels_below_it() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("examples/grid/stick-wall"))
        .unwrap();
    let f = written(&lib, &wall);
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(PathBuf::from(dir).join("curtain.ifc"), &f).unwrap();
    }
    assert_eq!(count(&f, "IFCCURTAINWALL"), 1);
    assert_eq!(count(&f, "IFCMEMBER"), 27, "the frames");
    assert_eq!(count(&f, "IFCPLATE"), 10, "the panels");
    assert!(f.contains(",.MULLION.);") && f.contains(",.CURTAIN_PANEL.);"));
    // One aggregation lists all 37 parts; only the curtain wall is in the storey.
    let rel = f
        .lines()
        .find(|l| l.contains("=IFCRELAGGREGATES(") && l.matches(",#").count() > 30)
        .expect("an aggregation of the parts");
    let list = |l: &str| {
        l.split_once(",(")
            .unwrap()
            .1
            .split(')')
            .next()
            .unwrap()
            .to_string()
    };
    assert_eq!(list(rel).split(',').count(), 37, "{rel}");
    let contained = f
        .lines()
        .find(|l| l.contains("=IFCRELCONTAINEDINSPATIALSTRUCTURE("))
        .unwrap();
    assert_eq!(list(contained).split(',').count(), 1, "{contained}");
}

#[test]
fn a_stair_has_a_flight_a_landing_and_a_handrail_below_it() {
    let lib = Library::new(&fixtures());
    let path = fixtures().join("library/templates/IfcStair/object.ifcx");
    let text = std::fs::read_to_string(path).unwrap();
    // The template's one solid, named in three ways: a flight, a landing and a handrail.
    let items = "\"items\": [\n              {\n                \"geometry\": \"body\",\n                \"material\": \"material\"\n              }\n            ]";
    let at = text.find("\"id\": \"model.high\"").unwrap();
    let from = at + text[at..].find(items).unwrap();
    let three = ["Flight", "Landing", "Handrail"]
        .map(|p| {
            format!("{{\"geometry\": \"body\", \"material\": \"material\", \"part\": \"{p}\"}}")
        })
        .join(",");
    let edited = format!(
        "{}\"items\": [{three}]{}",
        &text[..from],
        &text[from + items.len()..]
    );
    let stair = lib.load_bytes("stair", edited.as_bytes()).unwrap();
    let f = written(&lib, &stair);
    assert_eq!(count(&f, "IFCSTAIR"), 1);
    assert_eq!(count(&f, "IFCSTAIRFLIGHT"), 1);
    assert_eq!(count(&f, "IFCRAILING"), 1);
    assert!(f.contains(",.LANDING.);") && f.contains(",.HANDRAIL.);"));
    // The flight's volume is written (its solid has straight edges), in its own quantity set.
    let qto = f
        .lines()
        .find(|l| l.contains("'Qto_StairFlightBaseQuantities'"))
        .expect("the flight's quantity set");
    assert!(qto.contains("IFCELEMENTQUANTITY("), "{qto}");
    assert!(
        f.lines()
            .any(|l| l.contains("=IFCSLAB(") && l.contains("'Landing 1'"))
    );
    assert_eq!(
        count(&f, "IFCRELAGGREGATES"),
        4,
        "project, site, building, the stair"
    );
    // Each part has its own material, not only the stair: the flight, the landing and the
    // handrail each get a constituent set (a part with several materials also names its solids).
    assert_eq!(
        count(&f, "IFCRELASSOCIATESMATERIAL"),
        4,
        "the stair and its three parts"
    );
}

#[test]
fn an_object_without_a_decomposition_keeps_its_solids() {
    let lib = Library::new(&fixtures());
    let slab = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    let f = written(&lib, &slab);
    assert_eq!(
        count(&f, "IFCRELAGGREGATES"),
        3,
        "project, site and building only"
    );
    assert!(f.contains("'Body','SweptSolid'") || f.contains("'Body','"));
}
