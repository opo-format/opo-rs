//! A wall with a list of added and subtracted solids (proposal 0047) in IFC: the file holds the
//! wall as the engine builds it, in both schemas. The numbers are those of
//! `conformance/joins/solid-list-scene.json`; every volume was worked out by hand there, and the
//! round bars are written as true circles (arcs), never as chords.

use std::path::PathBuf;

use opo_engine::{Body, Context, Library, Placement};
use opo_ifc::{Hosted, Schema, Wall};
use serde_json::{Map, Value, json};

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn map(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// The first quantity of a name in the file.
fn quantity(f: &str, name: &str) -> f64 {
    let head = format!("('{name}',$,$,");
    f.lines()
        .find_map(|l| l.split_once(&head))
        .and_then(|(_, r)| r.split(',').next()?.parse().ok())
        .unwrap_or_else(|| panic!("no {name}"))
}

fn count(f: &str, what: &str) -> usize {
    f.matches(what).count()
}

/// The layered wall of the conformance suite with `solids`, written as IFC; `door` puts the
/// single swing door of the fixtures in it, `at` metres from its start.
fn write(solids: &Value, door: Option<f64>, schema: Schema) -> Result<String, opo_ifc::Error> {
    let file = spec().join("conformance/joins/solid-list-scene.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let object = lib
        .load(&file.parent().unwrap().join(doc["wall"].as_str().unwrap()))
        .unwrap();
    let inputs = json!({"path": doc["path"], "solids": solids});
    let ctx = Context::default();
    let wall = object
        .evaluate_in(&lib, &map(&doc["values"]), &map(&inputs), None, &ctx)
        .unwrap();
    let door_t = lib
        .load(&spec().join("conformance/fixtures/examples/door/single-swing-door"))
        .unwrap();
    let host = wall.provides().unwrap();
    let ev = door.map(|_| {
        door_t
            .evaluate_in(&lib, &Map::new(), &Map::new(), Some(&host), &ctx)
            .unwrap()
    });
    let hosted: Vec<_> = ev
        .iter()
        .zip(door)
        .map(|(e, at)| Hosted::new(Placement::new(e, 0, at)))
        .collect();
    let options = opo_ifc::Options::new().with_schema(schema);
    opo_ifc::write_all(&[Wall::new(&wall)], &hosted, &[], &options)
}

fn cases() -> Vec<Value> {
    let file = spec().join("conformance/joins/solid-list-scene.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    doc["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c.get("slab").is_none())
        .cloned()
        .collect()
}

fn case(id: &str) -> Value {
    cases().into_iter().find(|c| c["id"] == id).unwrap()
}

const BOTH: [Schema; 2] = [Schema::Ifc4x3, Schema::Ifc4];

#[test]
fn the_volume_of_the_wall_in_the_file_is_the_volume_of_the_case() {
    for schema in BOTH {
        for c in cases() {
            let id = c["id"].as_str().unwrap();
            // Cases in a scene with a slab are about the cuts between elements, not the file.
            if id.contains("slab") {
                continue;
            }
            let f = write(&c["solids"], None, schema).unwrap_or_else(|e| panic!("{id}: {e}"));
            let want = c["expected"]["volume"].as_f64().unwrap();
            for q in ["GrossVolume", "NetVolume"] {
                let got = quantity(&f, q);
                assert!(
                    (got - want).abs() <= 1e-9,
                    "{id} {schema:?} {q}: {got} vs {want}"
                );
            }
        }
    }
}

#[test]
fn a_niche_is_a_difference_a_pilaster_a_union_and_no_list_is_as_before() {
    for schema in BOTH {
        let none = write(&json!([]), None, schema).unwrap();
        assert_eq!(count(&none, "IFCBOOLEANRESULT("), 0);
        let niche = write(&case("niche")["solids"], None, schema).unwrap();
        assert_eq!(count(&niche, "IFCBOOLEANRESULT(.DIFFERENCE."), 1);
        assert_eq!(count(&niche, "IFCBOOLEANRESULT(.UNION."), 0);
        let pilaster = write(&case("pilaster")["solids"], None, schema).unwrap();
        assert_eq!(count(&pilaster, "IFCBOOLEANRESULT(.UNION."), 1);
        assert_eq!(count(&pilaster, "IFCBOOLEANRESULT(.DIFFERENCE."), 0);
        let both = write(&case("niche and pilaster")["solids"], None, schema).unwrap();
        assert_eq!(count(&both, "IFCBOOLEANRESULT(.DIFFERENCE."), 1);
        assert_eq!(count(&both, "IFCBOOLEANRESULT(.UNION."), 1);
    }
}

#[test]
fn a_round_pipe_hole_and_a_round_post_are_true_circles() {
    for schema in BOTH {
        let pipe = write(&case("pipe")["solids"], None, schema).unwrap();
        assert_eq!(count(&pipe, "IFCBOOLEANRESULT(.DIFFERENCE."), 1);
        assert_eq!(count(&pipe, "IFCARCINDEX("), 4, "four arcs, one circle");
        let post = write(&case("round post on the wall")["solids"], None, schema).unwrap();
        assert_eq!(count(&post, "IFCBOOLEANRESULT(.UNION."), 1);
        assert_eq!(count(&post, "IFCARCINDEX("), 4);
    }
}

#[test]
fn the_openings_stay_elements_of_their_own_and_the_list_is_in_the_wall() {
    // The door is at 3.5 m; the niche (x 2.2 to 2.8) and the pilaster (x 2.3 to 2.7) are away
    // from it. The wall holds the list only: 3.45 - 0.072 = 3.378 gross, the door's
    // 0.9 x 2.1 x 0.23 = 0.4347 is taken by the opening element.
    for schema in BOTH {
        let f = write(&case("niche")["solids"], Some(3.5), schema).unwrap();
        assert_eq!(count(&f, "=IFCOPENINGELEMENT("), 1);
        assert_eq!(count(&f, "IFCRELVOIDSELEMENT("), 1);
        assert!((quantity(&f, "GrossVolume") - 3.378).abs() < 1e-9);
        assert!((quantity(&f, "NetVolume") - (3.378 - 0.4347)).abs() < 1e-9);
        let f = write(&case("pilaster")["solids"], Some(3.5), schema).unwrap();
        assert_eq!(count(&f, "=IFCOPENINGELEMENT("), 1);
        assert_eq!(
            count(&f, "IFCBOOLEANRESULT(.DIFFERENCE."),
            0,
            "no opening in the wall"
        );
        assert!((quantity(&f, "GrossVolume") - 3.57).abs() < 1e-9);
        assert!((quantity(&f, "NetVolume") - (3.57 - 0.4347)).abs() < 1e-9);
    }
}

#[test]
fn an_added_solid_over_an_opening_is_cut_through_its_whole_depth_in_the_file() {
    // A block 0.4 x 0.1 x 3 on the front face at x 3.3 to 3.7, over the door (3.05 to 3.95, 2.1 m
    // high; proposal 0058). It stands wholly proud of the wall, and the opening goes through the
    // whole depth of the block: 0.4 x 0.1 x 2.1 = 0.084 of it is cut, 0.036 is left over the door.
    // The opening element voids the rest of the wall: 3.45 + 0.036 = 3.486 gross, less the door's
    // 0.4347 net. Without the door the whole block is in the wall (3.57).
    let block = serde_json::to_value(Body::cuboid([3.3, 0.115, 0.0], [3.7, 0.215, 3.0])).unwrap();
    let solids = json!([{"op": "add", "solid": block}]);
    for schema in BOTH {
        let f = write(&solids, Some(3.5), schema).unwrap();
        assert_eq!(count(&f, "=IFCOPENINGELEMENT("), 1);
        assert!((quantity(&f, "GrossVolume") - 3.486).abs() < 1e-9);
        assert!((quantity(&f, "NetVolume") - (3.486 - 0.4347)).abs() < 1e-9);
        let f = write(&solids, None, schema).unwrap();
        assert!((quantity(&f, "GrossVolume") - 3.57).abs() < 1e-9);
    }
}
