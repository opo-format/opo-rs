//! The cut cases of the conformance suite for sloped elements (proposal 0011,
//! `conformance/joins/cuts-sloped.json`).

use std::path::PathBuf;

use geo::{LineString, MultiPolygon, Polygon};
use opo_recipe::convex::Convex;
use opo_recipe::cuts::{Element, Kind, Layer, cut};
use serde_json::Value;

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn pair(v: &Value) -> [f64; 2] {
    [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()]
}

fn kind(s: &str) -> Kind {
    match s {
        "wall" => Kind::Wall,
        "slab" => Kind::Slab,
        "column" => Kind::Column,
        "roof" => Kind::Roof,
        "beam" => Kind::Beam,
        "curtain_wall" => Kind::CurtainWall,
        "stair" => Kind::Stair,
        _ => Kind::Other,
    }
}

fn element(e: &Value) -> Element {
    let layers = e["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let (x, y, z) = (pair(&l["x"]), pair(&l["y"]), pair(&l["z"]));
            let slope = l.get("slope").map(pair);
            // A sloped layer: its bottom plane through the four corners, two triangles swept
            // up by its thickness; the region is its footprint, bottom and top its extremes.
            let (solid, bottom, top) = match slope {
                None => (None, z[0], z[1]),
                Some(g) => {
                    let at =
                        |px: f64, py: f64| [px, py, z[0] + g[0] * (px - x[0]) + g[1] * (py - y[0])];
                    let (a, b, c, d) = (
                        at(x[0], y[0]),
                        at(x[1], y[0]),
                        at(x[1], y[1]),
                        at(x[0], y[1]),
                    );
                    let up = [0.0, 0.0, z[1] - z[0]];
                    let zs = [a[2], b[2], c[2], d[2]];
                    let lo = zs.iter().copied().fold(f64::MAX, f64::min);
                    let hi = zs.iter().copied().fold(f64::MIN, f64::max) + up[2];
                    (
                        Some(vec![
                            Convex::prism([a, b, c], up),
                            Convex::prism([a, c, d], up),
                        ]),
                        lo,
                        hi,
                    )
                }
            };
            Layer {
                region: MultiPolygon(vec![Polygon::new(
                    LineString::from(vec![
                        (x[0], y[0]),
                        (x[1], y[0]),
                        (x[1], y[1]),
                        (x[0], y[1]),
                        (x[0], y[0]),
                    ]),
                    vec![],
                )]),
                bottom,
                top,
                core: l["core"].as_bool().unwrap(),
                solid,
            }
        })
        .collect();
    Element::new(kind(e["kind"].as_str().unwrap()), layers)
}

#[test]
fn sloped_cuts_follow_the_conformance_cases() {
    let file = spec_dir().join("conformance/joins/cuts-sloped.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let rel = doc["tolerance_relative"].as_f64().unwrap();
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let elements: Vec<Element> = case["elements"]
            .as_array()
            .unwrap()
            .iter()
            .map(element)
            .collect();
        let whole: Vec<(usize, usize)> = case
            .get("whole")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|p| {
                (
                    p[0].as_u64().unwrap() as usize,
                    p[1].as_u64().unwrap() as usize,
                )
            })
            .collect();
        let got = cut(&elements, &whole);
        let near = |g: f64, w: f64, what: &str| {
            assert!(
                (g - w).abs() <= rel * w.abs().max(1e-3),
                "{id}: {what}: {g} vs {w}"
            );
        };
        for (e, want) in case["expected"].as_array().unwrap().iter().enumerate() {
            let Some(want) = want.as_array() else {
                continue;
            };
            assert_eq!(got[e].len(), want.len(), "{id}");
            for (l, w) in want.iter().enumerate() {
                near(got[e][l].volume, w.as_f64().unwrap(), "volume");
            }
        }
        if let Some(total) = case.get("wall_total") {
            let sum: f64 = got[0].iter().map(|l| l.volume).sum();
            near(sum, total.as_f64().unwrap(), "wall total");
        }
    }
}
