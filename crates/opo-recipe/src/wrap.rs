//! Wall layers that wrap (proposal 0010): a layer can turn round the side of an opening or
//! the free end of its wall and cover the ends of the layers inside it. Only the plan areas
//! of the layers change; the wall's shape, solid and the size of its openings do not.
//!
//! A wrapping layer has a *return* at each cut: a strip as wide as the layer is thick, along
//! the wall, from the layer's own face across every layer inside it to the far face. Where
//! the layers on both faces wrap, their returns meet at the middle of the space between them.

use geo::{Area, BooleanOps, LineString, MultiPolygon, Polygon};
use opo_feel::Value;

use crate::joins::Lines;
use crate::run::Evaluation;

/// Where a layer wraps (the `wrap` value of a layer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wrap {
    /// Cut square (the default).
    #[default]
    None,
    /// At the sides of openings.
    Openings,
    /// At free ends of the wall.
    Ends,
    /// Both.
    Both,
}

impl Wrap {
    /// Read the `wrap` value of a layer; anything unknown is [`Wrap::None`].
    pub fn parse(s: &str) -> Wrap {
        match s {
            "openings" => Wrap::Openings,
            "ends" => Wrap::Ends,
            "both" => Wrap::Both,
            _ => Wrap::None,
        }
    }

    fn at_openings(self) -> bool {
        matches!(self, Wrap::Openings | Wrap::Both)
    }

    fn at_ends(self) -> bool {
        matches!(self, Wrap::Ends | Wrap::Both)
    }
}

/// What the wrapping of one layer needs: where it lies across the wall and whether it wraps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WrapLayer {
    /// Distance of the layer's near face from the wall's front face.
    pub start: f64,
    /// Thickness.
    pub thickness: f64,
    /// Where it wraps.
    pub wrap: Wrap,
}

/// The `wrap` value of each layer of a wall, in the order of its `layers` value.
pub fn layer_wraps(ev: &Evaluation) -> Vec<Wrap> {
    match ev.eval("layers") {
        Ok(Value::List(ls)) => ls
            .iter()
            .map(|l| match l {
                Value::Context(m) => match m.get("wrap") {
                    Some(Value::String(s)) => Wrap::parse(s),
                    _ => Wrap::None,
                },
                _ => Wrap::None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A rectangle in the wall's frame: `along` the travel direction `d` from `o`, `across` to
/// its left.
fn rect(o: [f64; 2], d: [f64; 2], along: [f64; 2], across: [f64; 2]) -> MultiPolygon<f64> {
    let p = |a: f64, v: f64| (o[0] + d[0] * a - d[1] * v, o[1] + d[1] * a + d[0] * v);
    MultiPolygon(vec![Polygon::new(
        LineString::from(vec![
            p(along[0], across[0]),
            p(along[1], across[0]),
            p(along[1], across[1]),
            p(along[0], across[1]),
            p(along[0], across[0]),
        ]),
        vec![],
    )])
}

/// Give each wrapping layer its returns inside `strips` (`along` ranges of the wall's frame
/// per layer thickness) and take them from the layers inside it. `ends` says whether the
/// cut is a free end (else an opening).
fn wrap_strips(
    areas: &mut [MultiPolygon<f64>],
    layers: &[WrapLayer],
    left: f64,
    thickness: f64,
    frame: ([f64; 2], [f64; 2]),
    ends: bool,
    strips: &dyn Fn(f64) -> Vec<[f64; 2]>,
) {
    let (o, d) = frame;
    let (front, back) = (left, left - thickness);
    let applies = |l: &WrapLayer| {
        if ends {
            l.wrap.at_ends()
        } else {
            l.wrap.at_openings()
        }
    };
    // The face edge of a layer: offsets of its two faces, outer then inner (towards the far
    // face of the wall).
    let near_front = |l: &WrapLayer| {
        let mid = front - l.start - l.thickness / 2.0;
        (front - mid) <= (mid - back)
    };
    for (i, l) in layers.iter().enumerate() {
        if !applies(l) || l.thickness <= 0.0 || i >= areas.len() {
            continue;
        }
        let from_front = near_front(l);
        let inner_edge = if from_front {
            front - l.start - l.thickness
        } else {
            front - l.start
        };
        // A wrapper on the other face: the returns meet half way between the inner edges.
        let other = layers.iter().enumerate().find(|(k, m)| {
            *k != i && applies(m) && near_front(m) != from_front && *k < areas.len()
        });
        let limit = other.map(|(_, m)| {
            let e = if near_front(m) {
                front - m.start - m.thickness
            } else {
                front - m.start
            };
            (inner_edge + e) / 2.0
        });
        let across = if from_front {
            [limit.unwrap_or(back - 1.0), front + 1.0]
        } else {
            [back - 1.0, limit.unwrap_or(front + 1.0)]
        };
        // The layer and the layers inside it.
        let group: Vec<usize> = (0..layers.len().min(areas.len()))
            .filter(|&j| {
                j == i
                    || if from_front {
                        layers[j].start >= layers[i].start + layers[i].thickness - 1e-12
                    } else {
                        layers[j].start + layers[j].thickness <= layers[i].start + 1e-12
                    }
            })
            .collect();
        let mut ret = MultiPolygon::<f64>(Vec::new());
        for a in strips(l.thickness) {
            ret = ret.union(&rect(o, d, a, across));
        }
        let mut cover = MultiPolygon::<f64>(Vec::new());
        for &j in &group {
            cover = cover.union(&areas[j]);
        }
        let ret = ret.intersection(&cover);
        if ret.unsigned_area() < 1e-14 {
            continue;
        }
        for &j in &group {
            if j != i {
                areas[j] = areas[j].difference(&ret);
            }
        }
        areas[i] = areas[i].union(&ret);
        // Put the new corners back on the lines they were built from: the polygon library
        // rounds to its grid.
        let mut lines = Lines::default();
        let n = [-d[1], d[0]];
        let offsets = layers
            .iter()
            .flat_map(|m| [front - m.start, front - m.start - m.thickness])
            .chain(limit);
        for off in offsets {
            lines.add([o[0] + n[0] * off, o[1] + n[1] * off], d);
        }
        for a in strips(l.thickness).iter().flatten() {
            lines.add([o[0] + d[0] * a, o[1] + d[1] * a], n);
        }
        for &j in &group {
            areas[j] = lines.snapped(&areas[j], 1e-7);
        }
    }
}

/// Wrap the layers round the sides of one opening: `foot` is the opening's footprint in plan,
/// the wall runs from `origin` along `dir` there. `areas` are the layers' plan areas, with the
/// opening already cut, in the order of `layers`.
pub fn wrap_at_opening(
    areas: &mut [MultiPolygon<f64>],
    layers: &[WrapLayer],
    left: f64,
    thickness: f64,
    foot: &MultiPolygon<f64>,
    origin: [f64; 2],
    dir: [f64; 2],
) {
    // The extent of each part of the opening along the wall.
    let ranges: Vec<[f64; 2]> = foot
        .0
        .iter()
        .map(|p| {
            p.exterior().coords().fold([f64::MAX, f64::MIN], |r, c| {
                let a = (c.x - origin[0]) * dir[0] + (c.y - origin[1]) * dir[1];
                [r[0].min(a), r[1].max(a)]
            })
        })
        .collect();
    wrap_strips(areas, layers, left, thickness, (origin, dir), false, &|t| {
        ranges
            .iter()
            .flat_map(|r| [[r[0] - t, r[0]], [r[1], r[1] + t]])
            .collect()
    });
}

/// Wrap the layers round a free end of the wall: the end is at `point`, the wall travels along
/// `dir` there, and `start` says whether it is the start of the path (the wall lies ahead) or
/// its end (the wall lies behind).
pub fn wrap_at_end(
    areas: &mut [MultiPolygon<f64>],
    layers: &[WrapLayer],
    left: f64,
    thickness: f64,
    point: [f64; 2],
    dir: [f64; 2],
    start: bool,
) {
    wrap_strips(areas, layers, left, thickness, (point, dir), true, &|t| {
        vec![if start { [0.0, t] } else { [-t, 0.0] }]
    });
}
