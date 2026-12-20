//! Objects that stand on their own: a slab, a column and a stair (opo-rs#118).

use std::path::PathBuf;

use opo_engine::{Context, Evaluated, Library, Object};
use opo_ifc::Free;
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

fn template(lib: &Library, name: &str) -> Object {
    lib.load(&fixtures().join("library/templates").join(name))
        .unwrap()
}

/// The beam template with its class changed to a column, for a vertical member (the library's
/// own column is not built yet).
fn column_template(lib: &Library) -> Object {
    let path = fixtures().join("library/templates/IfcBeam/object.ifcx");
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains("\"class\": \"IfcBeam\""));
    let text = text.replace("\"class\": \"IfcBeam\"", "\"class\": \"IfcColumn\"");
    lib.load_bytes("column", text.as_bytes()).unwrap()
}

fn count(f: &str, entity: &str) -> usize {
    f.matches(&format!("={entity}(")).count()
}

/// A slab of 6 × 4 m and 0.2 m, a column of 0.3 × 0.3 m and 2.8 m, and a stair.
fn written() -> String {
    let lib = Library::new(&fixtures());
    let ctx = Context::default();
    let (slab_t, column_t, stair_t) = (
        template(&lib, "IfcSlab"),
        column_template(&lib),
        template(&lib, "IfcStair"),
    );
    let slab = slab_t
        .evaluate_in(
            &lib,
            &map(json!({"layers": [{"material": "reinforced_concrete", "thickness": 0.2}]})),
            &Map::new(),
            None,
            &ctx,
        )
        .unwrap();
    let column = column_t
        .evaluate_in(
            &lib,
            &map(json!({"width": 0.3, "depth": 0.3})),
            &map(json!({"path": [[0.0, 0.0, 0.0], [0.0, 0.0, 2.8]]})),
            None,
            &ctx,
        )
        .unwrap();
    let stair = stair_t
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &ctx)
        .unwrap();
    let free: Vec<Free<'_, '_>> = vec![
        Free::new(&slab, [0.0, 0.0]),
        Free::new(&column, [1.0, 1.0]),
        Free {
            rotation: 90.0,
            ..Free::new(&stair, [2.0, 0.5])
        },
    ];
    let walls: Vec<&Evaluated<'_>> = Vec::new();
    opo_ifc::write_all(&walls, &[], &free, &opo_ifc::Options::default()).unwrap()
}

#[test]
fn a_slab_a_column_and_a_stair_are_written_as_elements_of_their_classes() {
    let f = written();
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(PathBuf::from(dir).join("free.ifc"), &f).unwrap();
    }
    assert_eq!(count(&f, "IFCSLAB"), 1);
    assert_eq!(count(&f, "IFCCOLUMN"), 1);
    assert_eq!(count(&f, "IFCSTAIR"), 1);
    // Each with its own type object, and all contained in the storey.
    assert_eq!(count(&f, "IFCSLABTYPE"), 1);
    assert_eq!(count(&f, "IFCCOLUMNTYPE"), 1);
    assert_eq!(count(&f, "IFCSTAIRTYPE"), 1);
    assert_eq!(count(&f, "IFCRELCONTAINEDINSPATIALSTRUCTURE"), 1);
    // The slab's one layer is 0.2 m deep; the column is 2.8 m high.
    assert!(
        f.contains("IFCEXTRUDEDAREASOLID(") && f.contains(",0.2);"),
        "{f}"
    );
    assert!(f.contains(",2.8);"), "{f}");
}

#[test]
fn free_objects_are_written_the_same_every_time() {
    assert_eq!(written(), written());
}
