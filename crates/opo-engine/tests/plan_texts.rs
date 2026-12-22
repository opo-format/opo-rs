//! The texts an object draws in its plan (opo-rs#200).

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

/// The example door with a label step `UP` at (0.5, 0.3), 3 mm high on paper, drawn in its
/// low plan.
fn door_with_label() -> Vec<u8> {
    let path = fixtures().join("examples/door/single-swing-door/object.ifcx");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let attrs = &mut doc["data"][1]["attributes"];
    attrs["opo::recipe"].as_array_mut().unwrap().push(json!({
        "id": "arrow_label", "op": "text", "plane": "xy",
        "args": {"at": [0.5, 0.3], "value": "\"UP\"", "height": 0.003}
    }));
    let reps = attrs["opo::representations"].as_array_mut().unwrap();
    let low = reps.iter_mut().find(|r| r["id"] == "plan.low").unwrap();
    low["items"].as_array_mut().unwrap().push(json!(
        {"geometry": "arrow_label", "class": "annotation", "role": "label"}
    ));
    serde_json::to_vec(&doc).unwrap()
}

#[test]
fn a_text_in_the_plan_has_its_place_and_paper_height() {
    let lib = Library::new(&fixtures());
    let door = lib.load_bytes("door.ifcx", &door_with_label()).unwrap();
    let ev = door.evaluate(&lib, &Map::new(), &Map::new(), None).unwrap();
    let texts = ev.plan_texts(Lod::Low).unwrap();
    assert_eq!(texts.len(), 1);
    let t = &texts[0];
    assert_eq!(t.value, "UP");
    assert_eq!(t.at, [0.5, 0.3, 0.0]);
    assert_eq!(t.angle, 0.0);
    assert!((t.height_mm - 3.0).abs() < 1e-9);
    assert_eq!(t.class.as_deref(), Some("annotation"));
    assert_eq!(t.role.as_deref(), Some("label"));
    // The curves of the same plan are still there, and the text is not one of them.
    assert!(!ev.plan_symbols(Lod::Low).unwrap().is_empty());
    // A plan without text gives none.
    assert!(ev.plan_texts(Lod::Medium).unwrap().is_empty());
}
