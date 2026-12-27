//! Materials: layer sets for walls and slabs, constituent sets for the rest (opo-rs#101).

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

fn count(f: &str, entity: &str) -> usize {
    f.matches(&format!("={entity}(")).count()
}

/// A wall of two layers with a door, and a slab of one layer.
fn written() -> String {
    let lib = Library::new(&fixtures());
    let ctx = Context::default();
    let wall_t = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let slab_t = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    let none = Map::new();
    let layers = json!({"layers": [
        {"material": "gypsum_board", "thickness": 0.0125},
        {"material": "reinforced_concrete", "thickness": 0.2}
    ]});
    let walls: Vec<_> = [[0, 0, 4, 0], [4, 0, 4, 3]]
        .iter()
        .map(|c| {
            wall_t
                .evaluate_in(
                    &lib,
                    &map(layers.clone()),
                    &map(json!({"path": [[c[0], c[1]], [c[2], c[3]]]})),
                    None,
                    &ctx,
                )
                .unwrap()
        })
        .collect();
    let door = door_t
        .evaluate_in(
            &lib,
            &none,
            &none,
            Some(&walls[0].provides().unwrap()),
            &ctx,
        )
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
    let wall_list: Vec<Wall<'_, '_>> = walls.iter().map(Wall::new).collect();
    let hosted = [Hosted::new(Placement::new(&door, 0, 1.5))];
    let free = [Free::new(&slab, [0.0, 0.0])];
    opo_ifc::write_all(&wall_list, &hosted, &free, &opo_ifc::Options::default()).unwrap()
}

#[test]
fn walls_and_slabs_have_layer_set_usages_and_other_objects_constituent_sets() {
    let f = written();
    // Every unit the file uses is written out, the mass unit as a gram with a kilo prefix.
    assert!(f.contains("IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.)"), "{f}");
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(PathBuf::from(dir).join("materials.ifc"), &f).unwrap();
    }
    // The two walls have the same layers: one layer set, two usages. The slab has its own.
    assert_eq!(count(&f, "IFCMATERIALLAYERSET"), 2);
    assert_eq!(count(&f, "IFCMATERIALLAYERSETUSAGE"), 3);
    assert_eq!(count(&f, "IFCMATERIALLAYER"), 3);
    assert!(f.contains("=IFCMATERIALLAYER(#"), "{f}");
    assert!(f.contains(",0.0125,$,$,$,$,$);"));
    assert!(f.contains(",.AXIS2.,.NEGATIVE.,"), "a wall's direction");
    assert!(f.contains(",.AXIS3.,.NEGATIVE.,"), "a slab's direction");
    // Each material is made once, however many layers use it.
    let materials: Vec<&str> = f.lines().filter(|l| l.contains("=IFCMATERIAL(")).collect();
    let mut unique = materials.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(materials.len(), unique.len(), "{materials:?}");
    // The door's parts give a constituent set.
    assert_eq!(count(&f, "IFCMATERIALCONSTITUENTSET"), 1);
    assert!(count(&f, "IFCMATERIALCONSTITUENT") >= 2);
    // Each constituent names the solids of its part: one shape aspect of the same name, with
    // its own representation that lists solids already in the door's Body.
    let constituents = f
        .lines()
        .filter(|l| l.contains("=IFCMATERIALCONSTITUENT("))
        .count();
    assert_eq!(count(&f, "IFCSHAPEASPECT"), constituents, "{f}");
    for line in f.lines().filter(|l| l.contains("=IFCMATERIALCONSTITUENT(")) {
        let name = line.split('(').nth(1).unwrap().split(',').next().unwrap();
        assert!(
            f.contains(&format!(",{name},$,.T.,#")),
            "an aspect for {name}"
        );
    }
    // Walls, door and slab are each related to their material.
    assert_eq!(count(&f, "IFCRELASSOCIATESMATERIAL"), 4);
}
