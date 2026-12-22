//! Drawing sloped layers (proposal 0011): the sloped cases of the conformance suite
//! (`conformance/joins/cuts-sloped.json`) are cut, then cut again by planes for sections and
//! plans. The suite gives volumes, not drawings, so the drawings are checked two ways: swept
//! across the element, a layer's drawn area adds up to its volume in the suite (in sections
//! along x and along y and in plans), and a few sections worked by hand.

use std::path::PathBuf;

use geo::{Area, LineString, MultiPolygon, Polygon};
use opo_recipe::convex::Convex;
use opo_recipe::cuts::{CutLayer, DrawingCut, Element, Kind, Layer, cut};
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

/// An element of the file. A layer with `slope` has its bottom plane through its four
/// corners and is two triangles swept up by its thickness; its region is its footprint and
/// its bottom and top its lowest and highest point.
fn element(e: &Value) -> Element {
    let layers = e["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let (x, y, z) = (pair(&l["x"]), pair(&l["y"]), pair(&l["z"]));
            let (solid, bottom, top) = match l.get("slope").map(pair) {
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

fn cases() -> Vec<(String, Vec<Vec<CutLayer>>, Value, f64)> {
    let file = spec_dir().join("conformance/joins/cuts-sloped.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let rel = doc["tolerance_relative"].as_f64().unwrap();
    doc["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| {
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
            (
                case["id"].as_str().unwrap().to_string(),
                cut(&elements, &whole),
                case["expected"].clone(),
                rel,
            )
        })
        .collect()
}

/// The heights along `axis` (0 x, 1 y, 2 z) where the drawn area of a layer can change how it
/// grows: the corners of its solids, or the edges of its prism pieces.
fn breaks(l: &CutLayer, axis: usize) -> Vec<f64> {
    let mut t: Vec<f64> = match &l.solids {
        Some(s) => s.iter().flat_map(Convex::points).map(|p| p[axis]).collect(),
        None => l
            .pieces
            .iter()
            .flat_map(|(bottom, top, region)| {
                let corners = region.0.iter().flat_map(|p| p.exterior().0.iter());
                match axis {
                    0 => corners.map(|c| c.x).collect(),
                    1 => corners.map(|c| c.y).collect(),
                    _ => vec![*bottom, *top],
                }
            })
            .collect(),
    };
    t.sort_by(f64::total_cmp);
    t.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    t
}

/// The drawn area swept across the layer along `axis`. Between two breaks the area of a plane
/// section of convex solids is a polynomial of degree two at most, so two-point Gauss
/// quadrature on each stretch is exact.
fn swept(l: &CutLayer, axis: usize) -> f64 {
    let plane = |t: f64| match axis {
        0 => DrawingCut::SectionX(t),
        1 => DrawingCut::SectionY(t),
        _ => DrawingCut::Plan(t),
    };
    let g = 0.5 / 3f64.sqrt();
    breaks(l, axis)
        .windows(2)
        .map(|w| {
            let (m, h) = ((w[0] + w[1]) / 2.0, w[1] - w[0]);
            h / 2.0
                * (l.drawn(plane(m - g * h)).unsigned_area()
                    + l.drawn(plane(m + g * h)).unsigned_area())
        })
        .sum()
}

#[test]
fn sloped_layers_drawn_across_add_up_to_their_volumes() {
    for (id, got, expected, rel) in cases() {
        for (e, want) in expected.as_array().unwrap().iter().enumerate() {
            for (k, w) in want.as_array().unwrap().iter().enumerate() {
                let w = w.as_f64().unwrap();
                for axis in 0..3 {
                    let v = swept(&got[e][k], axis);
                    assert!(
                        (v - w).abs() <= rel * w.abs().max(1e-3),
                        "{id}: element {e} layer {k} along axis {axis}: {v} vs {w}"
                    );
                }
            }
        }
    }
}

fn areas(m: &MultiPolygon<f64>) -> Vec<f64> {
    let mut a: Vec<f64> = m.0.iter().map(|p| p.unsigned_area()).collect();
    a.sort_by(f64::total_cmp);
    a
}

fn near(got: &[f64], want: &[f64]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 1e-7, "{got:?} vs {want:?}");
    }
}

#[test]
fn sloped_sections_worked_by_hand() {
    let all = cases();
    let find = |id: &str| &all.iter().find(|c| c.0 == id).unwrap().1;

    // A slab rising 1 in 10 away from a wall, section x = 2 (y across, z up). The brick
    // keeps its whole 0.2 x 4 height; the slab's concrete, 0.2 high all along, keeps a strip
    // 0.02 wide under the outer plaster and 2.9 wide beyond the wall: 0.004 and 0.58 m2.
    let r = find("sloped-slab-through-wall");
    let x2 = DrawingCut::SectionX(2.0);
    near(&areas(&r[0][1].drawn(x2)), &[0.8]);
    near(&areas(&r[1][1].drawn(x2)), &[0.004, 0.58]);
    // The screed, 0.06 high, loses the 0.2 of the brick: 0.0012 and 0.174.
    near(&areas(&r[1][0].drawn(x2)), &[0.0012, 0.174]);
    // A section along the wall at y = 1, through the slab only: two flat strips 4 long.
    let y1 = DrawingCut::SectionY(1.0);
    near(&areas(&r[1][0].drawn(y1)), &[0.24]);
    near(&areas(&r[1][1].drawn(y1)), &[0.8]);
    assert!(r[0][1].drawn(y1).0.is_empty());

    // A roof rising 1 in 20 along x over a flat slab, plan at z = -0.05: the roof's finish
    // (bottom -0.1 + 0.05 (x - 3)) is there for x from 3 to 4, 1 x 3; the screed (z -0.06 to
    // 0, x 0 to 4) loses that metre to it and keeps 3 x 3.
    let r = find("sloped-roof-on-slab");
    let z = DrawingCut::Plan(-0.05);
    near(&areas(&r[1][0].drawn(z)), &[3.0]);
    near(&areas(&r[0][0].drawn(z)), &[9.0]);
}
