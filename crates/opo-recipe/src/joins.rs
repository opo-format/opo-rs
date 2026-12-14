//! Wall joins (decision 0026): the application says which walls are in the project; this
//! module finds where their paths meet and trims their plan shapes so they join cleanly. A
//! wall is one solid (decision 0028), so a join only shares out the overlap:
//!
//! - **L** (two path ends meet): both walls are extended past the corner and split along the
//!   line through the corner that halves the angle between them (a mitre);
//! - **T** (a path end meets another wall's path away from its ends): the meeting wall runs
//!   into the other and stops at its far face; the other runs through;
//! - **any other overlap** (walls crossing): the wall listed first runs through.
//!
//! Each wall's layers are the bands of its build-up along its extended path, kept inside the
//! wall's share, so hatching follows each wall to the join.

use geo::{BooleanOps, LineString, MultiPolygon, Polygon};
use opo_feel::Value;

use crate::Error;
use crate::run::Evaluation;

/// What the join module needs of one wall, read from a wall's evaluation (the wall class
/// template's names: `path`, `left_face`, `total_thickness`, `layers`, `layer_start`).
#[derive(Debug, Clone)]
pub struct WallPlan {
    /// The wall path in plan.
    pub path: Vec<[f64; 2]>,
    /// Offset of the left (front) face from the path, positive to the left.
    pub left: f64,
    /// Total thickness.
    pub thickness: f64,
    /// Layers front to back: offset of the layer's front face from the wall's front face,
    /// thickness, material key and function.
    pub layers: Vec<(f64, f64, Option<String>, Option<String>)>,
    /// Height of the wall's bottom (its `bottom`), from the storey.
    pub bottom: f64,
    /// Height of its top (its `top`).
    pub top: f64,
}

impl WallPlan {
    /// Whether two walls share some height, so they can join.
    pub fn meets_in_height(&self, other: &WallPlan) -> bool {
        self.top.min(other.top) - self.bottom.max(other.bottom) > 1e-9
    }
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(x) => Some(*x),
        _ => None,
    }
}

impl WallPlan {
    /// Read a wall from its evaluation.
    pub fn from_evaluation(ev: &Evaluation) -> Result<WallPlan, Error> {
        let bad = |what: &str| Error::Op(format!("wall join: the wall has no usable {what}"));
        let path = match ev.eval("path")? {
            Value::List(ps) => ps
                .iter()
                .map(|p| match p {
                    Value::List(c) if c.len() >= 2 => {
                        Some([num(&c[0]).unwrap_or(0.0), num(&c[1]).unwrap_or(0.0)])
                    }
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| bad("path"))?,
            _ => return Err(bad("path")),
        };
        let left = num(&ev.eval("left_face")?).ok_or_else(|| bad("left_face"))?;
        let thickness = num(&ev.eval("total_thickness")?).ok_or_else(|| bad("thickness"))?;
        let starts = match ev.eval("layer_start")? {
            Value::List(v) => v.iter().map(num).collect::<Option<Vec<_>>>(),
            _ => None,
        }
        .ok_or_else(|| bad("layer_start"))?;
        let layers = match ev.eval("layers")? {
            Value::List(ls) => ls,
            _ => return Err(bad("layers")),
        };
        let field = |l: &Value, k: &str| match l {
            Value::Context(m) => m.get(k).cloned(),
            _ => None,
        };
        let layers = layers
            .iter()
            .zip(starts)
            .map(|(l, s)| {
                let t = field(l, "thickness").as_ref().and_then(num).unwrap_or(0.0);
                let text = |k| match field(l, k) {
                    Some(Value::String(x)) => Some(x),
                    _ => None,
                };
                (s, t, text("material"), text("function"))
            })
            .collect();
        let height = |k: &str, d: f64| match ev.eval(k) {
            Ok(Value::Number(x)) => x,
            _ => d,
        };
        Ok(WallPlan {
            path,
            left,
            thickness,
            layers,
            bottom: height("bottom", f64::NEG_INFINITY),
            top: height("top", f64::INFINITY),
        })
    }
}

/// One wall after joining: its share of the plan, and its layer bands inside it.
#[derive(Debug, Clone)]
pub struct JoinedWall {
    /// The wall's plan shape after the joins.
    pub shape: MultiPolygon<f64>,
    /// Each layer's band inside the shape, with material key and function.
    pub layers: Vec<(MultiPolygon<f64>, Option<String>, Option<String>)>,
    /// The wall in 3D, bottom to top: its plan shape over each height range where the walls
    /// it joins differ (a wall that rises above its neighbours is not cut by them up there).
    /// One piece, the plan shape from bottom to top, when they are the same all the way.
    pub pieces: Vec<(f64, f64, MultiPolygon<f64>)>,
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn unit(v: [f64; 2]) -> [f64; 2] {
    let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if l < 1e-12 {
        [0.0, 0.0]
    } else {
        [v[0] / l, v[1] / l]
    }
}

/// Distance from a point to a polyline, and the parameter of the nearest point (segment index
/// plus position along it).
fn nearest(p: [f64; 2], path: &[[f64; 2]]) -> (f64, f64) {
    let mut best = (f64::INFINITY, 0.0);
    for (i, w) in path.windows(2).enumerate() {
        let d = sub(w[1], w[0]);
        let l2 = d[0] * d[0] + d[1] * d[1];
        let t = if l2 < 1e-18 {
            0.0
        } else {
            (((p[0] - w[0][0]) * d[0] + (p[1] - w[0][1]) * d[1]) / l2).clamp(0.0, 1.0)
        };
        let q = [w[0][0] + t * d[0], w[0][1] + t * d[1]];
        let dist = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt();
        if dist < best.0 {
            best = (dist, i as f64 + t);
        }
    }
    best
}

/// A half-plane as a large polygon (half-size `big`; kept near the walls' size, since the
/// polygon library snaps coordinates to a grid scaled to the shapes): the side of the line
/// through `c` with direction `d` that contains `inside`.
fn half_plane(
    c: [f64; 2],
    d: [f64; 2],
    inside: [f64; 2],
    big: f64,
    grow: f64,
) -> MultiPolygon<f64> {
    let d = unit(d);
    let mut n = [-d[1], d[0]];
    if (inside[0] - c[0]) * n[0] + (inside[1] - c[1]) * n[1] < 0.0 {
        n = [-n[0], -n[1]];
    }
    let c = [c[0] - n[0] * grow, c[1] - n[1] * grow];
    let a = [c[0] - d[0] * big, c[1] - d[1] * big];
    let b = [c[0] + d[0] * big, c[1] + d[1] * big];
    let pts = [
        a,
        b,
        [b[0] + n[0] * big, b[1] + n[1] * big],
        [a[0] + n[0] * big, a[1] + n[1] * big],
        a,
    ];
    MultiPolygon(vec![Polygon::new(
        LineString::from(pts.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>()),
        vec![],
    )])
}

/// The point at a distance along a path, and the path's direction there (a unit vector). A
/// distance past either end is clamped to that end.
pub fn point_at(path: &[[f64; 2]], distance: f64) -> ([f64; 2], [f64; 2]) {
    let mut left = distance.max(0.0);
    let mut last = ([0.0, 0.0], [1.0, 0.0]);
    for w in path.windows(2) {
        let d = sub(w[1], w[0]);
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if len < 1e-12 {
            continue;
        }
        let u = [d[0] / len, d[1] / len];
        if left <= len {
            return ([w[0][0] + u[0] * left, w[0][1] + u[1] * left], u);
        }
        left -= len;
        last = (w[1], u);
    }
    last
}

/// The distance along a path of the point on it nearest to `p`, and how far `p` is from the
/// path: what an application needs to place a door where the user clicked on a wall, in plan
/// or on a wall face in 3D (give the picked point's x and y).
pub fn locate(path: &[[f64; 2]], p: [f64; 2]) -> (f64, f64) {
    let (dist, t) = nearest(p, path);
    let seg = (t.floor() as usize).min(path.len().saturating_sub(2));
    let mut along = 0.0;
    for w in path.windows(2).take(seg) {
        let d = sub(w[1], w[0]);
        along += (d[0] * d[0] + d[1] * d[1]).sqrt();
    }
    if path.len() >= 2 {
        let d = sub(path[seg + 1], path[seg]);
        along += (t - seg as f64) * (d[0] * d[0] + d[1] * d[1]).sqrt();
    }
    (along, dist)
}

/// The lines the joined shapes are built from (a point and a unit direction): faces, layer
/// boundaries, end caps and mitres. The polygon library rounds coordinates to its grid, so
/// every vertex is put back on these lines at the end ([`snap`]): a corner at 0.115 m comes out
/// at 0.115, not 0.11499999.
#[derive(Default)]
struct Lines(Vec<([f64; 2], [f64; 2])>);

impl Lines {
    fn add(&mut self, p: [f64; 2], d: [f64; 2]) {
        let d = unit(d);
        if d != [0.0, 0.0] {
            self.0.push((p, d));
        }
    }

    /// The lines at offsets (positive to the left) of each segment of a path, and its end
    /// caps.
    fn offsets(&mut self, path: &[[f64; 2]], offsets: &[f64]) {
        for w in path.windows(2) {
            let d = unit(sub(w[1], w[0]));
            let n = [-d[1], d[0]];
            for o in offsets {
                self.add([w[0][0] + n[0] * o, w[0][1] + n[1] * o], d);
            }
        }
        if path.len() >= 2 {
            for (e, f) in [(0, 1), (path.len() - 1, path.len() - 2)] {
                let d = unit(sub(path[f], path[e]));
                self.add(path[e], [-d[1], d[0]]);
            }
        }
    }

    /// The point on these lines nearest to `v` within `tol`: where two of them cross, or the
    /// foot on the only one; `v` itself if none is that close.
    fn snap(&self, v: [f64; 2], tol: f64) -> [f64; 2] {
        let near: Vec<_> = self
            .0
            .iter()
            .filter(|(p, d)| ((v[0] - p[0]) * d[1] - (v[1] - p[1]) * d[0]).abs() < tol)
            .collect();
        let mut best: Option<([f64; 2], f64)> = None;
        for (i, (p, d)) in near.iter().enumerate() {
            for (q, e) in &near[i + 1..] {
                let cross = d[0] * e[1] - d[1] * e[0];
                if cross.abs() < 1e-9 {
                    continue;
                }
                let t = ((q[0] - p[0]) * e[1] - (q[1] - p[1]) * e[0]) / cross;
                let mut x = [p[0] + d[0] * t, p[1] + d[1] * t];
                // Lines along an axis give that coordinate exactly.
                for (o, dir) in [(p, d), (q, e)] {
                    if dir[0] == 0.0 {
                        x[0] = o[0];
                    }
                    if dir[1] == 0.0 {
                        x[1] = o[1];
                    }
                }
                let dist = ((x[0] - v[0]).powi(2) + (x[1] - v[1]).powi(2)).sqrt();
                if dist < tol && best.is_none_or(|b| dist < b.1) {
                    best = Some((x, dist));
                }
            }
        }
        if let Some((x, _)) = best {
            return x;
        }
        near.iter()
            .map(|(p, d)| {
                let t = (v[0] - p[0]) * d[0] + (v[1] - p[1]) * d[1];
                let mut x = [p[0] + d[0] * t, p[1] + d[1] * t];
                if d[0] == 0.0 {
                    x[0] = p[0];
                }
                if d[1] == 0.0 {
                    x[1] = p[1];
                }
                x
            })
            .min_by(|a, b| {
                let da = (a[0] - v[0]).powi(2) + (a[1] - v[1]).powi(2);
                let db = (b[0] - v[0]).powi(2) + (b[1] - v[1]).powi(2);
                da.total_cmp(&db)
            })
            .unwrap_or(v)
    }

    /// A shape with every vertex snapped (see [`Lines::snap`]), repeated vertices dropped.
    fn snapped(&self, shape: &MultiPolygon<f64>, tol: f64) -> MultiPolygon<f64> {
        let ring = |ls: &LineString<f64>| {
            let mut pts: Vec<(f64, f64)> = Vec::new();
            for c in ls.coords() {
                let q = self.snap([c.x, c.y], tol);
                if pts.last() != Some(&(q[0], q[1])) {
                    pts.push((q[0], q[1]));
                }
            }
            LineString::from(pts)
        };
        MultiPolygon(
            shape
                .0
                .iter()
                .map(|p| Polygon::new(ring(p.exterior()), p.interiors().iter().map(ring).collect()))
                .collect(),
        )
    }
}

/// `a` minus `b`, with every vertex put back on the lines of the two shapes' edges, so the
/// polygon library's rounding does not show (a layer area with an opening cut out keeps its
/// corners at 0.115 m, not 0.11499999).
pub fn difference_exact(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> MultiPolygon<f64> {
    let mut lines = Lines::default();
    let mut extent = 0.0f64;
    for shape in [a, b] {
        for poly in &shape.0 {
            for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
                for w in ring.0.windows(2) {
                    lines.add([w[0].x, w[0].y], [w[1].x - w[0].x, w[1].y - w[0].y]);
                    extent = extent.max(w[0].x.abs()).max(w[0].y.abs());
                }
            }
        }
    }
    let tol = ((extent * 2.0 + 10.0) * 2e-8).max(1e-7);
    lines.snapped(&a.difference(b), tol)
}

/// Tolerance for a path end to meet another wall's path (1 mm).
pub const MEET: f64 = 1e-3;

/// The walls with path ends that meet (within [`MEET`] of each other) moved to one point,
/// their average, so walls meeting at a corner are all cut through the same point
/// (opo-rs#75).
fn shared_corners(walls: &[WallPlan]) -> Vec<WallPlan> {
    let mut out = walls.to_vec();
    // Every path end: (wall, index in its path).
    let ends: Vec<(usize, usize)> = walls
        .iter()
        .enumerate()
        .filter(|(_, w)| w.path.len() >= 2)
        .flat_map(|(i, w)| [(i, 0), (i, w.path.len() - 1)])
        .collect();
    let at = |&(i, k): &(usize, usize)| walls[i].path[k];
    // Group ends that meet, directly or through others.
    let mut group: Vec<usize> = (0..ends.len()).collect();
    fn root(g: &mut [usize], mut x: usize) -> usize {
        while g[x] != x {
            g[x] = g[g[x]];
            x = g[x];
        }
        x
    }
    for a in 0..ends.len() {
        for b in a + 1..ends.len() {
            let (p, q) = (at(&ends[a]), at(&ends[b]));
            if ends[a].0 != ends[b].0
                && walls[ends[a].0].meets_in_height(&walls[ends[b].0])
                && ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt() <= MEET
            {
                let (ra, rb) = (root(&mut group, a), root(&mut group, b));
                group[ra] = rb;
            }
        }
    }
    for r in 0..ends.len() {
        let members: Vec<usize> = (0..ends.len())
            .filter(|&e| root(&mut group, e) == r)
            .collect();
        if members.len() < 2 {
            continue;
        }
        let k = members.len() as f64;
        let c = members.iter().fold([0.0, 0.0], |c, &e| {
            let p = at(&ends[e]);
            [c[0] + p[0] / k, c[1] + p[1] / k]
        });
        for &e in &members {
            let (i, j) = ends[e];
            out[i].path[j] = c;
        }
    }
    out
}

/// Join walls (see the module documentation). Walls join only where they share height:
/// walls of different storeys that cross in plan are not cut from each other, and a wall
/// taller than its neighbour keeps its full shape above it ([`JoinedWall::pieces`]).
pub fn join(walls: &[WallPlan]) -> Vec<JoinedWall> {
    let walls = shared_corners(walls);
    let n = walls.len();
    let mut out = join_active(&walls, &vec![true; n]);
    // Heights where the set of walls present changes.
    let mut zs: Vec<f64> = walls
        .iter()
        .flat_map(|w| [w.bottom, w.top])
        .filter(|z| z.is_finite())
        .collect();
    zs.sort_by(f64::total_cmp);
    zs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut cache: Vec<(Vec<bool>, Vec<JoinedWall>)> = Vec::new();
    for (i, w) in walls.iter().enumerate() {
        let mut cuts: Vec<f64> = std::iter::once(w.bottom)
            .chain(
                zs.iter()
                    .copied()
                    .filter(|z| *z > w.bottom + 1e-9 && *z < w.top - 1e-9),
            )
            .chain(std::iter::once(w.top))
            .collect();
        cuts.dedup();
        let mut pieces: Vec<(f64, f64, MultiPolygon<f64>)> = Vec::new();
        for z in cuts.windows(2) {
            let mid = match (z[0].is_finite(), z[1].is_finite()) {
                (true, true) => (z[0] + z[1]) / 2.0,
                (true, false) => z[0] + 1.0,
                (false, true) => z[1] - 1.0,
                (false, false) => 0.0,
            };
            let active: Vec<bool> = walls
                .iter()
                .map(|o| o.bottom < mid && mid < o.top)
                .collect();
            let shape = if active.iter().all(|a| *a) {
                out[i].shape.clone()
            } else {
                let k = match cache.iter().position(|(a, _)| *a == active) {
                    Some(k) => k,
                    None => {
                        cache.push((active.clone(), join_active(&walls, &active)));
                        cache.len() - 1
                    }
                };
                cache[k].1[i].shape.clone()
            };
            match pieces.last_mut() {
                Some(last) if last.2 == shape => last.1 = z[1],
                _ => pieces.push((z[0], z[1], shape)),
            }
        }
        out[i].pieces = pieces;
    }
    out
}

/// Join the walls marked active, where they share height; the others are left empty.
fn join_active(walls: &[WallPlan], active: &[bool]) -> Vec<JoinedWall> {
    let meet = |a: usize, b: usize| active[a] && active[b] && walls[a].meets_in_height(&walls[b]);
    let n = walls.len();
    // Extend each wall's path at ends that meet another wall, so the walls overlap there.
    let mut paths: Vec<Vec<[f64; 2]>> = walls.iter().map(|w| w.path.clone()).collect();
    // (wall, other, corner, direction into the wall from the corner) for L joins.
    let mut corners: Vec<(usize, usize, [f64; 2], [f64; 2])> = Vec::new();
    // (stem wall, through wall) for T joins.
    let mut tees: Vec<(usize, usize)> = Vec::new();
    for a in 0..n {
        let pa = &walls[a].path;
        if pa.len() < 2 {
            continue;
        }
        for (end, inner) in [(0usize, 1usize), (pa.len() - 1, pa.len() - 2)] {
            let p = pa[end];
            for b in 0..n {
                if a == b || walls[b].path.len() < 2 || !meet(a, b) {
                    continue;
                }
                let pb = &walls[b].path;
                let (dist, _) = nearest(p, pb);
                if dist > MEET {
                    continue;
                }
                let into = unit(sub(pa[inner], p));
                // A wall running along the other from here (drawn over it, or a copy in
                // place) does not join it: it overlaps it (opo-rs#74).
                let (_, t) = nearest(p, pb);
                let seg = (t.floor() as usize).min(pb.len() - 2);
                let along = unit(sub(pb[seg + 1], pb[seg]));
                let cross = into[0] * along[1] - into[1] * along[0];
                let (t0, t1) = (t <= 1e-9, t >= (pb.len() - 1) as f64 - 1e-9);
                let away = if t0 {
                    Some(along)
                } else if t1 {
                    Some([-along[0], -along[1]])
                } else {
                    None
                };
                let overlaps = cross.abs() < 1e-9
                    && away.is_none_or(|w| into[0] * w[0] + into[1] * w[1] > 0.0);
                if overlaps {
                    continue;
                }
                let ext = walls[b].thickness + walls[a].thickness;
                let q = [p[0] - into[0] * ext, p[1] - into[1] * ext];
                paths[a][end] = q;
                let at_end = [pb[0], pb[pb.len() - 1]]
                    .iter()
                    .any(|e| ((e[0] - p[0]).powi(2) + (e[1] - p[1]).powi(2)).sqrt() <= MEET);
                if at_end {
                    corners.push((a, b, p, into));
                } else {
                    tees.push((a, b));
                }
            }
        }
    }
    let big = paths
        .iter()
        .flatten()
        .fold(0.0f64, |m, p| m.max(p[0].abs()).max(p[1].abs()))
        * 2.0
        + 10.0;
    let band = |i: usize, l: f64, r: f64| crate::ops::band_region(&paths[i], l, r);
    let mut lines = Lines::default();
    for (i, w) in walls.iter().enumerate() {
        let mut offs = vec![w.left, w.left - w.thickness];
        for (st, t, _, _) in &w.layers {
            offs.extend([w.left - st, w.left - st - t]);
        }
        lines.offsets(&paths[i], &offs);
    }
    let mut shapes: Vec<MultiPolygon<f64>> = (0..n)
        .map(|i| band(i, walls[i].left, walls[i].left - walls[i].thickness))
        .collect();
    // Layer shares overlap a hair (0.01 mm) across mitres, so layers of the same material
    // merge across a corner without a seam.
    let mut layer_shares = shapes.clone();
    // L joins: keep the wall's side of the mitre line.
    for &(a, b, c, into) in &corners {
        let other = corners
            .iter()
            .find(|(x, y, _, _)| *x == b && *y == a)
            .map(|t| t.3)
            .unwrap_or(into);
        let bis = unit([into[0] + other[0], into[1] + other[1]]);
        let line = if bis == [0.0, 0.0] {
            [-into[1], into[0]]
        } else {
            bis
        };
        let inside = [c[0] + into[0], c[1] + into[1]];
        lines.add(c, line);
        for g in [1e-5, -1e-5] {
            lines.add([c[0] - line[1] * g, c[1] + line[0] * g], line);
        }
        shapes[a] = shapes[a].intersection(&half_plane(c, line, inside, big, 0.0));
        layer_shares[a] = layer_shares[a].intersection(&half_plane(c, line, inside, big, 1e-5));
    }
    // T joins: the stem stops at the through wall's far face.
    let originals = shapes.clone();
    for &(a, b) in &tees {
        shapes[a] = shapes[a].difference(&originals[b]);
        // The stem's layers reach a hair into the through wall, so the outline closes over
        // the join.
        let core = band(
            b,
            walls[b].left - 1e-5,
            walls[b].left - walls[b].thickness + 1e-5,
        );
        layer_shares[a] = layer_shares[a].difference(&core);
        lines.offsets(
            &paths[b],
            &[
                walls[b].left - 1e-5,
                walls[b].left - walls[b].thickness + 1e-5,
            ],
        );
        // Drop pieces of the stem left beyond the through wall.
        let pa = &walls[a].path;
        let keep: Vec<Polygon<f64>> = shapes[a]
            .0
            .iter()
            .filter(|poly| {
                use geo::Intersects;
                pa.windows(2).any(|w| {
                    let mid = geo::Point::new((w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0);
                    poly.intersects(&mid)
                })
            })
            .cloned()
            .collect();
        if !keep.is_empty() {
            shapes[a] = MultiPolygon(keep);
        }
        // Only the layer pieces that touch the stem's share are kept.
        let share = shapes[a].clone();
        layer_shares[a] = MultiPolygon(
            layer_shares[a]
                .0
                .iter()
                .filter(|poly| {
                    use geo::Intersects;
                    share.intersects(*poly)
                })
                .cloned()
                .collect(),
        );
    }
    // Any other overlap: the wall listed first runs through.
    for a in 0..n {
        for b in 0..a {
            if !meet(a, b)
                || tees.contains(&(a, b))
                || tees.contains(&(b, a))
                || corners.iter().any(|c| c.0 == a && c.1 == b)
            {
                continue;
            }
            shapes[a] = shapes[a].difference(&shapes[b]);
            layer_shares[a] = layer_shares[a].difference(&shapes[b]);
        }
    }
    // Rounding of the polygon library: far below a micrometre at building sizes.
    let tol = (big * 2e-8).max(1e-7);
    (0..n)
        .map(|i| {
            let w = &walls[i];
            let layers = w
                .layers
                .iter()
                .map(|(s, t, m, f)| {
                    let l = w.left - s;
                    (
                        lines.snapped(&band(i, l, l - t).intersection(&layer_shares[i]), tol),
                        m.clone(),
                        f.clone(),
                    )
                })
                .collect();
            if !active[i] {
                return JoinedWall {
                    shape: MultiPolygon(Vec::new()),
                    layers: Vec::new(),
                    pieces: Vec::new(),
                };
            }
            JoinedWall {
                shape: lines.snapped(&shapes[i], tol),
                layers,
                pieces: Vec::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::Area;

    fn wall(path: Vec<[f64; 2]>, t: f64) -> WallPlan {
        WallPlan {
            path,
            left: t / 2.0,
            thickness: t,
            layers: vec![(0.0, t, Some("m".into()), Some("structure".into()))],
            bottom: 0.0,
            top: 3.0,
        }
    }

    #[test]
    fn an_l_corner_is_mitred_without_overlap_or_gap() {
        let w = [
            wall(vec![[0.0, 0.0], [4.0, 0.0]], 0.2),
            wall(vec![[0.0, 0.0], [0.0, 3.0]], 0.2),
        ];
        let j = join(&w);
        let total: f64 = j.iter().map(|x| x.shape.unsigned_area()).sum();
        // Outer 4.1 × 3.1 L minus the inner 3.9 × 2.9 rectangle.
        let expected = 4.1 * 3.1 - 3.9 * 2.9;
        assert!((total - expected).abs() < 1e-6, "{total} vs {expected}");
        let overlap = j[0].shape.intersection(&j[1].shape).unsigned_area();
        assert!(overlap < 1e-9);
    }

    #[test]
    fn joined_corners_are_exact() {
        // Two 230 mm walls of three layers meeting at a corner (opo-rs#69): every vertex lies
        // on the faces and layer lines to double precision, not the polygon library's grid.
        let w = |p: Vec<[f64; 2]>| WallPlan {
            path: p,
            left: 0.115,
            thickness: 0.23,
            layers: vec![
                (0.0, 0.015, None, None),
                (0.015, 0.2, None, None),
                (0.215, 0.015, None, None),
            ],
            bottom: 0.0,
            top: 3.0,
        };
        let j = join(&[
            w(vec![[0.0, 0.0], [5.0, 0.0]]),
            w(vec![[5.0, 0.0], [5.0, 4.0]]),
        ]);
        let on = |v: f64, xs: &[f64]| xs.iter().any(|x| (v - x).abs() < 1e-12);
        for c in j[0].shape.0[0].exterior().coords() {
            assert!(on(c.x, &[0.0, 4.885, 5.115]), "x {}", c.x);
            assert!(on(c.y, &[0.115, -0.115]), "y {}", c.y);
        }
        for c in j[1].shape.0[0].exterior().coords() {
            assert!(on(c.x, &[4.885, 5.115]), "x {}", c.x);
            assert!(on(c.y, &[0.115, -0.115, 4.0]), "y {}", c.y);
        }
        for c in j[1].layers[1].0.0[0].exterior().coords() {
            assert!(on(c.x, &[4.9, 5.1]), "core x {}", c.x);
        }
    }

    #[test]
    fn walls_on_the_same_path_let_the_first_run_through() {
        // A wall copied in place, or drawn again over the same line (opo-rs#74), either way.
        for back in [false, true] {
            let mut p = vec![[0.0, 0.0], [4.0, 0.0]];
            let a = wall(p.clone(), 0.3);
            if back {
                p.reverse();
            }
            let j = join(&[a, wall(p, 0.3)]);
            assert!((j[0].shape.unsigned_area() - 1.2).abs() < 1e-6, "{back}");
            assert!(j[1].shape.unsigned_area() < 1e-9, "{back}");
        }
        // Walls that continue each other in a line still meet square.
        let j = join(&[
            wall(vec![[0.0, 0.0], [4.0, 0.0]], 0.3),
            wall(vec![[4.0, 0.0], [8.0, 0.0]], 0.3),
        ]);
        assert!((j[0].shape.unsigned_area() - 1.2).abs() < 1e-6);
        assert!((j[1].shape.unsigned_area() - 1.2).abs() < 1e-6);
        // A wall drawn along part of another, from its middle, is an overlap too.
        let j = join(&[
            wall(vec![[0.0, 0.0], [4.0, 0.0]], 0.3),
            wall(vec![[2.0, 0.0], [6.0, 0.0]], 0.3),
        ]);
        assert!((j[1].shape.unsigned_area() - 0.6).abs() < 1e-6);
    }

    #[test]
    fn ends_that_nearly_meet_share_one_corner() {
        // Three walls whose ends lie within 1 mm (opo-rs#75): no two overlap.
        let w = [
            wall(vec![[8.0, 4.0], [6.0585, 0.0195]], 0.3),
            wall(vec![[0.0, 2.0], [6.0585, 0.0195]], 0.3),
            wall(vec![[2.0, 2.0635], [6.0582, 0.0188]], 0.3),
        ];
        let j = join(&w);
        for a in 0..3 {
            for b in 0..a {
                let o = j[a].shape.intersection(&j[b].shape).unsigned_area();
                assert!(o < 1e-7, "walls {a} and {b} share {o}");
            }
        }
        // Two walls at an L whose ends are 0.5 mm apart join without overlap.
        let j = join(&[
            wall(vec![[0.0, 0.0], [4.0, 0.0]], 0.2),
            wall(vec![[4.0005, 0.0], [4.0005, 3.0]], 0.2),
        ]);
        assert!(j[0].shape.intersection(&j[1].shape).unsigned_area() < 1e-9);
    }

    #[test]
    fn an_exact_difference_keeps_its_corners() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            MultiPolygon(vec![Polygon::new(
                LineString::from(vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]),
                vec![],
            )])
        };
        let d = difference_exact(&rect(0.0, -0.115, 5.0, 0.115), &rect(1.55, -0.3, 2.45, 0.3));
        assert_eq!(d.0.len(), 2);
        for c in d.0.iter().flat_map(|p| p.exterior().coords()) {
            assert!(
                [0.0, 1.55, 2.45, 5.0].contains(&c.x) && [-0.115, 0.115].contains(&c.y),
                "{c:?}"
            );
        }
    }

    #[test]
    fn walls_join_only_where_they_share_height() {
        let at = |path: Vec<[f64; 2]>, bottom: f64, top: f64| WallPlan {
            bottom,
            top,
            ..wall(path, 0.2)
        };
        // Walls of two storeys that cross in plan leave each other whole.
        let j = join(&[
            at(vec![[-2.0, 0.0], [2.0, 0.0]], 0.0, 3.0),
            at(vec![[0.0, -2.0], [0.0, 2.0]], 3.0, 6.0),
        ]);
        assert!((j[1].shape.unsigned_area() - 0.8).abs() < 1e-6);
        assert_eq!(j[1].pieces.len(), 1);
        // At an L corner of a 3 m and a 6 m wall, the tall one is mitred up to 3 m and is its
        // own band above.
        let j = join(&[
            at(vec![[0.0, 0.0], [4.0, 0.0]], 0.0, 3.0),
            at(vec![[0.0, 0.0], [0.0, 3.0]], 0.0, 6.0),
        ]);
        assert_eq!(j[0].pieces.len(), 1, "the low wall is one piece");
        let p = &j[1].pieces;
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!((p[0].0, p[0].1, p[1].0, p[1].1), (0.0, 3.0, 3.0, 6.0));
        assert!((p[0].2.unsigned_area() - j[1].shape.unsigned_area()).abs() < 1e-12);
        assert!(
            (p[1].2.unsigned_area() - 0.2 * 3.0).abs() < 1e-6,
            "alone above 3 m"
        );
        // Walls of the same height are one piece each.
        let j = join(&[
            at(vec![[0.0, 0.0], [4.0, 0.0]], 0.0, 3.0),
            at(vec![[0.0, 0.0], [0.0, 3.0]], 0.0, 3.0),
        ]);
        assert!(
            j.iter()
                .all(|w| w.pieces.len() == 1 && w.pieces[0].2 == w.shape)
        );
    }

    #[test]
    fn a_tee_stops_at_the_far_face() {
        let w = [
            wall(vec![[0.0, 0.0], [4.0, 0.0]], 0.3),
            wall(vec![[2.0, 0.0], [2.0, 3.0]], 0.1),
        ];
        let j = join(&w);
        assert!(
            (j[0].shape.unsigned_area() - 4.0 * 0.3).abs() < 1e-6,
            "through wall unchanged"
        );
        assert!(
            (j[1].shape.unsigned_area() - 0.1 * 2.85).abs() < 1e-6,
            "stem from the face"
        );
    }

    #[test]
    fn a_point_along_a_path_has_the_direction_of_its_segment() {
        let path = [[0.0, 0.0], [2.0, 0.0], [2.0, 3.0]];
        assert_eq!(point_at(&path, 1.0), ([1.0, 0.0], [1.0, 0.0]));
        assert_eq!(point_at(&path, 3.0), ([2.0, 1.0], [0.0, 1.0]));
        assert_eq!(point_at(&path, 9.0), ([2.0, 3.0], [0.0, 1.0]));
    }

    #[test]
    fn a_picked_point_is_located_along_the_path() {
        let path = [[0.0, 0.0], [2.0, 0.0], [2.0, 3.0]];
        let (along, off) = locate(&path, [1.5, 0.1]);
        assert!((along - 1.5).abs() < 1e-12 && (off - 0.1).abs() < 1e-12);
        let (along, off) = locate(&path, [2.1, 2.0]);
        assert!((along - 4.0).abs() < 1e-12 && (off - 0.1).abs() < 1e-12);
    }

    #[test]
    fn crossing_walls_let_the_first_run_through() {
        let w = [
            wall(vec![[-2.0, 0.0], [2.0, 0.0]], 0.2),
            wall(vec![[0.0, -2.0], [0.0, 2.0]], 0.2),
        ];
        let j = join(&w);
        assert!((j[0].shape.unsigned_area() - 0.8).abs() < 1e-6);
        assert!((j[1].shape.unsigned_area() - (0.8 - 0.04)).abs() < 1e-6);
    }
}
