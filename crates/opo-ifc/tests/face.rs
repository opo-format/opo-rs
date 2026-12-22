//! A flat face with no thickness (proposal 0033) is a part of kind `face`: it has an exact
//! area and a normal and no volume, and it is written as a surface model, never as a mesh.

use std::path::PathBuf;

use opo_engine::{Body, Context, Library};
use opo_ifc::Free;
use opo_model::Lod;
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

fn write(values: Value) -> (Vec<opo_engine::Part>, String) {
    let lib = Library::new(&fixtures());
    let object = lib
        .load(&fixtures().join("examples/faces/flat-face"))
        .unwrap();
    let ev = object
        .evaluate_in(&lib, &map(values), &Map::new(), None, &Context::default())
        .unwrap();
    let parts = ev.model(Lod::Medium).unwrap();
    let free = vec![Free::new(&ev, [0.0, 0.0])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    (parts, f)
}

#[test]
fn a_face_has_an_area_and_a_normal_and_no_volume() {
    let (parts, _) = write(json!({"mode": "hole"}));
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].kind(), "face");
    assert!(matches!(parts[0].body, Body::Face { .. }));
    // 1.5 x 2.4 m less a hole of radius 0.2 m, the circle measured as a circle.
    let area = parts[0].area().unwrap();
    assert!(
        (area - (3.6 - std::f64::consts::PI * 0.04)).abs() < 1e-12,
        "{area}"
    );
    assert_eq!(parts[0].normal().unwrap(), [0.0, 1.0, 0.0]);
    assert_eq!(parts[0].volume(), 0.0);
}

#[test]
fn a_solid_beside_a_face_is_two_parts_and_the_volume_is_the_solids() {
    let (parts, _) = write(json!({"mode": "rect", "with_solid": true}));
    let kinds: Vec<_> = parts.iter().map(|p| p.kind()).collect();
    assert_eq!(kinds, ["face", "solid"]);
    let volume: f64 = parts.iter().map(|p| p.volume()).sum();
    assert!((volume - 1.0).abs() < 1e-12);
    assert!(parts[1].area().is_none() && parts[1].normal().is_none());
}

#[test]
fn a_face_is_written_as_a_surface_model_with_arcs_kept() {
    let (_, f) = write(json!({"mode": "arch_hole"}));
    assert!(f.contains("IFCSHELLBASEDSURFACEMODEL(("), "{f}");
    assert!(f.contains("IFCOPENSHELL(("));
    assert!(f.contains("IFCADVANCEDFACE("));
    assert!(f.contains("IFCPLANE("));
    assert!(f.contains("IFCFACEOUTERBOUND(") && f.contains("IFCFACEBOUND("));
    assert!(
        f.contains("IFCRATIONALBSPLINECURVEWITHKNOTS("),
        "arcs stay arcs"
    );
    assert!(f.contains("'Body','SurfaceModel'"));
    assert!(!f.contains("IFCTRIANGULATEDFACESET") && !f.contains("IFCEXTRUDEDAREASOLID"));
}

#[test]
fn a_solid_and_a_face_have_a_representation_each() {
    let (_, f) = write(json!({"mode": "rect", "with_solid": true}));
    assert!(
        f.contains("'SurfaceModel'") && f.contains("'SweptSolid'"),
        "{f}"
    );
}
