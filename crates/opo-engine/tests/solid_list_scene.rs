//! Added and subtracted solids on a wall in a scene (proposal 0047, stage 3): the vertical
//! section across the wall, the volume of each layer, the plan and the layers cut between
//! elements follow the list. The numbers are those of `conformance/joins/solid-list-scene.json`.

use std::path::PathBuf;

use opo_engine::{Evaluated, Library, Object, Scene, SceneInput, build_scene, build_scene_with};
use opo_model::Lod;
use opo_recipe::Area;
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

fn areas(layers: &[(opo_engine::Profile, Option<String>)]) -> Vec<f64> {
    layers.iter().map(|(p, _)| p.area()).collect()
}

/// Two JSON values equal, numbers to 1e-12.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-12
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

/// The round bars of a case (`bars`: `start`, `end`, `radius`) are what `opo exact` writes for a
/// bar: the solids of the entries that have a curved outline are those, in order.
fn check_bars(case: &Value) {
    let id = case["id"].as_str().unwrap();
    let round: Vec<&Value> = case["solids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| &e["solid"])
        .filter(|s| s["outer"][0]["degree"] == 2)
        .collect();
    let bars = case["bars"].as_array().cloned().unwrap_or_default();
    assert_eq!(round.len(), bars.len(), "{id}: bars");
    for (solid, bar) in round.iter().zip(&bars) {
        let p = |k: &str| {
            let v = floats(&bar[k]);
            [v[0], v[1], v[2]]
        };
        let made =
            opo_engine::Body::cylinder(p("start"), p("end"), bar["radius"].as_f64().unwrap())
                .unwrap();
        assert!(
            same(&serde_json::to_value(made).unwrap(), solid),
            "{id}: the bar is not what opo exact writes"
        );
    }
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

fn wall<'a>(lib: &Library, o: &'a Object, doc: &Value, solids: &Value) -> Evaluated<'a> {
    let inputs = json!({"path": doc["path"], "solids": solids});
    o.evaluate(lib, &map(&doc["values"]), &map(&inputs), None)
        .unwrap()
}

#[test]
fn section_volumes_and_plan_follow_the_list() {
    let file = spec().join("conformance/joins/solid-list-scene.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let object = lib
        .load(&file.parent().unwrap().join(doc["wall"].as_str().unwrap()))
        .unwrap();
    for case in doc["cases"].as_array().unwrap() {
        if case.get("slab").is_some() {
            continue;
        }
        let id = case["id"].as_str().unwrap();
        check_bars(case);
        if std::env::var("OPO_CASE").is_ok_and(|o| o != id) {
            continue;
        }
        let want = &case["expected"];
        let w = wall(&lib, &object, &doc, &case["solids"]);
        let scene = build_scene(&[&w], &[], Lod::Medium).unwrap_or_else(|e| panic!("{id}: {e}"));
        let sw = &scene.walls[0];
        near(
            &format!("{id}: volume"),
            sw.body.exact_volume().unwrap(),
            want["volume"].as_f64().unwrap(),
            tol,
        );
        let lv = want["layer_volumes"].as_array().unwrap();
        assert_eq!(sw.layer_volumes.len(), lv.len(), "{id}: layer volumes");
        for (k, (got, want)) in sw.layer_volumes.iter().zip(lv).enumerate() {
            let want = floats(want);
            near(&format!("{id}: gross {k}"), got[0], want[0], tol);
            near(&format!("{id}: net {k}"), got[1], want[1], tol);
        }
        // The layers add up to the wall.
        near(
            &format!("{id}: layers add up"),
            sw.layer_volumes.iter().map(|v| v[1]).sum(),
            want["volume"].as_f64().unwrap(),
            tol,
        );
        for (key, at) in [
            ("section", doc["section_at"].as_f64().unwrap()),
            ("section_away", doc["section_away_at"].as_f64().unwrap()),
        ] {
            let got = areas(&sw.section(at));
            let want = floats(&want[key]);
            assert_eq!(got.len(), want.len(), "{id}: {key}");
            for (k, (g, w)) in got.iter().zip(&want).enumerate() {
                near(&format!("{id}: {key} layer {k}"), *g, *w, tol);
            }
        }
        if case["solids"].as_array().is_some_and(|l| !l.is_empty())
            && want["warnings"].as_array().unwrap().is_empty()
        {
            // A wall alone in the scene: its layers as cut parts (what `opo section` draws) add up
            // to the wall, and a section drawn from them is the section of the wall.
            assert_eq!(sw.cut.len(), 3, "{id}: cut parts of a lone wall");
            near(
                &format!("{id}: cut parts add up"),
                sw.cut.iter().map(|p| p.volume).sum(),
                want["volume"].as_f64().unwrap(),
                tol,
            );
            for (k, w) in floats(&want["section"]).iter().enumerate() {
                let got = cut_section(&sw.cut[k], doc["section_at"].as_f64().unwrap());
                near(&format!("{id}: drawn section layer {k}"), got, *w, 1e-7);
            }
        } else {
            assert!(
                sw.cut.is_empty(),
                "{id}: a wall without a list is as before"
            );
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
    }
}

/// The slab of the document, over the whole wall, so that the wall's layers are cut by it
/// (proposal 0011).
fn slab<'a>(lib: &Library, o: &'a Object, doc: &Value) -> Evaluated<'a> {
    let slab = &doc["slab"];
    o.evaluate(
        lib,
        &map(&json!({"layers": slab["layers"], "elevation_offset": slab["top"]})),
        &map(&json!({"boundary": slab["boundary"]})),
        None,
    )
    .unwrap()
}

fn cut_volumes(s: &Scene) -> Vec<f64> {
    s.walls[0].cut.iter().map(|p| p.volume).collect()
}

/// The area of a part cut by the plane across the wall at `x`, as the drawing of a section
/// makes it.
fn cut_section(part: &opo_engine::CutPart, x: f64) -> f64 {
    let pieces = part
        .trimmed
        .clone()
        .or_else(|| opo_recipe::convex::from_body(&part.body))
        .unwrap_or_else(|| panic!("not straight-edged: {:?}", part.body));
    // The plane across the wall at x: the point (x, 0) and the direction along x.
    opo_recipe::solids::vertical_section(&pieces, [x, 0.0], [1.0, 0.0]).unsigned_area()
}

#[test]
fn the_layers_cut_between_elements_follow_the_list() {
    let file = spec().join("conformance/joins/solid-list-scene.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let object = lib
        .load(&file.parent().unwrap().join(doc["wall"].as_str().unwrap()))
        .unwrap();
    let slab_object = lib
        .load(&spec().join("conformance/fixtures/library/templates/IfcSlab"))
        .unwrap();
    let s = slab(&lib, &slab_object, &doc);
    let run = |solids: &Value| {
        let w = wall(&lib, &object, &doc, solids);
        build_scene_with(
            &SceneInput::new(Lod::Medium)
                .with_walls(&[&w])
                .with_others(&[&s]),
        )
        .unwrap()
    };
    let none = run(&json!([]));
    assert_eq!(none.walls[0].cut.len(), 3);
    let at = doc["section_at"].as_f64().unwrap();
    let mut seen = 0;
    for case in doc["cases"].as_array().unwrap() {
        if case.get("slab").is_none() {
            continue;
        }
        seen += 1;
        let id = case["id"].as_str().unwrap();
        if case.get("bars").is_some() {
            check_bars(case);
        }
        let want = &case["expected"];
        let r = run(&case["solids"]);
        let (a, b) = (cut_volumes(&none), cut_volumes(&r));
        for (k, w) in floats(&want["cut_change"]).iter().enumerate() {
            near(&format!("{id}: cut volume {k}"), b[k] - a[k], *w, tol);
        }
        // The parts still add up to the wall's solid.
        near(
            &format!("{id}: the parts add up to the wall"),
            b.iter().sum(),
            r.walls[0].body.exact_volume().unwrap(),
            tol,
        );
        // A section drawn from the cut parts.
        for (k, w) in floats(&want["cut_section_change"]).iter().enumerate() {
            let (x, y) = (
                cut_section(&none.walls[0].cut[k], at),
                cut_section(&r.walls[0].cut[k], at),
            );
            near(&format!("{id}: section {k}"), y - x, *w, 1e-7);
        }
    }
    assert!(seen >= 2);
}

fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Value {
    serde_json::to_value(opo_engine::Body::cuboid(lo, hi)).unwrap()
}

#[test]
fn a_slab_with_a_list_in_a_scene_keeps_its_layers_and_its_section() {
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let slab_object = lib
        .load(&spec().join("conformance/fixtures/examples/solids/solid-list-slab"))
        .unwrap();
    // A slab 6 x 4 x 0.2 m on z = 0, two layers of 0.1 m, the lower the core. A pocket of
    // 1 x 1 m from above, 0.15 m deep (all of the upper layer, 0.05 m of the core), and a block
    // of 0.5 x 0.5 x 0.1 m on the slab.
    let list = json!([
        {"op": "subtract", "solid": cuboid([1.0, 1.0, 0.05], [2.0, 2.0, 0.3])},
        {"op": "add", "solid": cuboid([4.0, 1.0, 0.2], [4.5, 1.5, 0.3])},
    ]);
    let make = |solids: Value| {
        slab_object
            .evaluate(&lib, &Map::new(), &map(&json!({"solids": solids})), None)
            .unwrap()
    };
    let (slab, none) = (make(list), make(json!([])));
    // A wall along the slab's far edge, 0.115 m over it, so the layers meet and are cut.
    let wall_object = lib
        .load(&spec().join("conformance/fixtures/library/templates/IfcWall"))
        .unwrap();
    let wall = wall_object
        .evaluate(
            &lib,
            &map(&json!({"top_mode": "unconnected", "unconnected_height": 3.0})),
            &map(&json!({"path": [[0, 4], [6, 4]]})),
            None,
        )
        .unwrap();
    let run = |s: &Evaluated| {
        build_scene_with(
            &SceneInput::new(Lod::Medium)
                .with_walls(&[&wall])
                .with_others(&[s]),
        )
        .unwrap()
    };
    let (a, b) = (run(&none), run(&slab));
    let v = |s: &Scene| -> Vec<f64> { s.elements[0].layers.iter().map(|l| l.volume).collect() };
    let (va, vb) = (v(&a), v(&b));
    // The slab layers change by what the list takes and adds, wherever the wall cut them.
    near("upper layer", vb[0] - va[0], -0.1, 1e-9);
    near("core layer", vb[1] - va[1], -0.05 + 0.025, 1e-9);
    // A section through the pocket drawn from the cut layers: 1 m wide over the upper layer's
    // 0.1 m and the core's 0.05 m (y = 1.5, across the slab).
    let area = |s: &Scene, k: usize| -> f64 {
        let part = &s.elements[0].layers[k];
        let pieces = part
            .trimmed
            .clone()
            .or_else(|| opo_recipe::convex::from_body(&part.body))
            .unwrap_or_else(|| panic!("layer {k} cannot be drawn: {:?}", part.body));
        opo_recipe::solids::vertical_section(&pieces, [0.0, 1.5], [0.0, 1.0]).unsigned_area()
    };
    near("section, upper", area(&b, 0) - area(&a, 0), -0.1, 1e-7);
    near("section, core", area(&b, 1) - area(&a, 1), -0.05, 1e-7);
}
