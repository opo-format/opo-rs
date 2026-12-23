//! The wall meeting cases of the conformance suite (proposal 0009).

use std::path::PathBuf;

use geo::{Area, BooleanOps};
use opo_recipe::joins::{
    JoinKind, JoinOverride, JoinedWall, WallEnd, WallPlan, join_with, with_saved_joins,
};
use serde_json::Value;

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn points(v: &Value) -> Vec<[f64; 2]> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()])
        .collect()
}

fn plan(w: &Value) -> WallPlan {
    let t = w["thickness"].as_f64().unwrap();
    let mut at = 0.0;
    let layers = w["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let lt = l["thickness"].as_f64().unwrap();
            let r = (
                at,
                lt,
                Some("m".to_string()),
                Some(l["function"].as_str().unwrap().to_string()),
            );
            at += lt;
            r
        })
        .collect();
    WallPlan {
        path: points(&w["path"]),
        left: t / 2.0,
        thickness: t,
        layers,
        bottom: 0.0,
        top: 3.0,
        curve: None,
        top_line: None,
    }
}

fn end(s: &str) -> WallEnd {
    if s == "start" {
        WallEnd::Start
    } else {
        WallEnd::End
    }
}

fn kind(s: &str) -> JoinKind {
    match s {
        "none" => JoinKind::None,
        "mitre" => JoinKind::Mitre,
        "butt" => JoinKind::Butt,
        _ => JoinKind::Automatic,
    }
}

fn run(case: &Value, with_overrides: bool) -> Vec<JoinedWall> {
    let walls: Vec<WallPlan> = case["walls"].as_array().unwrap().iter().map(plan).collect();
    let overrides: Vec<JoinOverride> = if with_overrides {
        case["overrides"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or(&[])
            .iter()
            .map(|o| {
                JoinOverride::new(
                    o["wall"].as_u64().unwrap() as usize,
                    end(o["end"].as_str().unwrap()),
                    kind(o["kind"].as_str().unwrap()),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    // The joins saved on the walls (proposal 0046): `join_start` and `join_end`.
    let saved: Vec<[JoinKind; 2]> = case["walls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            if with_overrides {
                [
                    kind(w["join_start"].as_str().unwrap_or("automatic")),
                    kind(w["join_end"].as_str().unwrap_or("automatic")),
                ]
            } else {
                [JoinKind::Automatic; 2]
            }
        })
        .collect();
    join_with(&walls, &with_saved_joins(&saved, &overrides))
}

#[test]
fn wall_meetings_follow_the_conformance_cases() {
    check_file("wall-meetings.json");
}

/// Joins saved on the wall (proposal 0046).
#[test]
fn join_values_on_the_wall_follow_the_conformance_cases() {
    check_file("wall-join-values.json");
}

fn check_file(name: &str) {
    let file = spec_dir().join("conformance/joins").join(name);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let j = run(case, true);
        if case.get("same_as").is_some() {
            let base = run(case, false);
            for (a, b) in j.iter().zip(&base) {
                assert!(
                    (a.shape.unsigned_area() - b.shape.unsigned_area()).abs() < tol,
                    "{id}"
                );
            }
        }
        let Some(exp) = case.get("expected") else {
            continue;
        };
        let near = |a: f64, b: f64, what: &str| {
            assert!((a - b).abs() < tol, "{id}: {what}: {a} vs {b}");
        };
        if let Some(area) = exp.get("area") {
            for (i, a) in area.as_array().unwrap().iter().enumerate() {
                near(j[i].shape.unsigned_area(), a.as_f64().unwrap(), "area");
            }
        }
        for s in exp
            .get("shared")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (a, b) = (
                s[0].as_u64().unwrap() as usize,
                s[1].as_u64().unwrap() as usize,
            );
            let shared = j[a].shape.intersection(&j[b].shape).unsigned_area();
            near(shared, s[2].as_f64().unwrap(), "shared");
        }
        for (i, row) in exp
            .get("layer_area")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            for (k, a) in row.as_array().unwrap().iter().enumerate() {
                near(
                    j[i].layers[k].0.unsigned_area(),
                    a.as_f64().unwrap(),
                    "layer",
                );
            }
        }
        for m in exp
            .get("meetings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let w = m[0].as_u64().unwrap() as usize;
            let found = j[w].meetings.iter().any(|x| {
                x.end == end(m[1].as_str().unwrap())
                    && x.other == m[2].as_u64().unwrap() as usize
                    && x.kind == kind(m[3].as_str().unwrap())
            });
            assert!(found, "{id}: meeting {m} not reported: {:?}", j[w].meetings);
        }
    }
}
