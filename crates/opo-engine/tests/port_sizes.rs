//! Sizes and turn of a connection point (proposal 0066): what an evaluated port returns, and
//! the problems it reports. The object is a fixture door with ports added in memory.

use std::path::PathBuf;

use opo_engine::Library;
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

/// The ports of the fixture door's definition replaced by `ports`, evaluated.
fn ports(ports: Value) -> (Vec<opo_engine::EvaluatedPort>, Vec<String>) {
    let lib = Library::new(&fixtures());
    let ifcx =
        std::fs::read(fixtures().join("examples/door/single-swing-door/object.ifcx")).unwrap();
    let mut doc: Value = serde_json::from_slice(&ifcx).unwrap();
    doc["data"][0]["attributes"]["opo::ports"] = ports;
    let obj = lib
        .load_bytes("door.ifcx", &serde_json::to_vec(&doc).unwrap())
        .unwrap();
    let none = Map::new();
    let ev = obj.evaluate(&lib, &none, &none, None).unwrap();
    ev.ports()
}

fn port(extra: Value) -> Value {
    let mut p = json!({"name": "p", "system_type": "VENTILATION", "flow_direction": "SOURCEANDSINK",
        "port_type": "DUCT", "nominal_size": "0.3", "position": "[0, 0, 0]", "direction": "[1, 0, 0]"});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

#[test]
fn a_port_with_only_a_nominal_size_returns_no_shape() {
    let (p, problems) = ports(json!([port(json!({}))]));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(p[0].nominal_size, Some(0.3));
    assert!(p[0].shape.is_none() && p[0].up.is_none() && p[0].width.is_none());
}

#[test]
fn a_rectangular_end_gets_the_default_up_square_to_its_direction() {
    let (p, problems) = ports(json!([
        port(json!({"width": "0.3", "height": "0.2"})),
        port(json!({"name": "q", "width": "0.3", "height": "0.2", "direction": "[0, 0, 1]"})),
        port(json!({"name": "r", "width": "0.3", "height": "0.2", "direction": "[1, 0, 1]"})),
    ]));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(p[0].shape.as_deref(), Some("rectangular"));
    assert_eq!(p[0].up, Some([0.0, 0.0, 1.0]));
    // Pointing straight up: +x.
    assert_eq!(p[1].up, Some([1.0, 0.0, 0.0]));
    // Pointing at an angle: +z made square to the direction.
    let u = p[2].up.unwrap();
    let h = 0.5_f64.sqrt();
    assert!(
        (u[0] + h).abs() < 1e-9 && u[1].abs() < 1e-9 && (u[2] - h).abs() < 1e-9,
        "{u:?}"
    );
}

#[test]
fn a_given_up_is_made_square_and_a_tray_says_so() {
    let (p, problems) = ports(json!([port(
        json!({"shape": "\"tray\"", "width": "0.3", "height": "0.06", "up": "[1, 0, -1]"})
    )]));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(p[0].shape.as_deref(), Some("tray"));
    let u = p[0].up.unwrap();
    assert!(u[0].abs() < 1e-9 && (u[2] + 1.0).abs() < 1e-9, "{u:?}");
}

#[test]
fn a_round_end_has_a_diameter() {
    let (p, problems) = ports(json!([port(json!({"diameter": "0.028"}))]));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(p[0].shape.as_deref(), Some("round"));
    assert_eq!(p[0].diameter, Some(0.028));
    assert!(p[0].up.is_none());
}

#[test]
fn mistakes_are_reported_and_the_port_is_still_returned() {
    let (p, problems) = ports(json!([
        port(json!({"width": "0.3"})),
        port(json!({"name": "b", "diameter": "0.1", "width": "0.3", "height": "0.2"})),
        port(json!({"name": "c", "shape": "\"tray\"", "diameter": "0.1"})),
        port(json!({"name": "d", "width": "0.3", "height": "0.2", "up": "[1, 0, 0]"})),
    ]));
    assert_eq!(p.len(), 4);
    let all = problems.join("\n");
    assert!(all.contains("port p: give both width and height"), "{all}");
    assert!(all.contains("port b: a round end has a diameter"), "{all}");
    assert!(
        all.contains("port c: a rectangular end or a tray needs"),
        "{all}"
    );
    assert!(
        all.contains("port d: up cannot be evaluated or lies along"),
        "{all}"
    );
}
