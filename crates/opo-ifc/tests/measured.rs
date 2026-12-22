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
        2,
        "the wall and the slab have densities for all their parts, the door not: {weight:?}"
    );
    // The wall: 3 m³ of concrete at 2500 kg/m³; the slab as above.
    assert!(
        weight.iter().any(|w| (w - 7500.0).abs() < 1e-6),
        "{weight:?}"
    );
    assert!(
        weight.iter().any(|w| (w - 12000.0).abs() < 1e-6),
        "{weight:?}"
    );
    assert_eq!(
        weight.len(),
        quantity(&f, "IFCQUANTITYWEIGHT", "NetWeight").len()
    );
}

#[test]
fn a_walls_lengths_and_areas_come_from_its_solid() {
    let lib = Library::new(&fixtures());
    let ctx = Context::default();
    let none = Map::new();
    let wall_t = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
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
    let walls = [Wall::new(&wall)];
    let opts = opo_ifc::Options::default();
    let one = |f: &str, class: &str, name: &str| {
        let v = quantity(f, class, name);
        assert_eq!(v.len(), 1, "{name}: {v:?}");
        v[0]
    };

    // The template spells the footprint areas as IFC does (`Footprint`); older copies of the
    // fixture used `FootPrint`, so both are read.
    let foot = |f: &str, name: &str| {
        let mut v = quantity(f, "IFCQUANTITYAREA", name);
        v.extend(quantity(
            f,
            "IFCQUANTITYAREA",
            &name.replace("Footprint", "FootPrint"),
        ));
        v
    };

    // Without an opening: 5 m long, 3 m high, 0.2 m thick.
    let f = opo_ifc::write_all(&walls, &[], &[], &opts).unwrap();
    assert!((one(&f, "IFCQUANTITYLENGTH", "Length") - 5.0).abs() < 1e-9);
    assert!((foot(&f, "GrossFootprintArea")[0] - 1.0).abs() < 1e-9);
    assert_eq!(foot(&f, "GrossFootprintArea").len(), 1);
    assert!((foot(&f, "NetFootprintArea")[0] - 1.0).abs() < 1e-9);
    assert!((one(&f, "IFCQUANTITYAREA", "GrossSideArea") - 15.0).abs() < 1e-9);
    assert!((one(&f, "IFCQUANTITYAREA", "NetSideArea") - 15.0).abs() < 1e-9);
    assert!((one(&f, "IFCQUANTITYWEIGHT", "GrossWeight") - 7500.0).abs() < 1e-6);

    // A door reaches the foot of the wall: the side area shrinks by its opening, the net
    // footprint stays (the wall above the door still covers the plan, proposal 0021).
    let hosted = [Hosted::new(Placement::new(&door, 0, 1.5))];
    let f = opo_ifc::write_all(&walls, &hosted, &[], &opts).unwrap();
    assert!((one(&f, "IFCQUANTITYLENGTH", "Length") - 5.0).abs() < 1e-9);
    assert!((one(&f, "IFCQUANTITYAREA", "GrossSideArea") - 15.0).abs() < 1e-9);
    let net_side = one(&f, "IFCQUANTITYAREA", "NetSideArea");
    assert!(net_side < 15.0 - 1.0 && net_side > 10.0, "{net_side}");
    assert!((foot(&f, "NetFootprintArea")[0] - 1.0).abs() < 1e-9);
    let net_weight = one(&f, "IFCQUANTITYWEIGHT", "NetWeight");
    assert!((net_weight - net_side * 0.2 * 2500.0).abs() < 1e-6);
}

#[test]
fn lining_and_panel_properties_of_a_door_are_property_sets() {
    let lib = Library::new(&fixtures());
    let ctx = Context::default();
    let none = Map::new();
    let wall_t = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let wall = wall_t
        .evaluate_in(
            &lib,
            &none,
            &map(json!({"path": [[0, 0], [5, 0]]})),
            None,
            &ctx,
        )
        .unwrap();
    let door = door_t
        .evaluate_in(&lib, &none, &none, Some(&wall.provides().unwrap()), &ctx)
        .unwrap();
    let walls = [Wall::new(&wall)];
    let hosted = [Hosted::new(Placement::new(&door, 0, 1.5))];
    let f = opo_ifc::write_all(&walls, &hosted, &[], &opo_ifc::Options::default()).unwrap();
    let line = |entity: &str| {
        f.lines()
            .find(|l| l.contains(&format!("={entity}(")))
            .unwrap_or_else(|| panic!("no {entity}"))
            .to_string()
    };
    // LiningDepth, LiningThickness, threshold depth (not given), threshold thickness, then
    // the casing at its place (the door's formulas give the sizes).
    let lining = line("IFCDOORLININGPROPERTIES");
    assert!(
        lining.contains(",'Lining',$,0.23000000000000004,0.017,$,0.0,$,$,$,$,0.06,0.01,$,$,$);"),
        "{lining}"
    );
    // PanelDepth, PanelOperation, PanelWidth, PanelPosition.
    let panel = line("IFCDOORPANELPROPERTIES");
    assert!(
        panel.contains(",'Panel',$,0.04,.SWINGING.,1.0,.MIDDLE.,$);"),
        "{panel}"
    );
    assert_eq!(f.matches("IFCDOORLININGPROPERTIES(").count(), 1);
    // IFC lets these sets define a type only: both are in the door type's HasPropertySets,
    // and none is related to the door itself.
    let ty = line("IFCDOORTYPE");
    let id = |l: &str| l.split('=').next().unwrap().to_string();
    assert!(
        ty.contains(&format!(",({},{}),$,$,", id(&lining), id(&panel))),
        "{ty}"
    );
    assert!(
        !f.lines()
            .filter(|l| l.contains("=IFCRELDEFINESBYPROPERTIES("))
            .any(|l| l.contains(&format!(",{});", id(&lining)))
                || l.contains(&format!(",{});", id(&panel)))),
        "a lining or panel set defines an occurrence"
    );
    // A wall has none.
    assert!(!f.contains("IFCWINDOW"));
}

#[test]
fn property_sets_take_values_from_ifc_properties_first() {
    // Proposal 0022: `Pset_DoorLiningProperties` and `Pset_DoorPanelProperties` of the door
    // are written from `bsi::ifc::prop::<name>`, typed by the template; a null is not written.
    let lib = Library::new(&fixtures());
    let ctx = Context::default();
    let none = Map::new();
    let wall_t = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let wall = wall_t
        .evaluate_in(
            &lib,
            &none,
            &map(json!({"path": [[0, 0], [5, 0]]})),
            None,
            &ctx,
        )
        .unwrap();
    let door = door_t
        .evaluate_in(&lib, &none, &none, Some(&wall.provides().unwrap()), &ctx)
        .unwrap();
    let walls = [Wall::new(&wall)];
    let hosted = [Hosted::new(Placement::new(&door, 0, 1.5))];
    let f = opo_ifc::write_all(&walls, &hosted, &[], &opo_ifc::Options::default()).unwrap();
    let set = |name: &str| {
        f.lines()
            .find(|l| l.contains("IFCPROPERTYSET(") && l.contains(&format!(",'{name}',")))
            .unwrap_or_else(|| panic!("no property set {name}"))
            .to_string()
    };
    let property = |line: &str, name: &str| -> String {
        // The set lists its properties as `#n` references.
        let refs = line
            .rsplit_once(",(")
            .unwrap()
            .1
            .trim_end_matches([')', ';']);
        refs.split(',')
            .filter_map(|r| {
                f.lines()
                    .find(|l| l.starts_with(&format!("{}=", r)))
                    .map(str::to_string)
            })
            .find(|l| l.contains(&format!("IFCPROPERTYSINGLEVALUE('{name}',")))
            .unwrap_or_else(|| panic!("no property {name}"))
    };
    let lining = set("Pset_DoorLiningProperties");
    // IFC 4.3 types LiningThickness and ThresholdThickness as non-negative lengths: the door
    // has no threshold, and 0 is not a positive length.
    assert!(property(&lining, "LiningThickness").contains("IFCNONNEGATIVELENGTHMEASURE(0.017)"));
    assert!(property(&lining, "ThresholdThickness").contains("IFCNONNEGATIVELENGTHMEASURE(0.0)"));
    assert!(!f.contains("IFCPOSITIVELENGTHMEASURE(0.0)"));
    assert!(property(&lining, "CasingThickness").contains("IFCPOSITIVELENGTHMEASURE(0.06)"));
    // The door has no threshold: its depth is null and is not written.
    assert!(!lining.is_empty());
    let all: Vec<&str> = f
        .lines()
        .filter(|l| l.contains("'ThresholdDepth'"))
        .collect();
    assert!(all.is_empty(), "{all:?}");
    let panel = set("Pset_DoorPanelProperties");
    assert!(property(&panel, "PanelWidth").contains("IFCNORMALISEDRATIOMEASURE(1.0)"));
    assert!(property(&panel, "PanelOperation").contains("IFCLABEL('SWINGING')"));
    assert!(property(&panel, "PanelPosition").contains("IFCLABEL('MIDDLE')"));
}
