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
    // The extent of each part of the opening along the wall and across it.
    let n = [-dir[1], dir[0]];
    let (front, back) = (left, left - thickness);
    let tol = 1e-6;
    let mut ranges: Vec<[f64; 2]> = Vec::new();
    // Parts that do not reach the far face (niches): along range, across range.
    let mut niches: Vec<([f64; 2], [f64; 2])> = Vec::new();
    for p in &foot.0 {
        let (mut al, mut ac) = ([f64::MAX, f64::MIN], [f64::MAX, f64::MIN]);
        for c in p.exterior().coords() {
            let a = (c.x - origin[0]) * dir[0] + (c.y - origin[1]) * dir[1];
            let v = (c.x - origin[0]) * n[0] + (c.y - origin[1]) * n[1];
            al = [al[0].min(a), al[1].max(a)];
            ac = [ac[0].min(v), ac[1].max(v)];
        }
        if ac[0] <= back + tol && ac[1] >= front - tol {
            ranges.push(al);
        } else {
            niches.push((al, ac));
        }
    }
    for (al, ac) in niches {
        wrap_niche(
            areas,
            layers,
            left,
            thickness,
            (origin, dir),
            &[al[0], al[1]],
            ac,
            [false, false],
        );
    }
    if ranges.is_empty() {
        return;
    }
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

/// Wrap the layers round a niche: a void that opens on one face of the wall and stops inside
/// it. The layers on the open face that wrap at openings have a return along the sides of the
/// niche and across its back, as wide as the layer is thick; the layers inside lose it.
/// Layers on the other face are not exposed and do not wrap. The niche runs `along` the wall
/// from `frame.0` (direction `frame.1`) and `across` it (offsets from the path); `closed` says
/// whether the strip beyond the low and the high end of `along` is not wanted (a sill or head
/// that is not there, in a section).
#[allow(clippy::too_many_arguments)]
fn wrap_niche(
    areas: &mut [MultiPolygon<f64>],
    layers: &[WrapLayer],
    left: f64,
    thickness: f64,
    frame: ([f64; 2], [f64; 2]),
    along: &[f64; 2],
    across: [f64; 2],
    closed: [bool; 2],
) {
    let (o, d) = frame;
    let (front, back) = (left, left - thickness);
    let tol = 1e-6;
    // The face the niche opens on.
    let opens_front = across[1] >= front - tol;
    if !opens_front && across[0] > back + tol {
        return; // inside the wall: no face sees it
    }
    let n = [-d[1], d[0]];
    for (i, l) in layers.iter().enumerate() {
        if !l.wrap.at_openings() || l.thickness <= 0.0 || i >= areas.len() {
            continue;
        }
        let mid = front - l.start - l.thickness / 2.0;
        let on_front = (front - mid) <= (mid - back);
        if on_front != opens_front {
            continue;
        }
        let t = l.thickness;
        let (lo, hi) = (
            along[0] - if closed[0] { 0.0 } else { t },
            along[1] + if closed[1] { 0.0 } else { t },
        );
        // The ring: a band of width t round the niche on the sides and the back.
        let (c0, c1) = if opens_front {
            (across[0] - t, front + 1.0)
        } else {
            (back - 1.0, across[1] + t)
        };
        let ring = rect(o, d, [lo, hi], [c0, c1]).difference(&rect(
            o,
            d,
            [along[0], along[1]],
            if opens_front {
                [across[0], front + 1.0]
            } else {
                [back - 1.0, across[1]]
            },
        ));
        let group: Vec<usize> = (0..layers.len().min(areas.len()))
            .filter(|&j| {
                j == i
                    || if opens_front {
                        layers[j].start >= l.start + l.thickness - 1e-12
                    } else {
                        layers[j].start + layers[j].thickness <= l.start + 1e-12
                    }
            })
            .collect();
        let mut cover = MultiPolygon::<f64>(Vec::new());
        for &j in &group {
            cover = cover.union(&areas[j]);
        }
        let ret = ring.intersection(&cover);
        if ret.unsigned_area() < 1e-14 {
            continue;
        }
        for &j in &group {
            if j != i {
                areas[j] = areas[j].difference(&ret);
            }
        }
        areas[i] = areas[i].union(&ret);
        let mut lines = Lines::default();
        for m in layers {
            for off in [front - m.start, front - m.start - m.thickness] {
                lines.add([o[0] + n[0] * off, o[1] + n[1] * off], d);
            }
        }
        for off in [across[0], across[1], across[0] - t, across[1] + t] {
            lines.add([o[0] + n[0] * off, o[1] + n[1] * off], d);
        }
        for a in [lo, along[0], along[1], hi] {
            lines.add([o[0] + d[0] * a, o[1] + d[1] * a], n);
        }
        for &j in &group {
            areas[j] = lines.snapped(&areas[j], 1e-7);
        }
    }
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
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SectionVoid {
    /// Height of the sill and of the head, from the same zero as the wall's bottom and top.
    pub z: [f64; 2],
    /// Offsets from the wall's path (positive to the left) of the frame's two faces.
    pub frame: Option<[f64; 2]>,
    /// Offsets from the wall's path (positive to the left) of the void's two faces, if it does
    /// not run right through the wall (a niche).
    pub across: Option<[f64; 2]>,
    /// The void's outline in the plane of the wall, as polygons of (distance along the wall,
    /// height), for a head or sill that is not flat (an arch). Empty: the box `z` over the
    /// void's whole range.
    pub outline: Vec<Vec<[f64; 2]>>,
    /// Whether this is a notch of the opening (a recess for a sill board, a pocket beside the
    /// opening) and not the opening itself: it is cut from every layer but the layers do not
    /// wrap round it.
    pub notch: bool,
}

impl SectionVoid {
    /// A void with a flat head and sill that runs through the wall.
    pub fn flat(z: [f64; 2], frame: Option<[f64; 2]>) -> SectionVoid {
        SectionVoid {
            z,
            frame,
            across: None,
            outline: Vec::new(),
            notch: false,
        }
    }

    /// The void's height range at distance `at` along the wall: from the outline if it has
    /// one (an arched head is lower at its sides), else the box `z`. `None` where the
    /// outline does not reach `at`.
    pub fn z_at(&self, at: f64) -> Option<[f64; 2]> {
        if self.outline.is_empty() {
            return Some(self.z);
        }
        let mut range: Option<[f64; 2]> = None;
        for poly in &self.outline {
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                let (lo, hi) = (a[0].min(b[0]), a[0].max(b[0]));
                if at < lo - 1e-12 || at > hi + 1e-12 {
                    continue;
                }
                let zs = if (b[0] - a[0]).abs() < 1e-12 {
                    [a[1], b[1]]
                } else {
                    let z = a[1] + (b[1] - a[1]) * (at - a[0]) / (b[0] - a[0]);
                    [z, z]
                };
                for z in zs {
                    range = Some(match range {
                        Some(r) => [r[0].min(z), r[1].max(z)],
                        None => [z, z],
                    });
                }
            }
        }
        range.filter(|r| r[1] - r[0] > 1e-9)
    }
}

/// The outline of a void in the plane of the wall: polygons of (distance along the wall,
/// height). `body` is the void in world coordinates, `origin` and `dir` the wall's point and
/// direction at distance `at` along its path. Curves are sampled finely (the head of an arch
/// is within 10 µm of the true arc). An extrusion whose direction runs across the wall gives
/// its loop as it is; one that does not gives the hull of the loop and the loop moved by the
/// direction.
pub fn void_outline(
    body: &crate::exact::Body,
    origin: [f64; 2],
    dir: [f64; 2],
    at: f64,
) -> Vec<Vec<[f64; 2]>> {
    use crate::exact::{Body, Loop};
    fn sample(l: &Loop) -> Vec<[f64; 3]> {
        let mut pts = Vec::new();
        for c in &l.0 {
            let s = opo_feel::curve::Spline {
                degree: c.degree,
                knots: c.knots.clone(),
                hom: c
                    .points
                    .iter()
                    .zip(&c.weights)
                    .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w])
                    .collect(),
            };
            let (t0, t1) = (c.knots[0], c.knots[c.knots.len() - 1]);
            let n = if c.degree == 1 { 1 } else { 256 };
            for k in 0..n {
                pts.push(s.point(t0 + (t1 - t0) * k as f64 / n as f64));
            }
        }
        pts
    }
    let mut out = Vec::new();
    let walk = |b: &Body, out: &mut Vec<Vec<[f64; 2]>>| {
        fn go(b: &Body, origin: [f64; 2], dir: [f64; 2], at: f64, out: &mut Vec<Vec<[f64; 2]>>) {
            match b {
                Body::Extrusion {
                    outer, direction, ..
                } => {
                    let pr = |q: [f64; 3]| {
                        [
                            at + (q[0] - origin[0]) * dir[0] + (q[1] - origin[1]) * dir[1],
                            q[2],
                        ]
                    };
                    let pts = sample(outer);
                    let shift = pr([
                        origin[0] + direction[0],
                        origin[1] + direction[1],
                        direction[2],
                    ]);
                    let shift = [shift[0] - at, shift[1]];
                    let poly: Vec<[f64; 2]> = pts.iter().map(|q| pr(*q)).collect();
                    if shift[0].abs() < 1e-9 && shift[1].abs() < 1e-9 || poly.len() < 3 {
                        out.push(poly);
                        return;
                    }
                    if poly.len() >= 3 {
                        use geo::ConvexHull;
                        let all: Vec<geo::Point<f64>> = poly
                            .iter()
                            .flat_map(|q| [*q, [q[0] + shift[0], q[1] + shift[1]]])
                            .map(|q| geo::Point::new(q[0], q[1]))
                            .collect();
                        let hull = geo::MultiPoint::from(all).convex_hull();
                        let mut h: Vec<[f64; 2]> =
                            hull.exterior().coords().map(|c| [c.x, c.y]).collect();
                        h.pop();
                        out.push(h);
                    }
                }
                Body::Union { of } => of.iter().for_each(|x| go(x, origin, dir, at, out)),
                Body::Difference { from, .. } => go(from, origin, dir, at, out),
                // A revolution is not a flat section of a wall opening: it adds no outline.
                Body::Revolution { .. }
                | Body::Loft { .. }
                | Body::FlatSolid { .. }
                | Body::Polyhedron { .. }
                | Body::SpiralStep { .. }
                | Body::Face { .. } => {}
            }
        }
        go(b, origin, dir, at, out)
    };
    walk(body, &mut out);
    out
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
    section_areas_at(layers, left, thickness, bottom, top, voids, None)
}

/// [`section_areas`] for a section at distance `at` along the wall: the height range of each
/// void is taken at `at` (an arched head is lower towards its sides), and voids that do not
/// reach `at` are left out. Without `at` the box of each void is used.
pub fn section_areas_at(
    layers: &[WrapLayer],
    left: f64,
    thickness: f64,
    bottom: f64,
    top: f64,
    voids: &[SectionVoid],
    at: Option<f64>,
) -> Vec<MultiPolygon<f64>> {
    let voids: Vec<SectionVoid> = voids
        .iter()
        .filter_map(|v| {
            let z = match at {
                Some(a) => v.z_at(a)?,
                None => v.z,
            };
            Some(SectionVoid { z, ..v.clone() })
        })
        .collect();
    let voids = &voids[..];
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
                    v.across.map_or([left - thickness - 1.0, left + 1.0], |c| {
                        [
                            if c[0] <= left - thickness + 1e-6 {
                                left - thickness - 1.0
                            } else {
                                c[0]
                            },
                            if c[1] >= left - 1e-6 {
                                left + 1.0
                            } else {
                                c[1]
                            },
                        ]
                    }),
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
        if v.notch {
            continue;
        }
        let (sill, head) = (v.z[0] > bottom + 1e-9, v.z[1] < top - 1e-9);
        let niche = v
            .across
            .is_some_and(|c| !(c[0] <= left - thickness + 1e-6 && c[1] >= left - 1e-6));
        if let (true, Some(c)) = (niche, v.across) {
            wrap_niche(
                &mut areas,
                layers,
                left,
                thickness,
                ([0.0, 0.0], [1.0, 0.0]),
                &v.z,
                c,
                [!sill, !head],
            );
            continue;
        }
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
        SectionVoid::flat(z, frame)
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
    fn a_notch_is_cut_as_it_is_and_nothing_wraps_round_it() {
        // The opening 0.9 to 2.1 high through the wall, and a notch for a sill board 0.87 to
        // 0.9 high in the front half only (y from 0 to 0.115): the notch takes its own
        // volume, not that of the box round both.
        let opening = void([0.9, 2.1], None);
        let notch = SectionVoid {
            z: [0.87, 0.9],
            across: Some([0.0, 0.115]),
            notch: true,
            ..void([0.87, 0.9], None)
        };
        let with = areas(Wrap::Openings, &[opening.clone(), notch]);
        let without = areas(Wrap::Openings, &[opening]);
        let taken = 0.03 * 0.115;
        assert!(
            (without.iter().sum::<f64>() - with.iter().sum::<f64>() - taken).abs() < 1e-9,
            "{with:?} {without:?}"
        );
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

    fn rect_mp(x: [f64; 2], y: [f64; 2]) -> MultiPolygon<f64> {
        rect([0.0, 0.0], [1.0, 0.0], x, y)
    }

    /// The three layers of `layers` as plan areas of a wall 4 m long along x, y from -0.115 to
    /// 0.115 (front, to the left, at y = 0.115).
    fn plan(front: Wrap) -> (Vec<WrapLayer>, Vec<MultiPolygon<f64>>) {
        let l = layers(front);
        let a = l
            .iter()
            .map(|m| rect_mp([0.0, 4.0], [0.115 - m.start - m.thickness, 0.115 - m.start]))
            .collect();
        (l, a)
    }

    #[test]
    fn a_niche_in_plan_wraps_its_sides_and_back_with_the_front_finish() {
        // A niche 0.6 wide, from the front face (y = 0.115) back to y = 0.0.
        let (l, mut a) = plan(Wrap::Openings);
        let foot = rect_mp([1.7, 2.3], [0.0, 0.2]);
        for x in &mut a {
            *x = x.difference(&foot);
        }
        let before: Vec<f64> = a.iter().map(|x| x.unsigned_area()).collect();
        wrap_at_opening(&mut a, &l, 0.115, 0.23, &foot, [0.0, 0.0], [1.0, 0.0], None);
        let after: Vec<f64> = a.iter().map(|x| x.unsigned_area()).collect();
        // The return: two sides 0.015 wide from y = 0 up to the front finish's inner face
        // (0.1), and a back 0.6 + 2 × 0.015 wide, 0.015 deep, all taken from the core.
        let sides = 2.0 * 0.015 * (0.1 - 0.0);
        let back = (0.6 + 2.0 * 0.015) * 0.015;
        // The front finish gains the strip beside the niche only where it is not already.
        assert!(
            (after[0] - before[0] - (sides + back)).abs() < 1e-7,
            "{after:?} {before:?}"
        );
        assert!((before[1] - after[1] - (sides + back)).abs() < 1e-7);
        // The back finish and the total are unchanged.
        assert!((after[2] - before[2]).abs() < 1e-7);
        assert!((after.iter().sum::<f64>() - before.iter().sum::<f64>()).abs() < 1e-7);
    }

    #[test]
    fn a_niche_does_not_wrap_for_a_finish_on_the_other_face() {
        // The niche opens on the front; only a wrapping back finish: nothing changes.
        let mut l = layers(Wrap::None);
        l[2].wrap = Wrap::Openings;
        let a: Vec<_> = l
            .iter()
            .map(|m| rect_mp([0.0, 4.0], [0.115 - m.start - m.thickness, 0.115 - m.start]))
            .collect();
        let foot = rect_mp([1.7, 2.3], [0.0, 0.2]);
        let mut b: Vec<_> = a.iter().map(|x| x.difference(&foot)).collect();
        let c = b.clone();
        wrap_at_opening(&mut b, &l, 0.115, 0.23, &foot, [0.0, 0.0], [1.0, 0.0], None);
        for (x, y) in b.iter().zip(&c) {
            assert!((x.unsigned_area() - y.unsigned_area()).abs() < 1e-12);
        }
    }

    #[test]
    fn a_niche_in_a_section_wraps_its_head_sill_and_back() {
        let l = layers(Wrap::Openings);
        // Niche from z 0.9 to 2.1, open on the front (y 0.115), 0.115 deep.
        let niche = SectionVoid {
            z: [0.9, 2.1],
            frame: None,
            across: Some([0.0, 0.115]),
            outline: Vec::new(),
            notch: false,
        };
        let wrapped = section_areas(&l, 0.115, 0.23, 0.0, 3.0, std::slice::from_ref(&niche));
        let plain = section_areas(&layers(Wrap::None), 0.115, 0.23, 0.0, 3.0, &[niche]);
        let gain = wrapped[0].unsigned_area() - plain[0].unsigned_area();
        // Sill and head returns 0.015 high from y = 0 (the back of the niche, less 0.015) to the
        // front finish, and the back return 0.015 deep over the height of the niche.
        let expect = 2.0 * 0.015 * (0.1 - 0.0) + (1.2 + 2.0 * 0.015) * 0.015;
        assert!((gain - expect).abs() < 1e-7, "{gain} {expect}");
        // The far half of the wall is untouched.
        assert!((wrapped[2].unsigned_area() - plain[2].unsigned_area()).abs() < 1e-9);
        // Total area is conserved: returns only move area between layers.
        let (w, p): (f64, f64) = (
            wrapped.iter().map(|x| x.unsigned_area()).sum(),
            plain.iter().map(|x| x.unsigned_area()).sum(),
        );
        assert!((w - p).abs() < 1e-7);
    }

    #[test]
    fn an_arched_head_is_lower_towards_its_sides() {
        // A half-round head: sill 0, springing 2.0, radius 0.5 centred at (2.0, 2.0).
        let outline: Vec<[f64; 2]> = (0..=64)
            .map(|k| {
                let a = std::f64::consts::PI * k as f64 / 64.0;
                [2.0 + 0.5 * a.cos(), 2.0 + 0.5 * a.sin()]
            })
            .chain([[1.5, 0.0], [2.5, 0.0]].map(|[x, z]| [x, z]))
            .collect();
        let v = SectionVoid {
            z: [0.0, 2.5],
            frame: None,
            across: None,
            outline: vec![outline],
            notch: false,
        };
        let mid = v.z_at(2.0).unwrap();
        assert!((mid[1] - 2.5).abs() < 1e-3, "{mid:?}");
        let near_side = v.z_at(2.4).unwrap();
        // 2.0 + sqrt(0.25 - 0.16) = 2.3
        assert!((near_side[1] - 2.3).abs() < 1e-2, "{near_side:?}");
        assert!(v.z_at(2.6).is_none());
        // The wall in section at 2.4 has its head at 2.3, not 2.5.
        let a = section_areas_at(
            &layers(Wrap::None),
            0.115,
            0.23,
            0.0,
            3.0,
            std::slice::from_ref(&v),
            Some(2.4),
        );
        let core = a[1].unsigned_area();
        assert!(
            (core - 0.2 * (3.0 - 2.3)).abs() < 3e-3 + 0.2 * 0.0,
            "{core}"
        );
    }
}
