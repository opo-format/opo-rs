//! Wall weights and side areas where the layers of a wall differ in length (proposal 0021).
//!
//! At a mitred corner the layer on the inside of the corner is shorter than the one on the
//! outside, so a layer's share of the volume is not its share of the thickness. The test
//! gives plasterboard the density 1000 kg/m³ (the test's own value, not a norm value) and
//! reinforced concrete 2500 (the fixture's), and checks the weights against the layers' plan
//! areas worked out by hand.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Hosted, Wall};
use serde_json::{Map, Value, json};

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn object(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            copy(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// The values of the quantities of one name, in file order.
fn quantity(f: &str, name: &str) -> Vec<f64> {
    let head = format!("('{name}',$,$,");
    f.lines()
        .filter_map(|l| l.split_once(&head))
        .filter_map(|(_, r)| r.split(',').next()?.parse().ok())
        .collect()
}

/// The IFC file of walls along `paths`, 3 m high, with `layers` (front to back), and the
/// openings `(wall, at, width, height)`. Plasterboard weighs 1000 kg/m³ in it (the test's own
/// value), reinforced concrete 2500.
fn written(paths: &[Value], layers: Value, openings: &[(usize, f64, f64, f64)]) -> String {
    let fixtures = spec().join("conformance/fixtures");
    // One folder for each call: the tests run side by side.
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let to = std::env::temp_dir().join(format!(
        "opo-rs-weights-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed)
    ));
    copy(&fixtures, &to);
    let file = to.join("library/templates/IfcWall/object.ifcx");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    fn patch(v: &mut Value) {
        match v {
            Value::Object(m) => {
                if let Some(p) = m.get_mut("plasterboard").and_then(Value::as_object_mut)
                    && p.contains_key("ifc_name")
                {
                    p.insert("density".into(), json!(1000));
                }
                m.values_mut().for_each(patch);
            }
            Value::Array(a) => a.iter_mut().for_each(patch),
            _ => {}
        }
    }
    patch(&mut v);
    std::fs::write(&file, serde_json::to_string(&v).unwrap()).unwrap();
    let lib = Library::new(&to);
    let wall_t = lib.load(&to.join("library/templates/IfcWall")).unwrap();
    let opening_t = lib
        .load(&to.join("library/templates/IfcOpeningElement"))
        .unwrap();
    let values = object(&json!({
        "layers": layers,
        "top_mode": "unconnected",
        "unconnected_height": 3.0
    }));
    let ctx = Context::default();
    let walls: Vec<_> = paths
        .iter()
        .map(|p| {
            wall_t
                .evaluate_in(&lib, &values, &object(&json!({"path": p})), None, &ctx)
                .unwrap()
        })
        .collect();
    let opens: Vec<_> = openings
        .iter()
        .map(|(w, at, width, height)| {
            let v = object(&json!({"width": width, "height": height, "sill_height": 0.0}));
            let ev = opening_t
                .evaluate_in(
                    &lib,
                    &v,
                    &Map::new(),
                    Some(&walls[*w].provides().unwrap()),
                    &ctx,
                )
                .unwrap();
            (ev, *w, *at)
        })
        .collect();
    let wall_refs: Vec<_> = walls.iter().map(Wall::new).collect();
    let hosted: Vec<_> = opens
        .iter()
        .map(|(ev, w, at)| Hosted::new(Placement::new(ev, *w, *at)))
        .collect();
    let f = opo_ifc::write_all(&wall_refs, &hosted, &[], &opo_ifc::Options::default()).unwrap();
    std::fs::remove_dir_all(&to).ok();
    f
}

/// A plasterboard layer on the inside of the corner and a concrete one outside, 0.1 m each.
fn two_layers() -> Value {
    json!([
        {"material": "plasterboard", "thickness": 0.1, "function": "finish"},
        {"material": "reinforced_concrete", "thickness": 0.1, "function": "structure"}
    ])
}

/// The `GrossWeight` and `NetWeight` of each wall of an L: walls of 4 m and 3 m.
fn weights(openings: &[(usize, f64, f64, f64)]) -> (Vec<f64>, Vec<f64>) {
    let paths = [json!([[0, 0], [4, 0]]), json!([[4, 0], [4, 3]])];
    let f = written(&paths, two_layers(), openings);
    (quantity(&f, "GrossWeight"), quantity(&f, "NetWeight"))
}

fn near(got: f64, want: f64) {
    assert!(
        (got - want).abs() <= 1e-9 * want.abs().max(1.0),
        "want {want}, got {got}"
    );
}

#[test]
fn layers_of_different_length_weigh_by_their_own_volume() {
    // The plan areas of the layers after the mitre 0.395 and 0.405
    // (inside, outside) for wall 1 and 0.295 and 0.305 for wall 2, 3 m high.
    let (gross, net) = weights(&[]);
    assert_eq!(gross.len(), 2);
    near(gross[0], 3.0 * (0.395 * 1000.0 + 0.405 * 2500.0));
    near(gross[1], 3.0 * (0.295 * 1000.0 + 0.305 * 2500.0));
    near(net[0], gross[0]);
    near(net[1], gross[1]);
}

#[test]
fn an_opening_takes_the_weight_of_every_layer_it_passes_through() {
    // A door 1 m wide and 2.1 m high through both layers, away from the corner.
    let (gross, net) = weights(&[(0, 2.0, 1.0, 2.1)]);
    near(gross[0], 3.0 * (0.395 * 1000.0 + 0.405 * 2500.0));
    near(net[0], gross[0] - 1.0 * 2.1 * 0.1 * (1000.0 + 2500.0));
    near(net[1], gross[1]);
}

#[test]
fn layers_that_end_at_different_places_give_the_side_area_on_the_middle_line() {
    // A T (proposal 0007): wall 1 meets the middle of wall 0. Its core (the middle layer) runs
    // on to the near face of wall 0's core, 0.05 m from the path, and its finishes stop at wall
    // 0's face, 0.15 m from it. The middle surface of wall 1 is the centre line of its core:
    // 4 − 0.05 = 3.95 m long. Wall 0's core runs through: 5 m.
    let layers = json!([
        {"material": "plasterboard", "thickness": 0.1, "function": "finish"},
        {"material": "reinforced_concrete", "thickness": 0.1, "function": "structure"},
        {"material": "plasterboard", "thickness": 0.1, "function": "finish"}
    ]);
    let paths = [json!([[0, 0], [5, 0]]), json!([[2.5, 0], [2.5, 4]])];
    let f = written(&paths, layers, &[]);
    let side = quantity(&f, "GrossSideArea");
    assert_eq!(side.len(), 2);
    near(side[0], 5.0 * 3.0);
    near(side[1], 3.95 * 3.0);
    // The net side area is the same: nothing is cut out.
    let net = quantity(&f, "NetSideArea");
    near(net[0], side[0]);
    near(net[1], side[1]);
}
