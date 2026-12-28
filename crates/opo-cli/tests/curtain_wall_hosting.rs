//! Doors and windows hosted in a curtain wall (proposal 0059): the hole follows the object, the
//! file aggregates it into the curtain wall, and what cannot be hosted is refused.

use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

fn opo() -> Command {
    Command::new(env!("CARGO_BIN_EXE_opo"))
}

/// The built library next to this repository (`OPO_LIBRARY_BUILD`, or `../library/build`) when
/// its doors list `IfcCurtainWall` in their hosts. An older build is skipped with a message;
/// where `OPO_REQUIRE_CEILING_LIBRARY` is set (the CI job that builds the library) it fails.
fn library_build() -> Option<PathBuf> {
    let dir = std::env::var_os("OPO_LIBRARY_BUILD")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../library/build")
        });
    let ready = std::fs::read_to_string(dir.join("library/objects/door-single-swing/object.ifcx"))
        .is_ok_and(|t| t.contains("IfcCurtainWall"));
    assert!(
        ready || std::env::var_os("OPO_REQUIRE_CEILING_LIBRARY").is_none(),
        "no library build with doors in curtain walls in {}",
        dir.display()
    );
    if !ready {
        eprintln!("skipped: no library build with doors in curtain walls");
        return None;
    }
    Some(dir)
}

fn scene(root: &PathBuf, baseline: Value, objects: Value) -> Value {
    json!({
        "root": root,
        "walls": [],
        "elements": [{
            "folder": "library/objects/curtain-wall-stick",
            "values": {"storey_height": 2.7, "lower_spandrel": 0, "upper_spandrel": 0,
                "spandrel_height": 0, "has_transoms": false, "mullion_width": 0.03,
                "mullion_depth": 0.05, "has_edge_frame": true, "edge_width": 0.04,
                "edge_depth": 0.05, "glass_thickness": 0.012, "module": 1.2},
            "inputs": {"surface": {"baseline": baseline, "base": 0, "top": 2.7}}
        }],
        "objects": objects
    })
}

fn run(args: &[&str], spec: &Value, name: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("opo-hosting-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (spec_file, out) = (
        dir.join("spec.json"),
        dir.join(if name == "ifc" { "out.ifc" } else { "out.svg" }),
    );
    std::fs::write(&spec_file, spec.to_string()).unwrap();
    let r = opo()
        .args(args)
        .arg(&spec_file)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    if !r.status.success() {
        return Err(String::from_utf8_lossy(&r.stderr).into_owned());
    }
    Ok(std::fs::read_to_string(&out).unwrap())
}

fn door(at: f64) -> Value {
    json!({"folder": "library/objects/door-single-swing", "curtain_wall": 0, "at": at})
}

#[test]
fn a_door_cuts_the_grid_to_its_outline_and_is_a_part_of_the_curtain_wall() {
    let Some(root) = library_build() else { return };
    let spec = scene(&root, json!([[0, 0], [4.8, 0]]), json!([door(2.4)]));
    // Plan: the glass ends at the door's jambs (1.95 and 2.85), not at the cell lines.
    let svg = run(&["scene", "--view", "plan"], &spec, "plan").unwrap();
    assert!(svg.contains("L1.95 0.006"), "no glass ending at 1.95 m");
    assert!(svg.contains("M2.85 -0.006"), "no glass starting at 2.85 m");
    // The file: the door is aggregated into the curtain wall, and nothing is opened.
    let ifc = run(&["exact"], &spec, "ifc").unwrap();
    assert!(ifc.contains("IFCDOOR("));
    assert!(ifc.contains("IFCRELAGGREGATES"));
    assert!(
        !ifc.contains("IFCOPENINGELEMENT"),
        "a curtain wall has no solid to open"
    );
}

#[test]
fn what_cannot_be_hosted_is_refused_with_a_message() {
    let Some(root) = library_build() else { return };
    // Past the start of the run.
    let spec = scene(&root, json!([[0, 0], [4.8, 0]]), json!([door(0.3)]));
    let e = run(&["scene", "--view", "plan"], &spec, "start").unwrap_err();
    assert!(e.contains("not within one straight run"), "{e}");
    // Across a corner.
    let spec = scene(
        &root,
        json!([[0, 0], [2.4, 0], [2.4, 3.0]]),
        json!([door(2.4)]),
    );
    let e = run(&["scene", "--view", "plan"], &spec, "corner").unwrap_err();
    assert!(e.contains("not within one straight run"), "{e}");
    // Two objects that overlap.
    let spec = scene(
        &root,
        json!([[0, 0], [4.8, 0]]),
        json!([door(2.4), door(2.9)]),
    );
    let e = run(&["scene", "--view", "plan"], &spec, "overlap").unwrap_err();
    assert!(e.contains("overlap"), "{e}");
    // An object that does not list curtain walls as its hosts.
    let spec = scene(
        &root,
        json!([[0, 0], [4.8, 0]]),
        json!([{"folder": "library/objects/door-pocket", "curtain_wall": 0, "at": 2.4}]),
    );
    let e = run(&["scene", "--view", "plan"], &spec, "hosts").unwrap_err();
    assert!(e.contains("IfcCurtainWall"), "{e}");
}

#[test]
fn a_door_close_to_a_corner_post_gives_a_warning() {
    let Some(root) = library_build() else { return };
    let dir = std::env::temp_dir().join(format!("opo-hosting-{}-post", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let say = |at: f64| {
        let spec = scene(
            &root,
            json!([[0, 0], [3.6, 0], [3.6, 3.6]]),
            json!([door(at)]),
        );
        let file = dir.join(format!("spec-{at}.json"));
        std::fs::write(&file, spec.to_string()).unwrap();
        let r = opo()
            .args(["scene", "--view", "plan"])
            .arg(&file)
            .arg("-o")
            .arg(dir.join("out.svg"))
            .output()
            .unwrap();
        assert!(r.status.success());
        String::from_utf8_lossy(&r.stderr).into_owned()
    };
    // A door 0.9 m wide whose frame ends 0.03 m from the corner, and one well clear of it.
    assert!(
        say(3.12).contains("corner post"),
        "no warning near the corner"
    );
    assert!(
        !say(2.0).contains("corner post"),
        "warning far from the corner"
    );
}

fn gable(spec: &mut Value) {
    spec["elements"][0]["values"]["storey_height"] = json!(3.6);
    spec["elements"][0]["inputs"]["surface"] = json!({"face":
        [[0, 0, 0], [4.8, 0, 0], [4.8, 0, 2.4], [2.4, 0, 3.6], [0, 0, 2.4]]});
}

#[test]
fn a_door_off_the_middle_of_a_gable_has_posts_and_the_panes_follow_the_slope() {
    let Some(root) = library_build() else { return };
    let mut spec = scene(&root, json!([[0, 0], [4.8, 0]]), json!([door(1.5)]));
    gable(&mut spec);
    // The glass ends at the jambs (1.05 and 1.95): no pane is cut across them.
    let svg = run(&["scene", "--view", "plan"], &spec, "gable").unwrap();
    assert!(svg.contains("L1.05 0.006"), "no glass ending at 1.05 m");
    assert!(svg.contains("M1.95 -0.006"), "no glass starting at 1.95 m");
    let ifc = run(&["exact"], &spec, "ifc").unwrap();
    assert!(ifc.contains("IFCDOOR(") && ifc.contains("IFCRELAGGREGATES"));
}

#[test]
fn a_door_whose_head_reaches_the_sloping_edge_is_refused() {
    let Some(root) = library_build() else { return };
    // 0.9 m wide at 0.5 m: its head corner at 0.05 m is above the eaves line (2.425 m).
    let mut spec = scene(
        &root,
        json!([[0, 0], [4.8, 0]]),
        json!([{"folder": "library/objects/door-single-swing", "curtain_wall": 0, "at": 0.5,
            "values": {"nominal_height": 2.45}}]),
    );
    gable(&mut spec);
    let e = run(&["scene", "--view", "plan"], &spec, "high").unwrap_err();
    assert!(e.contains("sloping edge"), "{e}");
}

#[test]
fn a_leaning_face_refuses_a_hosted_object_with_a_message() {
    let Some(root) = library_build() else { return };
    let mut spec = scene(&root, json!([[0, 0], [4.8, 0]]), json!([door(2.4)]));
    spec["elements"][0]["inputs"]["surface"] =
        json!({"face": [[0, 0, 0], [4.8, 0, 0], [4.8, 1.0, 3.0], [0, 1.0, 3.0]]});
    let e = run(&["scene", "--view", "plan"], &spec, "lean").unwrap_err();
    assert!(e.contains("not an upright face"), "{e}");
}

/// The lowest z of the void of the first hosted object, from the exact output.
fn void_low(spec: &Value) -> f64 {
    let out = run(&["exact"], spec, "exact").unwrap();
    let j: Value = serde_json::from_str(&out).unwrap();
    let mut low = f64::MAX;
    for c in j["objects"][0]["void"]["outer"].as_array().unwrap() {
        for p in c["points"].as_array().unwrap() {
            low = low.min(p[2].as_f64().unwrap());
        }
    }
    low
}

#[test]
fn a_door_stands_on_the_walls_own_base_not_on_the_storey_level() {
    let Some(root) = library_build() else { return };
    // A wall on a plinth: its base is at 0.3 m, and the door's foot is there.
    let mut spec = scene(&root, json!([[0, 0], [4.8, 0]]), json!([door(2.4)]));
    spec["elements"][0]["inputs"]["surface"] =
        json!({"baseline": [[0, 0], [4.8, 0]], "base": 0.3, "top": 3.0});
    assert!((void_low(&spec) - 0.3).abs() < 1e-6);
    // The same for a face whose lowest corner is at 0.2 m: not refused, and the foot is there.
    let mut spec = scene(&root, json!([[0, 0], [4.8, 0]]), json!([door(1.5)]));
    gable(&mut spec);
    spec["elements"][0]["inputs"]["surface"] = json!({"face":
        [[0, 0, 0.2], [4.8, 0, 0.2], [4.8, 0, 2.6], [2.4, 0, 3.8], [0, 0, 2.6]]});
    assert!((void_low(&spec) - 0.2).abs() < 1e-6);
}

#[test]
fn a_door_whose_foot_is_below_a_base_that_rises_is_refused() {
    let Some(root) = library_build() else { return };
    let mut spec = scene(&root, json!([[0, 0], [4.8, 0]]), json!([door(3.0)]));
    spec["elements"][0]["inputs"]["surface"] = json!({"face":
        [[0, 0, 0], [4.8, 0, 0.6], [4.8, 0, 3.0], [0, 0, 2.4]]});
    let e = run(&["scene", "--view", "plan"], &spec, "rising").unwrap_err();
    assert!(e.contains("below the lower edge"), "{e}");
    // Where the base is still at the lowest corner, nothing is refused: a door at the left end.
    let mut spec = scene(&root, json!([[0, 0], [4.8, 0]]), json!([door(0.9)]));
    spec["elements"][0]["inputs"]["surface"] = json!({"face":
        [[0, 0, 0], [4.8, 0, 0.0], [4.8, 0, 3.0], [0, 0, 2.4]]});
    assert!(run(&["scene", "--view", "plan"], &spec, "flat").is_ok());
}

/// A quarter circle of radius 6 m: the bays are 1.178 m along the arc (proposal 0069).
fn quarter_arc() -> Value {
    json!({"start": [6, 0], "segments": [{"arc": {"through": [4.242640687119285, 4.242640687119285], "to": [0, 6]}}]})
}

#[test]
fn a_door_inside_one_bay_of_an_arc_is_hosted_and_one_across_a_post_is_refused() {
    let Some(root) = library_build() else { return };
    // The middle of the third bay (2.356 to 3.534 m along the arc).
    let spec = scene(&root, quarter_arc(), json!([door(2.945)]));
    let svg = run(&["scene", "--view", "plan"], &spec, "arc-plan");
    let svg = match svg {
        Ok(s) => s,
        Err(e) if e.contains("not placed on an arc") => {
            eprintln!("skipped: the library build still refuses holes on an arc");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    assert!(svg.contains("<svg"));
    let ifc = run(&["exact"], &spec, "ifc").unwrap();
    assert!(ifc.contains("IFCDOOR("));
    assert!(ifc.contains("IFCRELAGGREGATES"));
    // Over the post between two bays.
    let spec = scene(&root, quarter_arc(), json!([door(2.356)]));
    let e = run(&["scene", "--view", "plan"], &spec, "arc-post").unwrap_err();
    assert!(e.contains("crosses a post of an arc"), "{e}");
}
