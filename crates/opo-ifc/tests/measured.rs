//! Quantities measured from exact solids (`from_geometry`, opo-rs#101).

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Free, Hosted, Wall};
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// The values of the quantities of one name, in file order.
fn quantity(f: &str, class: &str, name: &str) -> Vec<f64> {
    let head = format!("={class}('{name}',$,$,");
    f.lines()
        .filter_map(|l| l.split_once(&head))
        .filter_map(|(_, r)| r.split(',').next()?.parse().ok())
        .collect()
}

#[test]
fn volumes_and_weights_come_from_the_exact_solids() {
    let lib = Library::new(&fixtures());
    let ctx = Context::default();
    let none = Map::new();
    let wall_t = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let slab_t = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    let wall = wall_t
        .evaluate_in(
            &lib,
            &map(json!({"layers": [{"material": "reinforced_concrete", "thickness": 0.2}]})),
            &map(json!({"path": [[0, 0], [5, 0]]})),
            None,
            &ctx,
        )
        .unwrap();
    let door = door_t
        .evaluate_in(&lib, &none, &none, Some(&wall.provides().unwrap()), &ctx)
        .unwrap();
    let slab = slab_t
        .evaluate_in(
            &lib,
            &map(json!({"layers": [{"material": "reinforced_concrete", "thickness": 0.2}]})),
            &none,
            None,
            &ctx,
        )
        .unwrap();
    let walls = [Wall::new(&wall)];
    let hosted = [Hosted::new(Placement::new(&door, 0, 1.5))];
    let free = [Free::new(&slab, [0.0, 0.0])];
    let f = opo_ifc::write_all(&walls, &hosted, &free, &opo_ifc::Options::default()).unwrap();

    // The wall is 5 m long, 3 m high and 0.2 m thick: 3 m³ before its opening, less after.
    let gross = quantity(&f, "IFCQUANTITYVOLUME", "GrossVolume");
    let net = quantity(&f, "IFCQUANTITYVOLUME", "NetVolume");
    assert!(gross.iter().any(|v| (v - 3.0).abs() < 1e-9), "{gross:?}");
    let wall_net = net.iter().copied().find(|v| *v < 3.0 - 1e-6).unwrap();
    let opening = 3.0 - wall_net;
    assert!(
        opening > 0.2 && opening < 1.0,
        "the door's opening: {opening}"
    );
    // The slab is 6 × 4 × 0.2 m: 4.8 m³ of concrete at 2500 kg/m³, measured from its solid.
    assert!(net.iter().any(|v| (v - 4.8).abs() < 1e-9), "{net:?}");
    let weight = quantity(&f, "IFCQUANTITYWEIGHT", "GrossWeight");
    assert_eq!(
        weight.len(),
        1,
        "only the slab has densities for all its parts"
    );
    assert!((weight[0] - 12000.0).abs() < 1e-6, "{weight:?}");
    assert_eq!(weight, quantity(&f, "IFCQUANTITYWEIGHT", "NetWeight"));
}
