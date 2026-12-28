//! A wall along an arc under a top face (proposal 0024): one plane in plan, in the frame of the
//! start of the path, cuts the wall, its layers and its volume.

use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

fn opo() -> Command {
    Command::new(env!("CARGO_BIN_EXE_opo"))
}

/// The built library next to this repository (`OPO_LIBRARY_BUILD`, or `../library/build`) when
/// its wall types take a top face on a path with arcs. An older build is skipped with a message;
/// where `OPO_REQUIRE_CEILING_LIBRARY` is set (the CI job that builds the library) it fails.
fn library_build() -> Option<PathBuf> {
    let dir = std::env::var_os("OPO_LIBRARY_BUILD")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../library/build")
        });
    let ready = std::fs::read_to_string(dir.join("library/objects/wall-block/object.ifcx"))
        .is_ok_and(|t| t.contains("face_pts"));
    assert!(
        ready || std::env::var_os("OPO_REQUIRE_CEILING_LIBRARY").is_none(),
        "no library build with a top face on arcs in {}",
        dir.display()
    );
    if !ready {
        eprintln!("skipped: no library build with a top face on arcs");
        return None;
    }
    Some(dir)
}

#[test]
fn a_wall_along_an_arc_is_cut_by_its_top_face() {
    let Some(root) = library_build() else { return };
    // An arc from (0, 0) to (6, 0) about (3, -1), clockwise: radius sqrt(10), the angle 2.498 rad,
    // the wall 0.216 m thick about the path. At the start the path runs up and to the right, and
    // the plane is 2.2 m high there, rising 5 degrees to the left. A point of the arc at the
    // angle d from the start and radius r is a distance r cos d - R to the left of the start's
    // tangent, so the mean height over the wall (area weighted, mean radius R + w² / 12 R) is
    // 2.2 + (r sin(a) / a - R) tan 5°, a the angle of the arc.
    let spec = json!({
        "root": root, "walls": [{
            "folder": "library/objects/wall-block",
            "values": {"top_mode": "unconnected", "unconnected_height": 3.0, "top_face_on": true,
                "top_face_height": 2.2, "top_face_slope_along": 0.0, "top_face_slope_across": 5.0},
            "inputs": {"path": {"type": "path", "segments": [
                {"arc": {"start": [0, 0], "end": [6, 0], "center": [3, -1], "ccw": false}}]}}
        }],
        "objects": [], "elements": []
    });
    let dir = std::env::temp_dir().join(format!("opo-arc-face-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (file, out) = (dir.join("spec.json"), dir.join("out.json"));
    std::fs::write(&file, spec.to_string()).unwrap();
    let r = opo()
        .arg("exact")
        .arg(&file)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let wall = &doc["walls"][0];
    assert!(
        wall["notes"].as_array().unwrap().is_empty(),
        "{}",
        wall["notes"]
    );
    let radius = 10f64.sqrt();
    let angle = 2.0 * (3.0 / radius).asin();
    let mean_radius = radius + 0.216 * 0.216 / (12.0 * radius);
    let mean = 2.2 + (mean_radius * angle.sin() / angle - radius) * 5f64.to_radians().tan();
    let expected = angle * radius * 0.216 * mean;
    let volume: f64 = wall["cut"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["volume"].as_f64().unwrap())
        .sum();
    assert!(
        (volume - expected).abs() < 1e-5,
        "{volume} against {expected}"
    );
}

#[test]
fn a_window_in_a_wall_along_an_arc_under_a_top_face_takes_its_part_out_of_the_layers() {
    let Some(root) = library_build() else { return };
    let wall = |objects: Value| {
        json!({
            "root": root, "walls": [{
                "folder": "library/objects/wall-block",
                "values": {"top_mode": "unconnected", "unconnected_height": 3.6,
                    "top_face_on": true, "top_face_height": 3.2, "top_face_slope_along": 0.0,
                    "top_face_slope_across": 5.0},
                "inputs": {"path": {"type": "path", "segments": [
                    {"arc": {"start": [0, 0], "end": [6, 0], "center": [3, -1], "ccw": false}}]}}
            }],
            "objects": objects, "elements": []
        })
    };
    let run = |spec: Value, name: &str| -> Value {
        let dir = std::env::temp_dir().join(format!("opo-arc-face-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, out) = (dir.join("spec.json"), dir.join("out.json"));
        std::fs::write(&file, spec.to_string()).unwrap();
        let r = opo()
            .arg("exact")
            .arg(&file)
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap()
    };
    let total = |doc: &Value| -> f64 {
        doc["walls"][0]["cut"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["volume"].as_f64().unwrap())
            .sum()
    };
    let plain = run(wall(json!([])), "plain");
    let with = run(
        wall(json!([{"folder": "library/objects/window-casement", "wall": 0, "at": 3.0}])),
        "window",
    );
    // The face is 2.8 m high or more over the window, which stands wholly under it. It takes
    // about its opening out of the wall (0.2 m³ or more), and the wall says that the volume is
    // measured on chords.
    assert!(total(&with) > 1.0 && total(&plain) - total(&with) > 0.2);
    assert!(
        with["walls"][0]["notes"].to_string().contains("512 chords"),
        "{}",
        with["walls"][0]["notes"]
    );
}

/// A section through a window in a wall along an arc under a sloping top shows the cut wall above
/// and below the window, with its hatch, as one through a level top does.
#[test]
fn a_section_through_a_window_in_a_sloping_curved_wall_shows_the_wall_above_and_below() {
    let Some(root) = library_build() else { return };
    let spec = |face: bool| {
        json!({
            "root": root, "walls": [{
                "folder": "library/objects/wall-block",
                "values": {"top_mode": "unconnected", "unconnected_height": 3.6,
                    "top_face_on": face, "top_face_height": 3.2, "top_face_slope_along": 0.0,
                    "top_face_slope_across": 5.0},
                "inputs": {"path": {"type": "path", "segments": [
                    {"arc": {"start": [0, 0], "end": [6, 0], "center": [3, -1], "ccw": false}}]}}
            }],
            "objects": [{"folder": "library/objects/window-casement", "wall": 0, "at": 3.0}],
            "elements": []
        })
    };
    // The hatch lines of the cut wall: the number of hatched areas that lie above the window
    // (the wall's head) and below it (its sill wall) is what the section must show.
    let hatched = |face: bool, name: &str| -> usize {
        let dir = std::env::temp_dir().join(format!("opo-arc-sec-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, out) = (dir.join("spec.json"), dir.join("out.svg"));
        std::fs::write(&file, spec(face).to_string()).unwrap();
        let r = opo()
            .args(["section"])
            .arg(&file)
            .args(["--axis", "x", "--at", "1.57", "-o"])
            .arg(&out)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let svg = std::fs::read_to_string(&out).unwrap();
        // Each cut area of the wall is a filled path with the wall's hatch pattern.
        svg.matches("url(#").count()
    };
    let level = hatched(false, "level");
    let sloping = hatched(true, "sloping");
    assert!(level >= 2, "a level top shows {level} hatched areas");
    assert!(sloping >= 2, "a sloping top shows {sloping} hatched areas");
}

/// A section through a door in a wall along an arc keeps the cut wall above the door head, with
/// its layers hatched (opo-rs#572); before, the layers lost the whole column of the door.
#[test]
fn a_section_through_a_door_in_a_curved_wall_keeps_the_wall_above_the_head() {
    let Some(root) = library_build() else { return };
    let dir = std::env::temp_dir().join(format!("opo-arc-door-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (file, out) = (dir.join("spec.json"), dir.join("out.svg"));
    let spec = json!({
        "root": root, "walls": [{
            "folder": "library/objects/wall-brick-cavity",
            "values": {"top_mode": "unconnected", "unconnected_height": 2.6},
            "inputs": {"path": {"type": "path", "segments": [
                {"arc": {"start": [0, 0], "end": [6, 0], "center": [3, -1], "ccw": false}}]}}
        }],
        "objects": [{"folder": "library/objects/door-single-swing", "wall": 0, "at": 3.0}],
        "elements": []
    });
    std::fs::write(&file, spec.to_string()).unwrap();
    let r = opo()
        .args(["section"])
        .arg(&file)
        .args(["--axis", "x", "--at", "2.0", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let svg = std::fs::read_to_string(&out).unwrap();
    // Three layers of the wall above the head, hatched (one hatched area before the fix).
    assert!(
        svg.matches("url(#").count() >= 3,
        "the wall above the door lost its hatch"
    );
}
