//! The plan of the floor an object arrives at (proposal 0057).

use std::path::PathBuf;

use opo_engine::Library;
use opo_model::Lod;
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

/// The example door with a copy of its low plan as `plan_above.low` that also writes `DN`.
fn door_with_plan_above() -> Vec<u8> {
    let path = fixtures().join("examples/door/single-swing-door/object.ifcx");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let attrs = &mut doc["data"][1]["attributes"];
    attrs["opo::recipe"].as_array_mut().unwrap().push(json!({
        "id": "down_label", "op": "text", "plane": "xy",
        "args": {"at": [0.5, 0.3], "value": "\"DN\"", "height": 0.003}
    }));
    let reps = attrs["opo::representations"].as_array_mut().unwrap();
    let mut above = reps.iter().find(|r| r["id"] == "plan.low").unwrap().clone();
    above["id"] = json!("plan_above.low");
    above["context"] = json!("plan_above");
    above["items"].as_array_mut().unwrap().push(json!(
        {"geometry": "down_label", "class": "annotation", "role": "label"}
    ));
    reps.push(above);
    serde_json::to_vec(&doc).unwrap()
}

#[test]
fn the_plan_above_is_asked_for_and_the_plan_is_not_changed() {
    let lib = Library::new(&fixtures());
    let door = lib
        .load_bytes("door.ifcx", &door_with_plan_above())
        .unwrap();
    let ev = door.evaluate(&lib, &Map::new(), &Map::new(), None).unwrap();
    let above = ev.plan_above(Lod::Low).unwrap();
    assert_eq!(above.texts.len(), 1);
    assert_eq!(above.texts[0].value, "DN");
    assert!(!above.symbols.is_empty());
    // The plan of its own floor draws no DN.
    assert!(ev.plan_texts(Lod::Low).unwrap().is_empty());
}

#[test]
fn an_object_without_a_plan_above_gives_a_clear_error() {
    let lib = Library::new(&fixtures());
    let door = lib
        .load_bytes("door.ifcx", &door_with_plan_above())
        .unwrap();
    let ev = door.evaluate(&lib, &Map::new(), &Map::new(), None).unwrap();
    let e = ev.plan_above(Lod::High).unwrap_err().to_string();
    assert!(e.contains("plan_above.high"), "{e}");
}
