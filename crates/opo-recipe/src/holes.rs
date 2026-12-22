//! Openings of any size and place in a grid (proposal 0029): the plane geometry the grid needs
//! to read `holes`. Everything here is in the plane of one run of the surface, in metres:
//! (u, v) with u along the run and v up it.

use geo::{Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon};

use crate::poly::{self, P2};

/// Two lengths are the same below this (metres).
pub(crate) const TOL: f64 = 1e-7;

/// A polygon from corners (not closed).
pub(crate) fn polygon(pts: &[P2]) -> Polygon<f64> {
    Polygon::new(
        LineString::new(pts.iter().map(|p| Coord { x: p[0], y: p[1] }).collect()),
        Vec::new(),
    )
}

/// The rectangle `[u0, u1] x [v0, v1]`.
pub(crate) fn rect(u0: f64, u1: f64, v0: f64, v1: f64) -> Polygon<f64> {
    polygon(&[[u0, v0], [u1, v0], [u1, v1], [u0, v1]])
}

/// The result of a boolean operation with its corners moved onto the coordinates of the
/// inputs they are within `TOL` of. The operation works on a grid of about 3e-9 m, so a corner
/// that was 1.37 comes back as 1.3700000012; the inputs are what the user wrote.
fn snapped(result: MultiPolygon<f64>, inputs: &[&MultiPolygon<f64>]) -> MultiPolygon<f64> {
    let mut us: Vec<f64> = Vec::new();
    let mut vs: Vec<f64> = Vec::new();
    for mp in inputs {
        for ring in rings(mp) {
            for p in ring {
                us.push(p[0]);
                vs.push(p[1]);
            }
        }
    }
    let near = |x: f64, set: &[f64]| {
        set.iter()
            .copied()
            .filter(|c| (c - x).abs() < TOL)
            .min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs()))
            .unwrap_or(x)
    };
    let fix = |r: &LineString<f64>| {
        LineString::new(
            r.0.iter()
                .map(|c| Coord {
                    x: near(c.x, &us),
                    y: near(c.y, &vs),
                })
                .collect(),
        )
    };
    MultiPolygon(
        result
            .0
            .iter()
            .map(|p| Polygon::new(fix(p.exterior()), p.interiors().iter().map(&fix).collect()))
            .collect(),
    )
}

/// The union of a list of areas.
pub(crate) fn union_all(parts: &[MultiPolygon<f64>]) -> MultiPolygon<f64> {
    let mut acc = MultiPolygon::<f64>(Vec::new());
    for p in parts {
        acc = snapped(acc.union(p), &[&acc, p]);
    }
    acc
}

/// A hole cut to the rectangle `[0, width] x [0, height]` of the surface.
pub(crate) fn clip_to_surface(hole: &Polygon<f64>, width: f64, height: f64) -> MultiPolygon<f64> {
    let (h, r) = (
        MultiPolygon(vec![hole.clone()]),
        MultiPolygon(vec![rect(0.0, width, 0.0, height)]),
    );
    snapped(h.intersection(&r), &[&h, &r])
}

fn orient(a: P2, b: P2, c: P2) -> f64 {
    poly::cross(poly::sub(b, a), poly::sub(c, a))
}

fn on_segment(a: P2, b: P2, p: P2) -> bool {
    poly::distance_to_segment(p, a, b) < TOL
}

/// Do the closed segments `a-b` and `c-d` share a point?
fn touch(a: P2, b: P2, c: P2, d: P2) -> bool {
    let (o1, o2, o3, o4) = (
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    );
    if o1 * o2 < 0.0 && o3 * o4 < 0.0 {
        return true;
    }
    on_segment(a, b, c) || on_segment(a, b, d) || on_segment(c, d, a) || on_segment(c, d, b)
}

/// Is a closed polygon simple: no two edges cross, touch (except neighbours at their shared
/// corner) or overlap, and it has an area?
pub(crate) fn is_simple(pts: &[P2]) -> bool {
    let n = pts.len();
    if n < 3 || pts.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
        return false;
    }
    if poly::area(pts).abs() < 1e-12 {
        return false;
    }
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        if poly::len(poly::sub(b, a)) < TOL {
            return false;
        }
        for j in i + 1..n {
            let (c, d) = (pts[j], pts[(j + 1) % n]);
            let next = j == i + 1;
            let prev = (j + 1) % n == i;
            if next || prev {
                // Neighbours share one corner; they must not fold back on each other.
                let (shared, p, q) = if next { (b, a, d) } else { (a, b, c) };
                let (u, w) = (poly::sub(p, shared), poly::sub(q, shared));
                if poly::cross(u, w).abs() < 1e-12 && u[0] * w[0] + u[1] * w[1] > 0.0 {
                    return false;
                }
            } else if touch(a, b, c, d) {
                return false;
            }
        }
    }
    true
}

fn rings(mp: &MultiPolygon<f64>) -> Vec<Vec<P2>> {
    let mut out = Vec::new();
    for p in &mp.0 {
        for r in std::iter::once(p.exterior()).chain(p.interiors()) {
            let mut v: Vec<P2> = r.0.iter().map(|c| [c.x, c.y]).collect();
            if v.len() > 1 && v.first() == v.last() {
                v.pop();
            }
            if v.len() >= 3 {
                out.push(v);
            }
        }
    }
    out
}

/// Is `p` strictly inside the area (not on its edge)?
pub(crate) fn strictly_inside(mp: &MultiPolygon<f64>, p: P2) -> bool {
    let mut inside = false;
    for ring in rings(mp) {
        let n = ring.len();
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            if on_segment(a, b, p) {
                return false;
            }
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if x > p[0] {
                    inside = !inside;
                }
            }
        }
    }
    inside
}

/// The parts of the segment `a-b` that are not strictly inside the area, as pairs of
/// fractions of the segment (0 at `a`, 1 at `b`), in order. A part along the edge of the area
/// is kept.
pub(crate) fn runs_outside(mp: &MultiPolygon<f64>, a: P2, b: P2) -> Vec<(f64, f64)> {
    let d = poly::sub(b, a);
    let l2 = d[0] * d[0] + d[1] * d[1];
    if mp.0.is_empty() || l2 < 1e-24 {
        return vec![(0.0, 1.0)];
    }
    let frac = |p: P2| ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2;
    let len = l2.sqrt();
    let mut cuts = vec![0.0, 1.0];
    for ring in rings(mp) {
        let n = ring.len();
        for i in 0..n {
            let (p, q) = (ring[i], ring[(i + 1) % n]);
            let e = poly::sub(q, p);
            let den = poly::cross(d, e);
            if den.abs() < 1e-14 {
                // Parallel: along the line, its ends cut it.
                if poly::distance_to_segment(p, a, b) < TOL {
                    cuts.push(frac(p));
                }
                if poly::distance_to_segment(q, a, b) < TOL {
                    cuts.push(frac(q));
                }
            } else {
                let t = poly::cross(poly::sub(p, a), e) / den;
                let s = poly::cross(poly::sub(p, a), d) / den;
                if (-TOL..=1.0 + TOL).contains(&s) {
                    cuts.push(t);
                }
            }
        }
    }
    cuts.retain(|t| *t >= -TOL && *t <= 1.0 + TOL);
    cuts.iter_mut().for_each(|t| *t = t.clamp(0.0, 1.0));
    cuts.sort_by(f64::total_cmp);
    let mut keep: Vec<(f64, f64)> = Vec::new();
    for w in cuts.windows(2) {
        if (w[1] - w[0]) * len < TOL {
            continue;
        }
        let m = (w[0] + w[1]) / 2.0;
        if strictly_inside(mp, [a[0] + d[0] * m, a[1] + d[1] * m]) {
            continue;
        }
        match keep.last_mut() {
            Some(last) if (w[0] - last.1) * len < TOL => last.1 = w[1],
            _ => keep.push((w[0], w[1])),
        }
    }
    keep
}

/// A piece of a cell: a counter-clockwise outline and clockwise voids.
#[derive(Debug, Clone)]
pub(crate) struct Piece {
    pub outline: Vec<P2>,
    pub voids: Vec<Vec<P2>>,
}

fn ring_points(r: &LineString<f64>, ccw: bool) -> Vec<P2> {
    let mut v: Vec<P2> = r.0.iter().map(|c| [c.x, c.y]).collect();
    if v.len() > 1 && v.first() == v.last() {
        v.pop();
    }
    let mut v = poly::tidy(v);
    if (poly::area(&v) > 0.0) != ccw {
        v.reverse();
    }
    // Start at the lowest, then leftmost, corner so the result does not depend on the order
    // the boolean operation happened to produce.
    if let Some(k) = (0..v.len()).min_by(|&i, &j| {
        v[i][1]
            .total_cmp(&v[j][1])
            .then(v[i][0].total_cmp(&v[j][0]))
    }) {
        v.rotate_left(k);
    }
    v
}

/// The cell `[u0, u1] x [v0, v1]` without the opening: its area inside the opening, and the
/// pieces that remain.
pub(crate) fn cut_cell(cell: (f64, f64, f64, f64), open: &MultiPolygon<f64>) -> (f64, Vec<Piece>) {
    let (u0, u1, v0, v1) = cell;
    cut_shape(&rect(u0, u1, v0, v1), open)
}

/// A cell of any shape (a convex polygon: a cell of a polygon surface, proposal 0032) without
/// the opening: its area inside the opening, and the pieces that remain.
pub(crate) fn cut_shape(cell: &Polygon<f64>, open: &MultiPolygon<f64>) -> (f64, Vec<Piece>) {
    let total = cell.unsigned_area();
    let whole = MultiPolygon(vec![cell.clone()]);
    let left = snapped(whole.difference(open), &[&whole, open]);
    let mut pieces = Vec::new();
    let mut kept = 0.0;
    for p in left.0 {
        let a = p.unsigned_area();
        if a < 1e-9 {
            continue;
        }
        kept += a;
        pieces.push(Piece {
            outline: ring_points(p.exterior(), true),
            voids: p
                .interiors()
                .iter()
                .map(|r| ring_points(r, false))
                .collect(),
        });
    }
    pieces.sort_by(|a, b| {
        a.outline[0][0]
            .total_cmp(&b.outline[0][0])
            .then(a.outline[0][1].total_cmp(&b.outline[0][1]))
    });
    ((total - kept).max(0.0), pieces)
}

/// A hole cut to a convex polygon (the outline of a polygon surface).
pub(crate) fn clip_to_polygon(hole: &Polygon<f64>, surface: &[P2]) -> MultiPolygon<f64> {
    let (h, r) = (
        MultiPolygon(vec![hole.clone()]),
        MultiPolygon(vec![polygon(surface)]),
    );
    snapped(h.intersection(&r), &[&h, &r])
}

/// Area of a polygon area (the part of a hole inside the surface).
pub(crate) fn area_of(mp: &MultiPolygon<f64>) -> f64 {
    mp.unsigned_area()
}

/// The area of the overlap of a rectangle and an area.
pub(crate) fn overlap(cell: (f64, f64, f64, f64), open: &MultiPolygon<f64>) -> f64 {
    let (u0, u1, v0, v1) = cell;
    overlap_shape(&rect(u0, u1, v0, v1), open)
}

/// The area of the overlap of a polygon and an area.
pub(crate) fn overlap_shape(cell: &Polygon<f64>, open: &MultiPolygon<f64>) -> f64 {
    let whole = MultiPolygon(vec![cell.clone()]);
    snapped(whole.intersection(open), &[&whole, open]).unsigned_area()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_polygons() {
        assert!(is_simple(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]));
        assert!(!is_simple(&[
            [1.0, 1.0],
            [2.0, 2.0],
            [2.0, 1.0],
            [1.0, 2.0]
        ]));
        assert!(!is_simple(&[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]]));
        assert!(!is_simple(&[[0.0, 0.0], [1.0, 0.0]]));
    }

    #[test]
    fn cell_cut_by_a_hole_inside_has_a_void() {
        let hole = MultiPolygon(vec![polygon(&[[0.3, 1.2], [1.2, 1.2], [0.3, 3.0]])]);
        let (open, pieces) = cut_cell((0.0, 1.5, 0.9, 3.3), &hole);
        assert!((open - 0.81).abs() < 1e-9, "open {open}");
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].outline.len(), 4);
        assert_eq!(pieces[0].voids.len(), 1);
    }

    #[test]
    fn a_member_along_the_edge_is_kept() {
        let hole = MultiPolygon(vec![rect(1.5, 3.0, 0.9, 3.3)]);
        assert_eq!(
            runs_outside(&hole, [1.5, 0.9], [1.5, 3.3]),
            vec![(0.0, 1.0)]
        );
        assert!(runs_outside(&hole, [2.0, 0.9], [2.0, 3.3]).is_empty());
        let r = runs_outside(&hole, [0.0, 2.0], [4.5, 2.0]);
        assert_eq!(r.len(), 2);
    }
}
