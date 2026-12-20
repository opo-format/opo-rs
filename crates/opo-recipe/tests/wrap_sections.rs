//! The cases of the conformance suite for layers that wrap at the head, the sill and the
//! frame of an opening (proposal 0010, `conformance/joins/layer-wrap-sections.json`).

use std::path::PathBuf;

use geo::{Area, LineString, MultiPolygon, Polygon};
use opo_recipe::wrap::{
    SectionVoid, Wrap, WrapLayer, section_areas_at, wrap_at_end, wrap_at_opening,
};
use serde_json::Value;

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn pair(v: &Value) -> [f64; 2] {
    [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()]
}

/// A rectangle in plan.
fn rect(x: [f64; 2], y: [f64; 2]) -> MultiPolygon<f64> {
    MultiPolygon(vec![Polygon::new(
        LineString::from(vec![
            (x[0], y[0]),
            (x[1], y[0]),
            (x[1], y[1]),
            (x[0], y[1]),
            (x[0], y[0]),
        ]),
        vec![],
    )])
}

#[test]
fn layer_wrap_sections_follow_the_conformance_cases() {
    let file = spec_dir().join("conformance/joins/layer-wrap-sections.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    let wall = &doc["wall"];
    let length = wall["length"].as_f64().unwrap();
    let (bottom, top) = (
        wall["bottom"].as_f64().unwrap(),
        wall["top"].as_f64().unwrap(),
    );
    let thicknesses: Vec<f64> = wall["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_f64().unwrap())
        .collect();
    let thickness: f64 = thicknesses.iter().sum();
    let left = thickness / 2.0;
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let n = thicknesses.len();
        let mut start = 0.0;
        let layers: Vec<WrapLayer> = thicknesses
            .iter()
            .enumerate()
            .map(|(k, &t)| {
                let wrap = match k {
                    0 => Wrap::parse(case["front"].as_str().unwrap()),
                    k if k == n - 1 => Wrap::parse(case["back"].as_str().unwrap()),
                    _ => Wrap::None,
                };
                let l = WrapLayer {
                    start,
                    thickness: t,
                    wrap,
                };
                start += t;
                l
            })
            .collect();
        let voids: Vec<([f64; 2], SectionVoid)> = case["voids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                let frame = v.get("frame").map(pair);
                (pair(&v["x"]), SectionVoid::flat(pair(&v["z"]), frame))
            })
            .collect();
        let got: Vec<f64> = match case["view"].as_str().unwrap() {
            "section" => {
                let vs: Vec<SectionVoid> = voids.iter().map(|(_, v)| v.clone()).collect();
                section_areas_at(
                    &layers,
                    left,
                    thickness,
                    bottom,
                    top,
                    &vs,
                    Some(length / 2.0),
                )
                .iter()
                .map(|a| a.unsigned_area())
                .collect()
            }
            "plan" => {
                // The wall's length less the voids, as pieces along x (built directly, so that
                // the layers start exact).
                let mut cuts: Vec<[f64; 2]> = voids.iter().map(|(x, _)| *x).collect();
                cuts.sort_by(|a, b| a[0].total_cmp(&b[0]));
                let mut pieces = Vec::new();
                let mut from = 0.0;
                for c in &cuts {
                    pieces.push([from, c[0]]);
                    from = c[1];
                }
                pieces.push([from, length]);
                let mut areas: Vec<MultiPolygon<f64>> = layers
                    .iter()
                    .map(|l| {
                        let y = [left - l.start - l.thickness, left - l.start];
                        MultiPolygon(pieces.iter().flat_map(|x| rect(*x, y).0).collect())
                    })
                    .collect();
                let feet: Vec<MultiPolygon<f64>> =
                    voids.iter().map(|(x, _)| rect(*x, [-left, left])).collect();
                for ((_, v), f) in voids.iter().zip(&feet) {
                    wrap_at_opening(
                        &mut areas,
                        &layers,
                        left,
                        thickness,
                        f,
                        [0.0, 0.0],
                        [1.0, 0.0],
                        v.frame,
                    );
                }
                wrap_at_end(
                    &mut areas,
                    &layers,
                    left,
                    thickness,
                    [0.0, 0.0],
                    [1.0, 0.0],
                    true,
                );
                wrap_at_end(
                    &mut areas,
                    &layers,
                    left,
                    thickness,
                    [length, 0.0],
                    [1.0, 0.0],
                    false,
                );
                areas.iter().map(|a| a.unsigned_area()).collect()
            }
            other => panic!("{id}: unknown view {other}"),
        };
        let want: Vec<f64> = case["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert_eq!(got.len(), want.len(), "{id}");
        for (g, w) in got.iter().zip(&want) {
            assert!((g - w).abs() < tol, "{id}: {got:?} vs {want:?}");
        }
    }
}
