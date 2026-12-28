//! The leaves of a door move apart from its frame (opo-rs#550): `Hosted::with_leaf_offset`.

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Hosted, Wall};
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

/// The door in a 5 m wall, written with its leaves `offset` metres off their place.
fn written(offset: f64) -> String {
    let lib = Library::new(&fixtures());
    let wall_t = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let ctx = Context::default();
    let none = Map::new();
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
    let hosted = [Hosted::new(Placement::new(&door, 0, 1.5)).with_leaf_offset(offset)];
    let f = opo_ifc::write_all(
        &[Wall::new(&wall)],
        &hosted,
        &[],
        &opo_ifc::Options::default(),
    )
    .unwrap();
    // OPO_DUMP_DIR: keep the files, to look at them in another program.
    if let Some(dir) = std::env::var_os("OPO_DUMP_DIR") {
        std::fs::write(
            PathBuf::from(dir).join(format!("door-leaf-{offset}.ifc")),
            &f,
        )
        .unwrap();
    }
    f
}

#[test]
fn only_the_leaves_move_and_nothing_else_does() {
    let (here, moved) = (written(0.0), written(0.05));
    assert_eq!(here, written(0.0), "no offset: nothing changes");
    assert_ne!(here, moved, "the leaves are somewhere else");
    // The same entities, and the wall and its opening unchanged: only solids of the door differ.
    let count = |f: &str| f.lines().count();
    assert_eq!(count(&here), count(&moved));
    let opening = |f: &str| {
        f.lines()
            .filter(|l| l.contains("IFCOPENINGELEMENT") || l.contains("IFCWALL("))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(opening(&here), opening(&moved));
}
