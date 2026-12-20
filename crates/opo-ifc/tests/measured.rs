//! Quantities measured from exact solids (`from_geometry`, opo-rs#101).

use std::path::PathBuf;

use opo_engine::{Context, Evaluated, Library, Object, Placement};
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
        2,
        "the wall and the slab have densities for all their materials, the door not: {weight:?}"
    );
    // The wall: 3 m³ of concrete at 2500 kg/m³ before its opening, less after.
    assert!((weight[0] - 7500.0).abs() < 1e-6, "{weight:?}");
    assert!((weight[1] - 12000.0).abs() < 1e-6, "{weight:?}");
    let net_weight = quantity(&f, "IFCQUANTITYWEIGHT", "NetWeight");
    assert!(
        (net_weight[0] - 2500.0 * wall_net).abs() < 1e-6,
        "{net_weight:?}"
    );
    assert!((net_weight[1] - 12000.0).abs() < 1e-6, "{net_weight:?}");
}

fn wall_with<'a>(lib: &Library, t: &'a Object, layers: Value, path: Value) -> Evaluated<'a> {
    t.evaluate_in(
        lib,
        &map(json!({ "layers": layers })),
        &map(json!({ "path": path })),
        None,
        &Context::default(),
    )
    .unwrap()
}

#[test]
fn a_walls_footprint_is_its_gross_solid_seen_from_above() {
    let lib = Library::new(&fixtures());
    let t = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let concrete = json!([{"material": "reinforced_concrete", "thickness": 0.2}]);
    // 5 m long and 0.2 m thick, with a door: the door does not change the footprint.
    let straight = wall_with(&lib, &t, concrete.clone(), json!([[0, 0], [5, 0]]));
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let door = door_t
        .evaluate_in(
            &lib,
            &Map::new(),
            &Map::new(),
            Some(&straight.provides().unwrap()),
            &Context::default(),
        )
        .unwrap();
    // A half circle of radius 2 along its centre line, 0.2 m thick: half an annulus between
    // radii 1.9 and 2.1, π (2.1² − 1.9²) / 2 = 0.4π m².
    let arc = wall_with(
        &lib,
        &t,
        concrete.clone(),
        json!({"type": "path", "segments": [
            {"arc": {"start": [12, 0], "end": [8, 0], "center": [10, 0], "ccw": true}}]}),
    );
    // Concrete and insulation: densities that differ (and one missing), so no weight.
    let mixed = wall_with(
        &lib,
        &t,
        json!([{"material": "reinforced_concrete", "thickness": 0.2},
               {"material": "mineral_wool", "thickness": 0.1}]),
        json!([[0, 10], [4, 10]]),
    );
    let walls = [Wall::new(&straight), Wall::new(&arc), Wall::new(&mixed)];
    let hosted = [Hosted::new(Placement::new(&door, 0, 1.5))];
    let f = opo_ifc::write_all(&walls, &hosted, &[], &opo_ifc::Options::default()).unwrap();

    let area = quantity(&f, "IFCQUANTITYAREA", "GrossFootprintArea");
    assert_eq!(area.len(), 3, "{area:?}");
    assert!((area[0] - 1.0).abs() < 1e-9, "{area:?}");
    assert!(
        (area[1] - 0.4 * std::f64::consts::PI).abs() < 1e-9,
        "{area:?}"
    );
    assert!((area[2] - 4.0 * 0.3).abs() < 1e-9, "{area:?}");
    // The template lists it as `GrossFootPrintArea`; it is written with IFC's spelling.
    assert!(!f.contains("'GrossFootPrintArea'"));
    // Net footprint and side areas are not measured yet: nothing is written for them.
    for name in [
        "NetFootPrintArea",
        "NetFootprintArea",
        "GrossSideArea",
        "NetSideArea",
    ] {
        assert!(!f.contains(&format!("'{name}'")), "{name}");
    }
    // Weights: the two concrete walls, not the mixed one.
    let weight = quantity(&f, "IFCQUANTITYWEIGHT", "GrossWeight");
    assert_eq!(weight.len(), 2, "{weight:?}");
    assert!(
        (weight[0] - 2500.0 * 5.0 * 0.2 * 3.0).abs() < 1e-6,
        "{weight:?}"
    );
}
