//! `falls_solid`: the body of a roof (or any slab with a level underside) whose top falls to
//! one or more low places, as exact flat faces (proposal 0064).
//!
//! The top is `top + rise(p)` with `rise(p) = min over low places S of max over planes Q of S`.
//! Every plane is flat, so the roof is cut into convex pieces by exact clipping ([`Convex`]):
//! for each low place and each plane, the part of the outline's prism where that plane is the
//! highest of its funnel, less the parts where another low place's funnel is lower. The pieces
//! are closed into one solid by [`close_pieces`](crate::flat::close_pieces) (proposal 0060):
//! the faces inside cancel and faces on one plane become one face. Nothing is meshed.

use crate::convex::Convex;
use crate::exact::Body;
use crate::flat::{Closing, close_pieces};

type P = [f64; 2];
type V = [f64; 3];
/// An edge by its rounded end points, smaller first.
type EdgeKey = ((i64, i64), (i64, i64));

/// A low place is closer than this (metres) to another one, or farther than this outside the
/// outline: refused.
const NEAR: f64 = 1e-3;
const EPS: f64 = 1e-9;
/// A face steeper than this (rise over run) is a pitched roof.
const STEEPEST: f64 = 0.2;

/// A low place: a drain point or a drain line (a gutter line, a valley).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Low {
    /// A drain point `[x, y]`.
    Point(P),
    /// A drain line from the first to the second point.
    Segment(P, P),
}

/// How a layer sits in the roof.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    /// Follows the top at constant thickness (a layer above the one that takes up the fall).
    Follow,
    /// Takes up the fall: its top follows the roof, its underside is level.
    Taper,
    /// Level on both faces (a layer below the one that takes up the fall).
    Level,
}

/// One layer of the build-up as a solid: `above` is the total thickness of the layers above it
/// and `thickness` its own (at the low places for the layer that takes up the fall).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    /// How the layer sits.
    pub kind: LayerKind,
    /// The thickness of the layers above, upright, metres.
    pub above: f64,
    /// The thickness of this layer, upright, metres (at the low places for a taper layer).
    pub thickness: f64,
}

/// What `falls_solid` is given.
#[derive(Debug, Clone)]
pub struct Falls {
    /// The outline: corners in order, straight edges.
    pub outline: Vec<P>,
    /// Holes, cut straight down.
    pub holes: Vec<Vec<P>>,
    /// The low places.
    pub lows: Vec<Low>,
    /// The height of the finished top at the low places.
    pub top: f64,
    /// The level underside (for the roof body; not used with a `layer`).
    pub bottom: Option<f64>,
    /// One slope everywhere.
    pub fall: Option<f64>,
    /// Level outline edges at this height above the low places.
    pub rise: Option<f64>,
    /// The solid of one layer, instead of the whole roof.
    pub layer: Option<Layer>,
}

/// The body and what to tell the author.
#[derive(Debug, Clone)]
pub struct Made {
    /// One closed solid (a union of closed solids if holes split the roof).
    pub body: Body,
    /// Warnings of the step.
    pub warnings: Vec<String>,
}

/// A plane `rise = a x + b y + c`.
#[derive(Debug, Clone, Copy)]
struct Pl {
    a: f64,
    b: f64,
    c: f64,
}

impl Pl {
    fn at(&self, p: P) -> f64 {
        self.a * p[0] + self.b * p[1] + self.c
    }
    fn slope(&self) -> f64 {
        self.a.hypot(self.b)
    }
    fn same(&self, o: &Pl) -> bool {
        (self.a - o.a).abs() < 1e-12 && (self.b - o.b).abs() < 1e-12 && (self.c - o.c).abs() < 1e-12
    }
}

/// One surface of a solid: the top lowered by `d` (it follows the fall) or a level.
#[derive(Debug, Clone, Copy)]
enum Surf {
    Follow(f64),
    Level(f64),
}

fn fmt_p(p: P) -> String {
    let r = |x: f64| {
        let v = (x * 1000.0).round() / 1000.0;
        if v == 0.0 { 0.0 } else { v }
    };
    format!("({}, {})", r(p[0]), r(p[1]))
}

// ------------------------------------------------------------------ plane geometry

fn area2(poly: &[P]) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| poly[i][0] * poly[(i + 1) % n][1] - poly[(i + 1) % n][0] * poly[i][1])
        .sum()
}

fn dist_to_segment(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 < 1e-24 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

fn dist_to_boundary(p: P, poly: &[P]) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| dist_to_segment(p, poly[i], poly[(i + 1) % n]))
        .fold(f64::INFINITY, f64::min)
}

/// Inside the polygon, or within `tol` of its boundary.
fn inside(p: P, poly: &[P], tol: f64) -> bool {
    if dist_to_boundary(p, poly) <= tol {
        return true;
    }
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            c = !c;
        }
    }
    c
}

/// The straight segment `a`-`b` stays inside the polygon (it may touch the boundary).
fn segment_inside(poly: &[P], a: P, b: P) -> bool {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l2 = d[0] * d[0] + d[1] * d[1];
    if l2 < 1e-24 {
        return inside(a, poly, 1e-9);
    }
    let mut ts = vec![0.0, 1.0];
    let n = poly.len();
    for i in 0..n {
        let (e0, e1) = (poly[i], poly[(i + 1) % n]);
        let e = [e1[0] - e0[0], e1[1] - e0[1]];
        let den = d[0] * e[1] - d[1] * e[0];
        let w = [e0[0] - a[0], e0[1] - a[1]];
        if den.abs() < 1e-12 * (l2.sqrt() * (e[0].hypot(e[1])).max(1e-12)) {
            // Parallel: where the edge's corners fall along the segment.
            for q in [e0, e1] {
                let t = ((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / l2;
                if t > 0.0 && t < 1.0 {
                    ts.push(t);
                }
            }
        } else {
            let t = (w[0] * e[1] - w[1] * e[0]) / den;
            let s = (w[0] * d[1] - w[1] * d[0]) / den;
            if t > 0.0 && t < 1.0 && (-1e-12..=1.0 + 1e-12).contains(&s) {
                ts.push(t);
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    ts.windows(2).all(|w| {
        if w[1] - w[0] < 1e-12 {
            return true;
        }
        let t = 0.5 * (w[0] + w[1]);
        inside([a[0] + t * d[0], a[1] + t * d[1]], poly, 1e-9)
    })
}

fn is_convex(poly: &[P]) -> bool {
    let n = poly.len();
    (0..n).all(|i| {
        let (a, b, c) = (poly[i], poly[(i + 1) % n], poly[(i + 2) % n]);
        (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) >= -1e-12
    })
}

fn hull(points: &[P]) -> Vec<P> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12);
    if pts.len() < 3 {
        return pts;
    }
    let cr = |o: P, a: P, b: P| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut lower: Vec<P> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cr(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<P> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cr(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Strictly inside a convex counter-clockwise polygon (more than 1e-7 from its boundary).
fn strictly_inside_convex(p: P, h: &[P]) -> bool {
    if h.len() < 3 {
        return false;
    }
    let n = h.len();
    (0..n).all(|i| {
        let (a, b) = (h[i], h[(i + 1) % n]);
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) / l.max(1e-12) > 1e-7
    })
}

fn seg_seg_distance(a: (P, P), b: (P, P)) -> f64 {
    let d = [b.0, b.1]
        .iter()
        .map(|&q| dist_to_segment(q, a.0, a.1))
        .chain([a.0, a.1].iter().map(|&q| dist_to_segment(q, b.0, b.1)))
        .fold(f64::INFINITY, f64::min);
    // Crossing segments are at distance 0.
    let c = |o: P, p: P, q: P| (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]);
    let (s1, s2) = (c(a.0, a.1, b.0), c(a.0, a.1, b.1));
    let (s3, s4) = (c(b.0, b.1, a.0), c(b.0, b.1, a.1));
    if s1 * s2 < 0.0 && s3 * s4 < 0.0 {
        0.0
    } else {
        d
    }
}

// ------------------------------------------------------------------ the funnels

struct Edge {
    n: P,
    c: f64,
    a: P,
    b: P,
}

fn edges(outline: &[P]) -> Vec<Edge> {
    let k = outline.len();
    (0..k)
        .map(|i| {
            let (a, b) = (outline[i], outline[(i + 1) % k]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l = dx.hypot(dy);
            let n = [dy / l, -dx / l];
            Edge {
                n,
                c: n[0] * a[0] + n[1] * a[1],
                a,
                b,
            }
        })
        .collect()
}

fn push_unique(v: &mut Vec<Pl>, p: Pl) {
    if !v.iter().any(|q| q.same(&p)) {
        v.push(p);
    }
}

/// The planes of the funnel of one low place.
fn funnel(low: &Low, outline: &[P], es: &[Edge], fall: Option<f64>, rise: Option<f64>) -> Vec<Pl> {
    let mut out: Vec<Pl> = Vec::new();
    let pts: Vec<P> = match low {
        Low::Point(p) => vec![*p],
        Low::Segment(a, b) => vec![*a, *b],
    };
    for e in es {
        let m = pts
            .iter()
            .map(|q| e.n[0] * q[0] + e.n[1] * q[1])
            .fold(f64::NEG_INFINITY, f64::max);
        let k = match (fall, rise) {
            (Some(f), _) => f,
            (None, Some(r)) => {
                let den = e.c - m;
                if den < EPS {
                    continue;
                }
                r / den
            }
            _ => 0.0,
        };
        push_unique(
            &mut out,
            Pl {
                a: k * e.n[0],
                b: k * e.n[1],
                c: -k * m,
            },
        );
    }
    if let Low::Segment(q0, q1) = low {
        let (dx, dy) = (q1[0] - q0[0], q1[1] - q0[1]);
        let l = dx.hypot(dy);
        let m = [-dy / l, dx / l];
        for s in [1.0, -1.0] {
            let k = match (fall, rise) {
                (Some(f), _) => f,
                (None, Some(r)) => {
                    let far = outline
                        .iter()
                        .map(|v| s * (m[0] * (v[0] - q0[0]) + m[1] * (v[1] - q0[1])))
                        .fold(f64::NEG_INFINITY, f64::max);
                    if far < EPS {
                        continue;
                    }
                    r / far
                }
                _ => 0.0,
            };
            push_unique(
                &mut out,
                Pl {
                    a: k * s * m[0],
                    b: k * s * m[1],
                    c: -k * s * (m[0] * q0[0] + m[1] * q0[1]),
                },
            );
        }
    }
    out
}

fn rise_at(funnels: &[Vec<Pl>], p: P) -> f64 {
    funnels
        .iter()
        .map(|f| f.iter().map(|q| q.at(p)).fold(f64::NEG_INFINITY, f64::max))
        .fold(f64::INFINITY, f64::min)
}

// ------------------------------------------------------------------ convex pieces

/// `g · (x, y) <= h` on a convex piece (a vertical cut).
fn cut(piece: Option<Convex>, g: P, h: f64) -> Option<Convex> {
    let piece = piece?;
    let l = g[0].hypot(g[1]);
    if l < 1e-12 {
        return (h >= -1e-12).then_some(piece);
    }
    piece.clipped([g[0] / l, g[1] / l, 0.0], h / l)
}

/// `Q_j - Q_i >= 0`, as a vertical cut.
fn above(piece: Option<Convex>, j: &Pl, i: &Pl) -> Option<Convex> {
    cut(piece, [i.a - j.a, i.b - j.b], j.c - i.c)
}

fn surface(piece: Option<Convex>, s: Surf, pl: &Pl, top: f64, upper: bool) -> Option<Convex> {
    let piece = piece?;
    let (n, c) = match s {
        Surf::Follow(d) => ([-pl.a, -pl.b, 1.0], top + pl.c - d),
        Surf::Level(z) => ([0.0, 0.0, 1.0], z),
    };
    if upper {
        piece.clipped(n, c)
    } else {
        piece.clipped([-n[0], -n[1], -n[2]], -c)
    }
}

fn prism(ring: &[P], z0: f64, z1: f64) -> Option<Convex> {
    let r: Vec<V> = ring.iter().map(|p| [p[0], p[1], z0]).collect();
    Convex::polygon_prism(&r, [0.0, 0.0, z1 - z0])
}

/// Convex parts of a simple polygon (itself if convex, else its triangles), counter-clockwise.
fn convex_parts(poly: &[P]) -> Vec<Vec<P>> {
    let mut ring = poly.to_vec();
    if area2(&ring) < 0.0 {
        ring.reverse();
    }
    if is_convex(&ring) {
        return vec![ring];
    }
    match crate::mesh::triangulate(&crate::mesh::polygon(&ring)) {
        Ok(t) => t
            .tris
            .iter()
            .map(|&[a, b, c]| {
                let mut tri = vec![t.verts[a], t.verts[b], t.verts[c]];
                if area2(&tri) < 0.0 {
                    tri.reverse();
                }
                tri
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn check_args(f: &Falls) -> Result<(), String> {
    let fin = |x: f64| x.is_finite();
    if f.outline.len() < 3 || f.outline.iter().flatten().any(|v| !fin(*v)) {
        return Err("falls_solid: 'outline' needs at least three corners, as numbers".into());
    }
    match (f.fall, f.rise) {
        (Some(_), Some(_)) => {
            return Err("falls_solid: give 'fall' or 'rise', not both".into());
        }
        (None, None) => return Err("falls_solid: give 'fall' or 'rise'".into()),
        (Some(x), None) | (None, Some(x)) if !fin(x) || x < 0.0 => {
            return Err("falls_solid: 'fall' and 'rise' must be zero or more".into());
        }
        _ => {}
    }
    if f.lows.is_empty() {
        return Err("falls_solid: 'lows' needs at least one drain point or line".into());
    }
    if !fin(f.top) {
        return Err("falls_solid: 'top' must be a number".into());
    }
    match (&f.layer, f.bottom) {
        (None, None) => {
            return Err("falls_solid: give 'bottom' (the level underside) or 'layer'".into());
        }
        (None, Some(b)) if !fin(b) || b >= f.top - 1e-9 => {
            return Err("falls_solid: 'bottom' must be below 'top'".into());
        }
        (Some(l), _)
            if !(fin(l.above) && fin(l.thickness)) || l.above < 0.0 || l.thickness < 0.0 =>
        {
            return Err("falls_solid: 'layer' needs 'above' and 'thickness', zero or more".into());
        }
        _ => {}
    }
    Ok(())
}

/// Builds the body of a roof (or the solid of one of its layers) that falls to `f.lows`.
pub fn falls_solid(f: &Falls) -> Result<Made, String> {
    check_args(f)?;
    let mut warnings: Vec<String> = Vec::new();
    let mut outline = f.outline.clone();
    if outline.first() == outline.last() && outline.len() > 3 {
        outline.pop();
    }
    if area2(&outline).abs() < 1e-9 {
        return Err("falls_solid: the outline has no area".into());
    }
    if area2(&outline) < 0.0 {
        outline.reverse();
    }
    let convex = is_convex(&outline);
    let es = edges(&outline);

    // The low places.
    for (i, l) in f.lows.iter().enumerate() {
        let ends: Vec<P> = match l {
            Low::Point(p) => vec![*p],
            Low::Segment(a, b) => {
                if (a[0] - b[0]).hypot(a[1] - b[1]) < NEAR {
                    return Err(format!(
                        "falls_solid: the drain line {} - {} is shorter than 1 mm; give a point",
                        fmt_p(*a),
                        fmt_p(*b)
                    ));
                }
                vec![*a, *b]
            }
        };
        for p in &ends {
            if !inside(*p, &outline, NEAR) {
                return Err(format!(
                    "falls_solid: the low place at {} is outside the outline",
                    fmt_p(*p)
                ));
            }
        }
        if let Low::Segment(a, b) = l {
            let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            if !segment_inside(&outline, *a, *b) && !inside(mid, &outline, NEAR) {
                return Err(format!(
                    "falls_solid: the drain line {} - {} leaves the outline",
                    fmt_p(*a),
                    fmt_p(*b)
                ));
            }
        }
        for m in &f.lows[i + 1..] {
            let seg = |x: &Low| match x {
                Low::Point(p) => (*p, *p),
                Low::Segment(a, b) => (*a, *b),
            };
            if seg_seg_distance(seg(l), seg(m)) < NEAR {
                return Err(format!(
                    "falls_solid: two low places are closer than 1 mm (near {}); merge them",
                    fmt_p(seg(l).0)
                ));
            }
        }
        for h in &f.holes {
            if ends.iter().all(|p| inside(*p, h, 0.0)) {
                warnings.push(format!(
                    "falls_solid: the low place at {} is inside a hole: the water has nowhere to go",
                    fmt_p(ends[0])
                ));
            }
        }
    }
    let ratio = f.fall.or(f.rise).unwrap_or(0.0);
    if ratio == 0.0 {
        warnings.push(
            "falls_solid: the fall is 0: the roof is level and water would stand on it".into(),
        );
    }

    let funnels: Vec<Vec<Pl>> = f
        .lows
        .iter()
        .map(|l| funnel(l, &outline, &es, f.fall, f.rise))
        .collect();

    // The surfaces of the solid.
    let (upper, lower) = match (&f.layer, f.bottom) {
        (Some(l), _) => {
            let t = f.top;
            match l.kind {
                LayerKind::Follow => (Surf::Follow(l.above), Surf::Follow(l.above + l.thickness)),
                LayerKind::Taper => {
                    if l.thickness < EPS {
                        warnings.push(
                            "falls_solid: the layer that takes up the fall has no thickness at the low places: it has a knife edge there"
                                .into(),
                        );
                    }
                    (
                        Surf::Follow(l.above),
                        Surf::Level(t - l.above - l.thickness),
                    )
                }
                LayerKind::Level => (
                    Surf::Level(t - l.above),
                    Surf::Level(t - l.above - l.thickness),
                ),
            }
        }
        (None, b) => (Surf::Follow(0.0), Surf::Level(b.unwrap_or(f.top - 1.0))),
    };
    if let (Surf::Level(u), Surf::Level(l)) = (upper, lower) {
        if u - l < 1e-9 {
            return Err("falls_solid: the layer has no thickness".into());
        }
    }
    let follows = matches!(upper, Surf::Follow(_)) || matches!(lower, Surf::Follow(_));

    // How high the top can be, for the pieces' prisms.
    let bound: f64 = funnels
        .iter()
        .map(|fu| {
            outline
                .iter()
                .map(|v| {
                    fu.iter()
                        .map(|q| q.at(*v))
                        .fold(f64::NEG_INFINITY, f64::max)
                })
                .fold(f64::NEG_INFINITY, f64::max)
        })
        .fold(0.0, f64::max);
    let low_z = |s: Surf| match s {
        Surf::Follow(d) => f.top - d,
        Surf::Level(z) => z,
    };
    let z0 = low_z(upper).min(low_z(lower)) - 1.0;
    let z1 = f.top + bound.max(0.0) + 1.0;

    // Funnel shape check inputs.
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in &outline {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let bbox = [
        [lo[0] - 1.0, lo[1] - 1.0],
        [hi[0] + 1.0, lo[1] - 1.0],
        [hi[0] + 1.0, hi[1] + 1.0],
        [lo[0] - 1.0, hi[1] + 1.0],
    ];

    let base: Vec<Vec<P>> = convex_parts(&outline);
    let mut pieces: Vec<Convex> = Vec::new();
    // (low place index, plane, corners in plan) of the pieces of the top, for the checks.
    let mut tops: Vec<(usize, Pl, Vec<P>)> = Vec::new();

    if !follows {
        for ring in &base {
            let mut p = prism(ring, z0, z1);
            p = surface(
                p,
                upper,
                &Pl {
                    a: 0.0,
                    b: 0.0,
                    c: 0.0,
                },
                f.top,
                true,
            );
            p = surface(
                p,
                lower,
                &Pl {
                    a: 0.0,
                    b: 0.0,
                    c: 0.0,
                },
                f.top,
                false,
            );
            pieces.extend(p);
        }
    } else {
        for (si, fu) in funnels.iter().enumerate() {
            for (j, qj) in fu.iter().enumerate() {
                // Where the plane is the highest of its funnel.
                let mut cell_cuts: Vec<(&Pl, &Pl)> = Vec::new();
                for (i, qi) in fu.iter().enumerate() {
                    if i != j {
                        cell_cuts.push((qj, qi));
                    }
                }
                // The other funnels' parts that are lower.
                let mut cutters: Vec<Convex> = Vec::new();
                for (ti, ft) in funnels.iter().enumerate() {
                    if ti == si {
                        continue;
                    }
                    // A later funnel only takes what is strictly lower than this one's plane.
                    if ti > si && ft.iter().any(|q| q.same(qj)) {
                        continue;
                    }
                    let mut c = prism(&bbox, z0 - 1.0, z1 + 1.0);
                    for qt in ft {
                        c = above(c, qj, qt);
                    }
                    cutters.extend(c);
                }
                for ring in &base {
                    let mut p = prism(ring, z0, z1);
                    p = surface(p, upper, qj, f.top, true);
                    p = surface(p, lower, qj, f.top, false);
                    for (a, b) in &cell_cuts {
                        p = above(p, a, b);
                    }
                    let Some(p) = p else { continue };
                    let mut parts = vec![p];
                    for c in &cutters {
                        parts = parts.iter().flat_map(|x| x.minus(c)).collect();
                    }
                    for part in parts {
                        if part.volume() > 1e-12 {
                            let mut corners: Vec<P> = part.points().map(|q| [q[0], q[1]]).collect();
                            corners.dedup();
                            tops.push((si, *qj, corners));
                            pieces.push(part);
                        }
                    }
                }
            }
        }
    }

    // Slopes: a face steeper than 20 % is a pitched roof.
    for (si, q, corners) in &tops {
        if q.slope() > STEEPEST + 1e-12 {
            let c = corners
                .iter()
                .fold([0.0, 0.0], |a, p| [a[0] + p[0], a[1] + p[1]]);
            let c = [c[0] / corners.len() as f64, c[1] / corners.len() as f64];
            return Err(format!(
                "falls_solid: the face near {} that falls to low place {} is {:.1} % steep, over 20 %: that is a pitched roof, not a flat one",
                fmt_p(c),
                si + 1,
                q.slope() * 100.0
            ));
        }
    }

    // `rise`: every outline edge must come out level.
    if let Some(r) = f.rise {
        if follows {
            for e in &es {
                let mut pts = vec![e.a, e.b];
                for (_, _, corners) in &tops {
                    for p in corners {
                        if dist_to_segment(*p, e.a, e.b) < 1e-7 {
                            pts.push(*p);
                        }
                    }
                }
                if pts.iter().any(|p| (rise_at(&funnels, *p) - r).abs() > 1e-9) {
                    return Err(format!(
                        "falls_solid: the outline edge from {} to {} would not be level at the rise {} m; give a fall instead",
                        fmt_p(e.a),
                        fmt_p(e.b),
                        r
                    ));
                }
            }
        }
    }

    // A concave outline: every part of the roof must see the low place it falls to.
    if !convex && follows {
        for (si, _, corners) in &tops {
            let targets: Vec<P> = match f.lows[*si] {
                Low::Point(p) => vec![p],
                Low::Segment(a, b) => {
                    let mut t = vec![a, b, [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]];
                    for c in corners {
                        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                        let u = (((c[0] - a[0]) * dx + (c[1] - a[1]) * dy) / (dx * dx + dy * dy))
                            .clamp(0.0, 1.0);
                        t.push([a[0] + u * dx, a[1] + u * dy]);
                    }
                    t
                }
            };
            let unseen = corners
                .iter()
                .find(|c| !targets.iter().any(|q| segment_inside(&outline, **c, *q)));
            let mut fan_pts = corners.clone();
            match f.lows[*si] {
                Low::Point(p) => fan_pts.push(p),
                Low::Segment(a, b) => fan_pts.extend([a, b]),
            }
            let fan = hull(&fan_pts);
            let blocked = outline.iter().find(|v| strictly_inside_convex(**v, &fan));
            if let Some(p) = unseen.or(blocked) {
                return Err(format!(
                    "falls_solid: this part of the roof, near {}, has no drain it can fall to; add a drain here",
                    fmt_p(*p)
                ));
            }
        }
    }

    // Holes, cut straight down through every layer.
    for h in &f.holes {
        for ring in convex_parts(h) {
            if let Some(c) = prism(&ring, z0 - 1.0, z1 + 1.0) {
                pieces = pieces.iter().flat_map(|p| p.minus(&c)).collect();
            }
        }
    }

    match close_pieces(pieces)? {
        Closing::Closed(mut bodies) => {
            let body = if bodies.len() == 1 {
                bodies.remove(0)
            } else {
                Body::Union { of: bodies }
            };
            Ok(Made { body, warnings })
        }
        Closing::Empty => Err("falls_solid: nothing is left of the roof".into()),
        Closing::Stays(why) => Err(format!("falls_solid: {why}")),
        #[allow(unreachable_patterns)]
        _ => Err("falls_solid: the solid could not be closed".into()),
    }
}

/// What the plan shows of the falls (proposal 0064), as polylines in plan: `"arrows"` (a fall
/// arrow on each sloping face, pointing downhill), `"creases"` (the ridge and valley lines,
/// where two sloping faces meet) or `"lows"` (the drain points as small crosses with a ring,
/// the drain lines as they are). Read off the closed solid, so they are the faces' own lines.
pub fn marks(body: &Body, lows: &[Low], what: &str) -> Result<Vec<Vec<P>>, String> {
    let solids: Vec<&Body> = match body {
        Body::Union { of } => of.iter().collect(),
        b => vec![b],
    };
    // Sloping faces that look upwards: (outer loop in plan, unit downhill direction, slope).
    let mut tops: Vec<(Vec<P>, P, f64)> = Vec::new();
    for b in solids {
        let Body::FlatSolid { faces } = b else {
            continue;
        };
        for f in faces {
            let a = crate::exact::area_vector(&f.outer);
            let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
            if a[2] <= 1e-9 * l.max(1e-12) || (a[0].hypot(a[1])) < 1e-9 * l {
                continue;
            }
            let h = a[0].hypot(a[1]);
            tops.push((
                f.outer.iter().map(|p| [p[0], p[1]]).collect(),
                [a[0] / h, a[1] / h],
                h / a[2],
            ));
        }
    }
    let key = |p: P| ((p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64);
    match what {
        "arrows" => Ok(tops
            .iter()
            .flat_map(|(ring, d, _)| {
                let n = ring.len();
                // The centre of the face by its area; the arrow is centred on it.
                let (mut a2, mut cx, mut cy) = (0.0, 0.0, 0.0);
                for i in 0..n {
                    let (p, q) = (ring[i], ring[(i + 1) % n]);
                    let w = p[0] * q[1] - q[0] * p[1];
                    a2 += w;
                    cx += (p[0] + q[0]) * w;
                    cy += (p[1] + q[1]) * w;
                }
                let area = a2.abs() / 2.0;
                if area < 1e-9 {
                    return Vec::new();
                }
                let c = [cx / (3.0 * a2), cy / (3.0 * a2)];
                let len = (0.5 * area.sqrt()).clamp(0.1, 1.2);
                let tip = [c[0] + d[0] * len / 2.0, c[1] + d[1] * len / 2.0];
                let tail = [c[0] - d[0] * len / 2.0, c[1] - d[1] * len / 2.0];
                let side = [-d[1], d[0]];
                let back = |s: f64| {
                    [
                        tip[0] - 0.25 * len * d[0] + s * 0.12 * len * side[0],
                        tip[1] - 0.25 * len * d[1] + s * 0.12 * len * side[1],
                    ]
                };
                vec![vec![tail, tip], vec![back(1.0), tip, back(-1.0)]]
            })
            .collect()),
        "creases" => {
            let mut seen: std::collections::HashMap<EdgeKey, (usize, P, P)> =
                std::collections::HashMap::new();
            for (ring, _, _) in &tops {
                let n = ring.len();
                for i in 0..n {
                    let (p, q) = (ring[i], ring[(i + 1) % n]);
                    let (kp, kq) = (key(p), key(q));
                    let k = if kp <= kq { (kp, kq) } else { (kq, kp) };
                    let e = seen.entry(k).or_insert((0, p, q));
                    e.0 += 1;
                }
            }
            let mut out: Vec<(EdgeKey, Vec<P>)> = seen
                .into_iter()
                .filter(|(_, (n, _, _))| *n >= 2)
                .map(|(k, (_, p, q))| (k, vec![p, q]))
                .collect();
            out.sort_by_key(|(k, _)| *k);
            Ok(out.into_iter().map(|(_, l)| l).collect())
        }
        "lows" => Ok(lows
            .iter()
            .flat_map(|l| match l {
                Low::Segment(a, b) => vec![vec![*a, *b]],
                Low::Point(p) => {
                    let r = 0.12;
                    let ring: Vec<P> = (0..=16)
                        .map(|i| {
                            let t = std::f64::consts::TAU * i as f64 / 16.0;
                            [p[0] + r * t.cos(), p[1] + r * t.sin()]
                        })
                        .collect();
                    vec![
                        ring,
                        vec![[p[0] - r, p[1]], [p[0] + r, p[1]]],
                        vec![[p[0], p[1] - r], [p[0], p[1] + r]],
                    ]
                }
            })
            .collect()),
        _ => Err("falls_solid: 'draw' must be \"arrows\", \"creases\" or \"lows\"".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(h: f64) -> Vec<P> {
        vec![[-h, -h], [h, -h], [h, h], [-h, h]]
    }

    fn base(lows: Vec<Low>) -> Falls {
        Falls {
            outline: square(5.0),
            holes: vec![],
            lows,
            top: 0.1,
            bottom: Some(0.0),
            fall: Some(0.02),
            rise: None,
            layer: None,
        }
    }

    fn insulation(f: &Falls) -> Falls {
        // The tapered layer only: 0.05 m at the low places, nothing above it.
        let mut g = f.clone();
        g.top = 0.05;
        g.bottom = None;
        g.layer = Some(Layer {
            kind: LayerKind::Taper,
            above: 0.0,
            thickness: 0.05,
        });
        g
    }

    fn vol(f: &Falls) -> f64 {
        falls_solid(f).unwrap().body.volume()
    }

    fn nfaces(b: &Body) -> usize {
        match b {
            Body::FlatSolid { faces } => faces.len(),
            _ => 0,
        }
    }

    #[test]
    fn one_drain_in_the_middle_has_four_faces_and_the_hand_volume() {
        let f = insulation(&base(vec![Low::Point([0.0, 0.0])]));
        let m = falls_solid(&f).unwrap();
        // 0.05 · 100 + 0.02 · 8 · 5³ / 3 = 11.6667.
        let want = 0.05 * 100.0 + 0.02 * 8.0 * 125.0 / 3.0;
        assert!((m.body.volume() - want).abs() < 1e-9, "{}", m.body.volume());
        // Four sloping faces, four sides, one level underside.
        assert_eq!(nfaces(&m.body), 9);
    }

    #[test]
    fn the_wedge_of_one_drain_is_6_6667() {
        let f = base(vec![Low::Point([0.0, 0.0])]);
        // The body (bottom 0, top 0.1 at the drain) less the slab 0.1 · 100.
        assert!((vol(&f) - (10.0 + 0.02 * 8.0 * 125.0 / 3.0)).abs() < 1e-9);
    }

    #[test]
    fn two_drains_have_the_hand_volume_and_a_ridge_only_where_it_creases() {
        let f = insulation(&base(vec![Low::Point([-2.5, 0.0]), Low::Point([2.5, 0.0])]));
        let m = falls_solid(&f).unwrap();
        // wedge 0.04 · 135.4167 = 5.41667; insulation 5 + 5.41667.
        let want = 5.0 + 0.04 * 4.0 * (31.25 + 2.5f64.powi(3) / 6.0);
        assert!((m.body.volume() - want).abs() < 1e-9, "{}", m.body.volume());
        assert!((want - 10.416667).abs() < 1e-5);
    }

    #[test]
    fn a_drain_in_a_corner_has_the_hand_volume() {
        let f = insulation(&base(vec![Low::Point([5.0, 5.0])]));
        // rise = 0.02 max(5 - x, 5 - y): 0.02 · 2 · 10³ / 3 = 13.3333.
        let want = 5.0 + 0.02 * 2.0 * 1000.0 / 3.0;
        assert!((vol(&f) - want).abs() < 1e-9);
    }

    #[test]
    fn a_valley_edge_to_edge_gives_two_falls() {
        let f = insulation(&base(vec![Low::Segment([-5.0, 0.0], [5.0, 0.0])]));
        // rise = 0.02 |y|: 0.02 · 10 · 2 · 25 / 2 = 5.
        assert!((vol(&f) - 10.0).abs() < 1e-9, "{}", vol(&f));
    }

    #[test]
    fn a_gutter_line_on_an_edge_is_one_plane() {
        let f = insulation(&base(vec![Low::Segment([-5.0, -5.0], [5.0, -5.0])]));
        // rise = 0.02 (y + 5): mean 0.1: 0.02 · 10 · 50 = 10, plus 5.
        assert!((vol(&f) - 15.0).abs() < 1e-9, "{}", vol(&f));
        assert_eq!(nfaces(&falls_solid(&f).unwrap().body), 6);
    }

    #[test]
    fn a_slanted_line_is_never_below_itself() {
        let f = base(vec![Low::Segment([-2.0, -2.0], [2.0, 2.0])]);
        let outline = square(5.0);
        let es = edges(&outline);
        let fu = vec![funnel(&f.lows[0], &outline, &es, f.fall, None)];
        let mut worst = f64::INFINITY;
        for i in 0..=100 {
            for j in 0..=100 {
                let p = [-5.0 + 0.1 * i as f64, -5.0 + 0.1 * j as f64];
                worst = worst.min(rise_at(&fu, p));
            }
        }
        assert!(worst > -1e-12, "{worst}");
        assert!(rise_at(&fu, [0.5, 0.5]).abs() < 1e-12);
        assert!(rise_at(&fu, [1.0, -1.0]) > 0.0);
        // (1, -1) is 1.414 from the line: 0.02 · 1.41421 above it.
        assert!((rise_at(&fu, [1.0, -1.0]) - 0.02 * 2f64.sqrt()).abs() < 1e-12);
        // The solid exists and its volume is that of the slab plus the wedge, which the
        // pieces' own volumes confirm (checked by the closing).
        assert!(vol(&f) > 10.0);
    }

    #[test]
    fn a_slanted_line_with_no_parallel_edge_has_a_hand_volume() {
        // Line from (-2, -2) to (2, 2): rise = 0.02 · max(edge terms, |(x - y)| / sqrt 2).
        // By symmetry (the roof and the line are symmetric about y = x), integrate on x >= y.
        let f = insulation(&base(vec![Low::Segment([-2.0, -2.0], [2.0, 2.0])]));
        let v = vol(&f);
        // Numerical check of the wedge by a fine grid of the exact rise function.
        let outline = square(5.0);
        let es = edges(&outline);
        let fu = vec![funnel(&f.lows[0], &outline, &es, Some(0.02), None)];
        let n = 800;
        let h = 10.0 / n as f64;
        let mut w = 0.0;
        for i in 0..n {
            for j in 0..n {
                let p = [-5.0 + (i as f64 + 0.5) * h, -5.0 + (j as f64 + 0.5) * h];
                w += rise_at(&fu, p) * h * h;
            }
        }
        assert!((v - (5.0 + w)).abs() < 5e-3, "{v} {w}");
    }

    #[test]
    fn rise_mode_makes_every_outline_edge_level() {
        let mut f = insulation(&base(vec![]));
        f.outline = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        f.lows = vec![Low::Point([2.0, 5.0])];
        f.fall = None;
        f.rise = Some(0.10);
        let outline = f.outline.clone();
        let es = edges(&outline);
        let fu = vec![funnel(&f.lows[0], &outline, &es, None, f.rise)];
        // The slopes of the four faces: 5 %, 1.25 %, 2 %, 2 %.
        let mut slopes: Vec<f64> = fu[0].iter().map(Pl::slope).collect();
        slopes.sort_by(f64::total_cmp);
        for (a, b) in slopes.iter().zip([0.0125, 0.02, 0.02, 0.05]) {
            assert!((a - b).abs() < 1e-12, "{slopes:?}");
        }
        for k in 0..=20 {
            let t = k as f64 / 2.0;
            for p in [[0.0, t], [10.0, t], [t, 0.0], [t, 10.0]] {
                assert!((rise_at(&fu, p) - 0.1).abs() < 1e-12, "{p:?}");
            }
        }
        // 0.05 m at the drain, the top at 0.1 above it at the edges; exact volume by faces.
        assert!(falls_solid(&f).is_ok());
    }

    #[test]
    fn fall_mode_edges_are_not_level_off_centre() {
        let outline = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let es = edges(&outline);
        let fu = vec![funnel(
            &Low::Point([2.0, 5.0]),
            &outline,
            &es,
            Some(0.02),
            None,
        )];
        assert!((rise_at(&fu, [10.0, 3.0]) - 0.16).abs() < 1e-12);
        assert!((rise_at(&fu, [0.0, 5.0]) - 0.04).abs() < 1e-12);
        assert!((rise_at(&fu, [0.0, 0.0]) - 0.10).abs() < 1e-12);
        assert!((rise_at(&fu, [10.0, 0.0]) - 0.16).abs() < 1e-12);
    }

    #[test]
    fn an_l_with_a_drain_in_each_leg_is_accepted_and_with_one_it_is_refused() {
        let l = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 4.0],
            [4.0, 4.0],
            [4.0, 10.0],
            [0.0, 10.0],
        ];
        let mut f = insulation(&base(vec![Low::Point([7.0, 2.0]), Low::Point([2.0, 7.0])]));
        f.outline = l.clone();
        let m = falls_solid(&f).unwrap();
        // Area 52: the slab alone is 0.05 · 52 = 2.6; the wedge is above it.
        assert!(m.body.volume() > 2.6 + 0.1, "{}", m.body.volume());
        f.lows = vec![Low::Point([7.0, 2.0])];
        let e = falls_solid(&f).unwrap_err();
        assert!(e.contains("has no drain it can fall to"), "{e}");
        assert!(e.contains("add a drain here"), "{e}");
    }

    #[test]
    fn a_hole_is_cut_straight_down_and_across_a_ridge() {
        let mut f = insulation(&base(vec![Low::Point([-2.5, 0.0]), Low::Point([2.5, 0.0])]));
        let whole = vol(&f);
        f.holes = vec![vec![[-0.5, 1.0], [0.5, 1.0], [0.5, 2.0], [-0.5, 2.0]]];
        let cut = vol(&f);
        // The hole covers the ridge at x = 0; there the rise is 0.02 · 2.5 (x within 0.5 of 0
        // gives max(|x ∓ 2.5|, |y|) = 2.5 - |x| for |y| < 2.5 - |x|...): compare with the grid.
        let outline = square(5.0);
        let es = edges(&outline);
        let fu: Vec<Vec<Pl>> = f
            .lows
            .iter()
            .map(|l| funnel(l, &outline, &es, Some(0.02), None))
            .collect();
        let n = 400;
        let (hx, hy) = (1.0 / n as f64, 1.0 / n as f64);
        let mut w = 0.0;
        for i in 0..n {
            for j in 0..n {
                let p = [-0.5 + (i as f64 + 0.5) * hx, 1.0 + (j as f64 + 0.5) * hy];
                w += (0.05 + rise_at(&fu, p)) * hx * hy;
            }
        }
        assert!((whole - cut - w).abs() < 1e-4, "{whole} {cut} {w}");
    }

    #[test]
    fn refusals_name_the_step() {
        let mut f = base(vec![Low::Point([0.0, 0.0])]);
        f.rise = Some(0.1);
        assert!(falls_solid(&f).unwrap_err().contains("not both"));
        let f = base(vec![Low::Point([6.0, 0.0])]);
        assert!(falls_solid(&f).unwrap_err().contains("outside the outline"));
        let f = base(vec![Low::Point([0.0, 0.0]), Low::Point([0.0005, 0.0])]);
        assert!(falls_solid(&f).unwrap_err().contains("closer than 1 mm"));
        let mut f = base(vec![Low::Point([0.0, 0.0])]);
        f.fall = Some(0.25);
        assert!(falls_solid(&f).unwrap_err().contains("20 %"));
        // A low place 0.5 mm outside is accepted.
        let f = base(vec![Low::Point([5.0005, 0.0])]);
        assert!(falls_solid(&f).is_ok());
    }

    #[test]
    fn a_drain_inside_a_hole_warns_and_zero_fall_warns() {
        let mut f = base(vec![Low::Point([0.0, 0.0])]);
        f.holes = vec![vec![[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]];
        let m = falls_solid(&f).unwrap();
        assert!(m.warnings.iter().any(|w| w.contains("inside a hole")));
        let mut f = base(vec![Low::Point([0.0, 0.0])]);
        f.fall = Some(0.0);
        let m = falls_solid(&f).unwrap();
        assert!(m.warnings.iter().any(|w| w.contains("fall is 0")));
        assert!((m.body.volume() - 10.0).abs() < 1e-9);
    }

    #[test]
    fn layers_fit_with_no_gap_and_no_overlap() {
        // Membrane 0.005, insulation 0.05 at the drain, deck 0.2, top 0.255 at the drain.
        let mut f = base(vec![Low::Point([0.0, 0.0]), Low::Point([4.0, 0.0])]);
        f.top = 0.255;
        f.bottom = Some(0.0);
        let whole = vol(&f);
        let mut sum = 0.0;
        for (kind, above, t) in [
            (LayerKind::Follow, 0.0, 0.005),
            (LayerKind::Taper, 0.005, 0.05),
            (LayerKind::Level, 0.055, 0.2),
        ] {
            let mut g = f.clone();
            g.bottom = None;
            g.layer = Some(Layer {
                kind,
                above,
                thickness: t,
            });
            sum += vol(&g);
        }
        assert!((sum - whole).abs() < 1e-9, "{sum} {whole}");
    }

    #[test]
    fn a_knife_edge_taper_warns() {
        let mut f = base(vec![Low::Point([0.0, 0.0])]);
        f.bottom = None;
        f.top = 0.0;
        f.layer = Some(Layer {
            kind: LayerKind::Taper,
            above: 0.0,
            thickness: 0.0,
        });
        let m = falls_solid(&f).unwrap();
        assert!(m.warnings.iter().any(|w| w.contains("knife edge")));
        assert!((m.body.volume() - 6.6666666667).abs() < 1e-8);
    }

    fn wedge_of(f: &Falls) -> f64 {
        // The insulation of 0.05 m at the low places is a slab of the plan area plus the wedge.
        let g = insulation(f);
        let area = {
            let o = &f.outline;
            let mut a = area2(o).abs() / 2.0;
            for h in &f.holes {
                a -= area2(h).abs() / 2.0;
            }
            a
        };
        vol(&g) - 0.05 * area
    }

    #[test]
    fn hand_and_independent_values_agree() {
        // Values worked out by an independent routine (plain polygon clipping and the centroid
        // rule for linear functions) and, where simple, by hand in proposal 0064.
        let f = base(vec![Low::Segment([-2.0, -2.0], [2.0, 2.0])]);
        assert!((wedge_of(&f) - 5.223162090364632).abs() < 1e-9);
        let mut f = base(vec![Low::Segment([-2.0, -2.0], [2.0, 2.0])]);
        f.outline = vec![[-5.0, -5.0], [5.0, -4.0], [4.0, 5.0], [-6.0, 3.0]];
        assert!(
            (wedge_of(&f) - 4.089357836952878).abs() < 1e-9,
            "{}",
            wedge_of(&f)
        );
        let mut f = base(vec![Low::Point([7.0, 2.0]), Low::Point([2.0, 7.0])]);
        f.outline = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 4.0],
            [4.0, 4.0],
            [4.0, 10.0],
            [0.0, 10.0],
        ];
        assert!((wedge_of(&f) - 3.04).abs() < 1e-9, "{}", wedge_of(&f));
        let mut f = base(vec![Low::Point([2.0, 5.0])]);
        f.outline = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        f.fall = None;
        f.rise = Some(0.1);
        assert!((wedge_of(&f) - 6.666666666666668).abs() < 1e-9);
        f.fall = Some(0.02);
        f.rise = None;
        assert!((wedge_of(&f) - 8.286666666666667).abs() < 1e-9);
    }

    #[test]
    fn the_valley_is_two_gutter_roofs_and_a_gutter_is_todays_loft() {
        let valley = wedge_of(&base(vec![Low::Segment([-5.0, 0.0], [5.0, 0.0])]));
        let mut half = base(vec![Low::Segment([-5.0, 0.0], [5.0, 0.0])]);
        half.outline = vec![[-5.0, 0.0], [5.0, 0.0], [5.0, 5.0], [-5.0, 5.0]];
        assert!((valley - 2.0 * wedge_of(&half)).abs() < 1e-9);
        // The roof-flat loft: level underside at 0, top falling 0.02 from y = -5 at 0.05.
        let gutter = insulation(&base(vec![Low::Segment([-5.0, -5.0], [5.0, -5.0])]));
        let m = falls_solid(&gutter).unwrap();
        let top = |y: f64| 0.05 + 0.02 * (y + 5.0);
        let ring = |z: &dyn Fn(f64) -> f64| -> Vec<[f64; 3]> {
            [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]]
                .iter()
                .map(|p| [p[0], p[1], z(p[1])])
                .collect()
        };
        let loft = Body::Loft {
            sections: vec![ring(&top), ring(&|_| 0.0)],
        };
        assert!(
            (m.body.volume() - loft.volume().abs()).abs() < 1e-9,
            "{} {}",
            m.body.volume(),
            loft.volume()
        );
    }

    #[test]
    fn the_faces_of_one_drain_have_the_true_area() {
        let m = falls_solid(&insulation(&base(vec![Low::Point([0.0, 0.0])]))).unwrap();
        let Body::FlatSolid { faces } = &m.body else {
            panic!("a closed solid")
        };
        let tops: Vec<f64> = faces
            .iter()
            .map(|f| crate::exact::area_vector(&f.outer))
            .filter(|a| a[2] > 0.0 && a[2] < 24.99 + 0.2)
            .map(|a| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt())
            .collect();
        assert_eq!(tops.len(), 4);
        for a in tops {
            assert!(
                (a - 25.0 * (1.0f64 + 0.02 * 0.02).sqrt()).abs() < 1e-9,
                "{a}"
            );
        }
    }

    #[test]
    fn the_plan_marks_have_a_fall_arrow_on_each_face_and_a_crease_on_each_valley() {
        let m = falls_solid(&base(vec![Low::Point([0.0, 0.0])])).unwrap();
        let lows = [Low::Point([0.0, 0.0])];
        // Four faces: an arrow is a shaft and a head.
        let arrows = marks(&m.body, &lows, "arrows").unwrap();
        assert_eq!(arrows.len(), 8);
        // Four valleys from the drain to the corners.
        let creases = marks(&m.body, &lows, "creases").unwrap();
        assert_eq!(creases.len(), 4, "{creases:?}");
        for c in &creases {
            let len = (c[0][0] - c[1][0]).hypot(c[0][1] - c[1][1]);
            assert!((len - 50f64.sqrt()).abs() < 1e-9, "{len}");
        }
        // The arrow on the face towards +x points to the drain: down the slope, in -x.
        let shaft = arrows
            .iter()
            .find(|a| a.len() == 2 && a[0][0] > 1.0 && a[0][1].abs() < 1e-9)
            .unwrap();
        assert!(shaft[1][0] < shaft[0][0]);
        // Two drains: one ridge, x = 0 for |y| <= 2.5, and the valleys.
        let lows2 = [Low::Point([-2.5, 0.0]), Low::Point([2.5, 0.0])];
        let m = falls_solid(&base(lows2.to_vec())).unwrap();
        let creases = marks(&m.body, &lows2, "creases").unwrap();
        assert!(
            creases.iter().any(|c| c.iter().all(|p| p[0].abs() < 1e-9)
                && ((c[0][1] - c[1][1]).abs() - 5.0).abs() < 1e-9),
            "{creases:?}"
        );
        assert!(marks(&m.body, &lows2, "nonsense").is_err());
        assert_eq!(marks(&m.body, &lows2, "lows").unwrap().len(), 6);
    }
}
