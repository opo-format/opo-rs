//! A wall that ends under a sloping or level top (proposals 0019 and 0024) when it is cut against
//! other elements (proposal 0011): the layers follow the wall's own shape, so a wall under a roof
//! or a slab shares no space with it.

use std::path::PathBuf;

use opo_engine::{Body, Evaluated, Library, Object, SceneInput, build_scene, build_scene_with};
use opo_model::Lod;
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

fn near(got: f64, want: f64) {
    assert!(
        (got - want).abs() <= 1e-6 * want.abs().max(1e-3),
        "{got} vs {want}"
    );
}

fn rect(x: [f64; 2], y: [f64; 2]) -> Value {
    json!([[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]])
}

fn template(lib: &Library, name: &str) -> Object {
    lib.load(&fixtures().join(name)).unwrap()
}

/// A wall of plaster 0.02, brick 0.2 (core) and plaster 0.02, 4 m long along x from z = 0, with
/// its top as the face `face`.
fn wall<'a>(lib: &Library, o: &'a Object, face: Value) -> Evaluated<'a> {
    let mut v = map(json!({
        "layers": [
            {"material": "plaster", "thickness": 0.02, "function": "finish"},
            {"material": "brick", "thickness": 0.2, "function": "structure", "core": true},
            {"material": "plaster", "thickness": 0.02, "function": "finish"},
        ],
        "top_mode": "unconnected", "unconnected_height": 8,
        "top_face_on": true,
    }));
    v.extend(map(face));
    o.evaluate(lib, &v, &map(json!({"path": [[0, 0], [4, 0]]})), None)
        .unwrap()
}

/// A slab 0.26 thick (screed 0.06, concrete 0.2) with its top at z = `top`.
fn slab<'a>(lib: &Library, o: &'a Object, boundary: Value, top: f64) -> Evaluated<'a> {
    o.evaluate(
        lib,
        &map(json!({
            "layers": [
                {"material": "screed", "thickness": 0.06, "function": "finish"},
                {"material": "concrete", "thickness": 0.2, "function": "structure", "core": true},
            ],
            "elevation_offset": top,
        })),
        &map(json!({"boundary": boundary})),
        None,
    )
    .unwrap()
}

#[test]
fn a_wall_under_a_slab_ends_at_its_underside_and_shares_no_space() {
    let lib = Library::new(&fixtures());
    let (wo, so) = (
        template(&lib, "examples/walls/top-line-wall"),
        template(&lib, "library/templates/IfcSlab"),
    );
    let w = wall(&lib, &wo, json!({"top_face_height": 3}));
    let s = slab(&lib, &so, rect([-1.0, 5.0], [-1.0, 1.0]), 3.26);
    let r = build_scene_with(
        &SceneInput::new(Lod::Medium)
            .with_walls(&[&w])
            .with_others(&[&s]),
    )
    .unwrap();
    let cut: Vec<f64> = r.walls[0].cut.iter().map(|p| p.volume).collect();
    // The wall is as high as the face (3 m), not as high as its flat top (8 m).
    near(cut[0], 0.02 * 4.0 * 3.0);
    near(cut[1], 0.2 * 4.0 * 3.0);
    near(cut[2], 0.02 * 4.0 * 3.0);
    // The slab keeps all of itself: nothing of the wall reaches into it.
    let full = 6.0 * 2.0;
    near(r.elements[0].layers[0].volume, 0.06 * full);
    near(r.elements[0].layers[1].volume, 0.2 * full);
}

#[test]
fn a_wall_under_a_roof_slope_follows_the_slope() {
    // The top rises 45 degrees along the path from 3 m: 3 + s, 7 m at the far end.
    let lib = Library::new(&fixtures());
    let (wo, so) = (
        template(&lib, "examples/walls/top-line-wall"),
        template(&lib, "library/templates/IfcSlab"),
    );
    let w = wall(
        &lib,
        &wo,
        json!({"top_face_height": 3, "top_face_slope_along": 45}),
    );
    // A slab far from the wall, so that the cuts run but touch nothing.
    let s = slab(&lib, &so, rect([10.0, 12.0], [10.0, 12.0]), 3.26);
    let r = build_scene_with(
        &SceneInput::new(Lod::Medium)
            .with_walls(&[&w])
            .with_others(&[&s]),
    )
    .unwrap();
    let cut: Vec<f64> = r.walls[0].cut.iter().map(|p| p.volume).collect();
    let area = 3.0 * 4.0 + 0.5 * 4.0 * 4.0;
    near(cut[1], 0.2 * area);
    near(cut[0], 0.02 * area);
    // Its solid agrees with its volume.
    let sections = r.walls[0].cut[1].trimmed.as_ref().unwrap();
    near(sections.iter().map(|c| c.volume()).sum::<f64>(), 0.2 * area);
}

#[test]
fn a_walls_solid_keeps_its_top_face_for_a_reader_that_takes_the_solid_before_its_openings() {
    let lib = Library::new(&fixtures());
    let wo = template(&lib, "examples/walls/top-line-wall");
    // A face rising 45 degrees to the left of the path: over the wall's thickness (0.24 m,
    // its centre on the path) it averages the height on the path, 3 m.
    let w = wall(
        &lib,
        &wo,
        json!({"top_face_height": 3, "top_face_slope_across": 45}),
    );
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let Body::Difference { from, .. } = &scene.walls[0].body else {
        panic!("the wall's solid is a difference");
    };
    near(from.volume(), 0.24 * 4.0 * 3.0);
}
