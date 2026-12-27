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

fn spec_conformance() -> PathBuf {
    fixtures().join("../objects/ports-sizes.json")
}

/// `conformance/objects/ports-sizes.json`: the shape, sizes and `up` of seven ports. It exists
/// once the spec pinned here has proposal 0066; before that the test says so and passes.
#[test]
fn the_conformance_case_of_proposal_0066() {
    let Ok(text) = std::fs::read_to_string(spec_conformance()) else {
        eprintln!("ports-sizes.json is not in the pinned spec yet: skipped");
        return;
    };
    let suite: Value = serde_json::from_str(&text).unwrap();
    let lib = Library::new(&fixtures());
    let folder = fixtures()
        .join("../objects")
        .join(suite["object"].as_str().unwrap());
    let obj = lib.load(&folder).unwrap();
    let none = Map::new();
    let ev = obj.evaluate(&lib, &none, &none, None).unwrap();
    let (got, problems) = ev.ports();
    assert!(problems.is_empty(), "{problems:?}");
    let want = suite["cases"][0]["expected"]["ports"].as_object().unwrap();
    assert_eq!(got.len(), want.len());
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
    for p in got {
        let w = &want[&p.name];
        let unit = |v: &Value| -> Vec<f64> {
            let v: Vec<f64> = v
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect();
            let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
            v.iter().map(|x| x / n).collect()
        };
        let vec_ok = |got: [f64; 3], want: &Value| {
            want.as_array().is_some() && {
                let w = unit(want);
                got.iter().zip(&w).all(|(a, b)| close(*a, *b))
            }
        };
        let num_ok = |got: Option<f64>, want: &Value| match got {
            Some(g) => want.as_f64().is_some_and(|w| close(g, w)),
            None => want.is_null(),
        };
        assert_eq!(
            p.nominal_size.unwrap(),
            w["nominal_size"].as_f64().unwrap(),
            "{} nominal_size",
            p.name
        );
        assert!(
            vec_ok(p.direction, &w["direction"]),
            "{} direction {:?}",
            p.name,
            p.direction
        );
        assert_eq!(p.shape.as_deref(), w["shape"].as_str(), "{} shape", p.name);
        assert!(num_ok(p.diameter, &w["diameter"]), "{} diameter", p.name);
        assert!(num_ok(p.width, &w["width"]), "{} width", p.name);
        assert!(num_ok(p.height, &w["height"]), "{} height", p.name);
        match p.up {
            Some(u) => assert!(vec_ok(u, &w["up"]), "{} up {u:?}", p.name),
            None => assert!(w["up"].is_null(), "{} up", p.name),
        }
    }
}
