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

// ---------------------------------------------------------------------------------------------
// The medial axis of a convex boundary of lines and convex arcs.
// ---------------------------------------------------------------------------------------------

use std::f64::consts::TAU;

const EPS: f64 = 1e-7;

/// An edge of a convex boundary that runs counter-clockwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edge {
    /// A straight edge from `a` to `b`.
    Line {
        /// Start.
        a: P,
        /// End.
        b: P,
    },
    /// A convex arc, counter-clockwise about `centre` from the angle `start` through `sweep`
    /// (radians, `0 < sweep ≤ 2π`).
    Arc {
        /// Centre (inside the boundary).
        centre: P,
        /// Radius.
        r: f64,
        /// Angle of the start point.
        start: f64,
        /// Angle turned.
        sweep: f64,
    },
}

impl Edge {
    /// The start point.
    pub fn from(&self) -> P {
        match *self {
            Edge::Line { a, .. } => a,
            Edge::Arc {
                centre, r, start, ..
            } => [centre[0] + r * start.cos(), centre[1] + r * start.sin()],
        }
    }

    /// The end point.
    pub fn to(&self) -> P {
        match *self {
            Edge::Line { b, .. } => b,
            Edge::Arc {
                centre,
                r,
                start,
                sweep,
            } => {
                let t = start + sweep;
                [centre[0] + r * t.cos(), centre[1] + r * t.sin()]
            }
        }
    }

    fn site(&self) -> Site {
        match *self {
            Edge::Line { a, b } => {
                let d = [b[0] - a[0], b[1] - a[1]];
                let l = d[0].hypot(d[1]);
                let n = [-d[1] / l, d[0] / l];
                Site::Line {
                    n,
                    c: n[0] * a[0] + n[1] * a[1],
                }
            }
            Edge::Arc { centre, r, .. } => Site::Arc { centre, r },
        }
    }

    /// The distance from `p` to the edge, measured square to it, when the foot of the
    /// perpendicular lies on the edge; `None` otherwise.
    pub fn foot_distance(&self, p: P) -> Option<f64> {
        match *self {
            Edge::Line { a, b } => {
                let d = [b[0] - a[0], b[1] - a[1]];
                let l2 = d[0] * d[0] + d[1] * d[1];
                let u = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2;
                if !(-EPS..=1.0 + EPS).contains(&u) {
                    return None;
                }
                let n = [-d[1] / l2.sqrt(), d[0] / l2.sqrt()];
                Some(n[0] * (p[0] - a[0]) + n[1] * (p[1] - a[1]))
            }
            Edge::Arc {
                centre,
                r,
                start,
                sweep,
            } => {
                let v = [p[0] - centre[0], p[1] - centre[1]];
                let m = v[0].hypot(v[1]);
                if m < EPS {
                    // The centre is at the same distance from every point of the arc.
                    return Some(r);
                }
                let a = (v[1].atan2(v[0]) - start).rem_euclid(TAU);
                if a > sweep + 1e-9 && (TAU - a) > 1e-9 {
                    return None;
                }
                Some(r - m)
            }
        }
    }
}

/// A point of the medial axis: equally far from the edges in `edges`, at the plan distance `t`
/// (the height of the roof there is `t · tan θ`).
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Plan position.
    pub p: P,
    /// Distance from the boundary.
    pub t: f64,
    /// The edges that are that far away, ascending.
    pub edges: Vec<usize>,
}

/// A stretch of the medial axis between two nodes: the ridge, hip or valley where the slopes of
/// two edges meet. `conic` is the exact curve it lies on.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// Index of the first node.
    pub a: usize,
    /// Index of the second node.
    pub b: usize,
    /// The two edges.
    pub edges: [usize; 2],
    /// The conic through both nodes.
    pub conic: Conic,
}

/// The medial axis of a convex boundary.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Medial {
    /// Nodes: the corners of the boundary (at distance 0) and the points inside.
    pub nodes: Vec<Node>,
    /// Segments between nodes.
    pub segments: Vec<Segment>,
}

fn solve3(m: [[f64; 4]; 3]) -> Option<[f64; 3]> {
    let mut a = m;
    for c in 0..3 {
        let mut piv = c;
        for r in c + 1..3 {
            if a[r][c].abs() > a[piv][c].abs() {
                piv = r;
            }
        }
        if a[piv][c].abs() < 1e-12 {
            return None;
        }
        a.swap(c, piv);
        for r in 0..3 {
            if r != c {
                let f = a[r][c] / a[c][c];
                let row = a[c];
                for (x, y) in a[r].iter_mut().zip(row).skip(c) {
                    *x -= f * y;
                }
            }
        }
    }
    Some([a[0][3] / a[0][0], a[1][3] / a[1][1], a[2][3] / a[2][2]])
}

/// The points `(x, y, t)` equally far (distance `t`) from three sites.
fn triple(sites: [Site; 3]) -> Vec<[f64; 3]> {
    let mut lin: Vec<[f64; 4]> = Vec::new();
    let mut arcs: Vec<(P, f64)> = Vec::new();
    for s in sites {
        match s {
            Site::Line { n, c } => lin.push([n[0], n[1], -1.0, c]),
            Site::Arc { centre, r } => arcs.push((centre, r)),
        }
    }
    for k in 1..arcs.len() {
        let ((c1, r1), (c2, r2)) = (arcs[0], arcs[k]);
        // (|p−c1|² − (r1−t)²) − (|p−c2|² − (r2−t)²) = 0
        lin.push([
            -2.0 * (c1[0] - c2[0]),
            -2.0 * (c1[1] - c2[1]),
            2.0 * (r1 - r2),
            -(c1[0] * c1[0] + c1[1] * c1[1] - r1 * r1 - c2[0] * c2[0] - c2[1] * c2[1] + r2 * r2),
        ]);
    }
    if arcs.is_empty() {
        return solve3([lin[0], lin[1], lin[2]]).into_iter().collect();
    }
    // Two linear equations leave a line in (x, y, t); the first arc's equation is quadratic.
    let (r1, r2) = (lin[0], lin[1]);
    let d = [
        r1[1] * r2[2] - r1[2] * r2[1],
        r1[2] * r2[0] - r1[0] * r2[2],
        r1[0] * r2[1] - r1[1] * r2[0],
    ];
    if d.iter().all(|v| v.abs() < 1e-12) {
        return Vec::new();
    }
    // The point of the line nearest the origin: p0 = Aᵀ (A Aᵀ)⁻¹ b.
    let g = [
        [
            r1[0] * r1[0] + r1[1] * r1[1] + r1[2] * r1[2],
            r1[0] * r2[0] + r1[1] * r2[1] + r1[2] * r2[2],
        ],
        [
            r1[0] * r2[0] + r1[1] * r2[1] + r1[2] * r2[2],
            r2[0] * r2[0] + r2[1] * r2[1] + r2[2] * r2[2],
        ],
    ];
    let det = g[0][0] * g[1][1] - g[0][1] * g[1][0];
    if det.abs() < 1e-14 {
        return Vec::new();
    }
    let w = [
        (g[1][1] * r1[3] - g[0][1] * r2[3]) / det,
        (-g[1][0] * r1[3] + g[0][0] * r2[3]) / det,
    ];
    let p0 = [
        w[0] * r1[0] + w[1] * r2[0],
        w[0] * r1[1] + w[1] * r2[1],
        w[0] * r1[2] + w[1] * r2[2],
    ];
    let (c, r) = arcs[0];
    let q = |u: [f64; 3]| (u[0] - c[0]).powi(2) + (u[1] - c[1]).powi(2) - (r - u[2]).powi(2);
    let alpha = d[0] * d[0] + d[1] * d[1] - d[2] * d[2];
    let beta = 2.0 * ((p0[0] - c[0]) * d[0] + (p0[1] - c[1]) * d[1] + (r - p0[2]) * d[2]);
    let gamma = q(p0);
    let mut roots = Vec::new();
    if alpha.abs() < 1e-12 {
        if beta.abs() > 1e-12 {
            roots.push(-gamma / beta);
        }
    } else {
        let disc = beta * beta - 4.0 * alpha * gamma;
        if disc >= -1e-12 {
            let sq = disc.max(0.0).sqrt();
            roots.push((-beta + sq) / (2.0 * alpha));
            roots.push((-beta - sq) / (2.0 * alpha));
        }
    }
    roots
        .into_iter()
        .map(|s| [p0[0] + s * d[0], p0[1] + s * d[1], p0[2] + s * d[2]])
        .collect()
}

/// The medial axis of a convex boundary of lines and convex arcs, counter-clockwise, edges
/// ending where the next begins. Gives an error when the boundary is not of that kind.
pub fn medial_axis(edges: &[Edge]) -> Result<Medial, String> {
    let n = edges.len();
    for (i, e) in edges.iter().enumerate() {
        let (a, b) = (e.to(), edges[(i + 1) % n].from());
        if (a[0] - b[0]).hypot(a[1] - b[1]) > 1e-6 && n > 1 {
            return Err(format!(
                "edge {} does not end where edge {} begins",
                i + 1,
                (i + 1) % n + 1
            ));
        }
    }
    let sites: Vec<Site> = edges.iter().map(Edge::site).collect();
    let mut nodes: Vec<Node> = Vec::new();
    let add = |nodes: &mut Vec<Node>, p: P, t: f64| {
        if !nodes
            .iter()
            .any(|q| (q.p[0] - p[0]).hypot(q.p[1] - p[1]) < 1e-6 && (q.t - t).abs() < 1e-6)
        {
            nodes.push(Node {
                p,
                t,
                edges: Vec::new(),
            });
        }
    };
    if n == 1 {
        if let Edge::Arc { centre, r, .. } = edges[0] {
            add(&mut nodes, centre, r);
        }
    }
    for e in edges {
        add(&mut nodes, e.from(), 0.0);
    }
    for i in 0..n {
        for j in i + 1..n {
            for k in j + 1..n {
                for u in triple([sites[i], sites[j], sites[k]]) {
                    let (p, t) = ([u[0], u[1]], u[2]);
                    if t < -EPS {
                        continue;
                    }
                    let ok = [i, j, k].iter().all(|m| {
                        edges[*m]
                            .foot_distance(p)
                            .is_some_and(|d| (d - t).abs() < 1e-6)
                    });
                    let nearest = edges
                        .iter()
                        .filter_map(|e| e.foot_distance(p))
                        .all(|d| d >= t - 1e-6);
                    if ok && nearest {
                        add(&mut nodes, p, t.max(0.0));
                    }
                }
            }
        }
    }
    for nd in &mut nodes {
        nd.edges = (0..n)
            .filter(|m| {
                edges[*m]
                    .foot_distance(nd.p)
                    .is_some_and(|d| (d - nd.t).abs() < 1e-6)
            })
            .collect();
    }
    let mut segments = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            let mut on: Vec<usize> = (0..nodes.len())
                .filter(|k| nodes[*k].edges.contains(&i) && nodes[*k].edges.contains(&j))
                .collect();
            on.sort_by(|a, b| {
                nodes[*a]
                    .t
                    .total_cmp(&nodes[*b].t)
                    .then(nodes[*a].p[0].total_cmp(&nodes[*b].p[0]))
                    .then(nodes[*a].p[1].total_cmp(&nodes[*b].p[1]))
            });
            for w in on.windows(2) {
                segments.push(Segment {
                    a: w[0],
                    b: w[1],
                    edges: [i, j],
                    conic: bisector(sites[i], sites[j]),
                });
            }
        }
    }
    Ok(Medial { nodes, segments })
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

    fn line(a: P, b: P) -> Edge {
        Edge::Line { a, b }
    }

    fn quarter(centre: P, r: f64, start_deg: f64) -> Edge {
        Edge::Arc {
            centre,
            r,
            start: start_deg.to_radians(),
            sweep: std::f64::consts::FRAC_PI_2,
        }
    }

    fn has_node(m: &Medial, p: P, t: f64) -> bool {
        m.nodes
            .iter()
            .any(|n| (n.p[0] - p[0]).hypot(n.p[1] - p[1]) < 1e-6 && (n.t - t).abs() < 1e-6)
    }

    #[test]
    fn a_rectangle_has_four_hips_and_a_ridge() {
        let e = [
            line([0.0, 0.0], [10.0, 0.0]),
            line([10.0, 0.0], [10.0, 6.0]),
            line([10.0, 6.0], [0.0, 6.0]),
            line([0.0, 6.0], [0.0, 0.0]),
        ];
        let m = medial_axis(&e).unwrap();
        assert_eq!(m.nodes.len(), 6);
        assert!(has_node(&m, [3.0, 3.0], 3.0) && has_node(&m, [7.0, 3.0], 3.0));
        assert_eq!(m.segments.len(), 5);
    }

    #[test]
    fn a_rounded_rectangle_has_the_ridge_of_the_inner_rectangle() {
        // 10 × 6 m, corner radius 1 m: the ridge runs from x = 3 to x = 7 at distance 3.
        let e = [
            line([1.0, 0.0], [9.0, 0.0]),
            quarter([9.0, 1.0], 1.0, -90.0),
            line([10.0, 1.0], [10.0, 5.0]),
            quarter([9.0, 5.0], 1.0, 0.0),
            line([9.0, 6.0], [1.0, 6.0]),
            quarter([1.0, 5.0], 1.0, 90.0),
            line([0.0, 5.0], [0.0, 1.0]),
            quarter([1.0, 1.0], 1.0, 180.0),
        ];
        let m = medial_axis(&e).unwrap();
        assert!(has_node(&m, [3.0, 3.0], 3.0), "{:?}", m.nodes);
        assert!(has_node(&m, [7.0, 3.0], 3.0));
        // The hips run from the corner arcs' tangent points to those nodes along straight lines.
        assert!(m.segments.iter().any(|s| s.edges == [0, 1]));
    }

    #[test]
    fn a_stadium_has_a_ridge_between_the_centres_of_its_ends() {
        // 8 m long, 6 m wide, half-round ends of radius 3 centred at (3, 3) and (5, 3).
        let half = |c: P, start: f64| Edge::Arc {
            centre: c,
            r: 3.0,
            start: start.to_radians(),
            sweep: std::f64::consts::PI,
        };
        let e = [
            line([3.0, 0.0], [5.0, 0.0]),
            half([5.0, 3.0], -90.0),
            line([5.0, 6.0], [3.0, 6.0]),
            half([3.0, 3.0], 90.0),
        ];
        let m = medial_axis(&e).unwrap();
        assert!(has_node(&m, [3.0, 3.0], 3.0) && has_node(&m, [5.0, 3.0], 3.0));
    }

    #[test]
    fn a_circle_has_one_node_at_its_centre() {
        let e = [Edge::Arc {
            centre: [1.0, 2.0],
            r: 5.0,
            start: 0.0,
            sweep: TAU,
        }];
        let m = medial_axis(&e).unwrap();
        assert!(has_node(&m, [1.0, 2.0], 5.0));
    }

    #[test]
    fn a_half_round_end_meets_the_ridge_at_its_centre() {
        let e = [
            line([0.0, 0.0], [8.0, 0.0]),
            Edge::Arc {
                centre: [8.0, 2.0],
                r: 2.0,
                start: (-90.0f64).to_radians(),
                sweep: std::f64::consts::PI,
            },
            line([8.0, 4.0], [0.0, 4.0]),
            line([0.0, 4.0], [0.0, 0.0]),
        ];
        let m = medial_axis(&e).unwrap();
        assert!(has_node(&m, [2.0, 2.0], 2.0) && has_node(&m, [8.0, 2.0], 2.0));
        // Ridge between the long edges: from one node to the other.
        assert!(m.segments.iter().any(|s| s.edges == [0, 2]));
    }
}
