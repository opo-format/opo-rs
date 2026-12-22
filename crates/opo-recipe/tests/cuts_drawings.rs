//! The drawing cases of cuts between elements in the conformance suite (proposal 0011, spec
//! §4 "Joins merge by material"): the layers are cut, a plane cuts them for a plan or a
//! section, overlaps of parts that stay whole go to one layer by the drawing order (proposal
//! 0023), and regions of the same material merge.

use std::path::PathBuf;

use geo::{Area, LineString, MultiPolygon, Polygon};
use opo_recipe::cuts::{
    DrawingCut, Element, Kind, Layer, ToDraw, cut, in_drawing_order, merge_by_material,
    region_solids,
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

fn perimeter(p: &MultiPolygon<f64>) -> f64 {
    let ring = |r: &LineString<f64>| {
        r.0.windows(2)
            .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
            .sum::<f64>()
    };
    p.0.iter()
        .map(|q| ring(q.exterior()) + q.interiors().iter().map(ring).sum::<f64>())
        .sum()
}

/// The edges of a region's rings.
fn edges(p: &MultiPolygon<f64>) -> Vec<[(f64, f64); 2]> {
    let ring = |r: &LineString<f64>| -> Vec<[(f64, f64); 2]> {
        r.0.windows(2)
            .map(|w| [(w[0].x, w[0].y), (w[1].x, w[1].y)])
            .collect()
    };
    p.0.iter()
        .flat_map(|q| {
            let mut e = ring(q.exterior());
            q.interiors().iter().for_each(|r| e.extend(ring(r)));
            e
        })
        .collect()
}

/// The length two regions' boundaries have in common: edges that lie on one line (within
/// 0.1 µm, since corners found by different cuts can be a few nanometres apart) count for the
/// length where they overlap.
fn shared(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> f64 {
    const TOL: f64 = 1e-7;
    let mut total = 0.0;
    for [p, q] in edges(a) {
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let len = dx.hypot(dy);
        if len < TOL {
            continue;
        }
        let (ux, uy) = (dx / len, dy / len);
        for [r, s] in edges(b) {
            let off = |c: (f64, f64)| ((c.0 - p.0) * -uy + (c.1 - p.1) * ux).abs();
            if off(r) > TOL || off(s) > TOL {
                continue;
            }
            let t = |c: (f64, f64)| (c.0 - p.0) * ux + (c.1 - p.1) * uy;
            let (t0, t1) = (t(r).min(t(s)), t(r).max(t(s)));
            total += (t1.min(len) - t0.max(0.0)).max(0.0);
        }
    }
    total
}

/// Total length of the lines drawn: every region's boundary, a line shared by two regions
/// counted once.
fn lines(regions: &[MultiPolygon<f64>]) -> f64 {
    let mut total: f64 = regions.iter().map(perimeter).sum();
    for i in 0..regions.len() {
        for j in i + 1..regions.len() {
            total -= shared(&regions[i], &regions[j]);
        }
    }
    total
}

#[test]
fn cut_drawings_follow_the_conformance_cases() {
    check_cases("cuts-drawings.json", false);
}

/// The same cases with every layer held as convex solids, the way sloped layers are: the
/// drawings from the solids must match.
#[test]
fn cut_drawings_from_solids_follow_the_conformance_cases() {
    check_cases("cuts-drawings.json", true);
}

fn check_cases(name: &str, as_solids: bool) {
    let file = spec_dir().join("conformance/joins").join(name);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let rel = doc["tolerance_relative"].as_f64().unwrap();
    let near = |g: f64, w: f64| (g - w).abs() <= rel * w.abs().max(1e-3);
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let given = case["elements"].as_array().unwrap();
        let mut elements: Vec<Element> = given.iter().map(element).collect();
        if as_solids {
            for l in elements.iter_mut().flat_map(|e| e.layers.iter_mut()) {
                l.solid = Some(region_solids(&l.region, l.bottom, l.top));
            }
        }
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
        let c = &case["cut"];
        let plane = if let Some(s) = c.get("section") {
            match (s.get("x"), s.get("y")) {
                (Some(x), _) => DrawingCut::SectionX(x.as_f64().unwrap()),
                (_, Some(y)) => DrawingCut::SectionY(y.as_f64().unwrap()),
                _ => panic!("{id}: a section needs x or y"),
            }
        } else {
            DrawingCut::Plan(c["plan"]["z"].as_f64().unwrap())
        };
        let got = cut(&elements, &whole);
        let drawn: Vec<ToDraw<String>> = got
            .iter()
            .zip(given)
            .zip(&elements)
            .enumerate()
            .flat_map(|(i, ((layers, e), el))| {
                layers
                    .iter()
                    .zip(e["layers"].as_array().unwrap())
                    .zip(&el.layers)
                    .map(move |((l, g), given_layer)| ToDraw {
                        material: g["material"].as_str().unwrap().to_string(),
                        core: given_layer.core,
                        element: i,
                        region: l.drawn(plane),
                    })
            })
            .collect();
        let mut merged = merge_by_material(in_drawing_order(&drawn));
        merged.retain(|(_, s)| s.unsigned_area() > 1e-12);
        merged.sort_by(|a, b| a.0.cmp(&b.0));
        let want = case["expected"]["regions"].as_array().unwrap();
        assert_eq!(merged.len(), want.len(), "{id}: materials");
        for ((m, shape), w) in merged.iter().zip(want) {
            assert_eq!(m, w["material"].as_str().unwrap(), "{id}");
            let mut areas: Vec<f64> = shape.0.iter().map(|p| p.unsigned_area()).collect();
            areas.sort_by(|a, b| b.total_cmp(a));
            let wa: Vec<f64> = w["areas"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            assert_eq!(areas.len(), wa.len(), "{id}: regions of {m}: {areas:?}");
            for (g, w) in areas.iter().zip(&wa) {
                assert!(near(*g, *w), "{id}: {m}: {areas:?} vs {wa:?}");
            }
        }
        let shapes: Vec<MultiPolygon<f64>> = merged
            .iter()
            .flat_map(|(_, s)| s.0.iter().map(|p| MultiPolygon(vec![p.clone()])))
            .collect();
        let l = lines(&shapes);
        let wl = case["expected"]["lines"].as_f64().unwrap();
        assert!(near(l, wl), "{id}: lines {l} vs {wl}");
    }
}
