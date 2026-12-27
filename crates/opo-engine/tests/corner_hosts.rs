//! Objects hosted in two walls at a corner (proposal 0072): the conformance cases of
//! `hosted/corner.json`.

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement, build_scene, corner_hosts};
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

#[test]
fn corner_objects_follow_the_conformance_cases() {
    let file = spec().join("conformance/hosted/corner.json");
    let Ok(text) = std::fs::read_to_string(&file) else {
        eprintln!("skipped: no hosted/corner.json in this spec");
        return;
    };
    let doc: Value = serde_json::from_str(&text).unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    let dir = file.parent().unwrap();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let wall = lib.load(&dir.join(doc["wall"].as_str().unwrap())).unwrap();
    let ctx = Context::default();
    let object = |name: &str| lib.load(&dir.join(doc[name].as_str().unwrap())).unwrap();
    let corner = object("object");
    let plain = object("plain_object");
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let walls: Vec<_> = case["walls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|path| {
                let inputs = map(&json!({ "path": path }));
                wall.evaluate_in(&lib, &map(&doc["wall_values"]), &inputs, None, &ctx)
                    .unwrap_or_else(|e| panic!("{id}: {e}"))
            })
            .collect();
        let refs: Vec<_> = walls.iter().collect();
        let (first, second) = (
            case["wall"].as_u64().unwrap_or(0) as usize,
            case["wall2"].as_u64().unwrap_or(1) as usize,
        );
        let result = (|| {
            // The same wall twice is refused by the scene, not by the corner.
            let other = if first == second { 1 - first } else { second };
            let hosts =
                corner_hosts(&walls[first], &walls[other], &[]).map_err(|e| e.to_string())?;
            let which = if case["object"].as_str() == Some("plain") {
                &plain
            } else {
                &corner
            };
            let placed = which
                .evaluate_in(
                    &lib,
                    &map(&case["values"]),
                    &Map::new(),
                    Some(&hosts.host),
                    &ctx,
                )
                .map_err(|e| e.to_string())?;
            let scene = build_scene(
                &refs,
                &[Placement::new(&placed, first, 0.0).with_second_wall(second)],
                Lod::Medium,
            )
            .map_err(|e| e.to_string())?;
            let gross = build_scene(&refs, &[], Lod::Medium).map_err(|e| e.to_string())?;
            let loss: Vec<f64> = (0..2)
                .map(|i| gross.walls[i].body.volume() - scene.walls[i].body.volume())
                .collect();
            Ok::<_, String>((hosts.corner.angle, loss))
        })();
        let want = &case["expected"];
        if let Some(text) = want["refused"].as_str() {
            let err = result.err().unwrap_or_else(|| panic!("{id}: not refused"));
            assert!(err.contains(text), "{id}: `{err}` lacks `{text}`");
            continue;
        }
        let (angle, loss) = result.unwrap_or_else(|e| panic!("{id}: {e}"));
        if std::env::var_os("OPO_PRINT_CORNER").is_some() {
            eprintln!("{id}: angle {angle:?} loss {loss:?}");
        }
        assert!(
            (angle - want["angle"].as_f64().unwrap()).abs() < 1e-6,
            "{id}: angle {angle}"
        );
        for (i, w) in want["wall_loss"].as_array().unwrap().iter().enumerate() {
            let w = w.as_f64().unwrap();
            assert!(
                (loss[i] - w).abs() <= tol * w.max(1e-3),
                "{id}: wall {i} loses {} not {w}",
                loss[i]
            );
        }
    }
}
