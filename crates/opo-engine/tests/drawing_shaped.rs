//! Plans and sections through walls under a top line or a top face, or over a bottom line
//! (proposals 0019 and 0024): the drawing is as high as the wall where it is cut, and agrees
//! with the wall's own section ([`opo_engine::SceneWall::section`]).

use std::path::PathBuf;

use opo_engine::cuts::DrawingCut;
use opo_engine::{Context, Evaluated, Library, Object, build_scene, scene_drawing};
use opo_model::Lod;
use opo_recipe::Area;
use serde_json::{Map, Value, json};

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn object(m: &Value) -> Map<String, Value> {
    m.as_object().cloned().unwrap_or_default()
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-6, "{got} vs {want}");
}

fn load() -> (Library, Object) {
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let wall = lib
        .load(&spec().join("conformance/fixtures/examples/walls/top-line-wall"))
        .unwrap();
    (lib, wall)
}

fn one_layer() -> Value {
    json!([{"material": "concrete_block", "thickness": 0.2, "function": "structure", "core": true}])
}

fn wall<'a>(lib: &Library, o: &'a Object, values: Value, inputs: Value) -> Evaluated<'a> {
    o.evaluate_in(
        lib,
        &object(&values),
        &object(&inputs),
        None,
        &Context::default(),
    )
    .unwrap()
}

/// The area that a plane cuts through the scene of one wall.
fn drawn(w: &Evaluated<'_>, plane: DrawingCut) -> f64 {
    scene_drawing(&[w], &[], &[], Lod::Medium, &[], &[], plane)
        .unwrap()
        .iter()
        .map(|r| r.region.unsigned_area())
        .sum()
}

/// The area of the wall's own section across it at a distance along a straight path on x.
fn own_section(w: &Evaluated<'_>, at: f64) -> f64 {
    let scene = build_scene(&[w], &[], Lod::Medium).unwrap();
    scene.walls[0]
        .section(at)
        .iter()
        .map(|(p, _)| p.area())
        .sum()
}

#[test]
fn a_gable_wall_is_drawn_as_high_as_its_top_line() {
    let (lib, o) = load();
    let w = wall(
        &lib,
        &o,
        json!({}),
        json!({"path": [[0, 0], [6, 0]], "top_line": [[0, 3], [3, 4.5], [6, 3]]}),
    );
    for at in [0.5, 1.5, 3.0, 4.5] {
        near(drawn(&w, DrawingCut::SectionX(at)), own_section(&w, at));
    }
    // Along the wall, inside one layer: the gable in elevation, 6 m by 3 m with a triangle
    // 1.5 m high on top.
    near(
        drawn(&w, DrawingCut::SectionY(0.0137)),
        6.0 * 3.0 + 6.0 * 1.5 / 2.0,
    );
    // A plan at 3.75 m cuts the wall from 1.5 m to 4.5 m along it; the wall is 0.23 m thick.
    near(drawn(&w, DrawingCut::Plan(3.75)), 3.0 * 0.23);
    near(drawn(&w, DrawingCut::Plan(4.6)), 0.0);
}

#[test]
fn a_ramp_wall_is_drawn_from_its_bottom_line() {
    let (lib, o) = load();
    let w = wall(
        &lib,
        &o,
        json!({"layers": one_layer()}),
        json!({"path": [[0, 0], [6, 0]], "bottom_line": [[0, 0], [6, 2]]}),
    );
    for at in [1.0, 3.0, 5.0] {
        near(drawn(&w, DrawingCut::SectionX(at)), own_section(&w, at));
    }
    // Along the wall: 6 m by 3 m less the triangle under the ramp, 6 m by 2 m.
    near(drawn(&w, DrawingCut::SectionY(0.0137)), 18.0 - 6.0);
}

#[test]
fn a_wall_under_a_top_face_is_drawn_sloped() {
    let (lib, o) = load();
    for (slopes, want) in [
        (json!({"top_face_slope_across": 30}), 0.2 * 3.0),
        (json!({"top_face_slope_along": 45}), 0.2 * 5.0),
    ] {
        let mut values = object(&json!({
            "layers": one_layer(), "top_mode": "unconnected", "unconnected_height": 8,
            "top_face_on": true, "top_face_height": 3
        }));
        values.extend(object(&slopes));
        let w = wall(
            &lib,
            &o,
            Value::Object(values),
            json!({"path": [[0, 0], [5, 0]]}),
        );
        near(drawn(&w, DrawingCut::SectionX(2.0)), want);
        near(drawn(&w, DrawingCut::SectionX(2.0)), own_section(&w, 2.0));
    }
}

#[test]
fn a_bent_wall_is_drawn_as_high_as_its_line_on_each_leg() {
    let (lib, o) = load();
    let w = wall(
        &lib,
        &o,
        json!({"layers": one_layer()}),
        json!({
            "path": [[0, 0], [4, 0], [4, 3]],
            "top_line": [[0, 2], [3.5, 3], [4.5, 3], [7, 4]]
        }),
    );
    // Across the first leg 1.75 m along the path: 2.5 m high; across the second leg 1.75 m
    // along it (5.75 m along the path): 3.5 m high. The wall is 0.2 m thick.
    near(drawn(&w, DrawingCut::SectionX(1.75)), 0.2 * 2.5);
    near(drawn(&w, DrawingCut::SectionY(1.75)), 0.2 * 3.5);
}
