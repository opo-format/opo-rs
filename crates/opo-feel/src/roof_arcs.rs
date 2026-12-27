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
    /// An arc: distance `r − |p − centre|` when it is convex (centre inside the roof), and
    /// `|p − centre| − r` when it is concave (centre outside the roof).
    Arc {
        /// Centre.
        centre: P,
        /// Radius at the eaves.
        r: f64,
        /// The centre is outside the roof: the radius grows as the edge moves in.
        concave: bool,
    },
}

impl Site {
    /// The distance of `p` from the edge, measured into the roof.
    pub fn distance(&self, p: P) -> f64 {
        match *self {
            Site::Line { n, c } => n[0] * p[0] + n[1] * p[1] - c,
            Site::Arc { centre, r, concave } => {
                let d = r - (p[0] - centre[0]).hypot(p[1] - centre[1]);
                if concave { -d } else { d }
            }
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
    bisector_weighted(a, 1.0, b, 1.0)
}

/// The curve where the heights `ka` times the distance to `a` and `kb` times the distance to `b`
/// are equal (slopes `ka` and `kb`, as tangents). Two arcs need the same `k`.
pub fn bisector_weighted(a: Site, ka: f64, b: Site, kb: f64) -> Conic {
    // Write every distance as `l(p) − s·|p − C|` with a linear part and a radial part.
    // Line: l = n·p − c, no radial part. Arc: l = r, radial part |p − C| (sign −1).
    // d_a = d_b  ⇔  (l_a − l_b) = s_a|p−C_a| − s_b|p−C_b|.
    let lin = |s: Site, k: f64| -> ([f64; 3], Option<(P, f64)>) {
        match s {
            Site::Line { n, c } => ([k * n[0], k * n[1], -k * c], None),
            Site::Arc { centre, r, concave } => {
                // The distance is `σ (r − |p − C|)`, σ = −1 for a concave arc.
                let sg = if concave { -1.0 } else { 1.0 };
                ([0.0, 0.0, sg * k * r], Some((centre, sg * k)))
            }
        }
    };
    let (la, ra) = lin(a, ka);
    let (lb, rb) = lin(b, kb);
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
        (Some((c, rho)), None) | (None, Some((c, rho))) => Conic {
            k: add(lin_sq(l), sq(c), -rho * rho),
        },
        // l = |p−Ca| − |p−Cb|  → (l − Da + Db)... square twice:
        // (l + Db)² = Da²  →  l² + 2 l Db + Db² − Da² = 0 → 2 l Db = Da² − Db² − l²
        // → 4 l² Db² = (Da² − Db² − l²)²   (a quartic that reduces to a conic: Da²−Db² is linear)
        (Some((ca, rho)), Some((cb, _))) => {
            // Da² − Db² is linear: m(p) = −2(ca−cb)·p + |ca|² − |cb|².
            let m = [
                -2.0 * (ca[0] - cb[0]),
                -2.0 * (ca[1] - cb[1]),
                ca[0] * ca[0] + ca[1] * ca[1] - cb[0] * cb[0] - cb[1] * cb[1],
            ];
            // 2 l Db = m − l²  with l constant (both arcs: l = ra − rb): l is a number here.
            let lc = l[2] / rho;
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
    /// An arc about `centre` from the angle `start` through `sweep` (radians). Counter-clockwise
    /// (`0 < sweep ≤ 2π`) it is convex, the centre inside the boundary; clockwise (`sweep < 0`) it
    /// is concave, the centre outside it.
    Arc {
        /// Centre (inside the boundary for a convex arc, outside for a concave one).
        centre: P,
        /// Radius.
        r: f64,
        /// Angle of the start point.
        start: f64,
        /// Angle turned: negative for a concave arc.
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
            Edge::Arc {
                centre, r, sweep, ..
            } => Site::Arc {
                centre,
                r,
                concave: sweep < 0.0,
            },
        }
    }

    /// The distance from `p` to the nearest point of the edge.
    pub fn distance_to_point(&self, p: P) -> f64 {
        match *self {
            Edge::Line { a, b } => {
                let d = [b[0] - a[0], b[1] - a[1]];
                let l2 = d[0] * d[0] + d[1] * d[1];
                let u = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0);
                (p[0] - a[0] - u * d[0]).hypot(p[1] - a[1] - u * d[1])
            }
            Edge::Arc { centre, r, .. } => {
                // On the angular range the nearest point is on the ray through `p`; otherwise
                // it is an end.
                let m = (p[0] - centre[0]).hypot(p[1] - centre[1]);
                match self.foot_distance(p) {
                    Some(_) if m >= EPS => (m - r).abs(),
                    _ => {
                        let (f, t) = (self.from(), self.to());
                        (p[0] - f[0])
                            .hypot(p[1] - f[1])
                            .min((p[0] - t[0]).hypot(p[1] - t[1]))
                    }
                }
            }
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
                let concave = sweep < 0.0;
                if m < EPS {
                    // The centre is at the same distance from every point of the arc (and is
                    // never inside the roof of a concave arc).
                    return if concave { None } else { Some(r) };
                }
                let a = (sweep.signum() * (v[1].atan2(v[0]) - start)).rem_euclid(TAU);
                if a > sweep.abs() + 1e-9 && (TAU - a) > 1e-9 {
                    return None;
                }
                Some(if concave { m - r } else { r - m })
            }
        }
    }
}

/// A point of the medial axis: where the roofs of the edges in `edges` meet, at the height `t`
/// (the distance from the boundary times the slope as a tangent; with all slopes 1, the plan
/// distance).
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Plan position.
    pub p: P,
    /// Height of the roof there.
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

impl Medial {
    /// Whether a segment is a straight line: the point halfway between its nodes is as far from
    /// the two edges as the nodes are (a curved ridge bows away from its chord).
    pub fn straight(&self, edges: &[Edge], sg: &Segment) -> bool {
        let (a, b) = (&self.nodes[sg.a], &self.nodes[sg.b]);
        let m = [(a.p[0] + b.p[0]) / 2.0, (a.p[1] + b.p[1]) / 2.0];
        let k = |i: usize| self.ks.get(i).copied().unwrap_or(1.0);
        match (
            edges[sg.edges[0]].foot_distance(m),
            edges[sg.edges[1]].foot_distance(m),
        ) {
            (Some(x), Some(y)) => {
                let (x, y) = (x * k(sg.edges[0]), y * k(sg.edges[1]));
                (x - y).abs() < 1e-7 && (x - (a.t + b.t) / 2.0).abs() < 1e-7
            }
            _ => false,
        }
    }
}

/// The medial axis of a convex boundary.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Medial {
    /// Nodes: the corners of the boundary (at distance 0) and the points inside.
    pub nodes: Vec<Node>,
    /// Segments between nodes.
    pub segments: Vec<Segment>,
    /// The slope of each edge as a tangent (1 when the roof is worked out by distance).
    pub ks: Vec<f64>,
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
fn triple(sites: [Site; 3], ks: [f64; 3]) -> Vec<[f64; 3]> {
    let mut lin: Vec<[f64; 4]> = Vec::new();
    let mut arcs: Vec<(P, f64, f64)> = Vec::new();
    // The slope of the arcs (they must all have the same).
    let mut ka = 1.0;
    for (s, k) in sites.into_iter().zip(ks) {
        match s {
            Site::Line { n, c } => lin.push([n[0], n[1], -1.0 / k, c]),
            Site::Arc { centre, r, concave } => {
                arcs.push((centre, r, if concave { -1.0 } else { 1.0 }));
                ka = k;
            }
        }
    }
    for k in 1..arcs.len() {
        let ((c1, r1, s1), (c2, r2, s2)) = (arcs[0], arcs[k]);
        // (|p−c1|² − (r1−s1 t)²) − (|p−c2|² − (r2−s2 t)²) = 0, s = −1 for a concave arc
        lin.push([
            -2.0 * (c1[0] - c2[0]),
            -2.0 * (c1[1] - c2[1]),
            2.0 * (s1 * r1 - s2 * r2) / ka,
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
    let (c, r, sg) = arcs[0];
    let q =
        |u: [f64; 3]| (u[0] - c[0]).powi(2) + (u[1] - c[1]).powi(2) - (r - sg * u[2] / ka).powi(2);
    let alpha = d[0] * d[0] + d[1] * d[1] - (d[2] / ka) * (d[2] / ka);
    let beta = 2.0
        * ((p0[0] - c[0]) * d[0]
            + (p0[1] - c[1]) * d[1]
            + (r - sg * p0[2] / ka) * sg * (d[2] / ka));
    let gamma = q(p0);
    let mut roots = Vec::new();
    if alpha.abs() < 1e-12 {
        if beta.abs() > 1e-12 {
            roots.push(-gamma / beta);
        }
    } else {
        let mut disc = beta * beta - 4.0 * alpha * gamma;
        // A double root (an arc that meets a line without a corner) is found with less error
        // when a discriminant that is only rounding is taken as zero.
        if disc.abs() <= 1e-12 * (beta * beta + 4.0 * (alpha * gamma).abs()) {
            disc = 0.0;
        }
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
    medial_axis_weighted(edges, &vec![1.0; edges.len()])
}

/// Like [`medial_axis`] for edges with their own slopes `ks` (tangents of the angles): the nodes
/// are where three roofs meet and their `t` is the height. The arcs must all have one slope.
pub fn medial_axis_weighted(edges: &[Edge], ks: &[f64]) -> Result<Medial, String> {
    let n = edges.len();
    if ks.len() != n {
        return Err("one slope for every edge".into());
    }
    let mut arc_k: Option<f64> = None;
    for (e, k) in edges.iter().zip(ks) {
        if matches!(e, Edge::Arc { .. }) {
            if let Some(a) = arc_k {
                if (a - k).abs() > 1e-9 {
                    return Err(
                        "the arcs of a roof boundary must have one slope (proposal 0041)".into(),
                    );
                }
            }
            arc_k = Some(*k);
        }
    }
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
    let any_concave = edges
        .iter()
        .any(|e| matches!(e, Edge::Arc { sweep, .. } if *sweep < 0.0));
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
            add(&mut nodes, centre, r * ks[0]);
        }
    }
    for e in edges {
        add(&mut nodes, e.from(), 0.0);
    }
    for i in 0..n {
        for j in i + 1..n {
            for k in j + 1..n {
                for u in triple([sites[i], sites[j], sites[k]], [ks[i], ks[j], ks[k]]) {
                    let (p, t) = ([u[0], u[1]], u[2]);
                    if t < -EPS {
                        continue;
                    }
                    let ok = [i, j, k].iter().all(|m| {
                        edges[*m]
                            .foot_distance(p)
                            .is_some_and(|d| (d * ks[*m] - t).abs() < 1e-6)
                    });
                    let nearest = edges.iter().enumerate().all(|(m, e)| match e {
                        // The roof of a straight edge is a plane that reaches over the whole
                        // outline; the cone of an arc only over the sector of the arc.
                        // With a concave arc the outline is not convex and a plane does not
                        // reach past its own edge: only the edges that have a foot count.
                        Edge::Line { .. } if !any_concave => {
                            sites[m].distance(p) * ks[m] >= t - 1e-6
                        }
                        Edge::Line { .. } => {
                            e.foot_distance(p).is_none_or(|d| d * ks[m] >= t - 1e-6)
                        }
                        Edge::Arc { .. } => {
                            e.foot_distance(p).is_none_or(|d| d * ks[m] >= t - 1e-6)
                        }
                    });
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
                    .is_some_and(|d| (d * ks[*m] - nd.t).abs() < 1e-6)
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
                    conic: bisector_weighted(sites[i], ks[i], sites[j], ks[j]),
                });
            }
        }
    }
    Ok(Medial {
        nodes,
        segments,
        ks: ks.to_vec(),
    })
}

// ---------------------------------------------------------------------------------------------
// The slopes.
// ---------------------------------------------------------------------------------------------

/// The foot of a point of the edge, as a fraction `u` of the edge, and its inward normal.
fn edge_point(e: &Edge, u: f64) -> (P, P) {
    match *e {
        Edge::Line { a, b } => {
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = d[0].hypot(d[1]);
            ([a[0] + d[0] * u, a[1] + d[1] * u], [-d[1] / l, d[0] / l])
        }
        Edge::Arc {
            centre,
            r,
            start,
            sweep,
        } => {
            let phi = start + sweep * u;
            // Into the roof: towards the centre of a convex arc, away from a concave one.
            let into = if sweep < 0.0 { 1.0 } else { -1.0 };
            (
                [centre[0] + r * phi.cos(), centre[1] + r * phi.sin()],
                [into * phi.cos(), into * phi.sin()],
            )
        }
    }
}

/// How far the inward normal from the point `u` of edge `i` runs before the roof of another edge
/// is as low: the depth of the cell there. `ks` are the slopes (tangents) of the edges.
fn depth(edges: &[Edge], ks: &[f64], i: usize, u: f64) -> f64 {
    let (f, n) = edge_point(&edges[i], u);
    let mut best = f64::INFINITY;
    if let Edge::Arc { r, sweep, .. } = edges[i] {
        // A convex arc ends at its apex; a concave one grows without end.
        if sweep > 0.0 {
            best = r;
        }
    }
    for (j, e) in edges.iter().enumerate() {
        if j == i {
            continue;
        }
        let mut found: Vec<f64> = Vec::new();
        match e.site() {
            Site::Line { n: nj, c } => {
                let den = ks[i] - ks[j] * (nj[0] * n[0] + nj[1] * n[1]);
                if den < 1e-12 {
                    continue;
                }
                found.push(ks[j] * (nj[0] * f[0] + nj[1] * f[1] - c) / den);
            }
            Site::Arc { centre, r, concave } => {
                // |w + t n| = r − σ s t with s = k_i / k_j and σ = −1 for a concave arc.
                let w = [f[0] - centre[0], f[1] - centre[1]];
                let s = ks[i] / ks[j];
                let sg = if concave { -1.0 } else { 1.0 };
                let qa = 1.0 - s * s;
                let qb = 2.0 * (w[0] * n[0] + w[1] * n[1] + sg * r * s);
                let qc = w[0] * w[0] + w[1] * w[1] - r * r;
                if qa.abs() < 1e-12 {
                    if qb.abs() >= 1e-12 {
                        found.push(-qc / qb);
                    }
                } else {
                    let disc = qb * qb - 4.0 * qa * qc;
                    if disc >= 0.0 {
                        let sq = disc.sqrt();
                        found.push((-qb + sq) / (2.0 * qa));
                        found.push((-qb - sq) / (2.0 * qa));
                    }
                }
            }
        }
        for t in found {
            if t < -1e-12 || !t.is_finite() || t >= best {
                continue;
            }
            let p = [f[0] + t * n[0], f[1] + t * n[1]];
            if e.foot_distance(p)
                .is_some_and(|d| (d * ks[j] - t * ks[i]).abs() < 1e-6)
            {
                best = t.max(0.0);
            }
        }
    }
    best
}

/// The position of the foot of `p` on the edge, as a fraction of the edge.
fn foot_fraction(e: &Edge, p: P) -> f64 {
    match *e {
        Edge::Line { a, b } => {
            let d = [b[0] - a[0], b[1] - a[1]];
            ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1])
        }
        Edge::Arc {
            centre,
            start,
            sweep,
            ..
        } => {
            let a = (sweep.signum() * ((p[1] - centre[1]).atan2(p[0] - centre[0]) - start))
                .rem_euclid(TAU);
            if a > sweep.abs() + 1e-9 {
                1.0
            } else {
                a / sweep.abs()
            }
        }
    }
}

const GAUSS: [(f64, f64); 8] = [
    (-0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
    (-0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
];

/// The plan area of the cell of edge `i`, and the integral of the distance `t` over it.
pub fn cell_integrals(edges: &[Edge], medial: &Medial, i: usize) -> (f64, f64) {
    cell_integrals_capped(edges, medial, i, f64::INFINITY)
}

/// Like [`cell_integrals`] for the roof cut off flat where the distance from edge `i` is `cap`
/// (the cut height divided by its slope): the depth of the cell never goes beyond it. The
/// moment is that of the distance from the edge.
pub fn cell_integrals_capped(edges: &[Edge], medial: &Medial, i: usize, cap: f64) -> (f64, f64) {
    let mut cuts = vec![0.0, 1.0];
    for nd in medial.nodes.iter().filter(|n| n.edges.contains(&i)) {
        let u = foot_fraction(&edges[i], nd.p);
        if u > 1e-9 && u < 1.0 - 1e-9 {
            cuts.push(u);
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    if cap.is_finite() {
        // Where the depth of the cell crosses the cap the integrand has a corner.
        let mut extra = Vec::new();
        for w in cuts.windows(2) {
            let n = 64;
            let f = |u: f64| depth(edges, &medial.ks, i, u) - cap;
            for k in 0..n {
                let lo = w[0] + (w[1] - w[0]) * k as f64 / n as f64;
                let hi = w[0] + (w[1] - w[0]) * (k + 1) as f64 / n as f64;
                let (flo, fhi) = (f(lo), f(hi));
                if flo * fhi < 0.0 {
                    let (mut a, mut b) = (lo, hi);
                    for _ in 0..60 {
                        let m = 0.5 * (a + b);
                        if f(m) * flo < 0.0 {
                            b = m;
                        } else {
                            a = m;
                        }
                    }
                    extra.push(0.5 * (a + b));
                }
            }
        }
        cuts.extend(extra);
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    }
    let (mut area, mut moment) = (0.0, 0.0);
    for w in cuts.windows(2) {
        // Split again so that the integrand is smooth enough for 8 points.
        let parts = 8;
        for k in 0..parts {
            let lo = w[0] + (w[1] - w[0]) * k as f64 / parts as f64;
            let hi = w[0] + (w[1] - w[0]) * (k + 1) as f64 / parts as f64;
            for (x, wt) in GAUSS {
                let u = 0.5 * (lo + hi) + 0.5 * (hi - lo) * x;
                let t = depth(edges, &medial.ks, i, u).min(cap);
                let k = 0.5 * (hi - lo) * wt;
                match edges[i] {
                    Edge::Line { a, b } => {
                        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
                        area += k * l * t;
                        moment += k * l * t * t / 2.0;
                    }
                    Edge::Arc { r, sweep, .. } => {
                        // The ring between radius r and r − t (convex) or r + t (concave).
                        let g = if sweep < 0.0 { 1.0 } else { -1.0 };
                        area += k * sweep.abs() * (r * t + g * t * t / 2.0);
                        moment += k * sweep.abs() * (r * t * t / 2.0 + g * t * t * t / 3.0);
                    }
                }
            }
        }
    }
    (area, moment)
}

fn num(x: f64) -> crate::value::Value {
    crate::value::Value::Number(x)
}

fn pt3(p: P, z: f64) -> crate::value::Value {
    crate::value::Value::List(vec![num(p[0]), num(p[1]), num(z)])
}

fn read_edges(v: &crate::value::Value) -> Result<Vec<Edge>, String> {
    use crate::curve::{Curve, Piece};
    let curve = Curve::from_value(v, true)?;
    if !curve.closed {
        return Err("the boundary of a roof must be closed".into());
    }
    let mut pieces = curve.pieces.clone();
    // Counter-clockwise: reverse a clockwise outline.
    let poly: Vec<P> = pieces
        .iter()
        .flat_map(|p| p.tessellate(0.01))
        .map(|p| [p[0], p[1]])
        .collect();
    let a2: f64 = (0..poly.len())
        .map(|i| {
            let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
            p[0] * q[1] - q[0] * p[1]
        })
        .sum();
    let reversed = a2 < 0.0;
    if reversed {
        pieces.reverse();
    }
    let mut edges = Vec::new();
    for piece in &pieces {
        match piece {
            Piece::Line { a, b } => {
                let (a, b) = if reversed { (*b, *a) } else { (*a, *b) };
                edges.push(Edge::Line {
                    a: [a[0], a[1]],
                    b: [b[0], b[1]],
                });
            }
            Piece::Arc(arc) => {
                let n = arc.normal();
                if n[0].abs() > 1e-9 || n[1].abs() > 1e-9 {
                    return Err("an arc of a roof boundary must lie in plan".into());
                }
                let ang0 = arc.e1[1].atan2(arc.e1[0]);
                let signed = if n[2] > 0.0 { arc.sweep } else { -arc.sweep };
                let (start, signed) = if reversed {
                    (ang0 + signed, -signed)
                } else {
                    (ang0, signed)
                };
                edges.push(Edge::Arc {
                    centre: [arc.c[0], arc.c[1]],
                    r: arc.r,
                    start,
                    sweep: signed,
                });
            }
            Piece::Spline(_) => {
                return Err("a spline edge is not supported for roofs; use lines and arcs".into());
            }
        }
    }
    // Convex: every corner turns left, and the outline turns once.
    let tangent = |e: &Edge, end: bool| -> P {
        match *e {
            Edge::Line { a, b } => {
                let d = [b[0] - a[0], b[1] - a[1]];
                let l = d[0].hypot(d[1]);
                [d[0] / l, d[1] / l]
            }
            Edge::Arc { start, sweep, .. } => {
                let phi = if end { start + sweep } else { start };
                [-sweep.signum() * phi.sin(), sweep.signum() * phi.cos()]
            }
        }
    };
    let mut turn = 0.0;
    for (i, e) in edges.iter().enumerate() {
        if let Edge::Arc { sweep, .. } = e {
            turn += sweep;
        }
        let (t0, t1) = (
            tangent(e, true),
            tangent(&edges[(i + 1) % edges.len()], false),
        );
        let (c, d) = (t0[0] * t1[1] - t0[1] * t1[0], t0[0] * t1[0] + t0[1] * t1[1]);
        if c < -1e-9 {
            return Err("a corner of the boundary turns the wrong way: corners must turn left (only arcs may curve the other way) for now (proposal 0041)".into());
        }
        if c.abs() <= 1e-9 && d < 0.0 {
            return Err("two edges of the boundary double back on each other (a turn of 180 degrees); the roof has no ridge there".into());
        }
        turn += c.atan2(d);
    }
    if (turn - TAU).abs() > 1e-6 {
        return Err("the boundary must be a simple outline that turns once".into());
    }
    // The circle of a concave arc must stay clear of the rest of the boundary: the part of the
    // building the circle cuts off would overlap it.
    for (i, e) in edges.iter().enumerate() {
        if let Edge::Arc {
            centre, r, sweep, ..
        } = *e
        {
            if sweep < 0.0 {
                for (j, o) in edges.iter().enumerate() {
                    if j != i && o.distance_to_point(centre) < r - 1e-6 {
                        return Err(format!(
                            "the circle of the concave arc (edge {}) reaches edge {}; the arc must stay clear of the rest of the boundary",
                            i + 1,
                            j + 1
                        ));
                    }
                }
            }
        }
    }
    Ok(edges)
}

/// The unit tangent of an edge at its start or its end.
fn end_tangent(e: &Edge, end: bool) -> P {
    match *e {
        Edge::Line { a, b } => {
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = d[0].hypot(d[1]);
            [d[0] / l, d[1] / l]
        }
        Edge::Arc { start, sweep, .. } => {
            let phi = if end { start + sweep } else { start };
            [-sweep.signum() * phi.sin(), sweep.signum() * phi.cos()]
        }
    }
}

/// The plan area of the outline.
fn outline_area(edges: &[Edge]) -> f64 {
    edges
        .iter()
        .map(|e| match *e {
            Edge::Line { a, b } => (a[0] * b[1] - b[0] * a[1]) / 2.0,
            Edge::Arc {
                centre,
                r,
                start,
                sweep,
            } => {
                let end = start + sweep;
                0.5 * (r * r * sweep
                    + r * (centre[0] * (end.sin() - start.sin())
                        - centre[1] * (end.cos() - start.cos())))
            }
        })
        .sum()
}

/// The conic arc between the points `a` and `b` of `conic`, as a rational quadratic Bézier: the
/// control point (where the tangents at the ends meet) and its weight.
fn conic_arc(conic: &Conic, a: P, b: P) -> Result<(P, f64), String> {
    let [ka, kb, kc, kd, ke, _] = conic.k;
    let grad = |p: P| {
        [
            2.0 * ka * p[0] + kb * p[1] + kd,
            kb * p[0] + 2.0 * kc * p[1] + ke,
        ]
    };
    let (ga, gb) = (grad(a), grad(b));
    let (ta, tb) = ([-ga[1], ga[0]], [-gb[1], gb[0]]);
    let den = ta[0] * tb[1] - ta[1] * tb[0];
    let scale = (ta[0].hypot(ta[1]) * tb[0].hypot(tb[1])).max(1e-300);
    if den.abs() < 1e-9 * scale {
        return Err("a ridge could not be written as an exact curve (parallel tangents)".into());
    }
    // a + s ta = b + u tb
    let s = ((b[0] - a[0]) * tb[1] - (b[1] - a[1]) * tb[0]) / den;
    let p1 = [a[0] + s * ta[0], a[1] + s * ta[1]];
    // The point of the arc on the line from the middle of the chord to the control point.
    let m0 = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let d = [p1[0] - m0[0], p1[1] - m0[1]];
    let [k0, k1, k2, k3, k4, k5] = conic.k;
    // f(m0 + u d) = alpha u^2 + beta u + gamma
    let alpha = k0 * d[0] * d[0] + k1 * d[0] * d[1] + k2 * d[1] * d[1];
    let beta = 2.0 * k0 * m0[0] * d[0]
        + k1 * (m0[0] * d[1] + m0[1] * d[0])
        + 2.0 * k2 * m0[1] * d[1]
        + k3 * d[0]
        + k4 * d[1];
    let gamma = conic.eval(m0);
    let _ = k5;
    let mut roots = Vec::new();
    if alpha.abs() < 1e-14 {
        if beta.abs() > 1e-14 {
            roots.push(-gamma / beta);
        }
    } else {
        let disc = beta * beta - 4.0 * alpha * gamma;
        if disc >= 0.0 {
            let sq = disc.sqrt();
            roots.push((-beta + sq) / (2.0 * alpha));
            roots.push((-beta - sq) / (2.0 * alpha));
        }
    }
    let u = roots
        .into_iter()
        .filter(|u| *u > 1e-9 && *u < 1.0 - 1e-9)
        .fold(None::<f64>, |best, u| match best {
            Some(b) if b <= u => Some(b),
            _ => Some(u),
        })
        .ok_or("a ridge could not be written as an exact curve (no point between its ends)")?;
    let w = u / (1.0 - u);
    // Check a second point of the curve.
    let at = |t: f64| -> P {
        let (b0, b1, b2) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * w, t * t);
        let den = b0 + b1 + b2;
        [
            (b0 * a[0] + b1 * p1[0] + b2 * b[0]) / den,
            (b0 * a[1] + b1 * p1[1] + b2 * b[1]) / den,
        ]
    };
    let size = (a[0] - b[0]).hypot(a[1] - b[1]).max(1e-9);
    let norm = (ga[0].hypot(ga[1]) + gb[0].hypot(gb[1])) / 2.0;
    for t in [0.25, 0.75] {
        if conic.eval(at(t)).abs() > 1e-6 * norm * size.max(1.0) {
            return Err("a ridge could not be written as an exact curve (it is not a conic arc between its ends)".into());
        }
    }
    Ok((p1, w))
}

/// The plan outline of the cell of edge `i` as a closed curve value of lines, arcs and rational
/// quadratic splines (the conic ridges), counter-clockwise: the eaves edge, then the ridges and
/// hips back to its start.
fn cell_outline(edges: &[Edge], medial: &Medial, i: usize) -> Result<crate::value::Value, String> {
    use crate::value::Value;
    use std::collections::BTreeMap;
    let pt = |p: P| Value::List(vec![num(p[0]), num(p[1])]);
    let near = |a: P, b: P| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6;
    let e = &edges[i];
    let (from, to) = (e.from(), e.to());
    let node_at = |p: P| {
        medial
            .nodes
            .iter()
            .position(|n| n.t.abs() < 1e-6 && near(n.p, p))
    };
    let mut segments: Vec<Value> = Vec::new();
    let mut one = |k: &str, body: BTreeMap<String, Value>| {
        let mut m = BTreeMap::new();
        m.insert(k.to_string(), Value::Context(body));
        segments.push(Value::Context(m));
    };
    // The eaves edge.
    match *e {
        Edge::Line { b, .. } => {
            let mut c = BTreeMap::new();
            c.insert("to".to_string(), pt(b));
            one("line", c);
        }
        Edge::Arc { sweep, .. } if sweep.abs() > std::f64::consts::PI + 1e-9 => {
            // More than a half turn: two arcs, so that each has a well-defined middle.
            let (mid, _) = edge_point(e, 0.5);
            let (q1, _) = edge_point(e, 0.25);
            let (q3, _) = edge_point(e, 0.75);
            for (th, t) in [(q1, mid), (q3, to)] {
                let mut c = BTreeMap::new();
                c.insert("through".to_string(), pt(th));
                c.insert("to".to_string(), pt(t));
                one("arc", c);
            }
        }
        Edge::Arc { .. } => {
            let (mid, _) = edge_point(e, 0.5);
            let mut c = BTreeMap::new();
            c.insert("through".to_string(), pt(mid));
            c.insert("to".to_string(), pt(to));
            one("arc", c);
        }
    }
    let (Some(start), Some(goal)) = (node_at(to), node_at(from)) else {
        return Err("a cell has no corner on the boundary".into());
    };
    let mine: Vec<usize> = (0..medial.segments.len())
        .filter(|k| medial.segments[*k].edges.contains(&i))
        .collect();
    let mut used = vec![false; mine.len()];
    let mut cur = start;
    let single = near(from, to);
    let mut guard = 0;
    while cur != goal || (single && guard == 0) {
        guard += 1;
        if guard > 4 * medial.nodes.len() + 8 {
            return Err("the outline of a cell does not close".into());
        }
        let next = mine.iter().enumerate().find(|(m, k)| {
            !used[*m] && (medial.segments[**k].a == cur || medial.segments[**k].b == cur)
        });
        let Some((m, k)) = next else {
            if single {
                break;
            }
            return Err("the outline of a cell does not close".into());
        };
        used[m] = true;
        let sg = &medial.segments[*k];
        let other = if sg.a == cur { sg.b } else { sg.a };
        let (pa, pb) = (medial.nodes[cur].p, medial.nodes[other].p);
        if medial.straight(edges, sg) {
            let mut c = BTreeMap::new();
            c.insert("to".to_string(), pt(pb));
            one("line", c);
        } else {
            let (p1, w) = conic_arc(&sg.conic, pa, pb)?;
            let mut c = BTreeMap::new();
            c.insert("controls".to_string(), Value::List(vec![pt(p1)]));
            c.insert("weights".to_string(), Value::List(vec![num(w)]));
            c.insert("degree".to_string(), num(2.0));
            c.insert("to".to_string(), pt(pb));
            one("spline", c);
        }
        cur = other;
    }
    let mut m = BTreeMap::new();
    m.insert("start".to_string(), pt(from));
    m.insert("closed".to_string(), Value::Bool(true));
    m.insert("segments".to_string(), Value::List(segments));
    Ok(Value::Context(m))
}

/// `roof_planes` for a boundary that is a curve of lines and arcs.
pub fn call(args: &[crate::value::Value]) -> Result<crate::value::Value, String> {
    use crate::value::Value;
    use std::collections::BTreeMap;
    let edges = read_edges(&args[0])?;
    let angles: Vec<f64> = match args.get(1) {
        Some(Value::Number(a)) => vec![*a; edges.len()],
        Some(Value::List(l)) => l
            .iter()
            .map(Value::as_number)
            .collect::<Option<_>>()
            .ok_or("the slopes must be numbers")?,
        _ => return Err("the slopes must be an angle or a list of angles".into()),
    };
    if angles.len() != edges.len() {
        return Err(format!(
            "the boundary has {} edges but {} slopes were given",
            edges.len(),
            angles.len()
        ));
    }
    if angles.iter().any(|a| !(*a > 0.0 && *a < 90.0)) {
        return Err(
            "the slope angle must be above 0 and below 90 degrees for a roof over arcs".into(),
        );
    }
    let cut_height = match args.get(2) {
        None | Some(Value::Null) => None,
        Some(Value::Context(o)) => match o.get("cut_height") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let h = v.as_number().ok_or("cut_height must be a number")?;
                if h <= 0.0 {
                    return Err("cut_height must be above the eaves (above 0)".into());
                }
                Some(h)
            }
        },
        Some(_) => return Err("the options must be a context such as {cut_height: 1}".into()),
    };
    // Along a smooth stretch (an arc and the edge it meets without a corner) the slope cannot
    // change: the roof would tear. Slopes may differ only at corners.
    for i in 0..edges.len() {
        let j = (i + 1) % edges.len();
        if edges.len() > 1
            && (matches!(edges[i], Edge::Arc { .. }) || matches!(edges[j], Edge::Arc { .. }))
            && (angles[i] - angles[j]).abs() > 1e-9
        {
            let (t0, t1) = (end_tangent(&edges[i], true), end_tangent(&edges[j], false));
            if (t0[0] * t1[1] - t0[1] * t1[0]).abs() < 1e-6 && t0[0] * t1[0] + t0[1] * t1[1] > 0.0 {
                return Err(format!(
                    "edges {} and {} meet without a corner, so they need the same slope (a rounded corner has the slope of both sides); slopes may differ at corners (proposal 0041)",
                    i + 1,
                    j + 1
                ));
            }
        }
    }
    let ks: Vec<f64> = angles.iter().map(|a| a.to_radians().tan()).collect();
    // The height at which the roof is cut off (infinite when it is not), and for each edge the
    // distance from it at which that is.
    let cap = cut_height.unwrap_or(f64::INFINITY);
    let medial = medial_axis_weighted(&edges, &ks)?;
    let z = |nd: &Node| nd.t;
    // The cells must fill the outline. They do not when the slopes of two neighbouring edges
    // differ so much that the ridge between them leaves the strip of an edge.
    let plan: f64 = (0..edges.len())
        .map(|i| cell_integrals(&edges, &medial, i).0)
        .sum();
    let whole = outline_area(&edges);
    if (plan - whole).abs() > 1e-6 * whole.max(1.0) {
        return Err(
            "these slopes do not give a roof this version can work out: the ridge between two edges leaves the strip over one of them; make the slopes of neighbouring edges closer (proposal 0041)"
                .into(),
        );
    }
    let mut slopes = Vec::new();
    for (i, e) in edges.iter().enumerate() {
        let (angle, tan) = (angles[i], ks[i]);
        let cos = angle.to_radians().cos();
        let (area, moment) = cell_integrals_capped(&edges, &medial, i, cap / tan);
        let mut c = BTreeMap::new();
        c.insert("edge".to_string(), num((i + 1) as f64));
        c.insert("piece".to_string(), num(1.0));
        match e {
            Edge::Line { .. } => {
                c.insert("surface".to_string(), Value::String("plane".into()));
                let (_, n) = edge_point(e, 0.0);
                let nz = angle.to_radians().cos();
                let nh = angle.to_radians().sin();
                c.insert(
                    "normal".to_string(),
                    Value::List(vec![num(-n[0] * nh), num(-n[1] * nh), num(nz)]),
                );
            }
            Edge::Arc { centre, r, .. } => {
                c.insert("surface".to_string(), Value::String("cone".into()));
                c.insert(
                    "centre".to_string(),
                    Value::List(vec![num(centre[0]), num(centre[1])]),
                );
                c.insert("radius".to_string(), num(*r));
                let concave = matches!(e, Edge::Arc { sweep, .. } if *sweep < 0.0);
                // The apex of a concave cone is below the eaves.
                c.insert(
                    "apex_height".to_string(),
                    num(if concave { -r * tan } else { r * tan }),
                );
                c.insert("concave".to_string(), Value::Bool(concave));
                if let Edge::Arc { start, sweep, .. } = e {
                    c.insert("start_angle".to_string(), num(start.to_degrees()));
                    c.insert("sweep".to_string(), num(sweep.to_degrees()));
                }
            }
        }
        // A cell whose outline is straight apart from its eave edge can be built from planes and
        // sectors of cones; one with a curved ridge needs the conic.
        let straight = medial
            .segments
            .iter()
            .filter(|sg| sg.edges.contains(&i))
            .all(|sg| medial.straight(&edges, sg));
        c.insert("straight".to_string(), Value::Bool(straight));
        // The plan outline as an exact curve, for a recipe that builds the cell. Not worked out
        // where it cannot be written (then `outline` is null).
        c.insert(
            "outline".to_string(),
            cell_outline(&edges, &medial, i).unwrap_or(Value::Null),
        );
        c.insert("angle".to_string(), num(angle));
        c.insert("plan_area".to_string(), num(area));
        c.insert("area".to_string(), num(area / cos));
        c.insert("volume".to_string(), num(moment * tan));
        let mut vs: Vec<&Node> = medial
            .nodes
            .iter()
            .filter(|n| n.edges.contains(&i))
            .collect();
        let m = [
            vs.iter().map(|n| n.p[0]).sum::<f64>() / vs.len() as f64,
            vs.iter().map(|n| n.p[1]).sum::<f64>() / vs.len() as f64,
        ];
        vs.sort_by(|a, b| {
            (a.p[1] - m[1])
                .atan2(a.p[0] - m[0])
                .total_cmp(&(b.p[1] - m[1]).atan2(b.p[0] - m[0]))
        });
        c.insert(
            "vertices".to_string(),
            Value::List(vs.iter().map(|n| pt3(n.p, z(n))).collect()),
        );
        slopes.push(Value::Context(c));
    }
    let mut ridges = Vec::new();
    let mut hips = Vec::new();
    for sg in &medial.segments {
        let (a, b) = (&medial.nodes[sg.a], &medial.nodes[sg.b]);
        if a.t.min(b.t) >= cap - 1e-9 && (a.t - b.t).abs() > 1e-9 {
            continue;
        }
        if a.t >= cap - 1e-9 && b.t >= cap - 1e-9 {
            continue;
        }
        let mut c = BTreeMap::new();
        let both_lines = sg
            .edges
            .iter()
            .all(|e| matches!(edges[*e], Edge::Line { .. }));
        // A straight hip that the cut crosses ends where it crosses; a curved one is given whole
        // and marked `clipped`.
        let (mut sa, mut sb) = ((a.p, a.t), (b.p, b.t));
        let crossed = a.t.min(b.t) < cap && a.t.max(b.t) > cap + 1e-9;
        if crossed {
            if both_lines {
                let k = (cap - a.t) / (b.t - a.t);
                let q = [
                    a.p[0] + k * (b.p[0] - a.p[0]),
                    a.p[1] + k * (b.p[1] - a.p[1]),
                ];
                if b.t > a.t {
                    sb = (q, cap);
                } else {
                    sa = (q, cap);
                }
            } else {
                c.insert("clipped".to_string(), Value::Bool(true));
            }
        }
        c.insert("start".to_string(), pt3(sa.0, sa.1));
        c.insert("end".to_string(), pt3(sb.0, sb.1));
        c.insert(
            "edges".to_string(),
            Value::List(vec![
                num((sg.edges[0] + 1) as f64),
                num((sg.edges[1] + 1) as f64),
            ]),
        );
        c.insert(
            "conic".to_string(),
            Value::List(sg.conic.k.iter().map(|x| num(*x)).collect()),
        );
        if both_lines {
            let d = [sb.0[0] - sa.0[0], sb.0[1] - sa.0[1], sb.1 - sa.1];
            c.insert(
                "length".to_string(),
                num((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()),
            );
        }
        if (sa.1 - sb.1).abs() < 1e-9 {
            ridges.push(Value::Context(c));
        } else {
            hips.push(Value::Context(c));
        }
    }
    let mut m = BTreeMap::new();
    m.insert("slopes".to_string(), Value::List(slopes));
    m.insert("ridges".to_string(), Value::List(ridges));
    m.insert("hips".to_string(), Value::List(hips));
    m.insert("valleys".to_string(), Value::List(vec![]));
    m.insert("gables".to_string(), Value::List(vec![]));
    m.insert("unused_edges".to_string(), Value::List(vec![]));
    // The flat top left by `cut_height`: what the slopes do not cover.
    let top = match cut_height {
        Some(h) if cap < medial.nodes.iter().map(|n| n.t).fold(0.0, f64::max) - 1e-9 => {
            let whole: f64 = (0..edges.len())
                .map(|i| cell_integrals(&edges, &medial, i).0)
                .sum();
            let covered: f64 = (0..edges.len())
                .map(|i| cell_integrals_capped(&edges, &medial, i, cap / ks[i]).0)
                .sum();
            let mut t = BTreeMap::new();
            t.insert("z".to_string(), num(h));
            t.insert("area".to_string(), num(whole - covered));
            Value::Context(t)
        }
        _ => Value::Null,
    };
    m.insert(
        "tops".to_string(),
        Value::List(if top == Value::Null {
            vec![]
        } else {
            vec![top.clone()]
        }),
    );
    m.insert("top".to_string(), top);
    m.insert(
        "nodes".to_string(),
        Value::List(medial.nodes.iter().map(|n| pt3(n.p, z(n))).collect()),
    );
    Ok(Value::Context(m))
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
            concave: false,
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
            concave: false,
        };
        let b = Site::Arc {
            centre: [6.0, 0.0],
            r: 4.0,
            concave: false,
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

    /// The volume under the roof of the cells, and by a fine grid of the lowest roof.
    fn volumes(edges: &[Edge], ks: &[f64], x: [f64; 2], y: [f64; 2]) -> (f64, f64) {
        let m = medial_axis_weighted(edges, ks).unwrap();
        let cells: f64 = (0..edges.len())
            .map(|i| ks[i] * cell_integrals(edges, &m, i).1)
            .sum();
        let sites: Vec<Site> = edges.iter().map(Edge::site).collect();
        let (nx, ny) = (800, 480);
        let (dx, dy) = ((x[1] - x[0]) / nx as f64, (y[1] - y[0]) / ny as f64);
        let mut grid = 0.0;
        for a in 0..nx {
            for b in 0..ny {
                let p = [x[0] + (a as f64 + 0.5) * dx, y[0] + (b as f64 + 0.5) * dy];
                let mut h = f64::INFINITY;
                let mut inside = true;
                for (j, e) in edges.iter().enumerate() {
                    let d = sites[j].distance(p);
                    if matches!(e, Edge::Line { .. }) {
                        if d < 0.0 {
                            inside = false;
                        }
                        h = h.min(ks[j] * d);
                    } else if let Some(f) = e.foot_distance(p) {
                        h = h.min(ks[j] * f);
                    }
                }
                if inside && h.is_finite() {
                    grid += h.max(0.0) * dx * dy;
                }
            }
        }
        (cells, grid)
    }

    #[test]
    fn a_rectangle_with_two_slopes_matches_the_lowest_roof() {
        let e = [
            line([0.0, 0.0], [10.0, 0.0]),
            line([10.0, 0.0], [10.0, 6.0]),
            line([10.0, 6.0], [0.0, 6.0]),
            line([0.0, 6.0], [0.0, 0.0]),
        ];
        let ks = [30f64.to_radians().tan(), 1.0, 30f64.to_radians().tan(), 1.0];
        let (cells, grid) = volumes(&e, &ks, [0.0, 10.0], [0.0, 6.0]);
        assert!((cells - grid).abs() < 1e-3 * grid, "{cells} {grid}");
    }

    #[test]
    fn a_half_disc_over_a_steeper_base_matches_the_lowest_roof() {
        // Base 6 m at 45°, half circle of radius 3 at 30°; they meet in corners.
        let e = [
            line([-3.0, 0.0], [3.0, 0.0]),
            Edge::Arc {
                centre: [0.0, 0.0],
                r: 3.0,
                start: 0.0,
                sweep: std::f64::consts::PI,
            },
        ];
        let ks = [1.0, 30f64.to_radians().tan()];
        let (cells, grid) = volumes(&e, &ks, [-3.0, 3.0], [0.0, 3.0]);
        assert!((cells - grid).abs() < 3e-3 * grid, "{cells} {grid}");
    }

    #[test]
    fn a_round_end_and_a_steeper_straight_end_match_the_lowest_roof() {
        // 8 m long, 4 m wide: a half round end of radius 2 at 30° with the long sides, and a
        // straight end at 45°.
        let e = [
            line([0.0, 0.0], [6.0, 0.0]),
            Edge::Arc {
                centre: [6.0, 2.0],
                r: 2.0,
                start: (-90.0f64).to_radians(),
                sweep: std::f64::consts::PI,
            },
            line([6.0, 4.0], [0.0, 4.0]),
            line([0.0, 4.0], [0.0, 0.0]),
        ];
        let k30 = 30f64.to_radians().tan();
        let ks = [k30, k30, k30, 1.0];
        let (cells, grid) = volumes(&e, &ks, [0.0, 8.0], [0.0, 4.0]);
        assert!((cells - grid).abs() < 3e-3 * grid, "{cells} {grid}");
    }

    /// A 10 x 6 rectangle whose right end is a concave arc: radius 5 about (14, 3), so the end
    /// bulges into the building by 1 m.
    fn concave_end() -> Vec<Edge> {
        let a = (3.0f64).atan2(-4.0) + TAU; // the start, at (10, 0)
        let sweep = -2.0 * (3.0f64 / 4.0).atan();
        vec![
            line([0.0, 0.0], [10.0, 0.0]),
            Edge::Arc {
                centre: [14.0, 3.0],
                r: 5.0,
                start: (-3.0f64).atan2(-4.0) + TAU - 0.0 * a,
                sweep,
            },
            line([10.0, 6.0], [0.0, 6.0]),
            line([0.0, 6.0], [0.0, 0.0]),
        ]
    }

    #[test]
    fn a_concave_arc_gives_a_cone_that_rises_away_from_its_centre() {
        let e = concave_end();
        for (i, w) in e.iter().enumerate() {
            let n = e.len();
            let (a, b) = (w.to(), e[(i + 1) % n].from());
            assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-9, "edge {i}");
        }
        let m = medial_axis(&e).unwrap();
        // The cells fill the outline: 60 m² less the segment of the circle cut off at x = 10.
        let seg = 25.0 * (2.0 * (3.0f64 / 4.0).atan()) / 2.0 - 0.5 * 6.0 * 4.0;
        let whole = 60.0 + seg - 0.0;
        let plan: f64 = (0..e.len()).map(|i| cell_integrals(&e, &m, i).0).sum();
        assert!(
            (outline_area(&e) - (60.0 - seg)).abs() < 1e-9,
            "{}",
            outline_area(&e)
        );
        let _ = whole;
        assert!(
            (plan - outline_area(&e)).abs() < 1e-6,
            "{plan} {}",
            outline_area(&e)
        );
        // A point of the cone cell, at (8, 3): 1 m from the arc, so the roof is 1 m high at 45 deg.
        let d = e[1].foot_distance([8.0, 3.0]).unwrap();
        assert!((d - 1.0).abs() < 1e-9, "{d}");
    }

    /// Points along the boundary, about 1 cm apart.
    fn boundary_points(e: &[Edge]) -> Vec<P> {
        let mut out = Vec::new();
        for w in e {
            let len = match *w {
                Edge::Line { a, b } => (b[0] - a[0]).hypot(b[1] - a[1]),
                Edge::Arc { r, sweep, .. } => r * sweep.abs(),
            };
            let n = (len / 0.01).ceil().max(2.0) as usize;
            for k in 0..n {
                out.push(edge_point(w, k as f64 / n as f64).0);
            }
        }
        out
    }

    /// The volume under the roof by brute force: the slope times the distance to the nearest
    /// point of the boundary, summed over a grid. Right where every corner turns left and the
    /// arcs are smooth (the medial axis is the roof then).
    fn brute_volume(e: &[Edge], k: f64) -> f64 {
        let pts = boundary_points(e);
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in &pts {
            for i in 0..2 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        let h = 0.05;
        let inside = |q: P| {
            let mut c = false;
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                if (a[1] > q[1]) != (b[1] > q[1])
                    && q[0] < a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
                {
                    c = !c;
                }
            }
            c
        };
        let (mut v, mut y) = (0.0, lo[1] + h / 2.0);
        while y < hi[1] {
            let mut x = lo[0] + h / 2.0;
            while x < hi[0] {
                let q = [x, y];
                if inside(q) {
                    let d = pts
                        .iter()
                        .map(|p| (p[0] - x).hypot(p[1] - y))
                        .fold(f64::MAX, f64::min);
                    v += d * k * h * h;
                }
                x += h;
            }
            y += h;
        }
        v
    }

    fn roof_volume(e: &[Edge], k: f64) -> f64 {
        let m = medial_axis(e).unwrap();
        (0..e.len()).map(|i| cell_integrals(e, &m, i).1 * k).sum()
    }

    /// A semicircular bite of radius 1.5 in the bottom of a 12 x 6 rectangle: both corners turn
    /// left, the arc turns the other way.
    fn bite() -> Vec<Edge> {
        vec![
            line([0.0, 0.0], [4.5, 0.0]),
            Edge::Arc {
                centre: [6.0, 0.0],
                r: 1.5,
                start: std::f64::consts::PI,
                sweep: -std::f64::consts::PI,
            },
            line([7.5, 0.0], [12.0, 0.0]),
            line([12.0, 0.0], [12.0, 6.0]),
            line([12.0, 6.0], [0.0, 6.0]),
            line([0.0, 6.0], [0.0, 0.0]),
        ]
    }

    /// An L shape whose inner corner is rounded by a concave arc of radius 1 that meets both
    /// sides without a corner.
    fn rounded_l() -> Vec<Edge> {
        // Outline: (0,0) (8,0) (8,4) (4,4) [arc] (4,... ) — inner corner at (5,4)/(4,5), centre (5,5).
        vec![
            line([0.0, 0.0], [8.0, 0.0]),
            line([8.0, 0.0], [8.0, 4.0]),
            line([8.0, 4.0], [5.0, 4.0]),
            Edge::Arc {
                centre: [5.0, 5.0],
                r: 1.0,
                start: -std::f64::consts::FRAC_PI_2,
                sweep: -std::f64::consts::FRAC_PI_2,
            },
            line([4.0, 5.0], [4.0, 8.0]),
            line([4.0, 8.0], [0.0, 8.0]),
            line([0.0, 8.0], [0.0, 0.0]),
        ]
    }

    #[test]
    fn the_roof_over_a_bite_is_the_distance_to_the_boundary() {
        let e = bite();
        let m = medial_axis(&e).unwrap();
        let plan: f64 = (0..e.len()).map(|i| cell_integrals(&e, &m, i).0).sum();
        assert!(
            (plan - outline_area(&e)).abs() < 1e-6,
            "{plan} {}",
            outline_area(&e)
        );
        let (a, b) = (roof_volume(&e, 1.0), brute_volume(&e, 1.0));
        assert!((a - b).abs() < 0.01 * b, "exact {a}, brute {b}");
    }

    #[test]
    fn the_roof_over_a_rounded_inner_corner_is_the_distance_to_the_boundary() {
        let e = rounded_l();
        let m = medial_axis(&e).unwrap();
        let plan: f64 = (0..e.len()).map(|i| cell_integrals(&e, &m, i).0).sum();
        assert!(
            (plan - outline_area(&e)).abs() < 1e-6,
            "{plan} {}",
            outline_area(&e)
        );
        let (a, b) = (roof_volume(&e, 1.0), brute_volume(&e, 1.0));
        assert!((a - b).abs() < 0.01 * b, "exact {a}, brute {b}");
    }

    #[test]
    fn the_roof_over_a_concave_end_is_the_distance_to_the_boundary() {
        let e = concave_end();
        let (a, b) = (roof_volume(&e, 1.0), brute_volume(&e, 1.0));
        assert!((a - b).abs() < 0.01 * b, "exact {a}, brute {b}");
    }
}
