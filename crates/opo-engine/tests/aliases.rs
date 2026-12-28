//! Old names of a setting keep working (proposal 0074), through the engine's public API: the
//! door of the conformance suite with `nominal_width` renamed from `door_width`, and
//! `frame_type` options renamed.

use std::path::PathBuf;

use opo_engine::{Library, Object, Renamed};
use opo_model::Lod;
use serde_json::{Map, Value as Json, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Json) -> Map<String, Json> {
    v.as_object().unwrap().clone()
}

/// The door, with the given edit applied to its `opo::parameters`.
fn door(lib: &Library, mut edit: impl FnMut(&mut Vec<Json>)) -> Object {
    let path = fixtures().join("examples/door/single-swing-door/object.ifcx");
    let mut doc: Json = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for n in doc["data"].as_array_mut().unwrap() {
        if let Some(p) = n["attributes"].get_mut("opo::parameters") {
            edit(p.as_array_mut().unwrap());
        }
    }
    lib.load_bytes("door.ifcx", doc.to_string().as_bytes())
        .unwrap()
}

fn aliased(lib: &Library) -> Object {
    door(lib, |ps| {
        for p in ps {
            if p["name"] == "nominal_width" {
                p["aliases"] = json!(["door_width", "width"]);
            }
            if p["name"] == "frame_type" {
                let first = p["options"][0].clone();
                p["option_aliases"] = json!({"old_frame": first});
            }
        }
    })
}

fn model(e: &opo_engine::Evaluated<'_>) -> String {
    format!("{:?}", e.model(Lod::High).unwrap())
}

#[test]
fn a_saved_value_under_a_former_name_gives_the_same_door_and_the_pairs() {
    let lib = Library::new(&fixtures());
    let d = aliased(&lib);
    let none = Map::new();
    let by_name = d
        .evaluate(&lib, &map(json!({"nominal_width": 1.1})), &none, None)
        .unwrap();
    let by_alias = d
        .evaluate(&lib, &map(json!({"door_width": 1.1})), &none, None)
        .unwrap();
    assert_eq!(model(&by_name), model(&by_alias));
    assert!(by_name.renamed().is_empty());
    assert_eq!(
        by_alias.renamed(),
        [Renamed::Name {
            alias: "door_width".into(),
            name: "nominal_width".into(),
            object: None
        }]
    );
    // And the default door is another, so the value did reach the geometry.
    let plain = d.evaluate(&lib, &none, &none, None).unwrap();
    assert_ne!(model(&plain), model(&by_alias));
    assert!(plain.renamed().is_empty() && plain.warnings().is_empty());
}

#[test]
fn the_current_name_wins_with_one_warning() {
    let lib = Library::new(&fixtures());
    let d = aliased(&lib);
    let none = Map::new();
    let ev = d
        .evaluate(
            &lib,
            &map(json!({"nominal_width": 1.1, "door_width": 0.7, "width": 0.8})),
            &none,
            None,
        )
        .unwrap();
    let alias_ignored: Vec<_> = ev
        .warnings()
        .iter()
        .filter(|w| w.starts_with("alias_ignored"))
        .collect();
    assert_eq!(alias_ignored.len(), 2, "{:?}", ev.warnings());
    assert!(ev.renamed().is_empty());
    let same = d
        .evaluate(
            &lib,
            &map(json!({"nominal_width": 1.1, "door_width": 1.1})),
            &none,
            None,
        )
        .unwrap();
    assert!(same.warnings().is_empty(), "{:?}", same.warnings());
}

#[test]
fn an_application_can_rewrite_its_saved_values_without_evaluating() {
    let lib = Library::new(&fixtures());
    let d = aliased(&lib);
    let read = d.read_values(&map(
        json!({"door_width": 1.0, "frame_type": "old_frame", "leaf_gap": 0.002}),
    ));
    assert_eq!(read.values["nominal_width"], json!(1.0));
    assert!(!read.values.contains_key("door_width"));
    assert_eq!(read.values["leaf_gap"], json!(0.002));
    assert_ne!(read.values["frame_type"], json!("old_frame"));
    assert_eq!(
        serde_json::to_value(&read.renamed).unwrap(),
        json!([
            {"alias": "door_width", "name": "nominal_width"},
            {"option_alias": "old_frame", "option": read.values["frame_type"], "name": "frame_type"}
        ])
    );
}

#[test]
fn unknown_names_accepts_a_former_name() {
    let lib = Library::new(&fixtures());
    let d = aliased(&lib);
    let none = Map::new();
    assert!(
        d.unknown_names(&map(json!({"door_width": 1.0})), &none)
            .is_empty()
    );
    assert_eq!(
        d.unknown_names(&map(json!({"door_widht": 1.0})), &none)
            .len(),
        1
    );
}

#[test]
fn an_object_without_aliases_is_evaluated_exactly_as_before() {
    let lib = Library::new(&fixtures());
    let d = door(&lib, |_| {});
    let none = Map::new();
    let a = d
        .evaluate(&lib, &map(json!({"nominal_width": 1.1})), &none, None)
        .unwrap();
    assert!(a.renamed().is_empty() && a.warnings().is_empty());
    // A name that only an aliased door knows is unknown here, with its warning, as before.
    let b = d
        .evaluate(&lib, &map(json!({"door_width": 1.1})), &none, None)
        .unwrap();
    assert_eq!(b.warnings().len(), 1, "{:?}", b.warnings());
    assert!(b.renamed().is_empty());
    assert_eq!(
        model(&b),
        model(&d.evaluate(&lib, &none, &none, None).unwrap())
    );
}
