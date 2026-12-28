//! `resolve_slab_cuts` (proposal 0068): the step an application runs on a scene before it
//! draws or exports it, so that the objects that open a slab cut it.

use std::path::PathBuf;

use opo_engine::resolve_slab_cuts;
use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

/// A library root with the slab template and a door that has an upper opening, a 3 x 2 m
/// rectangle round its origin.
fn root() -> PathBuf {
    let root = std::env::temp_dir().join(format!("opo-resolve-slab-cuts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let slab = root.join("library/templates/IfcSlab");
    std::fs::create_dir_all(&slab).unwrap();
    for e in std::fs::read_dir(fixtures().join("library/templates/IfcSlab")).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_file() {
            std::fs::copy(e.path(), slab.join(e.file_name())).unwrap();
        }
    }
    let door = fixtures().join("examples/door/single-swing-door/object.ifcx");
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

fn scene(root: &std::path::Path, opened_by: bool, cut: Value) -> Value {
    let mut slab = json!({"folder": "library/templates/IfcSlab",
        "inputs": {"boundary": [[0, 0], [12, 0], [12, 9], [0, 9]]}});
    if opened_by {
        slab["opened_by"] = json!([{"object": 0, "level": "upper"}]);
    }
    json!({"root": root, "elements": [slab], "objects": [{
        "folder": "library/objects/test-door", "at": [4.0, 4.0], "slab_cut": {"upper": cut}}],
        "context": {"level_elevation": 0.0, "level_height": 3.0}})
}

#[test]
fn the_cut_is_added_to_the_slabs_holes_and_a_scene_without_opened_by_is_left_alone() {
    let root = root();
    let mut plain = scene(&root, false, json!({"mode": "auto"}));
    let before = plain.clone();
    let r = resolve_slab_cuts(&mut plain).unwrap();
    assert_eq!(plain, before);
    assert!(r.cuts.is_empty() && r.warnings.is_empty());

    let mut cut = scene(&root, true, json!({"mode": "auto"}));
    let r = resolve_slab_cuts(&mut cut).unwrap();
    assert_eq!(
        cut["elements"][0]["inputs"]["holes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        (r.cuts.len(), r.cuts[0].element, &r.cuts[0].openers[..]),
        (1, 0, &[0][..])
    );

    let mut none = scene(&root, true, json!({"mode": "none"}));
    let before = none.clone();
    resolve_slab_cuts(&mut none).unwrap();
    assert_eq!(none, before, "mode none cuts nothing");
}

#[test]
fn an_opener_that_is_not_in_the_scene_is_refused() {
    let root = root();
    let mut s = scene(&root, true, json!({"mode": "auto"}));
    s["elements"][0]["opened_by"][0]["object"] = json!(3);
    let e = resolve_slab_cuts(&mut s).unwrap_err();
    assert!(e.contains("object 3"), "{e}");
}
