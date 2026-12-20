//! Walls along arcs that join other walls, with openings and the other ways walls can meet
//! (proposal 0013 §5): the engine on the conformance fixtures.

use std::path::PathBuf;

use opo_engine::{Evaluated, Library, Object, Placement, build_scene};
use opo_model::Lod;
use serde_json::{Map, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn path(p: serde_json::Value) -> Map<String, serde_json::Value> {
    let mut m = Map::new();
    m.insert("path".into(), p);
    m
}

fn three() -> Map<String, serde_json::Value> {
    json!({"layers": [
        {"material": "plaster", "thickness": 0.1, "function": "finish"},
        {"material": "concrete_block", "thickness": 0.1, "function": "structure", "core": true},
        {"material": "plaster", "thickness": 0.1, "function": "finish"}]})
    .as_object()
    .unwrap()
    .clone()
}

fn load(lib: &Library) -> Object {
    lib.load(&fixtures().join("library/templates/IfcWall"))
        .unwrap()
}

/// A wall of three layers of 0.1 m along `p`.
fn wall_along<'a>(lib: &Library, wall: &'a Object, p: serde_json::Value) -> Evaluated<'a> {
    wall.evaluate(lib, &three(), &path(p), None).unwrap()
}

/// A quarter circle of radius `r`, counter-clockwise from [r, 0].
fn quarter<'a>(lib: &Library, wall: &'a Object, r: f64) -> Evaluated<'a> {
    wall_along(
        lib,
        wall,
        json!({"type": "path", "segments": [
            {"arc": {"start": [r, 0], "end": [0, r], "center": [0, 0], "ccw": true}}]}),
    )
}

fn layer_area(scene: &opo_engine::Scene, wall: usize) -> f64 {
    scene.walls[wall].layers.iter().map(|(p, _)| p.area()).sum()
}

/// Simpson's rule for `f` from `a` to `b`.
#[allow(dead_code)]
fn integrate(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let n = 2000;
    let h = (b - a) / n as f64;
    let mut s = f(a) + f(b);
    for i in 1..n {
        s += f(a + h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    s * h / 3.0
}

#[test]
fn a_door_in_a_curved_wall_that_is_joined_cuts_the_layers_on_the_chord() {
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let arc = quarter(&lib, &wall, 4.0);
    let line = wall_along(&lib, &wall, json!([[4, 0], [8, 0]]));
    let none = Map::new();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let d = door
        .evaluate(&lib, &none, &none, Some(&arc.provides().unwrap()))
        .unwrap();
    let joined = build_scene(&[&arc, &line], &[], Lod::Medium).unwrap();
    let before = layer_area(&joined, 0);
    let half = std::f64::consts::FRAC_PI_2 * 4.0 / 2.0;
    let place = Placement {
        width: Some(1.0),
        ..Placement::new(&d, 0, half)
    };
    let scene = build_scene(&[&arc, &line], &[place], Lod::Medium).unwrap();
    // The same strip goes from the layers as from the wall alone (0.9 m of door void on the
    // chord of a 1.0 m opening: parallel sides, right through).
    let alone = build_scene(&[&arc], &[], Lod::Medium).unwrap();
    let alone_cut = build_scene(
        &[&arc],
        &[Placement {
            width: Some(1.0),
            ..Placement::new(&d, 0, half)
        }],
        Lod::Medium,
    )
    .unwrap();
    let expect = layer_area(&alone, 0) - layer_area(&alone_cut, 0);
    let got = before - layer_area(&scene, 0);
    assert!(expect > 0.2, "{expect}");
    assert!((got - expect).abs() < 5e-6, "{got} vs {expect}");
    // The other wall is untouched, and the solid has its hole.
    assert!((layer_area(&scene, 1) - layer_area(&joined, 1)).abs() < 1e-12);
    assert!(matches!(
        scene.walls[0].body,
        opo_engine::Body::Difference { .. }
    ));
}
