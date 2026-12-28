//! A slab opened by an object (proposal 0068): `opened_by` on the element and `slab_cut` on the
//! object's placement decide whether the slab has the object's own outline cut, an edited
//! outline, or no cut, and what the user is warned about.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), t).unwrap();
        }
    }
}

/// A library root with the slab template and a door that has an upper opening, a 3 x 2 m
/// rectangle round its origin.
fn root(name: &str) -> PathBuf {
    let fixtures = spec_dir().join("conformance/fixtures");
    let root = std::env::temp_dir().join(format!("opo-slabcut-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy_dir(
        &fixtures.join("library/templates/IfcSlab"),
        &root.join("library/templates/IfcSlab"),
    );
    let door = fixtures.join("examples/door/single-swing-door/object.ifcx");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(door).unwrap()).unwrap();
    let attrs = &mut doc["data"][1]["attributes"];
    attrs["opo::recipe"].as_array_mut().unwrap().push(json!({
        "id": "open_upper", "op": "rectangle", "plane": "xy",
        "args": {"min": "[-1, -1]", "max": "[2, 1]"}}));
    attrs["opo::host"]["slab_opening"] = json!({"upper": "open_upper"});
    let dir = root.join("library/objects/test-door");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("object.ifcx"), serde_json::to_vec(&doc).unwrap()).unwrap();
    root
}

/// The scene: a 6 x 4 m slab opened by the door-shaped object placed at (4, 4).
fn scene(root: &Path, slab_cut: Option<Value>) -> Value {
    let mut object = json!({"folder": "library/objects/test-door", "at": [4.0, 4.0], "angle": 0.0});
    if let Some(c) = slab_cut {
        object["slab_cut"] = json!({ "upper": c });
    }
    json!({
        "root": root,
        "walls": [],
        "elements": [{"folder": "library/templates/IfcSlab",
            "inputs": {"boundary": [[0, 0], [12, 0], [12, 9], [0, 9]]},
            "opened_by": [{"object": 0, "level": "upper"}]}],
        "objects": [object],
        "context": {"level_elevation": 0.0, "level_height": 3.0}
    })
}

/// Draw the scene; the drawing and what was said on stderr.
fn run(root: &Path, spec: &Value, name: &str) -> (String, String) {
    let file = root.join(format!("{name}.json"));
    let out = root.join(format!("{name}.svg"));
    std::fs::write(&file, spec.to_string()).unwrap();
    let r = Command::new(env!("CARGO_BIN_EXE_opo"))
        .args(["scene", file.to_str().unwrap(), "-o", out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    (
        std::fs::read_to_string(out).unwrap(),
        String::from_utf8_lossy(&r.stderr).into_owned(),
    )
}

const AUTO: [[f64; 2]; 4] = [[-1.0, -1.0], [2.0, -1.0], [2.0, 1.0], [-1.0, 1.0]];

#[test]
fn no_setting_and_none_leave_the_slab_whole_and_auto_and_edited_cut_it() {
    let root = root("modes");
    let (none, w) = run(&root, &scene(&root, None), "none");
    assert!(w.is_empty(), "{w}");
    let (off, _) = run(
        &root,
        &scene(
            &root,
            Some(json!({"mode": "none", "outline": [AUTO], "auto_outline": [AUTO]})),
        ),
        "off",
    );
    assert_eq!(none, off, "none cuts nothing, a stored outline or not");
    let (auto, w) = run(&root, &scene(&root, Some(json!({"mode": "auto"}))), "auto");
    assert!(w.is_empty(), "{w}");
    assert_ne!(auto, none, "the automatic cut changes the drawing");
    let bigger = json!([[-1.0, -1.0], [3.0, -1.0], [3.0, 1.0], [-1.0, 1.0]]);
    let (edited, w) = run(
        &root,
        &scene(
            &root,
            Some(json!({"mode": "edited", "outline": [bigger], "auto_outline": [AUTO]})),
        ),
        "edited",
    );
    assert!(w.is_empty(), "same object, outline covers it: {w}");
    assert_ne!(edited, auto, "the edited cut is the one drawn");
}

#[test]
fn moving_and_turning_the_object_takes_the_edited_cut_with_it_without_a_warning() {
    let root = root("move");
    let bigger = json!([[-1.0, -1.0], [3.0, -1.0], [3.0, 1.0], [-1.0, 1.0]]);
    let mut s = scene(
        &root,
        Some(json!({"mode": "edited", "outline": [bigger], "auto_outline": [AUTO]})),
    );
    s["objects"][0]["at"] = json!([7.0, 5.0]);
    s["objects"][0]["angle"] = json!(90.0);
    let (_, w) = run(&root, &s, "moved");
    assert!(
        w.is_empty(),
        "no \"changed\" warning after a move and a turn: {w}"
    );
}

#[test]
fn an_edited_cut_warns_about_a_changed_object_and_an_uncovered_opening() {
    let root = root("warn");
    let small = json!([[-1.0, -1.0], [0.0, -1.0], [0.0, 1.0], [-1.0, 1.0]]);
    let longer = json!([[-1.0, -1.0], [3.0, -1.0], [3.0, 1.0], [-1.0, 1.0]]);
    let (_, w) = run(
        &root,
        &scene(
            &root,
            Some(json!({"mode": "edited", "outline": [small], "auto_outline": [longer]})),
        ),
        "warn",
    );
    assert!(w.contains("changed since"), "{w}");
    assert!(w.contains("uncovered"), "{w}");
}

#[test]
fn an_edited_cut_too_small_for_the_object_says_the_slab_shares_space_with_it() {
    let root = root("shares");
    let small = json!([[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]]);
    let (_, w) = run(
        &root,
        &scene(
            &root,
            Some(json!({"mode": "edited", "outline": [small], "auto_outline": [AUTO]})),
        ),
        "shares",
    );
    assert!(w.contains("shares") && w.contains("too small"), "{w}");
}

/// `opo audit --floor` on the scene with the object at the origin, the slab top at `floor_z` and
/// an optional headroom; its exit status and what it printed.
fn audit_floor(
    root: &Path,
    slab_cut: Option<Value>,
    floor_z: f64,
    headroom: Option<f64>,
) -> (bool, String) {
    let mut spec = scene(root, slab_cut);
    spec["objects"][0]["at"] = json!([0.0, 0.0]);
    spec["elements"][0]["inputs"]["boundary"] = json!([[-5, -5], [12, -5], [12, 9], [-5, 9]]);
    spec["floor_z"] = json!(floor_z);
    if let Some(h) = headroom {
        spec["headroom"] = json!(h);
    }
    let file = root.join("floor.json");
    std::fs::write(&file, spec.to_string()).unwrap();
    let r = Command::new(env!("CARGO_BIN_EXE_opo"))
        .args(["audit", "--floor", file.to_str().unwrap()])
        .output()
        .unwrap();
    (
        r.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&r.stdout),
            String::from_utf8_lossy(&r.stderr)
        ),
    )
}

#[test]
fn the_floor_audit_cuts_the_slab_as_the_scene_does_and_checks_the_headroom() {
    let root = root("floor");
    // The door is 2.1 m high; a slab with its top at 2.2 m reaches down to 2.0 m (or lower).
    let (ok, out) = audit_floor(&root, None, 2.2, None);
    assert!(
        !ok && out.contains("shares"),
        "no cut: the door is in the slab: {out}"
    );
    let (ok, out) = audit_floor(&root, Some(json!({"mode": "auto"})), 2.2, None);
    assert!(ok, "the automatic cut leaves the door free: {out}");
    // A headroom of 1 m: lifted by it the door reaches the slab, unless the slab is opened.
    let (ok, out) = audit_floor(&root, Some(json!({"mode": "none"})), 3.2, Some(1.0));
    assert!(
        !ok && out.contains("less than 1 m"),
        "no cut, too low: {out}"
    );
    let (ok, out) = audit_floor(&root, Some(json!({"mode": "auto"})), 3.2, Some(1.0));
    assert!(ok, "the opening covers the door: {out}");
}

/// Write the scene as IFC (`opo exact SCENE -o FILE.ifc`): the file's text, or the error.
fn ifc(root: &Path, spec: &Value, name: &str) -> Result<String, String> {
    let file = root.join(format!("{name}.json"));
    let out = root.join(format!("{name}.ifc"));
    std::fs::write(&file, spec.to_string()).unwrap();
    let r = Command::new(env!("CARGO_BIN_EXE_opo"))
        .args(["exact", file.to_str().unwrap(), "-o", out.to_str().unwrap()])
        .output()
        .unwrap();
    if !r.status.success() {
        return Err(String::from_utf8_lossy(&r.stderr).into_owned());
    }
    Ok(std::fs::read_to_string(out).unwrap())
}

/// The numbers of inner curves of the slab's profiles: one entry per profile with holes.
fn holes_in(f: &str) -> Vec<usize> {
    f.lines()
        .filter_map(|l| l.split_once("IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,"))
        .map(|(_, r)| {
            let inner = r.split_once(",(").unwrap().1;
            inner.split(')').next().unwrap().split(',').count()
        })
        .collect()
}

#[test]
fn every_cut_arrives_in_the_ifc_as_a_hole_of_the_slab_and_no_cut_leaves_it_whole() {
    let root = root("ifc");
    let bigger = json!([[-1.0, -1.0], [3.0, -1.0], [3.0, 1.0], [-1.0, 1.0]]);
    let none = ifc(&root, &scene(&root, None), "none").unwrap();
    let off = ifc(&root, &scene(&root, Some(json!({"mode": "none"}))), "off").unwrap();
    assert!(holes_in(&none).is_empty(), "no setting: the slab is whole");
    assert_eq!(none, off, "mode none gives the file of no setting");
    let auto = ifc(&root, &scene(&root, Some(json!({"mode": "auto"}))), "auto").unwrap();
    assert!(!holes_in(&auto).is_empty());
    assert!(holes_in(&auto).iter().all(|&n| n == 1));
    let edited = ifc(
        &root,
        &scene(
            &root,
            Some(json!({"mode": "edited", "outline": [bigger], "auto_outline": [AUTO]})),
        ),
        "edited",
    )
    .unwrap();
    assert!(holes_in(&edited).iter().all(|&n| n == 1) && !holes_in(&edited).is_empty());
    assert_ne!(edited, auto, "the edited outline is the one written");
    // The slab already has a hole of its own: it keeps it and gains the cut.
    let mut own = scene(&root, Some(json!({"mode": "auto"})));
    own["elements"][0]["inputs"]["holes"] =
        json!([[[8.0, 2.0], [9.0, 2.0], [9.0, 3.0], [8.0, 3.0]]]);
    let own = ifc(&root, &own, "own").unwrap();
    assert!(!holes_in(&own).is_empty() && holes_in(&own).iter().all(|&n| n == 2));
    // An edited outline that runs past the slab's edge is refused, saying why.
    let past = json!([[-5.0, -1.0], [3.0, -1.0], [3.0, 1.0], [-5.0, 1.0]]);
    let e = ifc(
        &root,
        &scene(
            &root,
            Some(json!({"mode": "edited", "outline": [past], "auto_outline": [AUTO]})),
        ),
        "past",
    )
    .unwrap_err();
    assert!(e.contains("not inside boundary"), "{e}");
}
