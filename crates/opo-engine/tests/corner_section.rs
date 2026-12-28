//! An object hosted in two walls at a corner (proposal 0072): a vertical section across each
//! wall passes through the opening, so the wall is open between the head and the sill and
//! closed above and below.
//!
//! Needs the built library (`OPO_LIBRARY_BUILD`, or `../library/build`) with `window-corner`;
//! without it the test says so and passes, unless `OPO_REQUIRE_CORNER_LIBRARY` is set.

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement, build_scene, corner_hosts};
use serde_json::{Map, Value, json};

fn build_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("OPO_LIBRARY_BUILD")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../library/build")
        });
    let ready = dir
        .join("library/objects/window-corner/object.ifcx")
        .exists()
        && dir.join("library/objects/wall-block/object.ifcx").exists();
    assert!(
        ready || std::env::var_os("OPO_REQUIRE_CORNER_LIBRARY").is_none(),
        "no library build with window-corner in {}",
        dir.display()
    );
    if !ready {
        eprintln!("skipped: no library build with window-corner");
        return None;
    }
    Some(dir)
}

fn path(p: Value) -> Map<String, Value> {
    json!({ "path": p }).as_object().unwrap().clone()
}

/// The area of the section across wall `wall` at `at` along it.
fn area(scene: &opo_engine::Scene, wall: usize, at: f64) -> f64 {
    scene.walls[wall]
        .section(at)
        .iter()
        .map(|(p, _)| p.area())
        .sum()
}

#[test]
fn a_section_across_each_wall_of_a_corner_window_is_open_between_head_and_sill() {
    let Some(dir) = build_dir() else { return };
    let lib = Library::new(&dir);
    let wall = lib.load(&dir.join("library/objects/wall-block")).unwrap();
    let window = lib
        .load(&dir.join("library/objects/window-corner"))
        .unwrap();
    let ctx = Context::default();
    let none = Map::new();
    let w1 = wall
        .evaluate_in(&lib, &none, &path(json!([[0, 0], [5, 0]])), None, &ctx)
        .unwrap();
    let w2 = wall
        .evaluate_in(&lib, &none, &path(json!([[0, 0], [0, -4]])), None, &ctx)
        .unwrap();
    let hosts = corner_hosts(&w1, &w2, &[]).unwrap().host;
    let win = window
        .evaluate_in(&lib, &none, &none, Some(&hosts), &ctx)
        .unwrap();
    let scene = build_scene(
        &[&w1, &w2],
        &[Placement::new(&win, 0, 0.0).with_second_wall(1)],
        opo_model::Lod::Medium,
    )
    .unwrap();
    // The window is 1.4 m high with a 0.9 m sill in a 3 m wall. Across the opening the section
    // loses most of the wall (the finishes turn into the reveals and keep a little of it), and
    // above and below it the wall is still there.
    for (wall, inside, outside) in [(0, 0.6, 3.5), (1, 0.6, 3.0)] {
        let (a_in, a_out) = (area(&scene, wall, inside), area(&scene, wall, outside));
        assert!(
            a_out - a_in > 0.25 * a_out,
            "wall {wall}: the section across the window is not open: {a_in} against {a_out}"
        );
        assert!(
            a_in > 0.4 * a_out,
            "wall {wall}: the wall above and below the window is gone: {a_in} against {a_out}"
        );
    }
}
