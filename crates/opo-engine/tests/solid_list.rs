//! Added and subtracted solids on a wall in a scene (proposal 0047): the body of the scene
//! wall follows the list, and a bad entry is reported in the wall's notes.

use std::path::{Path, PathBuf};

use opo_engine::{Evaluated, Library, Object, Scene, build_scene};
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

/// The frozen wall template with a `solids` slot added, as the library's template has it.
fn wall_template(lib: &Library) -> Object {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.path().is_dir() {
                copy(&e.path(), &to.join(e.file_name()));
            } else if e.file_name() == "object.ifcx" {
                let text = std::fs::read_to_string(e.path()).unwrap().replace(
                    "\"opo::slots\": [",
                    "\"opo::slots\": [{\"name\": \"solids\", \"type\": \"solid_list\", \
                     \"optional\": true, \"default\": []},",
                );
                std::fs::write(to.join("object.ifcx"), text).unwrap();
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }
    // Built once: the tests run in parallel.
    let to = DIR.get_or_init(|| {
        let to = std::env::temp_dir().join(format!("opo-rs-solid-wall-{}", std::process::id()));
        copy(&fixtures().join("library/templates/IfcWall"), &to);
        to
    });
    lib.load(to).unwrap()
}

/// A box as an inline extrusion: `x`, `y` and `z` ranges in metres.
fn block(x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> Value {
    let p = |a: f64, b: f64| json!([a, b, z[0]]);
    let corners = [p(x[0], y[0]), p(x[1], y[0]), p(x[1], y[1]), p(x[0], y[1])];
    let edge = |i: usize| {
        let (a, b) = (&corners[i], &corners[(i + 1) % 4]);
        let length: f64 = (0..2)
            .map(|k| (b[k].as_f64().unwrap() - a[k].as_f64().unwrap()).powi(2))
            .sum::<f64>()
            .sqrt();
        json!({"degree": 1, "knots": [0.0, 0.0, length, length], "points": [a, b],
               "weights": [1.0, 1.0]})
    };
    json!({"kind": "extrusion", "outer": [edge(0), edge(1), edge(2), edge(3)], "holes": [],
           "direction": [0.0, 0.0, z[1] - z[0]]})
}

/// The wall of elements.rs (plaster, brick, plaster; 4 m along x; z from -0.26 to 3), centred
/// on y = 0, with a list of solids.
fn wall<'a>(lib: &Library, o: &'a Object, solids: Value) -> Evaluated<'a> {
    o.evaluate(
        lib,
        &map(json!({
            "layers": [
                {"material": "plaster", "thickness": 0.02, "function": "finish"},
                {"material": "brick", "thickness": 0.2, "function": "structure", "core": true},
                {"material": "plaster", "thickness": 0.02, "function": "finish"},
            ],
            "base_offset": -0.26,
        })),
        &map(json!({"path": [[0, 0], [4, 0]], "solids": solids})),
        None,
    )
    .unwrap()
}

fn scene(w: &Evaluated) -> Scene {
    build_scene(&[w], &[], Lod::Medium).unwrap()
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-6, "{got} vs {want}");
}

#[test]
fn a_wall_without_a_list_is_as_before() {
    let lib = Library::new(&fixtures());
    let o = wall_template(&lib);
    let r = scene(&wall(&lib, &o, json!([])));
    near(r.walls[0].body.volume(), 4.0 * 0.24 * 3.26);
    assert_eq!(r.walls[0].layer_volumes.len(), 3);
    assert!(r.walls[0].notes.is_empty());
}

#[test]
fn a_subtracted_solid_is_taken_out_of_the_wall_in_the_scene() {
    let lib = Library::new(&fixtures());
    let o = wall_template(&lib);
    // 1 m x 0.12 m x 1 m out of the half of the wall on the left of the path.
    let cut = json!({"op": "subtract", "solid": block([1.0, 2.0], [0.0, 0.12], [1.0, 2.0])});
    let r = scene(&wall(&lib, &o, json!([cut])));
    near(r.walls[0].body.volume(), 4.0 * 0.24 * 3.26 - 0.12);
    // The wall says what the list does not reach; there is no complaint about an entry.
    let notes = r.walls[0].notes.join("\n");
    assert!(
        notes.contains("proposal 0047") && !notes.contains("entry"),
        "{notes}"
    );
}

#[test]
fn an_added_solid_joins_the_wall_in_the_scene() {
    let lib = Library::new(&fixtures());
    let o = wall_template(&lib);
    // A pier 0.3 m x 0.1 m x 2 m against the left face (y from 0.12 to 0.22).
    let pier = json!({"op": "add", "solid": block([1.0, 1.3], [0.12, 0.22], [0.0, 2.0])});
    let r = scene(&wall(&lib, &o, json!([pier])));
    near(r.walls[0].body.volume(), 4.0 * 0.24 * 3.26 + 0.06);
    // The core layer gains it (the pier starts at the core's face: 0.3 x 0.12 x 2 = 0.072 m3 of
    // the pier is over the finish, taken from it) and the layers add up to the wall.
    let v = &r.walls[0].layer_volumes;
    assert_eq!(v.len(), 3);
    near(v.iter().map(|p| p[1]).sum(), 4.0 * 0.24 * 3.26 + 0.06);
}

#[test]
fn a_bad_entry_is_reported_in_the_notes_of_the_wall() {
    let lib = Library::new(&fixtures());
    let o = wall_template(&lib);
    let mut open = block([1.0, 2.0], [0.0, 0.12], [1.0, 2.0]);
    open["outer"].as_array_mut().unwrap().pop();
    let bad = json!({"op": "subtract", "solid": open});
    let r = scene(&wall(&lib, &o, json!([bad])));
    near(r.walls[0].body.volume(), 4.0 * 0.24 * 3.26);
    let notes = r.walls[0].notes.join("\n");
    assert!(notes.contains("entry 1"), "{notes}");
}
