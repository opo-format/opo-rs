//! Added solids are cut with their host (proposal 0058): what a wall's list adds joins the core
//! layer before the openings and the cuts between elements, so the openings of the wall cut it
//! through its whole depth, the other elements cut it as they cut the core layer, and a wall under
//! a top line cuts it to its shape. The numbers are those of
//! `conformance/joins/solid-list-cuts.json`, worked out by hand there.

use std::path::PathBuf;

use opo_engine::{
    Evaluated, Library, Object, Placement, Scene, SceneInput, build_scene, build_scene_with,
};
use opo_model::Lod;
use serde_json::{Map, Value, json};

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn map(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn near(what: &str, got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "{what}: {got} vs {want}");
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

fn document() -> (Value, PathBuf) {
    let file = spec().join("conformance/joins/solid-list-cuts.json");
    let doc = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    (doc, file.parent().unwrap().to_path_buf())
}

fn evaluate<'a>(
    lib: &Library,
    o: &'a Object,
    doc: &Value,
    case: &Value,
    extra: Option<(&str, &Value)>,
) -> Evaluated<'a> {
    let mut inputs = json!({"path": doc["path"], "solids": case["solids"]});
    if let Some((k, v)) = extra {
        inputs[k] = v.clone();
    }
    o.evaluate(lib, &map(&doc["values"]), &map(&inputs), None)
        .unwrap()
}

fn areas(layers: &[(opo_engine::Profile, Option<String>)]) -> Vec<f64> {
    layers.iter().map(|(p, _)| p.area()).collect()
}

/// What a case of the walls (a door, a top line or nothing) says about the scene.
fn check_wall(id: &str, doc: &Value, case: &Value, scene: &Scene) {
    let tol = doc["tolerance"].as_f64().unwrap();
    let want = &case["expected"];
    let sw = &scene.walls[0];
    near(
        &format!("{id}: volume"),
        sw.body.exact_volume().unwrap(),
        want["volume"].as_f64().unwrap(),
        tol,
    );
    if let Some(lv) = want.get("layer_volumes") {
        let lv = lv.as_array().unwrap();
        assert_eq!(sw.layer_volumes.len(), lv.len(), "{id}: layer volumes");
        for (k, (got, want)) in sw.layer_volumes.iter().zip(lv).enumerate() {
            let want = floats(want);
            near(&format!("{id}: gross {k}"), got[0], want[0], tol);
            near(&format!("{id}: net {k}"), got[1], want[1], tol);
        }
        near(
            &format!("{id}: layers add up"),
            sw.layer_volumes.iter().map(|v| v[1]).sum(),
            want["volume"].as_f64().unwrap(),
            tol,
        );
    }
    let at = case
        .get("section_at")
        .and_then(Value::as_f64)
        .unwrap_or(2.5);
    let away = case
        .get("section_away_at")
        .and_then(Value::as_f64)
        .unwrap_or(doc["section_away_at"].as_f64().unwrap());
    for (key, x) in [("section", at), ("section_away", away)] {
        let got = areas(&sw.section(x));
        let want = floats(&want[key]);
        assert_eq!(got.len(), want.len(), "{id}: {key}");
        for (k, (g, w)) in got.iter().zip(&want).enumerate() {
            near(&format!("{id}: {key} layer {k}"), *g, *w, tol);
        }
    }
    let plan = areas(&sw.layers);
    for (k, (g, w)) in plan.iter().zip(floats(&want["plan"])).enumerate() {
        near(
            &format!("{id}: plan layer {k}"),
            *g,
            w,
            doc["plan_tolerance"].as_f64().unwrap(),
        );
    }
    let notes = sw.notes.join("\n");
    for text in want["warnings"].as_array().unwrap() {
        assert!(notes.contains(text.as_str().unwrap()), "{id}: {notes}");
    }
    for text in want["quiet"].as_array().unwrap() {
        assert!(!notes.contains(text.as_str().unwrap()), "{id}: {notes}");
    }
}

#[test]
fn the_openings_cut_what_a_wall_adds_through_its_whole_depth() {
    let (doc, dir) = document();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let object = lib.load(&dir.join(doc["wall"].as_str().unwrap())).unwrap();
    let door = lib.load(&dir.join(doc["door"].as_str().unwrap())).unwrap();
    let mut seen = 0;
    for case in doc["cases"].as_array().unwrap() {
        let kind = case["kind"].as_str().unwrap();
        if kind != "door" && kind != "plain" {
            continue;
        }
        seen += 1;
        let id = case["id"].as_str().unwrap();
        let w = evaluate(&lib, &object, &doc, case, None);
        let scene = if kind == "door" {
            let d = door
                .evaluate(&lib, &Map::new(), &Map::new(), Some(&w.provides().unwrap()))
                .unwrap();
            let at = doc["door_at"].as_f64().unwrap();
            build_scene(&[&w], &[Placement::new(&d, 0, at)], Lod::Medium).unwrap()
        } else {
            build_scene(&[&w], &[], Lod::Medium).unwrap()
        };
        check_wall(id, &doc, case, &scene);
    }
    assert!(seen >= 5);
}

#[test]
fn a_wall_under_a_top_line_cuts_what_it_adds_to_its_shape() {
    let (doc, dir) = document();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let object = lib
        .load(&dir.join(doc["top_line_wall"].as_str().unwrap()))
        .unwrap();
    let mut seen = 0;
    for case in doc["cases"].as_array().unwrap() {
        if case["kind"] != "top_line" {
            continue;
        }
        seen += 1;
        let id = case["id"].as_str().unwrap();
        let w = evaluate(
            &lib,
            &object,
            &doc,
            case,
            Some(("top_line", &case["top_line"])),
        );
        let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
        check_wall(id, &doc, case, &scene);
    }
    assert!(seen >= 2);
}

#[test]
fn what_a_wall_adds_cuts_a_slab_as_the_core_layer_does() {
    let (doc, dir) = document();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let object = lib.load(&dir.join(doc["wall"].as_str().unwrap())).unwrap();
    let slab_object = lib
        .load(&spec().join("conformance/fixtures/library/templates/IfcSlab"))
        .unwrap();
    let slab = &doc["slab"];
    let s = slab_object
        .evaluate(
            &lib,
            &map(&json!({"layers": slab["layers"], "elevation_offset": slab["top"]})),
            &map(&json!({"boundary": slab["boundary"]})),
            None,
        )
        .unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    for case in doc["cases"].as_array().unwrap() {
        if case["kind"] != "slab" {
            continue;
        }
        let id = case["id"].as_str().unwrap();
        let want = &case["expected"];
        let w = evaluate(&lib, &object, &doc, case, None);
        let scene = build_scene_with(
            &SceneInput::new(Lod::Medium)
                .with_walls(&[&w])
                .with_others(&[&s]),
        )
        .unwrap();
        near(
            &format!("{id}: wall"),
            scene.walls[0].body.exact_volume().unwrap(),
            want["volume"].as_f64().unwrap(),
            tol,
        );
        let cut: Vec<f64> = scene.walls[0].cut.iter().map(|p| p.volume).collect();
        for (k, w) in floats(&want["wall_cut"]).iter().enumerate() {
            near(&format!("{id}: wall layer {k}"), cut[k], *w, tol);
        }
        let layers: Vec<f64> = scene.elements[0].layers.iter().map(|l| l.volume).collect();
        for (k, w) in floats(&want["slab_layers"]).iter().enumerate() {
            near(&format!("{id}: slab layer {k}"), layers[k], *w, tol);
        }
    }
}
