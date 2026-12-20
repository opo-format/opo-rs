//! Plane geometry for grids on a polygon (proposal 0014): clipping a grid line and a grid
//! rectangle to a convex polygon, and moving a polygon's edges inwards.

/// A point in the plane of a surface: (u, v).
pub type P2 = [f64; 2];

/// A point is on the inside of an edge if it is at most this far outside it.
const TOL: f64 = 1e-9;

pub fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

pub fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

pub fn len(a: P2) -> f64 {
    a[0].hypot(a[1])
}

pub fn unit(a: P2) -> P2 {
    let n = len(a);
    if n < 1e-15 { a } else { [a[0] / n, a[1] / n] }
}

/// Twice the signed area of a polygon is positive when it runs counter-clockwise.
pub fn area(p: &[P2]) -> f64 {
    let mut a = 0.0;
    for i in 0..p.len() {
        a += cross(p[i], p[(i + 1) % p.len()]);
    }
    a / 2.0
}

/// Signed distance of `x` from the edge `p -> q` of a counter-clockwise polygon (positive on
/// the inside).
fn inside(p: P2, q: P2, x: P2) -> f64 {
    cross(unit(sub(q, p)), sub(x, p))
}

/// The part of the segment `a -> b` inside the convex counter-clockwise polygon, as the
/// parameters (t0, t1) along it.
pub fn clip_segment(a: P2, b: P2, poly: &[P2]) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        let (da, db) = (inside(p, q, a), inside(p, q, b));
        if da < -TOL && db < -TOL {
            return None;
        }
        if da >= -TOL && db >= -TOL {
            continue;
        }
        let t = da / (da - db);
        if da < -TOL {
            t0 = t0.max(t);
        } else {
            t1 = t1.min(t);
        }
    }
    (t1 >= t0).then_some((t0, t1))
}

/// The convex polygon cut to the rectangle `[u0, u1] x [v0, v1]`, without repeated or
/// collinear points, starting at its lowest (then leftmost) corner; empty if its area is
/// below 1e-9.
pub fn clip_to_rect(poly: &[P2], u0: f64, u1: f64, v0: f64, v1: f64) -> Vec<P2> {
    // Each half plane as (axis, limit, keep greater).
    let planes = [(0, u0, true), (0, u1, false), (1, v0, true), (1, v1, false)];
    let mut pts: Vec<P2> = poly.to_vec();
    for (axis, limit, greater) in planes {
        let d = |p: P2| {
            if greater {
                p[axis] - limit
            } else {
                limit - p[axis]
            }
        };
        let mut out = Vec::new();
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let (da, db) = (d(a), d(b));
            if da >= 0.0 {
                out.push(a);
            }
            if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
                let t = da / (da - db);
                out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        pts = out;
        if pts.is_empty() {
            return pts;
        }
    }
    let pts = tidy(pts);
    if pts.len() < 3 || area(&pts) < 1e-9 {
        return Vec::new();
    }
    // Start at the lowest, then leftmost, corner.
    let first = (0..pts.len())
        .min_by(|&i, &j| {
            let (a, b) = (pts[i], pts[j]);
            if (a[1] - b[1]).abs() > 1e-9 {
                a[1].total_cmp(&b[1])
            } else {
                a[0].total_cmp(&b[0])
            }
        })
        .unwrap_or(0);
    pts.iter()
        .cycle()
        .skip(first)
        .take(pts.len())
        .copied()
        .collect()
}

/// Drop repeated points and points on the straight line between their neighbours.
pub fn tidy(mut pts: Vec<P2>) -> Vec<P2> {
    loop {
        let n = pts.len();
        if n < 3 {
            return pts;
        }
        let drop = (0..n).find(|&i| {
            let (a, b, c) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
            len(sub(b, a)) < 1e-9 || cross(sub(b, a), sub(c, b)).abs() < 1e-10
        });
        match drop {
            Some(i) => {
                pts.remove(i);
            }
            None => return pts,
        }
    }
}

/// The polygon with edge *i* moved inwards by `insets[i]`; the corners are the intersections
/// of neighbouring moved edges. `None` if the result is empty or turned over.
pub fn inset(poly: &[P2], insets: &[f64]) -> Option<Vec<P2>> {
    let n = poly.len();
    let line = |i: usize| {
        let (p, q) = (poly[i], poly[(i + 1) % n]);
        let d = unit(sub(q, p));
        let inward = [-d[1], d[0]];
        (
            [p[0] + inward[0] * insets[i], p[1] + inward[1] * insets[i]],
            d,
        )
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (p0, d0) = line((i + n - 1) % n);
        let (p1, d1) = line(i);
        let den = cross(d0, d1);
        if den.abs() < 1e-12 {
            out.push(p1);
        } else {
            let t = cross(sub(p1, p0), d1) / den;
            out.push([p0[0] + d0[0] * t, p0[1] + d0[1] * t]);
        }
    }
    let ok = area(&out) > 1e-12
        && (0..n).all(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let (c, d) = (out[i], out[(i + 1) % n]);
            let (e0, e1) = (sub(b, a), sub(d, c));
            e0[0] * e1[0] + e0[1] * e1[1] > 0.0
        });
    ok.then_some(out)
}

/// Distance from `x` to the segment `a -> b`.
pub fn distance_to_segment(x: P2, a: P2, b: P2) -> f64 {
    let ab = sub(b, a);
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 < 1e-30 {
        0.0
    } else {
        ((sub(x, a)[0] * ab[0] + sub(x, a)[1] * ab[1]) / l2).clamp(0.0, 1.0)
    };
    len(sub(x, [a[0] + ab[0] * t, a[1] + ab[1] * t]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GABLE: [P2; 5] = [[0.0, 0.0], [6.0, 0.0], [6.0, 3.0], [3.0, 4.5], [0.0, 3.0]];

    #[test]
    fn area_and_clip() {
        assert!((area(&GABLE) - 22.5).abs() < 1e-12);
        let c = clip_to_rect(&GABLE, 0.0, 1.5, 3.0, 4.5);
        assert_eq!(
            c.len(),
            3,
            "the corner cell above a transom at 3 m is a triangle"
        );
        assert!((area(&c) - 0.5625).abs() < 1e-12);
        assert_eq!(c[0], [0.0, 3.0]);
        assert!(
            clip_to_rect(&GABLE, 3.0, 4.5, 4.5, 5.0).is_empty(),
            "touching the apex only"
        );
    }

    #[test]
    fn line_pieces() {
        let (t0, t1) = clip_segment([1.5, 0.0], [1.5, 4.5], &GABLE).unwrap();
        assert!((t0).abs() < 1e-12 && (t1 * 4.5 - 3.75).abs() < 1e-12);
        let apex = clip_segment([0.0, 4.5], [6.0, 4.5], &GABLE).unwrap();
        assert!(
            (apex.1 - apex.0) * 6.0 < 1e-9,
            "the top line touches the apex only"
        );
    }

    #[test]
    fn insets_move_edges_inwards() {
        let sq = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]];
        let r = inset(&sq, &[0.1, 0.2, 0.3, 0.4]).unwrap();
        assert!((r[0][0] - 0.4).abs() < 1e-12 && (r[0][1] - 0.1).abs() < 1e-12);
        assert!((r[2][0] - 1.8).abs() < 1e-12 && (r[2][1] - 0.7).abs() < 1e-12);
        assert!(inset(&sq, &[0.6, 0.0, 0.6, 0.0]).is_none());
    }
}
