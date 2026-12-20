//! Wall layers that wrap (proposal 0010): a layer can turn round the side of an opening or
//! the free end of its wall and cover the ends of the layers inside it. Only the plan areas
//! of the layers change; the wall's shape, solid and the size of its openings do not.
//!
//! A wrapping layer has a *return* at each cut: a strip as wide as the layer is thick, along
//! the wall, from the layer's own face across every layer inside it to the far face. Where
//! the layers on both faces wrap, their returns meet at the middle of the space between them.

use geo::{Area, BooleanOps, LineString, MultiPolygon, Polygon};
use opo_feel::Value;
use serde::Serialize;

use crate::joins::Lines;
use crate::run::Evaluation;

/// Where a layer wraps (the `wrap` value of a layer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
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
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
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
#[allow(clippy::too_many_arguments)]
fn wrap_strips(
    areas: &mut [MultiPolygon<f64>],
    layers: &[WrapLayer],
    left: f64,
    thickness: f64,
    frame: ([f64; 2], [f64; 2]),
    ends: bool,
    stop: Option<[f64; 2]>,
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
        let mut across = if from_front {
            [limit.unwrap_or(back - 1.0), front + 1.0]
        } else {
            [back - 1.0, limit.unwrap_or(front + 1.0)]
        };
        // A frame in the hole: the return goes on to the frame and stops on the face of it
        // that is nearest to the wrapping layer (proposal 0010).
        if let Some([f_lo, f_hi]) = stop {
            if from_front {
                across[0] = across[0].max(f_hi);
            } else {
                across[1] = across[1].min(f_lo);
            }
        }
        if across[0] >= across[1] {
            continue;
        }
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

/// Wrap the layers round the sides of one opening: `frame` is the range of the hosted
/// object's frame across the wall (offsets from the path, low then high), if it has one; the
/// returns stop on its face. `foot` is the opening's footprint in plan,
/// the wall runs from `origin` along `dir` there. `areas` are the layers' plan areas, with the
/// opening already cut, in the order of `layers`.
#[allow(clippy::too_many_arguments)]
pub fn wrap_at_opening(
    areas: &mut [MultiPolygon<f64>],
    layers: &[WrapLayer],
    left: f64,
    thickness: f64,
    foot: &MultiPolygon<f64>,
    origin: [f64; 2],
    dir: [f64; 2],
    frame: Option<[f64; 2]>,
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
    wrap_strips(
        areas,
        layers,
        left,
        thickness,
        (origin, dir),
        false,
        frame,
        &|t| {
            ranges
                .iter()
                .flat_map(|r| [[r[0] - t, r[0]], [r[1], r[1] + t]])
                .collect()
        },
    );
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
    wrap_strips(
        areas,
        layers,
        left,
        thickness,
        (point, dir),
        true,
        None,
        &|t| vec![if start { [0.0, t] } else { [-t, 0.0] }],
    );
}

/// One void as a wall section sees it: its height range and the range of its frame across the
/// wall, if the hosted object has one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SectionVoid {
    /// Height of the sill and of the head, from the same zero as the wall's bottom and top.
    pub z: [f64; 2],
    /// Offsets from the wall's path (positive to the left) of the frame's two faces.
    pub frame: Option<[f64; 2]>,
}

/// The layers of a wall in a vertical section across it (proposal 0010): areas in the plane
/// of the cut with `x` the height and `y` the offset from the wall's path (positive to the
/// left). The wall runs from `bottom` to `top`; each void is cut through every layer, and the
/// layers that wrap at openings turn under the head and, where the void does not reach the
/// bottom, over the sill. A door to the floor has no sill return.
pub fn section_areas(
    layers: &[WrapLayer],
    left: f64,
    thickness: f64,
    bottom: f64,
    top: f64,
    voids: &[SectionVoid],
) -> Vec<MultiPolygon<f64>> {
    let front = left;
    let mut areas: Vec<MultiPolygon<f64>> = layers
        .iter()
        .map(|l| {
            let band = rect(
                [0.0, 0.0],
                [1.0, 0.0],
                [bottom, top],
                [front - l.start - l.thickness, front - l.start],
            );
            voids.iter().fold(band, |a, v| {
                a.difference(&rect(
                    [0.0, 0.0],
                    [1.0, 0.0],
                    v.z,
                    [left - thickness - 1.0, left + 1.0],
                ))
            })
        })
        .collect();
    // The polygon library rounds to its grid: put the corners back on the lines they come from.
    let mut lines = Lines::default();
    for l in layers {
        for off in [front - l.start, front - l.start - l.thickness] {
            lines.add([0.0, off], [1.0, 0.0]);
        }
    }
    for z in [bottom, top]
        .into_iter()
        .chain(voids.iter().flat_map(|v| v.z))
    {
        lines.add([z, 0.0], [0.0, 1.0]);
    }
    for a in &mut areas {
        *a = lines.snapped(a, 1e-7);
    }
    for v in voids {
        let (sill, head) = (v.z[0] > bottom + 1e-9, v.z[1] < top - 1e-9);
        wrap_strips(
            &mut areas,
            layers,
            left,
            thickness,
            ([0.0, 0.0], [1.0, 0.0]),
            false,
            v.frame,
            &|t| {
                let mut s = Vec::new();
                if head {
                    s.push([v.z[1], v.z[1] + t]);
                }
                if sill {
                    s.push([v.z[0] - t, v.z[0]]);
                }
                s
            },
        );
    }
    areas
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layers(front: Wrap) -> Vec<WrapLayer> {
        vec![
            WrapLayer {
                start: 0.0,
                thickness: 0.015,
                wrap: front,
            },
            WrapLayer {
                start: 0.015,
                thickness: 0.2,
                wrap: Wrap::None,
            },
            WrapLayer {
                start: 0.215,
                thickness: 0.015,
                wrap: Wrap::None,
            },
        ]
    }

    fn areas(front: Wrap, voids: &[SectionVoid]) -> Vec<f64> {
        section_areas(&layers(front), 0.115, 0.23, 0.0, 3.0, voids)
            .iter()
            .map(|a| a.unsigned_area())
            .collect()
    }

    fn void(z: [f64; 2], frame: Option<[f64; 2]>) -> SectionVoid {
        SectionVoid { z, frame }
    }

    #[test]
    fn a_window_has_returns_under_the_head_and_over_the_sill() {
        let v = [void([0.9, 2.1], None)];
        let square = areas(Wrap::None, &v);
        let wrapped = areas(Wrap::Openings, &v);
        let r = 2.0 * 0.015 * 0.215;
        assert!((wrapped[0] - square[0] - r).abs() < 1e-9, "{wrapped:?}");
        assert!((wrapped[1] - square[1] + 2.0 * 0.015 * 0.2).abs() < 1e-9);
        assert!((wrapped[2] - square[2] + 2.0 * 0.015 * 0.015).abs() < 1e-9);
        assert!((wrapped.iter().sum::<f64>() - square.iter().sum::<f64>()).abs() < 1e-9);
    }

    #[test]
    fn a_door_to_the_floor_has_no_sill_return() {
        let v = [void([0.0, 2.1], None)];
        let gain = areas(Wrap::Openings, &v)[0] - areas(Wrap::None, &v)[0];
        assert!((gain - 0.015 * 0.215).abs() < 1e-9, "{gain}");
    }

    #[test]
    fn the_return_stops_on_the_frame() {
        // A frame between y = -0.05 and 0.05: the front finish (y from 0.1 to 0.115) returns
        // from the front face to the frame's front face (0.065 deep, 0.05 of it inside the core).
        let v = [void([0.9, 2.1], Some([-0.05, 0.05]))];
        let gain = areas(Wrap::Openings, &v)[0] - areas(Wrap::None, &v)[0];
        assert!((gain - 2.0 * 0.015 * 0.05).abs() < 1e-9, "{gain}");
        // The layers behind the frame are cut square: the back finish loses nothing.
        let back = areas(Wrap::Openings, &v)[2] - areas(Wrap::None, &v)[2];
        assert!(back.abs() < 1e-9, "{back}");
    }

    #[test]
    fn two_voids_closer_than_a_return_count_nothing_twice() {
        let v = [void([0.9, 1.5], None), void([1.51, 2.1], None)];
        let a = areas(Wrap::Openings, &v);
        let all = areas(Wrap::None, &v);
        assert!((a.iter().sum::<f64>() - all.iter().sum::<f64>()).abs() < 1e-9);
    }
}
