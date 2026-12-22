//! The cut cases of the conformance suite (proposal 0011).

use std::path::PathBuf;

use geo::{LineString, MultiPolygon, Polygon};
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
                bottom: z[0],
                top: z[1],
                core: l["core"].as_bool().unwrap(),
                solid: None,
            }
        })
        .collect();
    Element::new(kind(e["kind"].as_str().unwrap()), layers)
}

#[test]
fn cuts_follow_the_conformance_cases() {
    let file = spec_dir().join("conformance/joins/cuts.json");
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

#[test]
fn a_wall_under_a_top_line_is_held_as_its_true_shape() {
    use opo_recipe::cuts::WallShape;
    use opo_recipe::top_line::{Face, TopLine};
    let region = opo_recipe::MultiPolygon(vec![opo_recipe::Polygon::new(
        opo_recipe::LineString::from(vec![(0.0, -0.1), (6.0, -0.1), (6.0, 0.1), (0.0, 0.1)]),
        vec![],
    )]);
    let gable = TopLine {
        points: vec![[0.0, 3.0], [3.0, 4.5], [6.0, 3.0]],
    };
    let ramp = TopLine {
        points: vec![[0.0, 0.0], [6.0, 2.0]],
    };
    let face = Face {
        height: 3.0,
        slope_along: 0.0,
        slope_across: 30.0,
    };
    let path = [[0.0, 0.0], [6.0, 0.0]];
    let shape = |top_line, bottom_line, face| WallShape {
        path: &path,
        left: 0.1,
        thickness: 0.2,
        bottom: 0.5,
        top: 3.5,
        top_line,
        bottom_line,
        face,
    };
    let volume = |s: WallShape<'_>| -> f64 { s.solids(&region).iter().map(|c| c.volume()).sum() };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    // Flat: 6 x 0.2 x 3.
    near(volume(shape(None, None, None)), 3.6);
    // The gable: 0.2 x (6 x 3 + 6 x 1.5 / 2).
    near(volume(shape(Some(&gable), None, None)), 0.2 * 22.5);
    // On a ramp, under the gable: less 0.2 x 6 x 2 / 2.
    near(
        volume(shape(Some(&gable), Some(&ramp), None)),
        0.2 * 22.5 - 1.2,
    );
    // Under a face 3 m high on the path, sloped across, and under the flat top 3 m above the
    // base: the face cuts only the right half, by a triangle 0.1 m wide and 0.1 tan 30° high.
    let t = 30f64.to_radians().tan();
    near(
        volume(shape(None, None, Some(&face))),
        6.0 * (0.6 - 0.1 * 0.1 * t / 2.0),
    );
    // The heights start at the wall's base.
    let solids = shape(Some(&gable), None, None).solids(&region);
    let top = solids
        .iter()
        .map(|c| c.bounds()[1][2])
        .fold(f64::MIN, f64::max);
    near(top, 0.5 + 4.5);
}
