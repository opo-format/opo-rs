//! `opo scene --view plan` with objects standing on the floor (`at` [x, y] and `angle`, with
//! no wall and no element): their plan is drawn where they stand, turned by `angle`.

use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

/// The built library next to this repository (`OPO_LIBRARY_BUILD`, or `../library/build`) when
/// it has the objects these tests use. Where `OPO_REQUIRE_CEILING_LIBRARY` is set (the CI job
/// that builds the library) a missing build is a failure, otherwise the test is skipped.
fn library_build() -> Option<PathBuf> {
    let dir = std::env::var_os("OPO_LIBRARY_BUILD")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../library/build")
        });
    let ready = ["furniture-table", "wall-block"].into_iter().all(|id| {
        dir.join(format!("library/objects/{id}/object.ifcx"))
            .exists()
    });
    assert!(
        ready || std::env::var_os("OPO_REQUIRE_CEILING_LIBRARY").is_none(),
        "no library build with the objects of this test at {}",
        dir.display()
    );
    if !ready {
        eprintln!("skipped: no library build at {}", dir.display());
    }
    ready.then_some(dir)
}

fn plan(name: &str, spec: &Value) -> String {
    let file = std::env::temp_dir().join(format!("opo-room-{name}-{}.json", std::process::id()));
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("scene")
        .arg(&file)
        .args(["--view", "plan"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// The points of the lines in the group `name`, as drawn (the y of the SVG is down).
fn group_points(svg: &str, name: &str) -> Vec<[f64; 2]> {
    let open = format!("<g class=\"{name}\">");
    let mut out = Vec::new();
    let mut rest = svg;
    while let Some(i) = rest.find(&open) {
        rest = &rest[i + open.len()..];
        let end = rest.find("</g>").unwrap();
        let mut part = &rest[..end];
        while let Some(k) = part.find("points=\"") {
            part = &part[k + 8..];
            let e = part.find('"').unwrap();
            for pt in part[..e].split_whitespace() {
                if let Some((x, y)) = pt.split_once(',') {
                    out.push([x.parse().unwrap(), y.parse().unwrap()]);
                }
            }
        }
    }
    out
}

#[test]
fn an_object_on_the_floor_is_drawn_where_it_stands() {
    let Some(build) = library_build() else {
        return;
    };
    let spec = |at: [f64; 2], angle: f64| {
        json!({
            "root": build,
            "walls": [{"folder": "library/objects/wall-block",
                       "inputs": {"path": [[0, 0], [6, 0], [6, 4], [0, 4], [0, 0]]}}],
            "objects": [{"folder": "library/objects/furniture-table", "at": at, "angle": angle}]
        })
    };
    let middle = |svg: &str| {
        let pts = group_points(svg, "free-object-0");
        assert!(!pts.is_empty(), "the table is not drawn");
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in &pts {
            for i in 0..2 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        (
            [(lo[0] + hi[0]) / 2.0, -(lo[1] + hi[1]) / 2.0],
            [hi[0] - lo[0], hi[1] - lo[1]],
        )
    };
    let at = [2.0, 1.5];
    let (mid, size) = middle(&plan("a", &spec(at, 0.0)));
    // The table's origin is not its middle: turned by 90° about `at`, the middle of its box
    // turns with it, and the sides of its box swap.
    let (mid90, size90) = middle(&plan("b", &spec(at, 90.0)));
    let want = [at[0] - (mid[1] - at[1]), at[1] + (mid[0] - at[0])];
    assert!(
        (mid90[0] - want[0]).abs() < 0.02 && (mid90[1] - want[1]).abs() < 0.02,
        "{mid90:?}, wanted {want:?}"
    );
    assert!(
        (size[0] - size90[1]).abs() < 0.02 && (size[1] - size90[0]).abs() < 0.02,
        "{size:?} {size90:?}"
    );
    // It stands in the room, not at the origin.
    assert!(
        (mid[0] - at[0]).abs() < 1.0 && (mid[1] - at[1]).abs() < 1.0,
        "{mid:?}"
    );
}

/// `opo section` cuts objects standing on the floor too: a plane through a table draws its top.
#[test]
fn a_section_cuts_an_object_on_the_floor() {
    let Some(build) = library_build() else {
        return;
    };
    let section = |objects: Value| {
        let file = std::env::temp_dir().join(format!("opo-room-sec-{}.json", std::process::id()));
        let spec = json!({
            "root": build,
            "walls": [{
                "folder": "library/objects/wall-block",
                "inputs": {"path": [[0.0, 0.0], [4.0, 0.0]]},
                "values": {"top_mode": "unconnected", "unconnected_height": 2.6}
            }],
            "objects": objects,
        });
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "y", "--at", "1.5"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let empty = section(json!([]));
    let with = section(json!([{
        "folder": "library/objects/furniture-table", "at": [2.0, 1.5], "angle": 0
    }]));
    assert!(
        with.matches("<path").count() + with.matches("<polygon").count()
            > empty.matches("<path").count() + empty.matches("<polygon").count(),
        "the table is not in the section"
    );
}

/// An object that names its host in a section (`element`, a ceiling in `elements`) sits in the
/// underside of that ceiling, as in the ceiling plan: the drawing differs from the same object
/// with no host, which sits at the storey height.
#[test]
fn a_section_puts_a_light_in_the_ceiling_it_names() {
    let Some(build) = library_build() else {
        return;
    };
    let section = |host: bool| {
        let file = std::env::temp_dir().join(format!(
            "opo-room-sec-host-{}-{host}.json",
            std::process::id()
        ));
        let mut light = json!({
            "folder": "library/objects/light-fixture", "at": [2.0, 1.5], "angle": 0,
            "values": {"kind": "downlight"}
        });
        if host {
            light["element"] = json!(0);
        }
        let spec = json!({
            "root": build,
            "walls": [{
                "folder": "library/objects/wall-block",
                "inputs": {"path": [[0.0, 0.0], [4.0, 0.0]]},
                "values": {"top_mode": "unconnected", "unconnected_height": 2.6}
            }],
            "elements": [{
                "folder": "library/objects/covering-suspended-ceiling",
                "values": {"height": 2.4},
                "inputs": {"boundary": [[0.1, 0.1], [3.9, 0.1], [3.9, 2.9], [0.1, 2.9]]}
            }],
            "objects": [light],
        });
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "y", "--at", "1.5"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    assert_ne!(
        section(true),
        section(false),
        "the light does not sit in the ceiling it names"
    );
}

/// A curved or hollow part (the washbasin's bowl is a difference of curved solids) is drawn in
/// a section, and nothing is left out without being named on stderr.
#[test]
fn a_section_draws_a_hollow_curved_part() {
    let build = std::env::var_os("OPO_LIBRARY_BUILD")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../library/build")
        });
    if !build
        .join("library/objects/sanitary-washbasin/object.ifcx")
        .exists()
    {
        assert!(
            std::env::var_os("OPO_REQUIRE_CEILING_LIBRARY").is_none(),
            "no library build at {}",
            build.display()
        );
        eprintln!("skipped: no library build at {}", build.display());
        return;
    }
    let file = std::env::temp_dir().join(format!("opo-basin-sec-{}.json", std::process::id()));
    let spec = json!({
        "root": build,
        "walls": [],
        "objects": [{"folder": "library/objects/sanitary-washbasin", "at": [0.0, 0.0], "angle": 0}],
    });
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("section")
        .arg(&file)
        .args(["--axis", "x", "--at", "0.0"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("left out"), "{err}");
    let svg = String::from_utf8(out.stdout).unwrap();
    assert!(svg.matches("<path").count() + svg.matches("<polygon").count() > 0);
}

/// A section through a scene draws what lies beyond the cut in thin lines: a table past the
/// cut shows although the plane does not reach it, and the lines of a wall do not cross it.
#[test]
fn a_section_draws_what_lies_beyond_the_cut() {
    let Some(build) = library_build() else {
        return;
    };
    let section = |name: &str, objects: Value| -> String {
        let file =
            std::env::temp_dir().join(format!("opo-beyond-{name}-{}.json", std::process::id()));
        let spec = json!({
            "root": build,
            "walls": [{"folder": "library/objects/wall-block", "inputs": {"path": [[0.0, 0.0], [0.0, 3.0]]}}],
            "objects": objects,
        });
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "x", "--at", "0.0"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let without = section("without", json!([]));
    let with = section(
        "with",
        json!([{"folder": "library/objects/furniture-table", "at": [2.0, 1.5], "angle": 0}]),
    );
    // The table stands beyond the cut: its lines are in the drawing, and are not hatched.
    assert!(
        with.len() > without.len() + 200,
        "the table beyond the cut is not drawn"
    );
    assert_eq!(
        with.matches("<pattern").count(),
        without.matches("<pattern").count(),
        "nothing beyond the cut is cut or hatched"
    );
}

/// A round wall is in the plan of a sheet (a scene with a slab or objects on the floor); a wall
/// with curved edges used to drop out of it without a word.
#[test]
fn a_round_wall_is_in_the_plan_of_a_sheet() {
    let Some(build) = library_build() else {
        return;
    };
    let file = std::env::temp_dir().join(format!("opo-round-sheet-{}.json", std::process::id()));
    let spec = json!({
        "root": build,
        "walls": [{
            "folder": "library/objects/wall-block",
            "values": {"unconnected_height": 3.0, "top_mode": "unconnected"},
            "inputs": {"path": {"type": "path", "closed": true, "segments": [
                {"arc": {"start": [3.0, 0.0], "end": [3.0, 0.0], "center": [0.0, 0.0], "ccw": true}}]}},
        }],
        "objects": [{"folder": "library/objects/furniture-table", "at": [0.0, 0.0], "angle": 0}],
    });
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("scene")
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8(out.stdout).unwrap();
    // The wall's hatch and outline reach the whole circle: the drawing is about 6 m wide.
    assert!(
        svg.contains("<pattern") || svg.matches("<path").count() > 3,
        "{svg:.400}"
    );
    let vb = svg
        .split("viewBox=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let w: f64 = vb.split_whitespace().nth(2).unwrap().parse().unwrap();
    assert!(
        w > 5.5,
        "the round wall is missing: the drawing is {w} m wide"
    );
}

/// A section through a window cuts the wall above its head and under its sill, as the wall's own
/// section gives it: the layers of the wall are cut in more than the two areas (front, back) of a
/// wall with no opening where the plane passes.
#[test]
fn a_section_through_a_window_cuts_the_wall_above_and_below() {
    let Some(build) = library_build() else {
        return;
    };
    let regions = |at: f64| -> usize {
        let file =
            std::env::temp_dir().join(format!("opo-window-sec-{at}-{}.json", std::process::id()));
        let spec = json!({
            "root": build,
            "walls": [{"folder": "library/objects/wall-block", "values": {"unconnected_height": 2.6, "top_mode": "unconnected"},
                       "inputs": {"path": [[0.0, 0.0], [4.0, 0.0]]}}],
            "objects": [{"folder": "library/objects/window-casement", "wall": 0, "at": 2.0, "height": 0.9}],
        });
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "x", "--at", &at.to_string()])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .unwrap()
            .matches("<clipPath")
            .count()
    };
    let at_the_window = regions(2.0);
    let away = regions(0.5);
    assert!(
        at_the_window > away,
        "the wall above and under the window is not cut: {at_the_window} areas, {away} away from it"
    );
}

/// A stair cut along its flight is one area in one material: no line between the waist and the
/// steps, also where a step's corner lies on the middle of the edge of the next piece.
#[test]
fn a_stair_section_is_one_area_with_no_line_between_its_steps() {
    let Some(build) = library_build() else {
        return;
    };
    let file = std::env::temp_dir().join(format!("opo-stair-sec-{}.json", std::process::id()));
    let spec = json!({
        "root": build,
        "objects": [{"folder": "library/objects/stair-straight", "at": [1.0, 0.9], "angle": 90.0}],
    });
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("section")
        .arg(&file)
        .args(["--axis", "x", "--at", "1.0"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8(out.stdout).unwrap();
    // The outline of the cut (the heavy stroke) is one closed ring.
    let rings: usize = svg
        .split("<path ")
        .filter(|p| p.contains("stroke-width=\"0.0175\""))
        .map(|p| p.split("stroke-width").next().unwrap().matches('Z').count())
        .sum();
    assert_eq!(rings, 1, "the stair's cut is {rings} areas, not one");
}

/// A roof on its own is drawn in plan, seen from above (its outline and the line where its
/// slopes meet), not as an empty sheet.
#[test]
fn a_roof_on_its_own_has_a_plan() {
    let Some(build) = library_build() else {
        return;
    };
    let file = std::env::temp_dir().join(format!("opo-roof-plan-{}.json", std::process::id()));
    let spec = json!({
        "root": build,
        "elements": [{"folder": "library/objects/roof-pitched",
                      "inputs": {"boundary": [[0.0, 0.0], [6.0, 0.0], [6.0, 5.0], [0.0, 5.0]]}}],
    });
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("scene")
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8(out.stdout).unwrap();
    assert!(
        svg.matches("<polyline").count() >= 1,
        "the plan of a roof on its own is empty"
    );
}

/// A wall seen beyond the cut shows its outline and its openings, not the lines where the
/// solid it is made of is split into pieces (long diagonals across the face).
#[test]
fn a_wall_behind_the_cut_has_no_lines_across_its_face() {
    let Some(build) = library_build() else {
        return;
    };
    let file = std::env::temp_dir().join(format!("opo-wall-beyond-{}.json", std::process::id()));
    let wall = |path: serde_json::Value| {
        json!({"folder": "library/objects/wall-brick-cavity",
               "values": {"top_mode": "unconnected", "unconnected_height": 6.0},
               "inputs": {"path": path}})
    };
    let spec = json!({
        "root": build,
        "walls": [
            wall(json!([[9.813, 0.187], [0.187, 0.187]])),
            json!({"folder": "library/objects/wall-brick-cavity",
                   "values": {"top_mode": "unconnected", "unconnected_height": 6.0},
                   "inputs": {"path": [[9.813, 6.813], [9.813, 0.187]],
                              "top_line": [[-0.5, 5.5709], [0.0, 5.8596], [3.313, 7.7724],
                                           [6.626, 5.8596], [7.126, 5.5709]]}}),
            wall(json!([[0.187, 6.813], [9.813, 6.813]])),
        ],
        "objects": [
            {"folder": "library/objects/door-double-swing", "values": {"flip": {"y": "back"}},
             "wall": 1, "at": 4.813},
            {"folder": "library/objects/window-fixed", "values": {"width": 1.0}, "wall": 1, "at": 1.313},
            {"folder": "library/objects/window-casement", "wall": 1, "at": 4.313, "height": 3.0},
        ],
    });
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("section")
        .arg(&file)
        .args(["--axis", "x", "--at", "6.2"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8(out.stdout).unwrap();
    let num = |s: &str| s.parse::<f64>().unwrap();
    let mut diagonals = 0;
    for d in svg.split("d=\"").skip(1) {
        let d = d.split('"').next().unwrap();
        for seg in d.split('M').skip(1) {
            let Some((a, b)) = seg.split_once('L') else {
                continue;
            };
            let (a, b): (Vec<&str>, Vec<&str>) = (
                a.split_whitespace().collect(),
                b.split_whitespace().collect(),
            );
            if a.len() == 2 && b.len() == 2 {
                let (dx, dy) = ((num(a[0]) - num(b[0])).abs(), (num(a[1]) - num(b[1])).abs());
                if dx.hypot(dy) > 1.2 && dx > 0.3 && dy > 0.3 {
                    diagonals += 1;
                }
            }
        }
    }
    // Only the gable's own sloping top edge (4 segments) may run across the view.
    assert!(
        diagonals <= 4,
        "{diagonals} lines run across a wall face behind the cut"
    );
}

/// A wall seen beyond the cut ends at its top face even when a curved corner cut is among its
/// solids (the corner cut is left off, the face is not).
#[test]
fn a_wall_beyond_the_cut_ends_at_its_top_face_with_a_corner_cut() {
    let Some(build) = library_build() else {
        return;
    };
    let file = std::env::temp_dir().join(format!("opo-wall-face-{}.json", std::process::id()));
    let spec = json!({
        "root": build,
        "walls": [{"folder": "library/objects/wall-brick-cavity",
                   "values": serde_json::from_str::<Value>(r#"{"is_external": true, "top_mode": "unconnected", "unconnected_height": 9.0, "top_face_on": true, "top_face_height": 7.3558, "top_face_slope_along": 0.0, "top_face_slope_across": -30.0, "solids": [{"op": "subtract", "solid": {"kind": "revolution", "outer": [{"degree": 1, "knots": [0.0, 0.0, 1.3856381593330918, 1.3856381593330918], "points": [[0.0, 3.0, 7.35575], [-1.19999, 3.00419, 6.66293]], "weights": [1.0, 1.0]}, {"degree": 1, "knots": [0.0, 0.0, 3.537069999999999, 3.537069999999999], "points": [[-1.19999, 3.00419, 6.66293], [-1.19999, 3.00419, 10.2]], "weights": [1.0, 1.0]}, {"degree": 1, "knots": [0.0, 0.0, 1.1999973150803296, 1.1999973150803296], "points": [[-1.19999, 3.00419, 10.2], [0.0, 3.0, 10.2]], "weights": [1.0, 1.0]}, {"degree": 1, "knots": [0.0, 0.0, 2.8442499999999997, 2.8442499999999997], "points": [[0.0, 3.0, 10.2], [0.0, 3.0, 7.35575]], "weights": [1.0, 1.0]}], "holes": [], "center": [0, 3, 0.0], "axis": [0.0, 0.0, 1.0], "angle": 45.4, "rise": 0.0}}, {"op": "subtract", "solid": {"kind": "revolution", "outer": [{"degree": 1, "knots": [0.0, 0.0, 1.3856368414559417, 1.3856368414559417], "points": [[0.0, 7.0, 7.35575], [-0.84556, 7.85148, 6.66293]], "weights": [1.0, 1.0]}, {"degree": 1, "knots": [0.0, 0.0, 3.537069999999999, 3.537069999999999], "points": [[-0.84556, 7.85148, 6.66293], [-0.84556, 7.85148, 10.2]], "weights": [1.0, 1.0]}, {"degree": 1, "knots": [0.0, 0.0, 1.1999957933259597, 1.1999957933259597], "points": [[-0.84556, 7.85148, 10.2], [0.0, 7.0, 10.2]], "weights": [1.0, 1.0]}, {"degree": 1, "knots": [0.0, 0.0, 2.8442499999999997, 2.8442499999999997], "points": [[0.0, 7.0, 10.2], [0.0, 7.0, 7.35575]], "weights": [1.0, 1.0]}], "holes": [], "center": [0, 7, 0.0], "axis": [0.0, 0.0, 1.0], "angle": 45.4, "rise": 0.0}}]}"#).unwrap(),
                   "inputs": {"path": [[0.0, 3.0], [0.0, 7.0]]}}],
    });
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("section")
        .arg(&file)
        .args(["--axis", "y", "--at", "5"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    let svg = String::from_utf8_lossy(&out.stdout).to_string();
    let view = svg.split("viewBox=\"").nth(1).unwrap_or("");
    let height: f64 = view
        .split('"')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .nth(3)
        .and_then(|v| v.parse().ok())
        .unwrap_or(f64::NAN);
    assert!(
        height < 9.0,
        "the wall is drawn {height} m high, not to its top face (7.4 m)"
    );
}

/// The steps of a straight stair below the plan's cut are drawn in plain lines across the
/// flight; the steps above it are dashed.
#[test]
fn the_steps_below_the_cut_of_a_stair_are_drawn_solid_in_plan() {
    let Some(build) = library_build() else {
        return;
    };
    let spec = json!({
        "root": build,
        "objects": [{"folder": "library/objects/stair-straight",
                     "values": {"going_mode": "fixed", "going": 0.22},
                     "at": [1.0, 6.0], "angle": 0.0}],
        "context": {"level_elevation": 0.0, "level_height": 3.0, "cut_height": 1.2},
    });
    let svg = plan("stair-steps", &spec);
    let mut solid = 0;
    for chunk in svg.split("<polyline points=\"").skip(1) {
        let (points, rest) = chunk.split_once('"').unwrap_or(("", ""));
        let tag = rest.split("/>").next().unwrap_or("");
        if tag.contains("dasharray") {
            continue;
        }
        let p: Vec<(f64, f64)> = points
            .split_whitespace()
            .filter_map(|q| {
                let (x, y) = q.split_once(',')?;
                Some((x.parse().ok()?, y.parse().ok()?))
            })
            .collect();
        solid += p
            .windows(2)
            .filter(|w| (w[0].0 - w[1].0).abs() < 1e-6 && (w[0].1 - w[1].1).abs() > 0.9)
            .count();
    }
    assert!(
        solid >= 5,
        "only {solid} solid lines across the steps below the cut"
    );
}

/// The floor the plan stands on shows the edge of its openings (a stair opening), seen from
/// above, though the slab lies below the cut.
#[test]
fn the_opening_in_the_floor_is_drawn_in_plan() {
    let Some(build) = library_build() else {
        return;
    };
    let spec = json!({
        "root": build,
        "elements": [{"folder": "library/templates/IfcSlab",
                      "values": {"elevation_offset": 0.0},
                      "inputs": {"boundary": [[0, 0], [6, 0], [6, 4], [0, 4]],
                                 "holes": [[[1, 1], [2, 1], [2, 3], [1, 3]]]}}],
        "context": {"level_elevation": 3.0, "level_height": 3.0, "cut_height": 1.2},
    });
    let svg = plan("floor-opening", &spec);
    assert!(
        svg.contains("class=\"floor-opening-0\""),
        "the slab's opening is not drawn"
    );
}

/// An object in a face of a pitched roof (`face`, `face_at`, `up`, `along`) is in a section of
/// the scene, as the chimney placed by `at` is.
#[test]
fn an_object_in_a_roof_face_is_in_the_section() {
    let Some(build) = library_build() else {
        return;
    };
    let section = |with_window: bool| {
        let mut objects = Vec::new();
        if with_window {
            objects.push(
                json!({"folder": "library/objects/window-roof", "element": 0,
                                "face": 1, "face_at": [3, 1], "up": 1.4, "along": 2.5}),
            );
        }
        let spec = json!({
            "root": build,
            "elements": [{"folder": "library/objects/roof-pitched",
                          "values": {"form": "gable", "slope_mode": "angle", "slope": 30},
                          "inputs": {"boundary": [[0, 0], [10, 0], [10, 6], [0, 6]]}}],
            "objects": objects,
        });
        let file = std::env::temp_dir().join(format!(
            "opo-roof-window-{}-{with_window}.json",
            std::process::id()
        ));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "y", "--at", "2.0"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout.len()
    };
    assert!(
        section(true) > section(false) + 1000,
        "the roof window is not in the section"
    );
}

/// An opening high in a wall (a niche for a duct) that does not reach the plan's cut height
/// still stops the hatch of the wall in a section along the wall.
#[test]
fn an_opening_above_the_cut_height_is_cut_from_the_wall_in_section() {
    let Some(build) = library_build() else {
        return;
    };
    let section = |with_niche: bool| {
        let mut objects = Vec::new();
        if with_niche {
            objects.push(
                json!({"folder": "library/objects/opening-niche", "at": 0.45, "wall": 0,
                                "values": {"width": 0.4, "height": 0.4, "sill_height": 3.17,
                                           "depth": 0.216}}),
            );
        }
        let b = json!([[-0.1, -0.1], [8.1, -0.1], [8.1, 2.1], [-0.1, 2.1]]);
        let spec = json!({
            "root": build,
            "walls": [{"folder": "library/objects/wall-block",
                       "inputs": {"path": [[4.0, 0.0], [4.0, 2.0]]},
                       "values": {"top_mode": "unconnected", "unconnected_height": 3.6}}],
            "objects": objects,
            "elements": [{"folder": "library/objects/slab-concrete", "inputs": {"boundary": b},
                          "values": {"elevation_offset": 0.0}}],
        });
        let file = std::env::temp_dir().join(format!(
            "opo-niche-{}-{with_niche}.json",
            std::process::id()
        ));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "x", "--at", "4"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout.len()
    };
    let (with, without) = (section(true), section(false));
    assert!(
        with.abs_diff(without) > 200,
        "the niche changes nothing in the section ({with} against {without} bytes)"
    );
}

/// A stair that arrives at this floor (`"plan": "above"`) is seen down the opening: every step
/// solid, nothing dashed (proposal 0057). Its own floor's plan has the dashed steps above the cut.
#[test]
fn a_stair_arriving_at_the_floor_has_no_dashed_steps() {
    let Some(build) = library_build() else {
        return;
    };
    let dashed = |plan_key: Option<&str>| {
        let mut stair = json!({"folder": "library/objects/stair-straight",
                               "values": {"going_mode": "fixed", "going": 0.22},
                               "at": [1.0, 6.0], "angle": 0.0});
        if let Some(k) = plan_key {
            stair["plan"] = json!(k);
        }
        let spec = json!({
            "root": build,
            "objects": [stair],
            "context": {"level_elevation": 3.0, "level_height": 3.0, "cut_height": 1.2},
        });
        plan("stair-above", &spec)
            .matches("stroke-dasharray")
            .count()
    };
    assert!(
        dashed(None) > 0,
        "the plan of its own floor has dashed steps"
    );
    assert_eq!(
        dashed(Some("above")),
        0,
        "the plan from above has dashed lines"
    );
}

/// The texts of an object's plan (the numbers of the steps, `UP`) are on the scene plan.
#[test]
fn the_step_numbers_of_a_stair_are_on_the_scene_plan() {
    let Some(build) = library_build() else {
        return;
    };
    let spec = json!({
        "root": build,
        "objects": [{"folder": "library/objects/stair-straight",
                     "values": {"going_mode": "fixed", "going": 0.22},
                     "at": [1.0, 6.0], "angle": 0.0}],
        "context": {"level_elevation": 0.0, "level_height": 3.0, "cut_height": 1.2},
    });
    let svg = plan("stair-numbers", &spec);
    assert!(svg.contains(">1</text>") && svg.contains(">16</text>"));
    assert!(svg.contains(">UP</text>"));
}

/// An object wholly above the plan's cut (an exit sign over a door) is drawn dashed.
#[test]
fn an_object_above_the_cut_is_dashed_in_plan() {
    let Some(build) = library_build() else {
        return;
    };
    let spec = json!({
        "root": build,
        "walls": [{"folder": "library/objects/wall-block",
                   "inputs": {"path": [[0.0, 0.0], [5.0, 0.0]]},
                   "values": {"top_mode": "unconnected", "unconnected_height": 3.0}}],
        "objects": [{"folder": "library/objects/exit-sign", "wall": 0, "at": 2.0},
                    {"folder": "library/objects/furniture-table", "at": [2.5, 2.0], "angle": 0.0}],
        "context": {"level_elevation": 0.0, "level_height": 3.0, "cut_height": 1.2},
    });
    let svg = plan("exit-sign", &spec);
    let start = svg
        .find("<g class=\"wall-object-0\">")
        .expect("the sign has plan lines");
    let group = &svg[start..start + svg[start..].find("</g>").unwrap()];
    assert!(group.contains("stroke-dasharray"), "{group}");
}

/// `--view roof` draws the roof seen from above: its edges and ridge, and what stands in it.
#[test]
fn the_roof_plan_has_the_roof_and_the_chimney() {
    let Some(build) = library_build() else {
        return;
    };
    let spec = json!({
        "root": build,
        "elements": [{"folder": "library/objects/roof-pitched",
                      "values": {"form": "gable", "slope_mode": "angle", "slope": 30},
                      "inputs": {"boundary": [[0, 0], [10, 0], [10, 6], [0, 6]]}}],
        "objects": [{"folder": "library/objects/chimney-fireplace", "element": 0,
                     "at": [7.5, 2.7],
                     "values": {"rise": 2.1, "height_above_roof": 0.9, "fireplace": "none"}}],
    });
    let file = std::env::temp_dir().join(format!("opo-roof-plan-{}.json", std::process::id()));
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("scene")
        .arg(&file)
        .args(["--view", "roof"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8(out.stdout).unwrap();
    let points = group_points(&svg, "roof");
    // The eaves (10 by 6 m, and a little more for the overhang) and the chimney's stack.
    let (min_x, max_x) = points
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[0]), b.max(p[0])));
    assert!(max_x - min_x > 9.9, "the eaves are not drawn: {points:?}");
    assert!(points.len() > 12, "the ridge and the chimney are not drawn");
}

/// A free object with `elevation` stands that many metres above the level in a section, as it
/// does in 3D: a bed on the first floor is not drawn on the ground floor.
#[test]
fn a_free_object_with_an_elevation_is_drawn_higher_in_the_section() {
    let Some(build) = library_build() else {
        return;
    };
    let height = |elevation: f64| {
        let spec = json!({
            "root": build,
            "walls": [{"folder": "library/objects/wall-block", "start": [0, 0], "end": [4, 0],
                       "values": {}}],
            "objects": [{"folder": "library/objects/furniture-table", "at": [2.0, 1.0],
                         "elevation": elevation}],
        });
        let file = std::env::temp_dir().join(format!(
            "opo-free-elevation-{}-{elevation}.json",
            std::process::id()
        ));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "x", "--at", "2.0"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let svg = String::from_utf8(out.stdout).unwrap();
        let vb = svg
            .split("viewBox=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        vb.split_whitespace()
            .nth(3)
            .unwrap()
            .parse::<f64>()
            .unwrap()
    };
    assert!(
        height(6.0) > height(0.0) + 2.0,
        "the table stays on the ground floor"
    );
}

/// A stair going up from this floor and the same stair arriving from below (`"plan": "above"`)
/// are one plan: the flight up to the break line with UP, then the stair from below with DN.
/// Nothing is numbered twice.
#[test]
fn a_stair_up_and_the_same_stair_arriving_are_one_plan() {
    let Some(build) = library_build() else {
        return;
    };
    let stair = |above: bool| {
        let mut o = json!({"folder": "library/objects/stair-u-shaped", "values": {},
                           "inputs": {}, "at": [2.2, 0.9], "angle": 0.0});
        if above {
            o["plan"] = json!("above");
        }
        o
    };
    let spec = json!({
        "root": build,
        "walls": [{"folder": "library/objects/wall-block", "values": {},
                   "inputs": {"path": [[0, 0], [8.6, 0]]}}],
        "objects": [stair(false), stair(true)],
        "elements": [{"folder": "library/templates/IfcSlab", "values": {},
                      "inputs": {"boundary": [[0, 0], [8.6, 0], [8.6, 5.4], [0, 5.4]]}}],
        "context": {"level_elevation": 3.0, "level_height": 3.0, "cut_height": 1.2},
    });
    let file = std::env::temp_dir().join(format!("opo-stair-pair-{}.json", std::process::id()));
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("scene")
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8(out.stdout).unwrap();
    let count = |t: &str| svg.matches(&format!(">{t}</text>")).count();
    for t in ["UP", "DN", "1", "6", "8", "10", "16"] {
        assert_eq!(count(t), 1, "{t} is drawn {} times", count(t));
    }
}

/// An opening that goes past the end of its wall, or above its top, is cut as given and the
/// scene says it does not fit.
#[test]
fn an_opening_that_does_not_fit_in_its_wall_is_reported() {
    let Some(build) = library_build() else {
        return;
    };
    let run = |at: f64| {
        let spec = json!({
            "root": build,
            "walls": [{"folder": "library/objects/wall-block", "values": {},
                       "inputs": {"path": [[0, 0], [4, 0]]}}],
            "objects": [{"folder": "library/objects/window-casement", "values": {},
                         "wall": 0, "at": at}],
            "elements": [{"folder": "library/templates/IfcSlab", "values": {},
                          "inputs": {"boundary": [[0, -1], [4, -1], [4, 3], [0, 3]]}}],
        });
        let file = std::env::temp_dir().join(format!("opo-nofit-{}-{at}.json", std::process::id()));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("scene")
            .arg(&file)
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    assert!(run(3.9).contains("does not fit"), "{}", run(3.9));
    assert!(!run(2.0).contains("does not fit"), "{}", run(2.0));
}

/// A round window in a wall, seen in a section, is a closed ring, as a window with straight edges
/// is: its curved opening is taken off the wall and its frame is drawn.
#[test]
fn a_round_window_is_drawn_in_a_section() {
    let Some(build) = library_build() else {
        return;
    };
    let size = |with_window: bool| {
        let mut objects = Vec::new();
        if with_window {
            objects.push(
                json!({"folder": "library/objects/window-casement", "wall": 0,
                "at": 2.0, "height": 1.2,
                "values": {"outline_mode": "round", "width": 1.2, "height": 1.2,
                           "sill_height": 0.0, "interior_sill": false,
                           "exterior_sill": false}}),
            );
        }
        let spec = json!({
            "root": build,
            "walls": [{"folder": "library/objects/wall-block", "values": {},
                       "inputs": {"path": [[0, 0], [4, 0]]}}],
            "objects": objects,
        });
        let file = std::env::temp_dir().join(format!(
            "opo-round-window-{}-{with_window}.json",
            std::process::id()
        ));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "y", "--at", "0.6"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout.len()
    };
    assert!(
        size(true) > size(false) + 600,
        "the round window is not in the section"
    );
}

/// The plan of an arc wall keeps the arcs: its layer edges are `A` commands about one centre,
/// not thousands of short lines.
#[test]
fn the_plan_of_an_arc_wall_has_arcs() {
    let Some(build) = library_build() else {
        return;
    };
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("render")
        .arg(build.join("library/objects/wall-block"))
        .arg("--root")
        .arg(&build)
        .args(["--view", "plan", "--values"])
        .arg(
            r#"{"path": {"start": [0,0], "segments": [{"arc": {"through": [2,1], "to": [4,0]}}], "closed": false}, "height": 2.7}"#,
        )
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8(out.stdout).unwrap();
    let arcs = svg.matches(" A").count() + svg.matches("\"A").count();
    assert!(arcs >= 4, "no arcs in the plan: {arcs}");
    assert!(
        svg.matches('L').count() < 100,
        "the arcs are still polylines"
    );
}

/// Windows in a wall seen at an angle (20 degrees to the cut) and in a wall along an arc are in
/// a section: their frames and openings are not lost behind the wall.
#[test]
fn windows_in_oblique_and_curved_walls_are_in_the_section() {
    let Some(build) = library_build() else {
        return;
    };
    let size = |path: serde_json::Value, shape: &str, with_window: bool, at: f64| {
        let mut objects = Vec::new();
        if with_window {
            let values = if shape == "round" {
                json!({"outline_mode": "round", "width": 1.2, "height": 1.2,
                       "sill_height": 0.0, "interior_sill": false, "exterior_sill": false})
            } else {
                json!({})
            };
            objects.push(
                json!({"folder": "library/objects/window-casement", "wall": 0,
                                "at": at, "height": 1.2, "values": values}),
            );
        }
        let spec = json!({
            "root": build,
            "walls": [{"folder": "library/objects/wall-block", "values": {}, "inputs": {"path": path}}],
            "objects": objects,
        });
        let file = std::env::temp_dir().join(format!(
            "opo-oblique-{}-{shape}-{with_window}.json",
            std::process::id()
        ));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "x", "--at", "-0.5"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout.len()
    };
    // A wall 20 degrees off the plane's direction (it runs mostly along y), x from 0 to 1.4.
    let oblique = json!([[0.0, 0.0], [1.4, 4.0]]);
    for shape in ["rect", "round"] {
        let (a, b) = (
            size(oblique.clone(), shape, true, 2.1),
            size(oblique.clone(), shape, false, 2.1),
        );
        assert!(
            a > b + 400,
            "{shape} window in a wall at 20 degrees: {a} {b}"
        );
    }
    // A wall along an arc, seen along x through its middle.
    let arc = json!({"start": [0, 0], "segments": [{"arc": {"through": [2, 1], "to": [4, 0]}}],
                     "closed": false});
    for shape in ["rect", "round"] {
        let (a, b) = (
            size(arc.clone(), shape, true, 2.0),
            size(arc.clone(), shape, false, 2.0),
        );
        assert!(a > b + 400, "{shape} window in an arc wall: {a} {b}");
    }
}

/// An elevation of a scene (`opo section --side`) is the outside of the building seen from one
/// side: a window in the wall is in it, and a window in the far wall is not.
#[test]
fn an_elevation_shows_the_windows_of_the_wall_that_faces_the_viewer() {
    let Some(build) = library_build() else {
        return;
    };
    let size = |side: &str, with_window: bool| {
        let mut objects = Vec::new();
        if with_window {
            objects.push(
                json!({"folder": "library/objects/window-casement", "wall": 0,
                "at": 2.0, "height": 0.9,
                "values": {"width": 1.2, "height": 1.2, "sill_height": 0.0}}),
            );
        }
        let spec = json!({
            "root": build,
            "walls": [{"folder": "library/objects/wall-block", "values": {},
                       "inputs": {"path": [[0, 0], [4, 0]]}}],
            "objects": objects,
        });
        let file = std::env::temp_dir().join(format!(
            "opo-elevation-{}-{side}-{with_window}.json",
            std::process::id()
        ));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--side", side])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout.len()
    };
    // The wall runs along x at y = 0: the south side looks at its outside, the north side at
    // its inside; both see the same wall edges, but only a window that is seen adds lines.
    assert!(size("south", true) > size("south", false) + 300);
    assert!(size("south", false) > 250, "the wall is drawn");
}

/// The lines of a section are never wider than a fifth of the thinnest cut part: a thin board is
/// not drawn as a black bar at a large scale (opo-rs#511).
#[test]
fn the_lines_of_a_section_are_thinner_than_a_thin_part() {
    let Some(build) = library_build() else {
        return;
    };
    if !build.join("library/objects/classroom-whiteboard").exists() {
        return;
    }
    let spec = json!({"root": build, "lod": "medium", "scale": 20, "walls": [],
        "objects": [{"folder": "library/objects/classroom-whiteboard", "at": [0, 0], "angle": 0}]});
    let file = std::env::temp_dir().join(format!("opo-thin-{}.json", std::process::id()));
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("section")
        .arg(&file)
        .args(["--axis", "x", "--at", "0"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(out.status.success());
    let svg = String::from_utf8(out.stdout).unwrap();
    let widths: Vec<f64> = svg
        .split("stroke-width=\"")
        .skip(1)
        .map(|w| w.split('"').next().unwrap().parse().unwrap())
        .collect();
    // The thin face of the board has a line thinner than itself; the lines beyond are capped.
    assert!(widths.iter().any(|w| *w <= 0.003), "{widths:?}");
    assert!(
        widths.iter().all(|w| (*w - 0.009).abs() > 1e-6),
        "{widths:?}"
    );
}

/// Where a cut part, or the gap between two, is thinner than about two heavy lines on paper, the
/// section uses the thin line: a sliding window in a wall at 1:100 is not a black mass, while
/// the wall keeps its heavy line.
#[test]
fn a_sliding_window_in_a_section_at_1_to_100_keeps_its_gaps() {
    let Some(build) = library_build() else {
        return;
    };
    if !build.join("library/objects/window-sliding").exists() {
        return;
    }
    let spec = json!({"root": build, "lod": "medium",
        "walls": [{"folder": "library/objects/wall-brick-cavity", "values": {},
                   "inputs": {"path": [[0, 0], [4, 0]]}}],
        "objects": [{"folder": "library/objects/window-sliding", "wall": 0, "at": 2.0,
                     "height": 0.9}]});
    let file = std::env::temp_dir().join(format!("opo-sliding-{}.json", std::process::id()));
    std::fs::write(&file, spec.to_string()).unwrap();
    let widths = |scale: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "x", "--at", "2.0", "--scale", scale])
            .output()
            .unwrap();
        assert!(out.status.success());
        let svg = String::from_utf8(out.stdout).unwrap();
        let mut w: Vec<f64> = svg
            .split("stroke-width=\"")
            .skip(1)
            .map(|v| v.split('"').next().unwrap().parse().unwrap())
            .collect();
        w.sort_by(|a, b| a.partial_cmp(b).unwrap());
        w
    };
    for scale in ["20", "50", "100"] {
        let w = widths(scale);
        let s: f64 = scale.parse().unwrap();
        // The heavy line (0.35 mm on paper) stays on the wall; the thinnest cut line is thinner.
        assert!(
            w.iter().any(|x| (x - 0.35 * s / 1000.0).abs() < 1e-3),
            "{scale}: no heavy line in {w:?}"
        );
        assert!(
            w.iter().any(|x| *x < 0.35 * s / 1000.0 - 1e-3),
            "{scale}: no thin line in {w:?}"
        );
    }
    std::fs::remove_file(&file).ok();
}

/// A wall whose body is a difference of a difference (a wall cut by a top face, with its
/// openings) shows its windows in an elevation: the frame is seen through the hole.
#[test]
fn an_elevation_of_a_cavity_wall_shows_its_window() {
    let Some(build) = library_build() else {
        return;
    };
    let size = |with_window: bool| {
        let mut objects = Vec::new();
        if with_window {
            objects.push(
                json!({"folder": "library/objects/window-casement", "wall": 0,
                                "at": 2.0, "height": 0.9, "values": {}}),
            );
        }
        let spec = json!({"root": build,
            "walls": [{"folder": "library/objects/wall-brick-cavity",
                       "values": {"top_mode": "unconnected", "unconnected_height": 6.0,
                                  "top_face_on": true, "top_face_height": 5.8596,
                                  "top_face_slope_along": 0.0, "top_face_slope_across": -30.0},
                       "inputs": {"path": [[4, 0], [0, 0]]}}],
            "objects": objects});
        let file = std::env::temp_dir().join(format!(
            "opo-cavity-elev-{}-{with_window}.json",
            std::process::id()
        ));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--side", "south"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(out.status.success());
        out.stdout.len()
    };
    assert!(
        size(true) > size(false) + 1500,
        "{} {}",
        size(true),
        size(false)
    );
}

/// The parapet of a flat roof, a named part that is not one of its layers, is cut in a section
/// and hatched by its material (opo-rs#521).
#[test]
fn the_parapet_of_a_flat_roof_is_in_the_section() {
    let Some(build) = library_build() else {
        return;
    };
    if !build.join("library/objects/roof-flat").exists() {
        return;
    }
    let size = |parapet: bool| {
        let spec = json!({"root": build, "walls": [], "objects": [],
            "elements": [{"folder": "library/objects/roof-flat",
                          "values": {"parapet": parapet}, "inputs": {}}]});
        let file =
            std::env::temp_dir().join(format!("opo-parapet-{}-{parapet}.json", std::process::id()));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--axis", "x", "--at", "2"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(out.status.success());
        out.stdout.len()
    };
    assert!(
        size(true) > size(false) + 1000,
        "{} {}",
        size(true),
        size(false)
    );
}

/// Two slabs of one floor (library#1011): no line along the joint in plan when they have the
/// same top and layers; a step of 2 cm, a gap, or an opening across the joint keeps it.
#[test]
fn slabs_that_make_one_floor_have_no_joint_line_in_plan() {
    let Some(build) = library_build() else {
        return;
    };
    if !build.join("library/objects/slab-floor-buildup").exists() {
        return;
    }
    let lines = |second: serde_json::Value, offset: f64| {
        let spec = json!({"root": build, "walls": [], "objects": [],
            "elements": [
                {"folder": "library/objects/slab-floor-buildup", "values": {},
                 "inputs": {"boundary": [[0, 0], [4, 0], [4, 3], [0, 3]]}},
                {"folder": "library/objects/slab-floor-buildup",
                 "values": {"elevation_offset": offset}, "inputs": second}]});
        let file = std::env::temp_dir().join(format!(
            "opo-slabs-{}-{}.json",
            std::process::id(),
            (offset * 1000.0) as i64 + second.to_string().len() as i64
        ));
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("scene")
            .arg(&file)
            .args(["--view", "ceiling"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout)
            .matches("<polyline")
            .count()
    };
    let touching = json!({"boundary": [[4, 0], [8, 0], [8, 3], [4, 3]]});
    let apart = json!({"boundary": [[4.5, 0], [8, 0], [8, 3], [4.5, 3]]});
    assert_eq!(lines(touching.clone(), 0.0), 6, "one floor: no joint line");
    assert_eq!(lines(touching, 0.02), 8, "a 2 cm step keeps the line");
    assert_eq!(lines(apart, 0.0), 8, "a gap keeps both edges");
}

#[test]
fn an_elevation_leaves_out_what_is_below_the_ground() {
    let Some(build) = library_build() else {
        return;
    };
    if !build.join("library/objects/roof-flat").exists() {
        return;
    }
    let spec = json!({"root": build, "walls": [], "objects": [],
        "elements": [{"folder": "library/objects/roof-flat", "values": {}, "inputs": {}}]});
    let file = std::env::temp_dir().join(format!("opo-ground-{}.json", std::process::id()));
    std::fs::write(&file, spec.to_string()).unwrap();
    let size = |ground: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("section")
            .arg(&file)
            .args(["--side", "south", "--ground", ground])
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout.len()
    };
    let (all, none) = (size("-1000"), size("1000"));
    std::fs::remove_file(&file).ok();
    assert!(none < all, "{none} {all}");
}

/// A curved wall with five round windows has more than 400 convex pieces. Its elevation must
/// show each hole's rim whole: no long slanted line across it, and each window drawn as a closed
/// outline (the loose faces of a body that was not joined left gaps and seams).
#[test]
fn an_elevation_of_a_curved_wall_with_many_windows_has_no_slanted_seam() {
    let Some(build) = library_build() else {
        return;
    };
    if !build.join("library/objects/window-casement").exists()
        || !build.join("library/objects/wall-brick-cavity").exists()
    {
        return;
    }
    let text = include_str!("data/rotunda-windows.json").replace("@ROOT@", build.to_str().unwrap());
    let file = std::env::temp_dir().join(format!("opo-rotunda-{}.json", std::process::id()));
    std::fs::write(&file, text).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("section")
        .arg(&file)
        .args(["--side", "east", "--ground", "0"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(out.status.success());
    let svg = String::from_utf8_lossy(&out.stdout);
    let nums = |s: &str| -> Vec<f64> {
        s.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
            .filter_map(|t| t.parse().ok())
            .collect()
    };
    let mut slanted = 0;
    for d in svg.split(" d=\"").skip(1) {
        let d = d.split('"').next().unwrap_or("");
        for seg in d.split('M').skip(1) {
            let v = nums(seg);
            if v.len() == 4 {
                let (dx, dy) = ((v[2] - v[0]).abs(), (v[3] - v[1]).abs());
                if dx.hypot(dy) > 1.0 && dx > 0.05 && dy > 0.05 {
                    slanted += 1;
                }
            }
        }
    }
    assert_eq!(slanted, 0, "a long slanted line is a seam between pieces");
}

/// A stair that arrives at the top floor: the steps that lie under the floor slab (outside its
/// opening) are not drawn on that floor's plan; those seen through the opening are.
#[test]
fn the_steps_of_an_arriving_stair_under_the_slab_are_left_out_of_the_plan() {
    let Some(build) = library_build() else {
        return;
    };
    for o in [
        "stair-u-shaped",
        "transport-lift",
        "railing-guard",
        "wall-block",
    ] {
        if !build.join("library/objects").join(o).exists() {
            return;
        }
    }
    let text =
        include_str!("data/stair-under-slab.json").replace("@ROOT@", build.to_str().unwrap());
    let file = std::env::temp_dir().join(format!("opo-stair-slab-{}.json", std::process::id()));
    std::fs::write(&file, text).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opo"))
        .arg("scene")
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(out.status.success());
    let svg = String::from_utf8_lossy(&out.stdout);
    let has = |n: &str| svg.contains(&format!(">{n}</text>"));
    assert!(
        has("5") && has("8"),
        "the steps seen through the opening stay"
    );
    assert!(!has("1") && !has("4"), "steps 1 to 4 lie under the slab");
}

/// The plan of the floor above (`--view above`) draws a stair with the rise of the storey it is
/// in, as the scene and the section do: a stair in a 4 m storey is longer than in a 2 m one.
#[test]
fn the_floor_above_draws_a_stair_at_the_rise_of_its_storey() {
    let Some(build) = library_build() else {
        return;
    };
    if !build
        .join("library/objects/stair-straight/object.ifcx")
        .exists()
    {
        return;
    }
    let width = |height: f64| -> f64 {
        let file = std::env::temp_dir().join(format!(
            "opo-above-rise-{height}-{}.json",
            std::process::id()
        ));
        let spec = json!({
            "root": build, "floor_z": height,
            "context": {"level_elevation": 0.0, "level_height": height},
            "objects": [{"folder": "library/objects/stair-straight", "at": [0.0, 0.0], "angle": 0.0}],
        });
        std::fs::write(&file, spec.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opo"))
            .arg("scene")
            .arg(&file)
            .args(["--view", "above"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let svg = String::from_utf8(out.stdout).unwrap();
        let vb = svg
            .split("viewBox=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        vb.split_whitespace().nth(2).unwrap().parse().unwrap()
    };
    let low = width(2.0);
    let high = width(4.0);
    assert!(
        high > low * 1.5,
        "the stair is as long in a 4 m storey ({high} m) as in a 2 m one ({low} m): the plan of the floor above ignores the storey height"
    );
}
