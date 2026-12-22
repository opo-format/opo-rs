//! Rounded corners on paths (proposal 0026): the conformance cases of
//! `joins/rounded-corners.json`, and what follows from them.

use std::path::PathBuf;

use opo_engine::{Anchor, Context, Library, Placement, build_scene};
use opo_model::Lod;
use serde_json::{Map, Value, json};

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn object(m: &Value) -> Map<String, Value> {
    m.as_object().cloned().unwrap_or_default()
}

fn curve(path: &Value) -> opo_feel::curve::Curve {
    let v = opo_feel::Value::from_json(path);
    opo_feel::curve::Curve::from_value(&v, false).unwrap()
}

#[test]
fn rounded_corners_follow_the_conformance_cases() {
    let file = spec().join("conformance/joins/rounded-corners.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    let dir = file.parent().unwrap();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let wall = lib.load(&dir.join(doc["wall"].as_str().unwrap())).unwrap();
    let opening = lib
        .load(&dir.join(doc["opening"].as_str().unwrap()))
        .unwrap();
    let values = object(&doc["values"]);
    let ctx = Context::default();
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let path = &case["walls"][0]["path"];
        let ev = wall
            .evaluate_in(&lib, &values, &object(&json!({"path": path})), None, &ctx)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        let hosted: Vec<_> = case["openings"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|o| {
                let v = object(&json!({
                    "width": o["width"], "height": o["height"], "sill_height": o["sill"]
                }));
                let ev = opening
                    .evaluate_in(&lib, &v, &Map::new(), Some(&ev.provides().unwrap()), &ctx)
                    .unwrap_or_else(|e| panic!("{id}: {e}"));
                let from = match o["from"].as_str().unwrap() {
                    "start" => Anchor::Start,
                    "end" => Anchor::End,
                    _ => Anchor::Vertex(o["vertex"].as_u64().unwrap() as usize),
                };
                (ev, o["at"].as_f64().unwrap(), from)
            })
            .collect();
        let placements: Vec<_> = hosted
            .iter()
            .map(|(e, at, from)| Placement {
                from: *from,
                ..Placement::new(e, 0, *at)
            })
            .collect();
        let scene =
            build_scene(&[&ev], &placements, Lod::Medium).unwrap_or_else(|e| panic!("{id}: {e}"));
        let want = &case["expected"];
        let got_length = curve(path).length();
        assert!(
            (got_length - want["length"].as_f64().unwrap()).abs() < tol,
            "{id}: length {got_length}"
        );
        let volume = scene.walls[0].body.exact_volume().unwrap();
        assert!(
            (volume - want["volume"].as_f64().unwrap()).abs() < tol,
            "{id}: volume {volume}"
        );
        let notes = want["notes"].as_array().unwrap();
        assert_eq!(
            notes.is_empty(),
            scene.walls[0].notes.is_empty(),
            "{id}: {:?}",
            scene.walls[0].notes
        );
        for n in notes {
            assert!(
                scene.walls[0]
                    .notes
                    .iter()
                    .any(|g| g.contains(n.as_str().unwrap())),
                "{id}: {:?}",
                scene.walls[0].notes
            );
        }
        if let Some(areas) = want["layer_area"].as_array() {
            for (i, (a, (p, _))) in areas.iter().zip(&scene.walls[0].layers).enumerate() {
                assert!(
                    (p.area() - a.as_f64().unwrap()).abs() < tol,
                    "{id}: layer {i}: {}",
                    p.area()
                );
            }
        }
        if let Some(other) = case.get("same_as_polyline") {
            let same = wall
                .evaluate_in(&lib, &values, &object(&json!({"path": other})), None, &ctx)
                .unwrap();
            let s = build_scene(&[&same], &[], Lod::Medium).unwrap();
            let v = s.walls[0].body.exact_volume().unwrap();
            assert!((v - volume).abs() < tol, "{id}: {v}");
        }
        for (o, (p, _)) in want["openings"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .zip(placements.iter().map(|p| (p, ())))
        {
            let d = p.distance(&ev).unwrap();
            assert!(
                (d - o["distance"].as_f64().unwrap()).abs() < tol,
                "{id}: distance {d}"
            );
            let q = curve(path).point_at(d);
            let w = o["point"].as_array().unwrap();
            assert!(
                (q[0] - w[0].as_f64().unwrap()).abs() < tol
                    && (q[1] - w[1].as_f64().unwrap()).abs() < tol,
                "{id}: point {q:?}"
            );
        }
    }
}

#[test]
fn the_plan_of_the_issue_case_is_one_outline_without_a_line_across() {
    let file = spec().join("conformance/joins/rounded-corners.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let wall = lib
        .load(&file.parent().unwrap().join(doc["wall"].as_str().unwrap()))
        .unwrap();
    let path = &doc["cases"][0]["walls"][0]["path"];
    let ev = wall
        .evaluate(
            &lib,
            &object(&doc["values"]),
            &object(&json!({"path": path})),
            None,
        )
        .unwrap();
    let scene = build_scene(&[&ev], &[], Lod::Medium).unwrap();
    // One extrusion whose plan is a single outline: two lines and an arc on each face, and a
    // line across each end; nothing across the wall where the arc begins.
    let opo_engine::Body::Extrusion { outer, holes, .. } = &scene.walls[0].body else {
        panic!("{:?}", scene.walls[0].body);
    };
    assert!(holes.is_empty());
    assert_eq!(outer.0.len(), 8);
    let arcs = outer.0.iter().filter(|c| c.degree == 2).count();
    assert_eq!(arcs, 2);
}
