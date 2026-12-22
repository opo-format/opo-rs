//! `roof_planes(boundary, slopes, options)` (proposal 0034): the weighted straight skeleton of a
//! simple polygon, read as the slopes of a hip roof.
//!
//! Every edge of the boundary moves inwards, square to itself, at the speed that gives its slope
//! angle: a plan distance of `d` from the edge is reached at the height `d · tan(angle)`, so an
//! edge of angle θ moves `1 / tan θ` metres in plan for every metre of height; a gable edge (90°)
//! does not move. The height of a point of the roof is the time the moving edges reach it. The
//! corners of the moving polygon travel along the hips and valleys; where two corners meet, or a
//! corner of the polygon that turns inwards (a reflex corner) reaches another edge, the moving
//! polygon changes or splits (an *event*). The planar graph of the corners' paths and the
//! boundary is then cut into one cell for each edge: its slope.

use std::collections::BTreeMap;

use crate::value::Value;

type P = [f64; 2];

/// One slope of the roof.
#[derive(Debug, Clone, PartialEq)]
pub struct Slope {
    /// The edge of the boundary, counted from 0.
    pub edge: usize,
    /// The plan outline, counter-clockwise.
    pub pts: Vec<P>,
    /// The height of each corner above the eaves.
    pub hz: Vec<f64>,
    /// The area on the slope.
    pub area: f64,
    /// The unit normal, pointing up.
    pub normal: [f64; 3],
}

/// A ridge, hip or valley.
#[derive(Debug, Clone, PartialEq)]
pub struct Line3 {
    /// Start.
    pub a: [f64; 3],
    /// End.
    pub b: [f64; 3],
    /// The two edges whose slopes meet along it.
    pub edges: [usize; 2],
}

/// The top of the roof, cut off flat, or the wall of a gable edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    /// The edge (for a gable; 0 for a top).
    pub edge: usize,
    /// Plan points.
    pub pts: Vec<P>,
    /// The height of each point.
    pub hz: Vec<f64>,
}

/// The result of [`roof_planes`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Roof {
    /// The slopes.
    pub slopes: Vec<Slope>,
    /// Horizontal lines where two slopes meet in a convex edge.
    pub ridges: Vec<Line3>,
    /// Rising lines where two slopes meet in a convex edge.
    pub hips: Vec<Line3>,
    /// Lines where two slopes meet in a concave edge.
    pub valleys: Vec<Line3>,
    /// The walls of the gable edges: the points of the edge where the roof meets it.
    pub gables: Vec<Outline>,
    /// The edges that have a slope but none in the roof.
    pub unused: Vec<usize>,
    /// The flat tops left by `cut_height`.
    pub tops: Vec<Outline>,
}

struct Line {
    n: P,
    c: f64,
    v: f64,
}

struct Vtx {
    p0: P,
    t0: f64,
    u: P,
    prev: usize,
    next: usize,
    e_in: usize,
    e_out: usize,
    node: usize,
    alive: bool,
    reflex: bool,
    anti: bool,
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}

/// The polygon is simple: no two edges cross or touch except neighbours at their shared corner.
fn is_simple(p: &[P], eps: f64) -> bool {
    let n = p.len();
    let seg = |i: usize| (p[i], p[(i + 1) % n]);
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = seg(i);
            let (c, d) = seg(j);
            let neighbours = j == i + 1 || (i == 0 && j == n - 1);
            if neighbours {
                // They may meet only at the shared corner: not run back along each other.
                let (shared, x, y) = if j == i + 1 { (b, a, d) } else { (a, b, c) };
                let (u, w) = (sub(x, shared), sub(y, shared));
                if cross(u, w).abs() <= eps * len(u) * len(w) && dot(u, w) > 0.0 {
                    return false;
                }
                continue;
            }
            if segments_touch(a, b, c, d, eps) {
                return false;
            }
        }
    }
    true
}

fn segments_touch(a: P, b: P, c: P, d: P, eps: f64) -> bool {
    let near = |p: P, s: P, e: P| {
        let l = sub(e, s);
        let t = (dot(sub(p, s), l) / dot(l, l)).clamp(0.0, 1.0);
        len(sub(p, [s[0] + l[0] * t, s[1] + l[1] * t])) <= eps
    };
    if near(a, c, d) || near(b, c, d) || near(c, a, b) || near(d, a, b) {
        return true;
    }
    let (d1, d2) = (cross(sub(b, a), sub(c, a)), cross(sub(b, a), sub(d, a)));
    let (d3, d4) = (cross(sub(d, c), sub(a, c)), cross(sub(d, c), sub(b, c)));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

fn area2(p: &[P]) -> f64 {
    (0..p.len())
        .map(|i| cross(p[i], p[(i + 1) % p.len()]))
        .sum::<f64>()
}

struct Sim {
    lines: Vec<Line>,
    v: Vec<Vtx>,
    nodes: Vec<(P, f64)>,
    arcs: Vec<(usize, usize)>,
    eps: f64,
}

impl Sim {
    fn pos(&self, i: usize, t: f64) -> P {
        let v = &self.v[i];
        [v.p0[0] + v.u[0] * (t - v.t0), v.p0[1] + v.u[1] * (t - v.t0)]
    }

    fn node(&mut self, p: P, t: f64) -> usize {
        let eps = self.eps;
        // A corner between two gable edges stands still and has no height until the roof
        // reaches it.
        if let Some(k) = self
            .nodes
            .iter()
            .position(|(q, h)| h.is_nan() && len(sub(*q, p)) <= eps)
        {
            self.nodes[k].1 = t;
            return k;
        }
        if let Some(k) = self
            .nodes
            .iter()
            .position(|(q, h)| len(sub(*q, p)) <= eps && (h - t).abs() <= eps)
        {
            return k;
        }
        self.nodes.push((p, t));
        self.nodes.len() - 1
    }

    fn arc(&mut self, a: usize, b: usize) {
        if a != b {
            let k = (a.min(b), a.max(b));
            if !self.arcs.contains(&k) {
                self.arcs.push(k);
            }
        }
    }

    /// The vertex ends at time `t`: its path becomes an arc. Gives the node where it ends.
    fn end(&mut self, i: usize, t: f64) -> usize {
        let p = self.pos(i, t);
        let n = self.node(p, t);
        let birth = self.v[i].node;
        self.arc(birth, n);
        self.v[i].alive = false;
        n
    }

    fn dir(&self, line: usize) -> P {
        let n = self.lines[line].n;
        [n[1], -n[0]]
    }

    /// A new vertex between two lines at `p` at time `t`; links are the caller's.
    #[allow(clippy::too_many_arguments)]
    fn make(
        &mut self,
        prev: usize,
        next: usize,
        e_in: usize,
        e_out: usize,
        p: P,
        t: f64,
        node: usize,
    ) -> Result<usize, String> {
        let (l1, l2) = (&self.lines[e_in], &self.lines[e_out]);
        let det = cross(l1.n, l2.n);
        let (mut u, mut anti) = ([0.0, 0.0], false);
        if det.abs() < 1e-12 {
            if dot(l1.n, l2.n) > 0.0 {
                if (l1.v - l2.v).abs() > 1e-9 {
                    return Err(
                        "two edges that meet in line have different slopes; there is no unique roof for it"
                            .into(),
                    );
                }
                u = [l1.n[0] * l1.v, l1.n[1] * l1.v];
            } else {
                anti = true;
            }
        } else {
            u = [
                (l1.v * l2.n[1] - l2.v * l1.n[1]) / det,
                (l1.n[0] * l2.v - l2.n[0] * l1.v) / det,
            ];
        }
        let d1 = self.dir(e_in);
        let d2 = self.dir(e_out);
        let reflex = cross(d1, d2) < -1e-12;
        self.v.push(Vtx {
            p0: p,
            t0: t,
            u,
            prev,
            next,
            e_in,
            e_out,
            node,
            alive: true,
            reflex,
            anti,
        });
        Ok(self.v.len() - 1)
    }

    fn loop_size(&self, i: usize) -> usize {
        let mut n = 1;
        let mut k = self.v[i].next;
        while k != i && n < 3 {
            n += 1;
            k = self.v[k].next;
        }
        n
    }

    /// A moving polygon of one or two corners is gone: its corners end here.
    fn finish_loop(&mut self, i: usize, t: f64) {
        let ids: Vec<usize> = if self.v[i].next == i {
            vec![i]
        } else {
            vec![i, self.v[i].next]
        };
        let nodes: Vec<usize> = ids.iter().map(|k| self.end(*k, t)).collect();
        if nodes.len() == 2 {
            self.arc(nodes[0], nodes[1]);
        }
    }

    /// A new vertex between antiparallel lines (two slopes that face each other and now meet
    /// along a line) collapses the stretch where they overlap.
    fn settle(&mut self, mut w: usize, t: f64) -> Result<(), String> {
        for _ in 0..10_000 {
            if self.loop_size(w) <= 2 {
                self.finish_loop(w, t);
                return Ok(());
            }
            if !self.v[w].anti {
                return Ok(());
            }
            let (a, b) = (self.v[w].prev, self.v[w].next);
            let pw = self.pos(w, t);
            let (pa, pb) = (self.pos(a, t), self.pos(b, t));
            let (la, lb) = (len(sub(pa, pw)), len(sub(pb, pw)));
            let node_w = self.v[w].node;
            self.v[w].alive = false;
            let eps = self.eps;
            if (la - lb).abs() <= eps {
                // A and B are at one point: one corner replaces A, W and B.
                let na = self.end(a, t);
                self.end(b, t);
                self.arc(node_w, na);
                let (z, y) = (self.v[a].prev, self.v[b].next);
                if z == b || z == a || y == a {
                    return Ok(());
                }
                let (e_in, e_out) = (self.v[a].e_in, self.v[b].e_out);
                let x = self.make(z, y, e_in, e_out, pa, t, na)?;
                self.v[z].next = x;
                self.v[y].prev = x;
                w = x;
            } else if la < lb {
                // A lies on the edge after W: A stays, with its edge before it and that edge.
                let na = self.end(a, t);
                self.arc(node_w, na);
                let z = self.v[a].prev;
                let (e_in, e_out) = (self.v[a].e_in, self.v[w].e_out);
                let x = self.make(z, b, e_in, e_out, pa, t, na)?;
                self.v[z].next = x;
                self.v[b].prev = x;
                w = x;
            } else {
                let nb = self.end(b, t);
                self.arc(node_w, nb);
                let y = self.v[b].next;
                let (e_in, e_out) = (self.v[w].e_in, self.v[b].e_out);
                let x = self.make(a, y, e_in, e_out, pb, t, nb)?;
                self.v[a].next = x;
                self.v[y].prev = x;
                w = x;
            }
        }
        Err("the roof does not settle".into())
    }

    fn alive(&self) -> Vec<usize> {
        (0..self.v.len()).filter(|i| self.v[*i].alive).collect()
    }
}

enum Event {
    /// The edge from vertex `a` to its next shrinks to nothing.
    Edge(usize),
    /// Reflex vertex `v` reaches the edge starting at vertex `a`.
    Split(usize, usize),
}

fn skeleton(pts: &[P], angles: &[f64], eps: f64) -> Result<Sim, String> {
    let n = pts.len();
    let mut sim = Sim {
        lines: Vec::new(),
        v: Vec::new(),
        nodes: Vec::new(),
        arcs: Vec::new(),
        eps,
    };
    for k in 0..n {
        let (a, b) = (pts[k], pts[(k + 1) % n]);
        let d = sub(b, a);
        let l = len(d);
        let nrm = [-d[1] / l, d[0] / l];
        let speed = if angles[k] >= 90.0 {
            0.0
        } else {
            1.0 / angles[k].to_radians().tan()
        };
        sim.lines.push(Line {
            n: nrm,
            c: dot(nrm, a),
            v: speed,
        });
    }
    for k in 0..n {
        let both_gables = angles[k] >= 90.0 && angles[(k + n - 1) % n] >= 90.0;
        sim.nodes
            .push((pts[k], if both_gables { f64::NAN } else { 0.0 }));
    }
    #[allow(clippy::needless_range_loop)]
    for k in 0..n {
        let (e_in, e_out) = ((k + n - 1) % n, k);
        let i = sim.make((k + n - 1) % n, (k + 1) % n, e_in, e_out, pts[k], 0.0, k)?;
        if sim.v[i].anti {
            return Err("two edges run back along each other".into());
        }
    }
    let mut now = 0.0;
    let limit = 50 * n * n + 1000;
    for _ in 0..limit {
        let alive = sim.alive();
        if alive.is_empty() {
            return Ok(sim);
        }
        let mut best: Option<(f64, u8, Event)> = None;
        let mut offer = |t: f64, order: u8, e: Event| {
            let better = match &best {
                None => true,
                Some((bt, bo, _)) => t < *bt - 1e-10 || (t < *bt + 1e-10 && order < *bo),
            };
            if better {
                best = Some((t, order, e));
            }
        };
        for &a in &alive {
            let b = sim.v[a].next;
            let line = sim.v[a].e_out;
            let d = sim.dir(line);
            let (pa, pb) = (sim.pos(a, now), sim.pos(b, now));
            let g0 = dot(sub(pb, pa), d);
            let rate = dot(sub(sim.v[b].u, sim.v[a].u), d);
            if g0 <= eps && rate <= 1e-12 {
                offer(now, 0, Event::Edge(a));
            } else if rate < -1e-12 && g0 > eps {
                offer(now + g0 / -rate, 0, Event::Edge(a));
            }
        }
        for &vi in &alive {
            if !sim.v[vi].reflex || sim.v[vi].anti {
                continue;
            }
            let pv = sim.pos(vi, now);
            let uv = sim.v[vi].u;
            for &a in &alive {
                let b = sim.v[a].next;
                if a == vi || b == vi {
                    continue;
                }
                let l = &sim.lines[sim.v[a].e_out];
                let s0 = dot(l.n, pv) - (l.c + l.v * now);
                let rate = dot(l.n, uv) - l.v;
                if rate >= -1e-12 || s0 < -eps {
                    continue;
                }
                let dt = (s0 / -rate).max(0.0);
                let t = now + dt;
                let d = sim.dir(sim.v[a].e_out);
                let q = [pv[0] + uv[0] * dt, pv[1] + uv[1] * dt];
                let (pa, pb) = (sim.pos(a, t), sim.pos(b, t));
                let (lam, total) = (dot(sub(q, pa), d), dot(sub(pb, pa), d));
                if lam >= -eps && lam <= total + eps {
                    offer(t, 1, Event::Split(vi, a));
                }
            }
        }
        let Some((t, _, event)) = best else {
            return Err("the moving outline reaches no event".into());
        };
        now = t.max(now);
        match event {
            Event::Edge(a) => {
                let b = sim.v[a].next;
                if sim.v[b].next == a {
                    sim.finish_loop(a, now);
                    continue;
                }
                let (p, z, y) = {
                    let (pa, pb) = (sim.pos(a, now), sim.pos(b, now));
                    (
                        [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0],
                        sim.v[a].prev,
                        sim.v[b].next,
                    )
                };
                let node = sim.node(p, now);
                sim.end(a, now);
                sim.end(b, now);
                let (e_in, e_out) = (sim.v[a].e_in, sim.v[b].e_out);
                let w = sim.make(z, y, e_in, e_out, p, now, node)?;
                sim.v[z].next = w;
                sim.v[y].prev = w;
                sim.settle(w, now)?;
            }
            Event::Split(vi, a) => {
                let b = sim.v[a].next;
                let (p, prev, next) = (sim.pos(vi, now), sim.v[vi].prev, sim.v[vi].next);
                let node = sim.end(vi, now);
                let (l_in, l_out, l_e) = (sim.v[vi].e_in, sim.v[vi].e_out, sim.v[a].e_out);
                // One loop runs a → V1 → next → …; the other prev → V2 → b → ….
                let v1 = sim.make(a, next, l_e, l_out, p, now, node)?;
                let v2 = sim.make(prev, b, l_in, l_e, p, now, node)?;
                sim.v[a].next = v1;
                sim.v[next].prev = v1;
                sim.v[prev].next = v2;
                sim.v[b].prev = v2;
                sim.settle(v1, now)?;
                sim.settle(v2, now)?;
            }
        }
    }
    Err("more than three slopes meet at one point and the engine cannot tell the roof".into())
}

struct Half {
    from: usize,
    to: usize,
    /// The boundary edge this half runs along (counter-clockwise), if any.
    edge: Option<usize>,
    twin: usize,
}

/// The roof over a boundary (counter-clockwise or clockwise) with a slope in degrees for each
/// edge; edge *i* runs from point *i* to point *i* + 1. `cut` cuts the roof off flat at that
/// height. The problem, when there is no roof, is the text of the error.
pub fn roof_planes(boundary: &[P], slopes: &[f64], cut: Option<f64>) -> Result<Roof, String> {
    let n = boundary.len();
    if n < 3 {
        return Err("the boundary needs at least three points".into());
    }
    if slopes.len() != n {
        return Err(format!(
            "the boundary has {n} edges but {} slopes are given",
            slopes.len()
        ));
    }
    if let Some(s) = slopes.iter().find(|s| !(**s > 0.0 && **s <= 90.0)) {
        return Err(format!("the slope {s} is not in (0, 90] degrees"));
    }
    if let Some(c) = cut
        && !(c > 0.0 && c.is_finite())
    {
        return Err("cut_height must be above the eaves".into());
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in boundary {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let size = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    let eps = 1e-9 * size.max(1.0);
    for i in 0..n {
        if len(sub(boundary[(i + 1) % n], boundary[i])) <= eps {
            return Err("two neighbouring points are the same".into());
        }
    }
    if !is_simple(boundary, eps) {
        return Err("the boundary is not a simple polygon (it crosses or touches itself)".into());
    }
    let signed = area2(boundary);
    if signed.abs() <= eps * size {
        return Err("the boundary has no area".into());
    }
    // Counter-clockwise from here on; `edge_of[k]` is the given edge of the k-th edge.
    let (pts, angles, edge_of): (Vec<P>, Vec<f64>, Vec<usize>) = if signed > 0.0 {
        (boundary.to_vec(), slopes.to_vec(), (0..n).collect())
    } else {
        let pts: Vec<P> = boundary.iter().rev().copied().collect();
        let edge_of: Vec<usize> = (0..n).map(|k| (2 * n - 2 - k) % n).collect();
        let angles = edge_of.iter().map(|e| slopes[*e]).collect();
        (pts, angles, edge_of)
    };
    // A gable wall that ends at a corner turning inwards would grow along its own line into the
    // roof: not supported.
    for k in 0..n {
        if angles[k] < 90.0 {
            continue;
        }
        for c in [k, (k + 1) % n] {
            let (a, b, d) = (pts[(c + n - 1) % n], pts[c], pts[(c + 1) % n]);
            if cross(sub(b, a), sub(d, b)) < -eps * len(sub(b, a)) * len(sub(d, b)) {
                return Err(format!(
                    "edge {} is a gable (90 degrees) but ends at a corner that turns inwards",
                    edge_of[k] + 1
                ));
            }
        }
    }
    let sim = skeleton(&pts, &angles, eps)?;
    let nodes = &sim.nodes;

    // The planar graph: boundary pieces (counter-clockwise, split where a node lies on them)
    // and arcs, each as two halves.
    let mut on_edge: Vec<Vec<(f64, usize)>> = vec![Vec::new(); n];
    for (k, edge) in on_edge.iter_mut().enumerate() {
        let (a, b) = (pts[k], pts[(k + 1) % n]);
        let d = sub(b, a);
        let l = len(d);
        edge.push((0.0, k));
        edge.push((l, (k + 1) % n));
        for (i, (p, _)) in nodes.iter().enumerate().skip(n) {
            let s = dot(sub(*p, a), d) / l;
            let off = cross(d, sub(*p, a)) / l;
            if off.abs() <= eps && s > eps && s < l - eps {
                edge.push((s, i));
            }
        }
        edge.sort_by(|x, y| x.0.total_cmp(&y.0));
    }
    let mut halves: Vec<Half> = Vec::new();
    let mut pairs = std::collections::BTreeSet::new();
    let push_pair = |halves: &mut Vec<Half>, a: usize, b: usize, edge: Option<usize>| {
        let k = halves.len();
        halves.push(Half {
            from: a,
            to: b,
            edge,
            twin: k + 1,
        });
        halves.push(Half {
            from: b,
            to: a,
            edge: None,
            twin: k,
        });
    };
    for (k, edge) in on_edge.iter().enumerate() {
        for w in edge.windows(2) {
            push_pair(&mut halves, w[0].1, w[1].1, Some(k));
            pairs.insert((w[0].1.min(w[1].1), w[0].1.max(w[1].1)));
        }
    }
    let mut arcs = Vec::new();
    for &(a, b) in &sim.arcs {
        if !pairs.contains(&(a, b)) {
            arcs.push(halves.len());
            push_pair(&mut halves, a, b, None);
        }
    }
    // Around each node, the halves that leave it, counter-clockwise.
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for (i, h) in halves.iter().enumerate() {
        around[h.from].push(i);
    }
    let angle_of = |h: &Half| {
        let d = sub(nodes[h.to].0, nodes[h.from].0);
        d[1].atan2(d[0])
    };
    for list in &mut around {
        list.sort_by(|a, b| angle_of(&halves[*a]).total_cmp(&angle_of(&halves[*b])));
    }
    let next_of = |i: usize| -> usize {
        let h = &halves[i];
        let list = &around[h.to];
        let k = list.iter().position(|x| *x == h.twin).unwrap_or(0);
        list[(k + list.len() - 1) % list.len()]
    };
    // The cells: cycles of halves with the cell on their left; the outer one runs clockwise.
    let mut cell_of = vec![usize::MAX; halves.len()];
    let mut cells: Vec<Vec<usize>> = Vec::new();
    for start in 0..halves.len() {
        if cell_of[start] != usize::MAX {
            continue;
        }
        let mut cycle = Vec::new();
        let mut i = start;
        while cell_of[i] == usize::MAX {
            cell_of[i] = cells.len();
            cycle.push(i);
            i = next_of(i);
            if cycle.len() > halves.len() {
                return Err("the roof outline does not close".into());
            }
        }
        cells.push(cycle);
    }
    let cell_poly =
        |c: &Vec<usize>| -> Vec<P> { c.iter().map(|h| nodes[halves[*h].from].0).collect() };

    let mut roof = Roof::default();
    let mut cell_edge: Vec<Option<usize>> = vec![None; cells.len()];
    let mut have = vec![false; n];
    for (ci, c) in cells.iter().enumerate() {
        let poly = cell_poly(c);
        if area2(&poly) <= eps * size {
            continue;
        }
        let mut sloped: Vec<usize> = c
            .iter()
            .filter_map(|h| halves[*h].edge)
            .filter(|k| angles[*k] < 90.0)
            .collect();
        sloped.sort_unstable();
        sloped.dedup();
        let [k] = sloped.as_slice() else {
            if sloped.is_empty() {
                continue;
            }
            return Err("two slopes share one piece of the roof".into());
        };
        let k = *k;
        cell_edge[ci] = Some(k);
        have[k] = true;
        let hz: Vec<f64> = c.iter().map(|h| nodes[halves[*h].from].1).collect();
        let (pts2, hz2) = tidy(&poly, &hz, eps);
        let theta = angles[k].to_radians();
        let ln = &sim.lines[k];
        roof.slopes.push(Slope {
            edge: edge_of[k],
            pts: pts2.clone(),
            hz: hz2,
            area: area2(&pts2) / 2.0 / theta.cos(),
            normal: [-theta.sin() * ln.n[0], -theta.sin() * ln.n[1], theta.cos()],
        });
    }
    roof.slopes.sort_by_key(|s| s.edge);
    for k in 0..n {
        if angles[k] >= 90.0 {
            let chain = &on_edge[k];
            roof.gables.push(Outline {
                edge: edge_of[k],
                pts: chain.iter().map(|(_, i)| nodes[*i].0).collect(),
                hz: chain.iter().map(|(_, i)| nodes[*i].1).collect(),
            });
        } else if !have[k] {
            roof.unused.push(edge_of[k]);
        }
    }
    roof.gables.sort_by_key(|g| g.edge);
    roof.unused.sort_unstable();
    // Ridges, hips and valleys: the arcs, by whether the two slopes meet in a convex edge.
    for &h in &arcs {
        let (a, b) = (&halves[h], &halves[halves[h].twin]);
        let _ = b;
        let (left, right) = (cell_edge[cell_of[h]], cell_edge[cell_of[halves[h].twin]]);
        let (Some(l), Some(r)) = (left, right) else {
            continue;
        };
        let (pa, pb) = (nodes[a.from], nodes[a.to]);
        let d = sub(pb.0, pa.0);
        let dl = len(d);
        let nl = [-d[1] / dl, d[0] / dl];
        let slope = |k: usize| {
            let t = angles[k].to_radians().tan();
            dot(sim.lines[k].n, nl) * t
        };
        let convex = slope(l) - slope(r) < 0.0;
        let line = Line3 {
            a: [pa.0[0], pa.0[1], pa.1],
            b: [pb.0[0], pb.0[1], pb.1],
            edges: {
                let (x, y) = (edge_of[l], edge_of[r]);
                [x.min(y), x.max(y)]
            },
        };
        if !convex {
            roof.valleys.push(line);
        } else if (pa.1 - pb.1).abs() <= eps {
            roof.ridges.push(line);
        } else {
            roof.hips.push(line);
        }
    }
    for l in [&mut roof.ridges, &mut roof.hips, &mut roof.valleys] {
        l.sort_by(|x, y| {
            let key = |l: &Line3| (l.edges, l.a.map(|v| (v * 1e6).round() as i64));
            key(x).cmp(&key(y))
        });
    }
    if let Some(h) = cut {
        cut_off(&mut roof, h, eps);
    }
    Ok(roof)
}

/// A cell outline without the points on a straight run.
fn tidy(poly: &[P], hz: &[f64], eps: f64) -> (Vec<P>, Vec<f64>) {
    let n = poly.len();
    let (mut pts, mut hs) = (Vec::new(), Vec::new());
    for k in 0..n {
        let (a, b, c) = (poly[(k + n - 1) % n], poly[k], poly[(k + 1) % n]);
        let (u, w) = (sub(b, a), sub(c, b));
        let straight = cross(u, w).abs() <= eps * len(u).max(len(w)) && dot(u, w) > 0.0;
        if !straight {
            pts.push(b);
            hs.push(hz[k]);
        }
    }
    (pts, hs)
}

/// Cut the roof off flat at height `h`: slopes lose what is above, lines too, and the parts
/// above make the tops.
type EdgeKey = ((i64, i64), (i64, i64));

fn cut_off(roof: &mut Roof, h: f64, eps: f64) {
    let clip = |pts: &[P], hz: &[f64], keep_below: bool| -> (Vec<P>, Vec<f64>) {
        let inside = |z: f64| if keep_below { z <= h } else { z >= h };
        let n = pts.len();
        let (mut out, mut oh) = (Vec::new(), Vec::new());
        for k in 0..n {
            let (p, q) = (k, (k + 1) % n);
            let (ip, iq) = (inside(hz[p]), inside(hz[q]));
            if ip {
                out.push(pts[p]);
                oh.push(hz[p]);
            }
            if ip != iq {
                let t = (h - hz[p]) / (hz[q] - hz[p]);
                out.push([
                    pts[p][0] + (pts[q][0] - pts[p][0]) * t,
                    pts[p][1] + (pts[q][1] - pts[p][1]) * t,
                ]);
                oh.push(h);
            }
        }
        (out, oh)
    };
    let mut above: Vec<Vec<P>> = Vec::new();
    let mut kept = Vec::new();
    for s in roof.slopes.drain(..) {
        let (up, _) = clip(&s.pts, &s.hz, false);
        if up.len() >= 3 && area2(&up).abs() > eps {
            above.push(up);
        }
        let (pts, hz) = clip(&s.pts, &s.hz, true);
        let (pts, hz) = tidy(&pts, &hz, eps);
        if pts.len() >= 3 && area2(&pts) > eps {
            let scale = s.area / (area2(&s.pts) / 2.0);
            kept.push(Slope {
                area: area2(&pts) / 2.0 * scale,
                pts,
                hz,
                ..s
            });
        }
    }
    roof.slopes = kept;
    for list in [&mut roof.ridges, &mut roof.hips, &mut roof.valleys] {
        let mut out = Vec::new();
        for l in list.drain(..) {
            let (za, zb) = (l.a[2], l.b[2]);
            if za.min(zb) >= h - eps {
                continue;
            }
            let mut m = l.clone();
            if za > h {
                let t = (h - za) / (zb - za);
                m.a = [
                    l.a[0] + (l.b[0] - l.a[0]) * t,
                    l.a[1] + (l.b[1] - l.a[1]) * t,
                    h,
                ];
            }
            if zb > h {
                let t = (h - zb) / (za - zb);
                m.b = [
                    l.b[0] + (l.a[0] - l.b[0]) * t,
                    l.b[1] + (l.a[1] - l.b[1]) * t,
                    h,
                ];
            }
            out.push(m);
        }
        *list = out;
    }
    for g in &mut roof.gables {
        let n = g.pts.len();
        let (mut pts, mut hz) = (Vec::new(), Vec::new());
        for k in 0..n {
            pts.push(g.pts[k]);
            hz.push(g.hz[k].min(h));
            if k + 1 < n && (g.hz[k] - h) * (g.hz[k + 1] - h) < 0.0 {
                let t = (h - g.hz[k]) / (g.hz[k + 1] - g.hz[k]);
                pts.push([
                    g.pts[k][0] + (g.pts[k + 1][0] - g.pts[k][0]) * t,
                    g.pts[k][1] + (g.pts[k + 1][1] - g.pts[k][1]) * t,
                ]);
                hz.push(h);
            }
        }
        g.pts = pts;
        g.hz = hz;
    }
    // The tops: the parts above, joined where they share an edge.
    let key = |p: P| ((p[0] * 1e7).round() as i64, (p[1] * 1e7).round() as i64);
    let mut edges: BTreeMap<EdgeKey, (P, P)> = BTreeMap::new();
    for poly in &above {
        for k in 0..poly.len() {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            if key(a) != key(b) {
                edges.insert((key(a), key(b)), (a, b));
            }
        }
    }
    let shared: Vec<_> = edges
        .keys()
        .filter(|(a, b)| edges.contains_key(&(*b, *a)))
        .copied()
        .collect();
    for k in &shared {
        edges.remove(k);
    }
    let mut by_start: BTreeMap<(i64, i64), Vec<EdgeKey>> = BTreeMap::new();
    for k in edges.keys() {
        by_start.entry(k.0).or_default().push(*k);
    }
    let mut used = std::collections::BTreeSet::new();
    for start in edges.keys().copied().collect::<Vec<_>>() {
        if used.contains(&start) {
            continue;
        }
        let mut loop_pts = Vec::new();
        let mut cur = start;
        loop {
            used.insert(cur);
            let (a, _) = edges[&cur];
            loop_pts.push(a);
            let Some(next) = by_start
                .get(&cur.1)
                .and_then(|v| v.iter().find(|k| !used.contains(*k)))
                .copied()
            else {
                break;
            };
            cur = next;
            if cur == start {
                break;
            }
        }
        let hz = vec![h; loop_pts.len()];
        let (pts, hz) = tidy(&loop_pts, &hz, eps);
        if pts.len() >= 3 && area2(&pts) > 0.0 {
            roof.tops.push(Outline { edge: 0, pts, hz });
        }
    }
    roof.tops
        .sort_by(|a, b| area2(&b.pts).total_cmp(&area2(&a.pts)));
}

/// Read the arguments of `roof_planes(boundary, slopes, options)` and make the roof.
pub fn call(args: &[Value]) -> Result<Roof, String> {
    if let Some(Value::Context(_)) = args.first() {
        return Err(
            "a boundary with arcs is not supported yet (proposal 0041); give a list of [x, y] points"
                .into(),
        );
    }
    let points = args
        .first()
        .and_then(Value::as_list)
        .ok_or("the boundary must be a list of [x, y] points")?;
    let boundary: Vec<P> = points
        .iter()
        .map(|p| match p.as_list() {
            Some([x, y, ..]) => x.as_number().zip(y.as_number()).map(|(x, y)| [x, y]),
            _ => None,
        })
        .collect::<Option<_>>()
        .ok_or("the boundary must be a list of [x, y] points")?;
    let slopes: Vec<f64> = match args.get(1) {
        Some(Value::Number(a)) => vec![*a; boundary.len()],
        Some(Value::List(l)) => l
            .iter()
            .map(Value::as_number)
            .collect::<Option<_>>()
            .ok_or("the slopes must be numbers")?,
        _ => return Err("the slopes must be an angle or a list of angles".into()),
    };
    let cut = match args.get(2) {
        None | Some(Value::Null) => None,
        Some(Value::Context(m)) => match m.get("cut_height") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_number().ok_or("cut_height must be a number")?),
        },
        Some(_) => return Err("the options must be a context such as {cut_height: 1}".into()),
    };
    roof_planes(&boundary, &slopes, cut)
}

/// The FEEL value of a result.
pub fn to_value(r: &Roof) -> Value {
    let num = Value::Number;
    let pt = |p: &P| Value::List(vec![num(p[0]), num(p[1])]);
    let p3 = |p: &[f64; 3]| Value::List(vec![num(p[0]), num(p[1]), num(p[2])]);
    let line = |l: &Line3| {
        let mut m = BTreeMap::new();
        m.insert("start".to_string(), p3(&l.a));
        m.insert("end".to_string(), p3(&l.b));
        let d = [l.b[0] - l.a[0], l.b[1] - l.a[1], l.b[2] - l.a[2]];
        m.insert(
            "length".to_string(),
            num((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()),
        );
        m.insert(
            "edges".to_string(),
            Value::List(vec![
                num((l.edges[0] + 1) as f64),
                num((l.edges[1] + 1) as f64),
            ]),
        );
        Value::Context(m)
    };
    let outline = |o: &Outline, key: &str| {
        let mut m = BTreeMap::new();
        if key == "edge" {
            m.insert("edge".to_string(), num((o.edge + 1) as f64));
        }
        m.insert(
            "pts".to_string(),
            Value::List(o.pts.iter().map(pt).collect()),
        );
        m.insert(
            "hz".to_string(),
            Value::List(o.hz.iter().map(|h| num(*h)).collect()),
        );
        Value::Context(m)
    };
    let mut m = BTreeMap::new();
    m.insert(
        "slopes".to_string(),
        Value::List(
            r.slopes
                .iter()
                .map(|s| {
                    let mut c = BTreeMap::new();
                    c.insert("edge".to_string(), num((s.edge + 1) as f64));
                    c.insert("piece".to_string(), num(1.0));
                    c.insert(
                        "pts".to_string(),
                        Value::List(s.pts.iter().map(pt).collect()),
                    );
                    c.insert(
                        "hz".to_string(),
                        Value::List(s.hz.iter().map(|h| num(*h)).collect()),
                    );
                    c.insert("area".to_string(), num(s.area));
                    c.insert("normal".to_string(), p3(&s.normal));
                    Value::Context(c)
                })
                .collect(),
        ),
    );
    for (k, v) in [
        ("ridges", &r.ridges),
        ("hips", &r.hips),
        ("valleys", &r.valleys),
    ] {
        m.insert(k.to_string(), Value::List(v.iter().map(line).collect()));
    }
    m.insert(
        "gables".to_string(),
        Value::List(r.gables.iter().map(|g| outline(g, "edge")).collect()),
    );
    m.insert(
        "unused_edges".to_string(),
        Value::List(r.unused.iter().map(|e| num((*e + 1) as f64)).collect()),
    );
    let tops: Vec<Value> = r
        .tops
        .iter()
        .map(|t| {
            let mut c = BTreeMap::new();
            c.insert(
                "pts".to_string(),
                Value::List(t.pts.iter().map(pt).collect()),
            );
            c.insert("z".to_string(), num(t.hz.first().copied().unwrap_or(0.0)));
            Value::Context(c)
        })
        .collect();
    m.insert(
        "top".to_string(),
        tops.first().cloned().unwrap_or(Value::Null),
    );
    m.insert("tops".to_string(), Value::List(tops));
    Value::Context(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECT: [P; 4] = [[0.0, 0.0], [10.0, 0.0], [10.0, 6.0], [0.0, 6.0]];
    const T30: f64 = 0.577_350_269_189_625_7; // tan 30 degrees

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }
    fn total(r: &Roof) -> f64 {
        r.slopes.iter().map(|s| s.area).sum()
    }
    fn length(l: &Line3) -> f64 {
        let d = [l.b[0] - l.a[0], l.b[1] - l.a[1], l.b[2] - l.a[2]];
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    }

    #[test]
    fn a_gable_10_by_6_at_30_degrees() {
        let r = roof_planes(&RECT, &[30.0, 90.0, 30.0, 90.0], None).unwrap();
        assert_eq!(r.slopes.len(), 2);
        assert!(close(total(&r), 60.0 / 30f64.to_radians().cos()));
        assert!(close(total(&r), 69.282_032_302_755_09));
        assert_eq!((r.ridges.len(), r.hips.len(), r.valleys.len()), (1, 0, 0));
        assert!(close(length(&r.ridges[0]), 10.0));
        assert!(close(r.ridges[0].a[2], 3.0 * T30));
        assert_eq!(r.gables.len(), 2);
        for g in &r.gables {
            assert_eq!(g.pts.len(), 3);
            assert!(close(g.hz[0], 0.0) && close(g.hz[1], 3.0 * T30) && close(g.hz[2], 0.0));
        }
        assert!(r.unused.is_empty());
    }

    #[test]
    fn a_hip_10_by_6_at_30_degrees() {
        let r = roof_planes(&RECT, &[30.0], None).unwrap_err();
        assert!(r.contains("4 edges"), "{r}");
        let r = roof_planes(&RECT, &[30.0; 4], None).unwrap();
        assert_eq!(r.slopes.len(), 4);
        assert!(close(total(&r), 69.282_032_302_755_09));
        assert_eq!((r.ridges.len(), r.hips.len(), r.valleys.len()), (1, 4, 0));
        assert!(close(length(&r.ridges[0]), 4.0));
        assert!(close(r.ridges[0].a[2], 3.0 * T30));
        for h in &r.hips {
            assert!(close(length(h), (18.0 + 9.0 * T30 * T30).sqrt()));
        }
        // The normal of the slope on the bottom edge leans to -y and up.
        let s = r.slopes.iter().find(|s| s.edge == 0).unwrap();
        assert!(close(s.normal[1], -0.5) && close(s.normal[2], 30f64.to_radians().cos()));
        assert_eq!(s.pts.len(), 4);
    }

    #[test]
    fn an_l_with_arms_4_m_wide_has_one_valley() {
        let l = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 4.0],
            [4.0, 4.0],
            [4.0, 10.0],
            [0.0, 10.0],
        ];
        let r = roof_planes(&l, &[30.0; 6], None).unwrap();
        assert_eq!(r.slopes.len(), 6);
        assert!(close(total(&r), 64.0 / 30f64.to_radians().cos()));
        assert!((total(&r) - 73.901).abs() < 1e-3);
        assert_eq!((r.ridges.len(), r.hips.len(), r.valleys.len()), (2, 5, 1));
        assert!(close(length(&r.valleys[0]), (8.0 + 4.0 * T30 * T30).sqrt()));
        for g in &r.ridges {
            assert!(close(length(g), 6.0));
        }
    }

    #[test]
    fn a_slope_for_each_edge() {
        let r = roof_planes(&RECT, &[30.0, 45.0, 30.0, 45.0], None).unwrap();
        assert_eq!(r.slopes.len(), 4);
        let ridge = &r.ridges[0];
        assert!(close(length(ridge), 10.0 - 2.0 * 3f64.sqrt()));
        assert!(close(ridge.a[2], 3.0 * T30));
        let long = (10.0 + 10.0 - 2.0 * 3f64.sqrt()) / 2.0 * 3.0 / 30f64.to_radians().cos();
        let short = 0.5 * 6.0 * 3.0 * T30 / 45f64.to_radians().cos();
        let long_area = r.slopes.iter().find(|s| s.edge == 0).unwrap().area;
        let short_area = r.slopes.iter().find(|s| s.edge == 1).unwrap().area;
        assert!(close(long_area, long) && close(short_area, short));
        assert!(close(total(&r), 2.0 * long + 2.0 * short));
    }

    #[test]
    fn a_t_has_two_valleys_and_the_ridges_meet() {
        let t = [
            [4.0, 0.0],
            [8.0, 0.0],
            [8.0, 6.0],
            [12.0, 6.0],
            [12.0, 10.0],
            [0.0, 10.0],
            [0.0, 6.0],
            [4.0, 6.0],
        ];
        let r = roof_planes(&t, &[30.0; 8], None).unwrap();
        assert_eq!(r.slopes.len(), 8);
        assert!(close(total(&r), 72.0 / 30f64.to_radians().cos()));
        assert_eq!(r.valleys.len(), 2);
        assert_eq!(r.hips.len(), 6);
        let ridge_length: f64 = r.ridges.iter().map(length).sum();
        assert!(close(ridge_length, 8.0 + 6.0));
        for v in &r.valleys {
            assert!(close(length(v), (8.0 + 4.0 * T30 * T30).sqrt()));
        }
    }

    #[test]
    fn a_hip_cut_off_flat_at_1_m() {
        let r = roof_planes(&RECT, &[30.0; 4], Some(1.0)).unwrap();
        let (w, d) = (10.0 - 2.0 / T30, 6.0 - 2.0 / T30);
        assert_eq!(r.tops.len(), 1);
        assert!(close(area2(&r.tops[0].pts) / 2.0, w * d));
        assert!(r.tops[0].hz.iter().all(|z| close(*z, 1.0)));
        assert!(close(total(&r), (60.0 - w * d) / 30f64.to_radians().cos()));
        assert!(r.ridges.is_empty());
        for h in &r.hips {
            assert!(close(h.b[2].max(h.a[2]), 1.0));
        }
        // Cut above the ridge: nothing changes.
        let high = roof_planes(&RECT, &[30.0; 4], Some(5.0)).unwrap();
        assert!(high.tops.is_empty() && close(total(&high), 69.282_032_302_755_09));
    }

    #[test]
    fn a_clockwise_boundary_gives_the_same_roof_with_its_own_edge_numbers() {
        let cw: Vec<P> = RECT.iter().rev().copied().collect();
        // Edge i of the clockwise list runs from point i to point i + 1: top, right, bottom, left.
        let r = roof_planes(&cw, &[45.0, 90.0, 30.0, 90.0], None).unwrap();
        let mut edges: Vec<usize> = r.slopes.iter().map(|s| s.edge).collect();
        edges.sort();
        assert_eq!(edges, [0, 2]);
        let area = |e: usize| r.slopes.iter().find(|s| s.edge == e).unwrap().area;
        // The top edge at 45 degrees is steeper, so the ridge is nearer the top and the two
        // slopes are of different widths.
        assert!(area(0) < area(2));
        assert!(r.slopes[0].normal[2] > 0.0);
    }

    #[test]
    fn refusals() {
        let bow = [[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]];
        assert!(
            roof_planes(&bow, &[30.0; 4], None)
                .unwrap_err()
                .contains("simple")
        );
        assert!(roof_planes(&RECT, &[0.0; 4], None).is_err());
        assert!(roof_planes(&RECT, &[91.0; 4], None).is_err());
        assert!(roof_planes(&RECT, &[30.0; 4], Some(0.0)).is_err());
        assert!(roof_planes(&RECT[..2], &[30.0; 2], None).is_err());
        let line = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]];
        assert!(roof_planes(&line, &[30.0; 3], None).is_err());
    }

    #[test]
    fn a_square_and_a_triangle_close_at_one_point() {
        let sq = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let r = roof_planes(&sq, &[45.0; 4], None).unwrap();
        assert_eq!((r.ridges.len(), r.hips.len()), (0, 4));
        assert!(close(r.hips[0].a[2].max(r.hips[0].b[2]), 2.0));
        let tri = [[0.0, 0.0], [6.0, 0.0], [0.0, 8.0]];
        let r = roof_planes(&tri, &[45.0; 3], None).unwrap();
        assert_eq!(r.slopes.len(), 3);
        assert!(close(total(&r), 24.0 * 2f64.sqrt()));
        assert_eq!(r.hips.len(), 3);
    }

    /// The plan areas of the slopes add up to the area of the boundary, and every corner of a
    /// slope lies on the plane of its edge.
    fn consistent(b: &[P], angles: &[f64], r: &Roof) -> Result<(), String> {
        let plan = area2(b).abs() / 2.0;
        let sum: f64 = r.slopes.iter().map(|s| area2(&s.pts) / 2.0).sum();
        if (plan - sum).abs() > 1e-6 * plan {
            return Err(format!("plan area {plan} but slopes cover {sum}"));
        }
        let n = b.len();
        let ccw = area2(b) > 0.0;
        for s in &r.slopes {
            let (a, c) = (b[s.edge], b[(s.edge + 1) % n]);
            let d = sub(c, a);
            let l = len(d);
            // Distance inside: to the left for counter-clockwise, to the right otherwise.
            let sign = if ccw { 1.0 } else { -1.0 };
            let tan = angles[s.edge].to_radians().tan();
            for (p, z) in s.pts.iter().zip(&s.hz) {
                let dist = sign * cross(d, sub(*p, a)) / l;
                if (dist * tan - z).abs() > 1e-6 * (1.0 + z.abs()) {
                    return Err(format!(
                        "edge {}: corner {p:?} at {z} but its plane gives {}",
                        s.edge,
                        dist * tan
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn many_polygons_give_consistent_roofs() {
        let mut seed = 12345u64;
        let mut rnd = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as f64) / ((1u64 << 31) as f64)
        };
        let mut failures = Vec::new();
        for case in 0..2000 {
            // A star-shaped polygon: points round a centre at random radii.
            let n = 3 + (rnd() * 9.0) as usize;
            let mut b: Vec<P> = (0..n)
                .map(|k| {
                    let a = (k as f64 + 0.2 + 0.6 * rnd()) / n as f64 * std::f64::consts::TAU;
                    let r = 2.0 + 8.0 * rnd();
                    [r * a.cos(), r * a.sin()]
                })
                .collect();
            if case % 3 == 0 {
                b.reverse();
            }
            let angles: Vec<f64> = (0..n)
                .map(|_| match case % 4 {
                    0 => 30.0,
                    1 => 15.0 + 70.0 * rnd(),
                    2 => {
                        if rnd() < 0.2 {
                            90.0
                        } else {
                            20.0 + 50.0 * rnd()
                        }
                    }
                    _ => 15.0 + 15.0 * ((rnd() * 3.0) as usize) as f64,
                })
                .collect();
            match roof_planes(&b, &angles, None) {
                Ok(r) => {
                    if let Err(e) = consistent(&b, &angles, &r) {
                        failures.push(format!("case {case} {b:?}: {e}"));
                    }
                }
                Err(e) if e.contains("turns inwards") => {}
                Err(e) => failures.push(format!("case {case} {b:?}: {e}")),
            }
        }
        let mut kinds = std::collections::BTreeMap::new();
        for f in &failures {
            let k = f
                .split("case ")
                .nth(1)
                .and_then(|c| c.split(' ').next())
                .and_then(|c| c.parse::<usize>().ok())
                .unwrap_or(0)
                % 4;
            let what: String = f
                .split(": ")
                .skip(1)
                .collect::<Vec<_>>()
                .join(": ")
                .chars()
                .take(40)
                .collect();
            *kinds.entry((k, what)).or_insert(0) += 1;
        }
        assert!(
            failures.is_empty(),
            "{} failures {kinds:?}, first: {}",
            failures.len(),
            failures[0]
        );
    }

    #[test]
    fn orthogonal_shapes_with_equal_slopes_give_consistent_roofs() {
        let shapes: Vec<Vec<P>> = vec![
            // A U.
            vec![
                [0.0, 0.0],
                [10.0, 0.0],
                [10.0, 8.0],
                [7.0, 8.0],
                [7.0, 3.0],
                [3.0, 3.0],
                [3.0, 8.0],
                [0.0, 8.0],
            ],
            // A plus.
            vec![
                [4.0, 0.0],
                [8.0, 0.0],
                [8.0, 4.0],
                [12.0, 4.0],
                [12.0, 8.0],
                [8.0, 8.0],
                [8.0, 12.0],
                [4.0, 12.0],
                [4.0, 8.0],
                [0.0, 8.0],
                [0.0, 4.0],
                [4.0, 4.0],
            ],
            // A staircase.
            vec![
                [0.0, 0.0],
                [9.0, 0.0],
                [9.0, 3.0],
                [6.0, 3.0],
                [6.0, 6.0],
                [3.0, 6.0],
                [3.0, 9.0],
                [0.0, 9.0],
            ],
            // An L with arms of different widths.
            vec![
                [0.0, 0.0],
                [12.0, 0.0],
                [12.0, 3.0],
                [5.0, 3.0],
                [5.0, 9.0],
                [0.0, 9.0],
            ],
        ];
        for (k, b) in shapes.iter().enumerate() {
            for angle in [30.0, 45.0] {
                let angles = vec![angle; b.len()];
                let r = roof_planes(b, &angles, None).unwrap_or_else(|e| panic!("shape {k}: {e}"));
                consistent(b, &angles, &r).unwrap_or_else(|e| panic!("shape {k}: {e}"));
                assert_eq!(r.slopes.len(), b.len(), "shape {k}");
            }
        }
    }

    #[test]
    fn gables_on_orthogonal_shapes() {
        let shapes: Vec<Vec<P>> = vec![
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 6.0], [0.0, 6.0]],
            vec![
                [0.0, 0.0],
                [10.0, 0.0],
                [10.0, 4.0],
                [4.0, 4.0],
                [4.0, 10.0],
                [0.0, 10.0],
            ],
            vec![
                [4.0, 0.0],
                [8.0, 0.0],
                [8.0, 6.0],
                [12.0, 6.0],
                [12.0, 10.0],
                [0.0, 10.0],
                [0.0, 6.0],
                [4.0, 6.0],
            ],
            vec![
                [0.0, 0.0],
                [10.0, 0.0],
                [10.0, 8.0],
                [7.0, 8.0],
                [7.0, 3.0],
                [3.0, 3.0],
                [3.0, 8.0],
                [0.0, 8.0],
            ],
        ];
        let mut bad = Vec::new();
        for (k, b) in shapes.iter().enumerate() {
            let n = b.len();
            for mask in 0u32..(1 << n) {
                if mask.count_ones() as usize >= n - 1 {
                    continue;
                }
                let angles: Vec<f64> = (0..n)
                    .map(|i| if mask >> i & 1 == 1 { 90.0 } else { 30.0 })
                    .collect();
                match roof_planes(b, &angles, None) {
                    Ok(r) => {
                        if let Err(e) = consistent(b, &angles, &r) {
                            bad.push(format!("shape {k} mask {mask:b}: {e}"));
                        }
                    }
                    Err(e) if e.contains("turns inwards") => {}
                    Err(e) => bad.push(format!("shape {k} mask {mask:b}: {e}")),
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} bad: {:#?}",
            bad.len(),
            &bad[..bad.len().min(12)]
        );
    }

    /// The outline of a set of grid cells, if it is one simple loop.
    fn polyomino(cells: &[(i32, i32)]) -> Option<Vec<P>> {
        use std::collections::{BTreeMap, BTreeSet};
        let set: BTreeSet<(i32, i32)> = cells.iter().copied().collect();
        let mut next: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
        for &(x, y) in &set {
            let sides = [
                ((x, y), (x + 1, y), (x, y - 1)),
                ((x + 1, y), (x + 1, y + 1), (x + 1, y)),
                ((x + 1, y + 1), (x, y + 1), (x, y + 1)),
                ((x, y + 1), (x, y), (x - 1, y)),
            ];
            for (a, b, nb) in sides {
                if !set.contains(&nb) {
                    next.entry(a).or_default().push(b);
                }
            }
        }
        if next.values().any(|v| v.len() != 1) {
            return None;
        }
        let start = *next.keys().next()?;
        let mut loop_pts = vec![start];
        let mut cur = next[&start][0];
        while cur != start {
            loop_pts.push(cur);
            cur = next.get(&cur)?[0];
            if loop_pts.len() > next.len() {
                return None;
            }
        }
        if loop_pts.len() != next.len() {
            return None;
        }
        let m = loop_pts.len();
        let keep: Vec<P> = (0..m)
            .filter(|&k| {
                let (a, b, c) = (
                    loop_pts[(k + m - 1) % m],
                    loop_pts[k],
                    loop_pts[(k + 1) % m],
                );
                (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0) != 0
            })
            .map(|k| {
                [
                    f64::from(loop_pts[k].0) * 3.0,
                    f64::from(loop_pts[k].1) * 3.0,
                ]
            })
            .collect();
        Some(keep)
    }

    #[test]
    fn polyomino_outlines_give_consistent_roofs() {
        let mut seed = 99u64;
        let mut rnd = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as f64) / ((1u64 << 31) as f64)
        };
        let (mut tried, mut failures) = (0, Vec::new());
        for case in 0..1500 {
            let size = 3 + (rnd() * 4.0) as usize;
            let mut cells = vec![(0, 0)];
            while cells.len() < size + 2 {
                let (x, y) = cells[(rnd() * cells.len() as f64) as usize];
                let (dx, dy) = [(1, 0), (-1, 0), (0, 1), (0, -1)][(rnd() * 4.0) as usize % 4];
                if !cells.contains(&(x + dx, y + dy)) {
                    cells.push((x + dx, y + dy));
                }
            }
            let Some(b) = polyomino(&cells) else { continue };
            tried += 1;
            let angles: Vec<f64> = (0..b.len())
                .map(|_| {
                    if case % 2 == 0 {
                        30.0
                    } else {
                        [30.0, 45.0, 60.0][(rnd() * 3.0) as usize % 3]
                    }
                })
                .collect();
            match roof_planes(&b, &angles, None) {
                Ok(r) => {
                    if let Err(e) = consistent(&b, &angles, &r) {
                        failures.push(format!("{b:?} {angles:?}: {e}"));
                    }
                }
                Err(e) if e.contains("different slopes") => {}
                Err(e) => failures.push(format!("{b:?} {angles:?}: {e}")),
            }
        }
        assert!(tried > 300, "only {tried} outlines");
        assert!(
            failures.is_empty(),
            "{} of {tried} failed, first: {}",
            failures.len(),
            failures[0]
        );
    }
}
