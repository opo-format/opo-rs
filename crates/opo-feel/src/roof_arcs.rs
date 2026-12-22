//! Roofs over boundaries of lines and arcs (proposal 0041, stage 3): the building blocks.
//!
//! With one slope angle the height of the roof at a point is `tan θ` times its plan distance to
//! the nearest edge. For the wavefront that moves inwards, the *distance* to a straight edge is
//! `n · p − c` (a plane) and the distance to a convex arc of centre `C` and radius `R` is
//! `R − |p − C|` (a cone). The ridge between two edges is the set of points where their
//! distances are equal. This module gives that set as an exact conic.

type P = [f64; 2];

/// An edge of the wavefront, seen as a distance function.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Site {
    /// A straight edge with the unit normal `n` pointing into the roof: distance `n · p − c`.
    Line {
        /// Unit normal, into the roof.
        n: P,
        /// Offset: `n · p = c` on the edge.
        c: f64,
    },
    /// A convex arc (centre inside the roof): distance `r − |p − centre|`.
    Arc {
        /// Centre.
        centre: P,
        /// Radius at the eaves.
        r: f64,
    },
}

impl Site {
    /// The distance of `p` from the edge, measured into the roof.
    pub fn distance(&self, p: P) -> f64 {
        match *self {
            Site::Line { n, c } => n[0] * p[0] + n[1] * p[1] - c,
            Site::Arc { centre, r } => r - (p[0] - centre[0]).hypot(p[1] - centre[1]),
        }
    }
}

/// The conic `a x² + b x y + c y² + d x + e y + f = 0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conic {
    /// Coefficients `[a, b, c, d, e, f]`.
    pub k: [f64; 6],
}

impl Conic {
    /// The value of the implicit form at `p` (zero on the curve).
    pub fn eval(&self, p: P) -> f64 {
        let [a, b, c, d, e, f] = self.k;
        a * p[0] * p[0] + b * p[0] * p[1] + c * p[1] * p[1] + d * p[0] + e * p[1] + f
    }

    /// `b² − 4ac`: negative for an ellipse, zero for a parabola (or a line pair), positive for a
    /// hyperbola.
    pub fn discriminant(&self) -> f64 {
        self.k[1] * self.k[1] - 4.0 * self.k[0] * self.k[2]
    }
}

/// The curve where the distances to `a` and `b` are equal, as a conic. Two straight edges give
/// a pair of lines in implicit form (the bisector is the one that lies in the roof).
pub fn bisector(a: Site, b: Site) -> Conic {
    // Write every distance as `l(p) − s·|p − C|` with a linear part and a radial part.
    // Line: l = n·p − c, no radial part. Arc: l = r, radial part |p − C| (sign −1).
    // d_a = d_b  ⇔  (l_a − l_b) = s_a|p−C_a| − s_b|p−C_b|.
    let lin = |s: Site| -> ([f64; 3], Option<(P, f64)>) {
        match s {
            Site::Line { n, c } => ([n[0], n[1], -c], None),
            Site::Arc { centre, r } => ([0.0, 0.0, r], Some((centre, 1.0))),
        }
    };
    let (la, ra) = lin(a);
    let (lb, rb) = lin(b);
    let l = [la[0] - lb[0], la[1] - lb[1], la[2] - lb[2]];
    // l(p) = |p − C_a|·[a is arc] − |p − C_b|·[b is arc]  (the arc's distance is r − |p − C|).
    // Squaring once or twice removes the roots.
    let sq = |c: P| -> [f64; 6] {
        // |p − c|² = x² + y² − 2 c.x x − 2 c.y y + c.x² + c.y²
        [
            1.0,
            0.0,
            1.0,
            -2.0 * c[0],
            -2.0 * c[1],
            c[0] * c[0] + c[1] * c[1],
        ]
    };
    let lin_sq = |l: [f64; 3]| -> [f64; 6] {
        [
            l[0] * l[0],
            2.0 * l[0] * l[1],
            l[1] * l[1],
            2.0 * l[0] * l[2],
            2.0 * l[1] * l[2],
            l[2] * l[2],
        ]
    };
    let lin6 = |l: [f64; 3]| -> [f64; 6] { [0.0, 0.0, 0.0, l[0], l[1], l[2]] };
    let add = |x: [f64; 6], y: [f64; 6], s: f64| -> [f64; 6] {
        let mut o = [0.0; 6];
        for i in 0..6 {
            o[i] = x[i] + s * y[i];
        }
        o
    };
    match (ra, rb) {
        (None, None) => Conic { k: lin6(l) },
        // l = |p − C|  →  l² − |p − C|² = 0
        (Some((c, _)), None) => Conic {
            k: add(lin_sq(l), sq(c), -1.0),
        },
        (None, Some((c, _))) => Conic {
            k: add(lin_sq(l), sq(c), -1.0),
        },
        // l = |p−Ca| − |p−Cb|  → (l − Da + Db)... square twice:
        // (l + Db)² = Da²  →  l² + 2 l Db + Db² − Da² = 0 → 2 l Db = Da² − Db² − l²
        // → 4 l² Db² = (Da² − Db² − l²)²   (a quartic that reduces to a conic: Da²−Db² is linear)
        (Some((ca, _)), Some((cb, _))) => {
            // Da² − Db² is linear: m(p) = −2(ca−cb)·p + |ca|² − |cb|².
            let m = [
                -2.0 * (ca[0] - cb[0]),
                -2.0 * (ca[1] - cb[1]),
                ca[0] * ca[0] + ca[1] * ca[1] - cb[0] * cb[0] - cb[1] * cb[1],
            ];
            // 2 l Db = m − l²  with l constant (both arcs: l = ra − rb): l is a number here.
            let lc = l[2];
            // (2 lc Db)² = (m − lc²)²  →  4 lc² |p−Cb|² − (m − lc²)² = 0
            let mm = [m[0], m[1], m[2] - lc * lc];
            let q = lin_sq(mm);
            Conic {
                k: add(
                    {
                        let mut s = sq(cb);
                        for v in s.iter_mut() {
                            *v *= 4.0 * lc * lc;
                        }
                        s
                    },
                    q,
                    -1.0,
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_ridge(a: Site, b: Site, p: P) -> bool {
        (a.distance(p) - b.distance(p)).abs() < 1e-9
    }

    #[test]
    fn two_lines_give_the_line_between_them() {
        let a = Site::Line {
            n: [0.0, 1.0],
            c: 0.0,
        };
        let b = Site::Line {
            n: [0.0, -1.0],
            c: -4.0,
        };
        let c = bisector(a, b);
        assert!(c.eval([3.0, 2.0]).abs() < 1e-12);
        assert!(c.eval([3.0, 1.0]).abs() > 0.5);
    }

    #[test]
    fn line_and_arc_give_a_parabola() {
        // Floor y = 0 against a circle of radius 2 about (0, 5)… as a convex arc seen from inside.
        let a = Site::Line {
            n: [0.0, 1.0],
            c: 0.0,
        };
        let b = Site::Arc {
            centre: [0.0, 3.0],
            r: 2.0,
        };
        let c = bisector(a, b);
        assert!(c.discriminant().abs() < 1e-12);
        // Points of the locus, found by solving y = 2 − sqrt(x² + (y − 3)²) for given x.
        for x in [-1.0f64, 0.0, 0.7, 1.5] {
            // |p − C| = 2 − y  ⇒  x² + (y − 3)² = (2 − y)² ⇒ x² + 9 − 6y = 4 − 4y ⇒ y = (x² + 5) / 2
            let y = (x * x + 5.0) / 2.0;
            assert!(c.eval([x, y]).abs() < 1e-9);
            // It is a ridge only where the distance is non-negative and equal.
            if 2.0 - y >= 0.0 {
                assert!(on_ridge(a, b, [x, y]));
            }
        }
    }

    #[test]
    fn two_arcs_give_a_conic_through_their_ridge_points() {
        let a = Site::Arc {
            centre: [0.0, 0.0],
            r: 5.0,
        };
        let b = Site::Arc {
            centre: [6.0, 0.0],
            r: 4.0,
        };
        let c = bisector(a, b);
        // |p − Ca| − |p − Cb| = 1: the point on the x axis with that difference, x = 3.5 − ... solve.
        // On the axis between the centres: x − (6 − x) = 1 ⇒ x = 3.5.
        assert!(c.eval([3.5, 0.0]).abs() < 1e-9);
        assert!(on_ridge(a, b, [3.5, 0.0]));
    }
}
