//! A wall is one solid; its layers are drawn, not modelled (decision 0028). The IFC file of a
//! wall with three layers holds one body for the wall and no part for any layer.

use std::path::PathBuf;

use opo_engine::Library;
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

/// Four walls of the class template, each with a front finish, a core and a back finish.
fn room() -> String {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let options = opo_ifc::Options::default();
    let none = Map::new();
    let corners = [[0, 0], [5, 0], [5, 4], [0, 4], [0, 0]];
    let walls: Vec<_> = corners
        .windows(2)
        .map(|c| {
            wall.evaluate_in(
                &lib,
                &none,
                &map(json!({"path": [c[0], c[1]]})),
                None,
                &options.context,
            )
            .unwrap()
        })
        .collect();
    let refs: Vec<_> = walls.iter().collect();
    opo_ifc::write(&refs, &[], &options).unwrap()
}

#[test]
fn layers_of_a_wall_are_not_written_as_bodies_or_parts() {
    let f = room();
    assert_eq!(count(&f, "IFCWALL"), 4);
    // No part, covering or second element stands for a layer.
    for entity in [
        "IFCBUILDINGELEMENTPART",
        "IFCCOVERING",
        "IFCPLATE",
        "IFCMEMBER",
    ] {
        assert_eq!(
            count(&f, entity),
            0,
            "{entity} would be a layer as its own body"
        );
    }
    // One body for each wall: its one extruded or boolean solid, never one per layer. The three
    // layers show only as outlines of areas in the plan view and as the material layer set.
    let solids = count(&f, "IFCEXTRUDEDAREASOLID")
        + count(&f, "IFCBOOLEANRESULT")
        + count(&f, "IFCFACETEDBREP")
        + count(&f, "IFCADVANCEDBREP");
    assert_eq!(
        solids, 4,
        "one solid for each of four walls, not one for each layer"
    );
    assert_eq!(count(&f, "IFCMATERIALLAYER"), 3, "one layer set, shared");
}
