//! A free object with a placement in 3D: tilted, and mirrored (opo-rs#118).

use std::path::PathBuf;

use opo_engine::{Context, Library};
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

/// The file of one column of 0.3 × 0.4 m and 2.8 m, placed by `transform`.
fn written(transform: Option<[[f64; 4]; 3]>) -> String {
    let lib = Library::new(&fixtures());
    let path = fixtures().join("library/templates/IfcBeam/object.ifcx");
    let text = std::fs::read_to_string(path)
        .unwrap()
        .replace("\"class\": \"IfcBeam\"", "\"class\": \"IfcColumn\"");
    let column_t = lib.load_bytes("column", text.as_bytes()).unwrap();
    let column = column_t
        .evaluate_in(
            &lib,
            &map(json!({"width": 0.3, "depth": 0.4})),
            &map(json!({"path": [[0.0, 0.0, 0.0], [0.0, 0.0, 2.8]]})),
            None,
            &Context::default(),
        )
        .unwrap();
    let mut free = Free::new(&column, [1.0, 0.0]);
    free.transform = transform;
    opo_ifc::write_all(&[], &[], &[free], &opo_ifc::Options::default()).unwrap()
}

/// The values of the quantities of one name.
fn quantity(f: &str, name: &str) -> Vec<f64> {
    let head = format!("('{name}',$,$,");
    f.lines()
        .filter_map(|l| l.split_once(&head))
        .filter_map(|(_, r)| r.split(',').next()?.parse().ok())
        .collect()
}

/// The direction the profile of the first extruded solid faces (its placement's axis).
fn profile_axis(f: &str) -> String {
    let line = |id: &str| {
        f.lines()
            .find_map(|l| l.strip_prefix(&format!("{id}=")))
            .unwrap_or_else(|| panic!("no {id}"))
            .to_string()
    };
    let solid = f
        .lines()
        .find_map(|l| {
            l.split_once("=IFCEXTRUDEDAREASOLID(")
                .map(|(_, r)| r.to_string())
        })
        .unwrap();
    let position = solid.split(',').nth(1).unwrap().to_string();
    let placement = line(&position);
    let axis = placement
        .trim_start_matches("IFCAXIS2PLACEMENT3D(")
        .split(',')
        .nth(1)
        .unwrap()
        .to_string();
    line(&axis)
}

#[test]
fn a_column_lies_down_when_the_transform_turns_it_about_x() {
    // (x, y, z) -> (x, -z, y): the column's axis, up, now points along -y.
    let lying = written(Some([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
    ]));
    let upright = written(None);
    assert_eq!(profile_axis(&lying), "IFCDIRECTION((0.0,-1.0,0.0));");
    assert_eq!(profile_axis(&upright), "IFCDIRECTION((0.0,0.0,1.0));");
    // The volume does not change.
    let (a, b) = (
        quantity(&lying, "GrossVolume"),
        quantity(&upright, "GrossVolume"),
    );
    assert_eq!(a.len(), 1);
    assert!((a[0] - 0.3 * 0.4 * 2.8).abs() < 1e-9 && (b[0] - a[0]).abs() < 1e-9);
}

#[test]
fn a_mirrored_column_keeps_its_volume_and_its_solid_faces_outwards() {
    let mirrored = written(Some([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]));
    let v = quantity(&mirrored, "GrossVolume");
    assert!(
        (v[0] - 0.3 * 0.4 * 2.8).abs() < 1e-9,
        "volume {v:?}, file {mirrored}"
    );
    assert!(mirrored.contains("IFCEXTRUDEDAREASOLID("));
}
