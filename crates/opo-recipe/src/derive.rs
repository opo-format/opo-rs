//! Plans derived from 3D geometry (spec §4.6, derived representations): the horizontal cut
//! through the solids at the view's cut height, and the edges below it that are visible from
//! above. Plans made this way always match the model.

use std::collections::HashMap;

use geo::{BooleanOps, Coord, LineString, MultiPolygon, Polygon};

use opo_feel::Value;
use opo_model::{
    Derive, DrawingView, Lod, LodTable, Representation, RepresentationItem, TypeDefinition,
    Visibility,
};

use crate::Error;
use crate::geometry::Solid;
use crate::run::{Evaluation, resolve_material};

type V3 = [f64; 3];
/// A point rounded to micrometres, for matching shared vertices.
type Key3 = (i64, i64, i64);
/// An edge's two ends and the normals of the faces that meet there.
type EdgeFaces = (V3, V3, Vec<V3>);

/// A tiny offset so that a cut exactly through vertices (a cut at a tread's height) does not
/// produce degenerate pieces.
const NUDGE: f64 = 1.234e-7;

fn key2(p: [f64; 2]) -> (i64, i64) {
    ((p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64)
}

fn key3(p: V3) -> Key3 {
    (
        (p[0] * 1e6).round() as i64,
        (p[1] * 1e6).round() as i64,
        (p[2] * 1e6).round() as i64,
    )
}

/// The area where a horizontal plane at height `h` cuts a solid, as polygons in plan.
pub fn section(s: &Solid, h: f64) -> MultiPolygon<f64> {
    let h = h + NUDGE;
    let mut segs: Vec<[[f64; 2]; 2]> = Vec::new();
    for f in &s.faces {
        let p = [s.points[f[0]], s.points[f[1]], s.points[f[2]]];
        let d = [p[0][2] - h, p[1][2] - h, p[2][2] - h];
        let mut cut = Vec::new();
        for i in 0..3 {
            let (a, b) = (i, (i + 1) % 3);
            if (d[a] < 0.0) != (d[b] < 0.0) {
                let t = d[a] / (d[a] - d[b]);
                cut.push([
                    p[a][0] + t * (p[b][0] - p[a][0]),
                    p[a][1] + t * (p[b][1] - p[a][1]),
                ]);
            }
        }
        if cut.len() == 2 && key2(cut[0]) != key2(cut[1]) {
            segs.push([cut[0], cut[1]]);
        }
    }
    // Chain the segments into closed loops.
    let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, sg) in segs.iter().enumerate() {
        at.entry(key2(sg[0])).or_default().push(i);
        at.entry(key2(sg[1])).or_default().push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut out = MultiPolygon::<f64>(vec![]);
    for start in 0..segs.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut ring = vec![segs[start][0], segs[start][1]];
        loop {
            let end = key2(*ring.last().expect("two points"));
            if end == key2(ring[0]) {
                break;
            }
            let next = at
                .get(&end)
                .and_then(|l| l.iter().copied().find(|&j| !used[j]));
            let Some(j) = next else { break };
            used[j] = true;
            let sg = segs[j];
            ring.push(if key2(sg[0]) == end { sg[1] } else { sg[0] });
        }
        if ring.len() < 4 {
            continue;
        }
        let poly = Polygon::new(
            LineString::from(
                ring.iter()
                    .map(|p| Coord { x: p[0], y: p[1] })
                    .collect::<Vec<_>>(),
            ),
            vec![],
        );
        // Even-odd: a hole loop inside an outer loop removes its area.
        out = out.xor(&MultiPolygon(vec![poly]));
    }
    out
}

fn normal(a: V3, b: V3, c: V3) -> V3 {
    let (u, v) = (
        [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
        [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
    );
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if l < 1e-15 {
        [0.0; 3]
    } else {
        [n[0] / l, n[1] / l, n[2] / l]
    }
}

/// The edges of a solid where its faces meet at more than `angle` degrees (the edges a
/// drawing shows), plus any open edges.
pub fn feature_edges(s: &Solid, angle: f64) -> Vec<[V3; 2]> {
    let cos_max = angle.to_radians().cos();
    let mut edges: HashMap<(Key3, Key3), EdgeFaces> = HashMap::new();
    for f in &s.faces {
        let p = [s.points[f[0]], s.points[f[1]], s.points[f[2]]];
        let n = normal(p[0], p[1], p[2]);
        if n == [0.0; 3] {
            continue;
        }
        for i in 0..3 {
            let (a, b) = (p[i], p[(i + 1) % 3]);
            let (ka, kb) = (key3(a), key3(b));
            if ka == kb {
                continue;
            }
            let k = if ka < kb { (ka, kb) } else { (kb, ka) };
            edges.entry(k).or_insert((a, b, vec![])).2.push(n);
        }
    }
    let mut out: Vec<[V3; 2]> = edges
        .into_values()
        .filter(|(_, _, ns)| {
            let dot = |u: &[f64; 3], v: &[f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
            // Two faces turned back to back on one plane are a zero-thickness wall inside the
            // solid (a seam where two parts meet): they cancel and the edge is not shown.
            let mut left: Vec<[f64; 3]> = ns.clone();
            let mut cancelled = false;
            'cancel: loop {
                for i in 0..left.len() {
                    for j in i + 1..left.len() {
                        if dot(&left[i], &left[j]) < -cos_max {
                            left.swap_remove(j);
                            left.swap_remove(i);
                            cancelled = true;
                            continue 'cancel;
                        }
                    }
                }
                break;
            }
            if cancelled {
                // What remains: two faces that bend, or any other count, is an edge.
                return match left.len() {
                    0 => false,
                    2 => dot(&left[0], &left[1]) < cos_max,
                    _ => true,
                };
            }
            ns.len() != 2 || dot(&ns[0], &ns[1]) < cos_max
        })
        .map(|(a, b, _)| [a, b])
        .collect();
    out = without_interior_edges(s, out, cos_max);
    out.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// Takes off the edges that lie inside a flat patch of faces: where solids cut into pieces meet
/// on one plane, the corners of one piece do not meet those of the next (a T-junction), so the
/// edge between them has a face on one side only and would be drawn as an open edge. An edge is
/// interior when the point just beside it, on the plane, is covered by a face of that plane.
fn without_interior_edges(s: &Solid, edges: Vec<[V3; 2]>, cos_max: f64) -> Vec<[V3; 2]> {
    // The faces by where they are: a grid of cells a metre across.
    let cell = |v: f64| (v.floor()) as i64;
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    let mut info: Vec<(V3, f64)> = Vec::new();
    for (i, f) in s.faces.iter().enumerate() {
        let p = [s.points[f[0]], s.points[f[1]], s.points[f[2]]];
        let n = normal(p[0], p[1], p[2]);
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l == 0.0 {
            info.push(([0.0; 3], 0.0));
            continue;
        }
        let n = [n[0] / l, n[1] / l, n[2] / l];
        let d = n[0] * p[0][0] + n[1] * p[0][1] + n[2] * p[0][2];
        info.push((n, d));
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for q in &p {
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        for x in cell(lo[0])..=cell(hi[0]) {
            for y in cell(lo[1])..=cell(hi[1]) {
                for z in cell(lo[2])..=cell(hi[2]) {
                    grid.entry((x, y, z)).or_default().push(i);
                }
            }
        }
    }
    let sub = |a: V3, b: V3| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: V3, b: V3| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let inside = |f: &[usize], q: V3, n: V3| {
        let p = [s.points[f[0]], s.points[f[1]], s.points[f[2]]];
        (0..3).all(|i| {
            let (a, b) = (p[i], p[(i + 1) % 3]);
            dot(cross(sub(b, a), sub(q, a)), n) >= -1e-9
        })
    };
    // The faces on each edge, to know the side it is on.
    let mut on_edge: HashMap<(Key3, Key3), Vec<usize>> = HashMap::new();
    for (i, f) in s.faces.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (s.points[f[k]], s.points[f[(k + 1) % 3]]);
            let (ka, kb) = (key3(a), key3(b));
            if ka != kb {
                on_edge
                    .entry(if ka < kb { (ka, kb) } else { (kb, ka) })
                    .or_default()
                    .push(i);
            }
        }
    }
    edges
        .into_iter()
        .filter(|[a, b]| {
            let (ka, kb) = (key3(*a), key3(*b));
            let Some(fs) = on_edge.get(&if ka < kb { (ka, kb) } else { (kb, ka) }) else {
                return true;
            };
            if fs.len() != 1 {
                return true;
            }
            let i = fs[0];
            let (n, _) = info[i];
            if n == [0.0; 3] {
                return true;
            }
            // The side away from the face: across the edge, in the plane.
            let m = [
                (a[0] + b[0]) / 2.0,
                (a[1] + b[1]) / 2.0,
                (a[2] + b[2]) / 2.0,
            ];
            let e = sub(*b, *a);
            let mut out = cross(n, e);
            let l = dot(out, out).sqrt();
            if l == 0.0 {
                return true;
            }
            // Pointing away from the face's own third corner.
            let f = &s.faces[i];
            let third = f
                .iter()
                .map(|&v| s.points[v])
                .find(|p| key3(*p) != ka && key3(*p) != kb)
                .unwrap_or(m);
            if dot(out, sub(third, m)) > 0.0 {
                out = [-out[0], -out[1], -out[2]];
            }
            let eps = 1e-4;
            let q = [
                m[0] + out[0] / l * eps,
                m[1] + out[1] / l * eps,
                m[2] + out[2] / l * eps,
            ];
            // Covered on that side by another face of the plane (counted the same way round).
            let Some(near) = grid.get(&(cell(q[0]), cell(q[1]), cell(q[2]))) else {
                return true;
            };
            !near.iter().any(|&j| {
                j != i
                    && dot(info[j].0, n) > cos_max
                    && (dot(info[j].0, q) - info[j].1).abs() < 5e-4
                    && inside(&s.faces[j], q, info[j].0)
            })
        })
        .collect()
}

/// The edges of a solid where it turns from facing up to facing down (or sideways): the outline
/// of a smooth round body (a tube, a rail) seen from above, which has no edge where its faces
/// meet at an angle. Edges already drawn by [`feature_edges`] are left out.
pub fn silhouette_edges(s: &Solid, angle: f64) -> Vec<[V3; 2]> {
    let cos_max = angle.to_radians().cos();
    let mut edges: HashMap<(Key3, Key3), EdgeFaces> = HashMap::new();
    for f in &s.faces {
        let p = [s.points[f[0]], s.points[f[1]], s.points[f[2]]];
        let n = normal(p[0], p[1], p[2]);
        if n == [0.0; 3] {
            continue;
        }
        for i in 0..3 {
            let (a, b) = (p[i], p[(i + 1) % 3]);
            let (ka, kb) = (key3(a), key3(b));
            if ka == kb {
                continue;
            }
            let k = if ka < kb { (ka, kb) } else { (kb, ka) };
            edges.entry(k).or_insert((a, b, vec![])).2.push(n);
        }
    }
    let mut out: Vec<[V3; 2]> = edges
        .into_values()
        .filter(|(_, _, ns)| {
            ns.len() == 2
                && ns[0][0] * ns[1][0] + ns[0][1] * ns[1][1] + ns[0][2] * ns[1][2] >= cos_max
                && ns[0][2] * ns[1][2] < 0.0
        })
        .map(|(a, b, _)| [a, b])
        .collect();
    out.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// A height map of the geometry below a cut, seen from above.
struct DepthMap {
    min: [f64; 2],
    px: f64,
    w: usize,
    h: usize,
    z: Vec<f64>,
}

impl DepthMap {
    fn new(tris: &[[V3; 3]]) -> Option<Self> {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for t in tris {
            for p in t {
                lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                hi = [hi[0].max(p[0]), hi[1].max(p[1])];
            }
        }
        if lo[0] > hi[0] {
            return None;
        }
        let px = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 3000.0).max(1e-4);
        let (w, h) = (
            ((hi[0] - lo[0]) / px).ceil() as usize + 3,
            ((hi[1] - lo[1]) / px).ceil() as usize + 3,
        );
        let mut m = DepthMap {
            min: [lo[0] - px, lo[1] - px],
            px,
            w,
            h,
            z: vec![f64::NEG_INFINITY; w * h],
        };
        for t in tris {
            m.fill(t);
        }
        Some(m)
    }

    fn cell(&self, x: f64, y: f64) -> (isize, isize) {
        (
            ((x - self.min[0]) / self.px).floor() as isize,
            ((y - self.min[1]) / self.px).floor() as isize,
        )
    }

    fn fill(&mut self, t: &[V3; 3]) {
        let (x0, y0) = self.cell(
            t[0][0].min(t[1][0]).min(t[2][0]),
            t[0][1].min(t[1][1]).min(t[2][1]),
        );
        let (x1, y1) = self.cell(
            t[0][0].max(t[1][0]).max(t[2][0]),
            t[0][1].max(t[1][1]).max(t[2][1]),
        );
        let den =
            (t[1][1] - t[2][1]) * (t[0][0] - t[2][0]) + (t[2][0] - t[1][0]) * (t[0][1] - t[2][1]);
        if den.abs() < 1e-18 {
            return; // a vertical face: its top edge is drawn as an edge
        }
        for j in y0.max(0)..=y1.min(self.h as isize - 1) {
            for i in x0.max(0)..=x1.min(self.w as isize - 1) {
                let (x, y) = (
                    self.min[0] + (i as f64 + 0.5) * self.px,
                    self.min[1] + (j as f64 + 0.5) * self.px,
                );
                let a = ((t[1][1] - t[2][1]) * (x - t[2][0]) + (t[2][0] - t[1][0]) * (y - t[2][1]))
                    / den;
                let b = ((t[2][1] - t[0][1]) * (x - t[2][0]) + (t[0][0] - t[2][0]) * (y - t[2][1]))
                    / den;
                let c = 1.0 - a - b;
                if a < -1e-9 || b < -1e-9 || c < -1e-9 {
                    continue;
                }
                let z = a * t[0][2] + b * t[1][2] + c * t[2][2];
                let k = j as usize * self.w + i as usize;
                if z > self.z[k] {
                    self.z[k] = z;
                }
            }
        }
    }

    /// How steeply the surface at a point slopes (height change per metre), from the cells beside
    /// the point; steps larger than a steep slope (edges of other solids) are not counted.
    fn slope(&self, x: f64, y: f64) -> f64 {
        let (ci, cj) = self.cell(x, y);
        let at = |i: isize, j: isize| {
            if i < 0 || j < 0 || i >= self.w as isize || j >= self.h as isize {
                f64::NEG_INFINITY
            } else {
                self.z[j as usize * self.w + i as usize]
            }
        };
        let c = at(ci, cj);
        let mut g = 0.0f64;
        for (di, dj) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let n = at(ci + di, cj + dj);
            if c.is_finite() && n.is_finite() {
                let d = (n - c).abs() / self.px;
                if d < 6.0 {
                    g = g.max(d);
                }
            }
        }
        g
    }

    /// The lowest height in the 3×3 cells round a point (so an edge on the rim of a face counts
    /// as seen).
    fn low(&self, x: f64, y: f64) -> f64 {
        let (ci, cj) = self.cell(x, y);
        let mut z = f64::INFINITY;
        for j in cj - 1..=cj + 1 {
            for i in ci - 1..=ci + 1 {
                if i < 0 || j < 0 || i >= self.w as isize || j >= self.h as isize {
                    return f64::NEG_INFINITY;
                }
                z = z.min(self.z[j as usize * self.w + i as usize]);
            }
        }
        z
    }
}

/// The part of a triangle at or below height `h` (none, one or two triangles).
fn clip_tri(t: [V3; 3], h: f64) -> Vec<[V3; 3]> {
    let inside: Vec<bool> = t.iter().map(|p| p[2] <= h).collect();
    let n = inside.iter().filter(|x| **x).count();
    if n == 3 {
        return vec![t];
    }
    if n == 0 {
        return vec![];
    }
    let mut poly = Vec::new();
    for i in 0..3 {
        let (a, b) = (t[i], t[(i + 1) % 3]);
        if inside[i] {
            poly.push(a);
        }
        if inside[i] != inside[(i + 1) % 3] {
            let s = (h - a[2]) / (b[2] - a[2]);
            poly.push([a[0] + s * (b[0] - a[0]), a[1] + s * (b[1] - a[1]), h]);
        }
    }
    (1..poly.len() - 1)
        .map(|i| [poly[0], poly[i], poly[i + 1]])
        .collect()
}

/// The edge pieces at or below height `h` that are seen from above, as 2D lines in plan.
pub fn visible_edges_below(solids: &[&Solid], h: f64) -> Vec<[[f64; 2]; 2]> {
    visible_edges_below_groups(&[solids.to_vec()], h)
}

/// Like [`visible_edges_below`], with the solids in groups. The solids of one group are one
/// surface: an edge where two of them meet in a continuous surface is not an edge. Solids of
/// different groups hide each other as before, but where they meet their joint is an edge, also
/// when their faces are flush (a sash against a mullion). A joint that two groups both draw is
/// drawn once.
pub fn visible_edges_below_groups(groups: &[Vec<&Solid>], h: f64) -> Vec<[[f64; 2]; 2]> {
    let h = h + NUDGE;
    let solids: Vec<&Solid> = groups.iter().flatten().copied().collect();
    let solids = solids.as_slice();
    let mut tris = Vec::new();
    for s in solids {
        for f in &s.faces {
            tris.extend(clip_tri(
                [s.points[f[0]], s.points[f[1]], s.points[f[2]]],
                h,
            ));
        }
    }
    let Some(depth) = DepthMap::new(&tris) else {
        return vec![];
    };
    // The cut itself is a face that hides what is behind it: the surfaces below the cut are
    // seen from above through the cut's opening, so an edge inside the cut area (inside the
    // material) is covered, though nothing in the mesh lies between it and the eye.
    let cut_area = {
        let mut all = MultiPolygon::<f64>(vec![]);
        for s in solids {
            all = all.union(&section(s, h - NUDGE));
        }
        all
    };
    // An edge on the outline of the cut (the sides of a post, a thin baluster) is not inside it:
    // it is covered only if it is clear of the outline all round.
    let margin = 3e-3_f64.max(2.0 * depth.px);
    let covered = |x: f64, y: f64| {
        use geo::Contains;
        [
            [0.0, 0.0],
            [margin, 0.0],
            [-margin, 0.0],
            [0.0, margin],
            [0.0, -margin],
        ]
        .iter()
        .all(|d| cut_area.contains(&geo::Point::new(x + d[0], y + d[1])))
    };
    let tol = 1e-3 + 2.0 * depth.px;
    let mut out = Vec::new();
    // All the solids as one mesh, so an edge where two bodies meet in a continuous surface (the
    // underside of the steps of a stair, each a body of its own) is not an edge: the faces of the
    // two bodies at the seam cancel, as the faces of one body do.
    let merged: Vec<Solid> = groups
        .iter()
        .map(|group| {
            let mut points = Vec::new();
            let mut faces = Vec::new();
            for s in group {
                let base = points.len();
                points.extend(s.points.iter().copied());
                faces.extend(
                    s.faces
                        .iter()
                        .map(|f| [f[0] + base, f[1] + base, f[2] + base]),
                );
            }
            Solid { points, faces }
        })
        .collect();
    for s in &merged {
        let edges = feature_edges(s, 20.0)
            .into_iter()
            .chain(silhouette_edges(s, 20.0));
        for [mut a, mut b] in edges {
            // Clip to the part below the cut.
            if a[2] > h && b[2] > h {
                continue;
            }
            if a[2] > h || b[2] > h {
                if a[2] > h {
                    std::mem::swap(&mut a, &mut b);
                }
                let s = (h - a[2]) / (b[2] - a[2]);
                b = [a[0] + s * (b[0] - a[0]), a[1] + s * (b[1] - a[1]), h];
            }
            let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
            if len < 1e-6 {
                continue; // vertical: a point in plan
            }
            let n = ((len / (depth.px * 0.5)).ceil() as usize).max(1);
            let at = |k: usize| {
                let t = k as f64 / n as f64;
                [
                    a[0] + t * (b[0] - a[0]),
                    a[1] + t * (b[1] - a[1]),
                    a[2] + t * (b[2] - a[2]),
                ]
            };
            let mut run: Option<[f64; 2]> = None;
            let mut last = [a[0], a[1]];
            for k in 0..=n {
                let p = at(k);
                let seen = p[2] + tol + 1.5 * depth.px * depth.slope(p[0], p[1])
                    >= depth.low(p[0], p[1])
                    && !covered(p[0], p[1]);
                match (seen, run) {
                    (true, None) => run = Some([p[0], p[1]]),
                    (false, Some(r)) => {
                        out.push([r, last]);
                        run = None;
                    }
                    _ => {}
                }
                last = [p[0], p[1]];
            }
            if let Some(r) = run {
                out.push([r, last]);
            }
        }
    }
    out.retain(|[p, q]| (p[0] - q[0]).abs() + (p[1] - q[1]).abs() > 1e-6);
    if groups.len() > 1 {
        out = merge_collinear(out, tol);
    }
    out
}

/// Lines on one straight line that overlap or touch become one line, so a joint that two groups
/// both draw is drawn once.
fn merge_collinear(lines: Vec<[[f64; 2]; 2]>, tol: f64) -> Vec<[[f64; 2]; 2]> {
    use std::collections::BTreeMap;
    /// A piece of a line: its parameter range along the line and the end points there.
    type Piece = (f64, f64, [f64; 2], [f64; 2]);
    let step = tol.max(1e-6);
    // The lines with the same direction (an angle in [0, pi), in steps of tol / 10) and the same
    // distance from the origin (in steps of tol).
    let mut buckets: BTreeMap<(i64, i64), Vec<Piece>> = BTreeMap::new();
    for [a, b] in lines {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        let (mut ux, mut uy) = (dx / len, dy / len);
        if uy < -1e-12 || (uy.abs() <= 1e-12 && ux < 0.0) {
            ux = -ux;
            uy = -uy;
        }
        let dist = -a[0] * uy + a[1] * ux;
        let (ta, tb) = (a[0] * ux + a[1] * uy, b[0] * ux + b[1] * uy);
        let piece = if ta <= tb {
            (ta, tb, a, b)
        } else {
            (tb, ta, b, a)
        };
        let key = (
            (uy.atan2(ux) / (step / 10.0)).round() as i64,
            (dist / step).round() as i64,
        );
        buckets.entry(key).or_default().push(piece);
    }
    let mut out = Vec::new();
    for (_, mut pieces) in buckets {
        pieces.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut cur: Option<Piece> = None;
        for piece in pieces {
            cur = match cur {
                Some((lo, hi, from, to)) if piece.0 <= hi + step => Some(if piece.1 > hi {
                    (lo, piece.1, from, piece.3)
                } else {
                    (lo, hi, from, to)
                }),
                Some((_, _, from, to)) => {
                    out.push([from, to]);
                    Some(piece)
                }
                None => Some(piece),
            };
        }
        if let Some((_, _, from, to)) = cur {
            out.push([from, to]);
        }
    }
    out
}

/// Lines in plan, as pairs of end points.
pub type Lines2 = Vec<[[f64; 2]; 2]>;

/// Split 3D edges into the parts that are seen from above and the parts that are covered by
/// `occluders` (their surfaces, seen from above), as 2D lines in plan: `(seen, covered)`. A part
/// of an edge is covered where a surface of an occluder lies above it, so edges under a slab are
/// covered and the same edges under a hole in it are not. Nothing is cut at a height; vertical
/// edges (a point in plan) are left out. Use this to draw what lies under a floor in the
/// `hidden` class instead of leaving it out.
pub fn split_edges_by_cover(edges: &[[V3; 2]], occluders: &[&Solid]) -> (Lines2, Lines2) {
    let mut tris = Vec::new();
    for s in occluders {
        for f in &s.faces {
            tris.push([s.points[f[0]], s.points[f[1]], s.points[f[2]]]);
        }
    }
    let Some(depth) = DepthMap::new(&tris) else {
        let all = edges
            .iter()
            .filter(|[a, b]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 1e-6)
            .map(|[a, b]| [[a[0], a[1]], [b[0], b[1]]])
            .collect();
        return (all, Vec::new());
    };
    let tol = 1e-3 + 2.0 * depth.px;
    let (mut seen, mut covered) = (Vec::new(), Vec::new());
    for &[a, b] in edges {
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if len < 1e-6 {
            continue;
        }
        let n = ((len / (depth.px * 0.5)).ceil() as usize).max(1);
        // Runs of the edge of one kind: (is it seen, where it starts, where it has got to).
        let mut run: Option<(bool, [f64; 2])> = None;
        let mut last = [a[0], a[1]];
        for k in 0..=n {
            let t = k as f64 / n as f64;
            let p = [
                a[0] + t * (b[0] - a[0]),
                a[1] + t * (b[1] - a[1]),
                a[2] + t * (b[2] - a[2]),
            ];
            let here = p[2] + tol >= depth.low(p[0], p[1]);
            match run {
                Some((was, start)) if was != here => {
                    let piece = [start, last];
                    if was { &mut seen } else { &mut covered }.push(piece);
                    run = Some((here, last));
                }
                None => run = Some((here, [p[0], p[1]])),
                _ => {}
            }
            last = [p[0], p[1]];
        }
        if let Some((was, start)) = run {
            if was { &mut seen } else { &mut covered }.push([start, last]);
        }
    }
    let long = |[p, q]: &[[f64; 2]; 2]| (p[0] - q[0]).abs() + (p[1] - q[1]).abs() > 1e-6;
    seen.retain(long);
    covered.retain(long);
    (seen, covered)
}

/// The view's cut height (`view.cut_height`, 1.2 m by default).
pub fn cut_height(ev: &Evaluation) -> f64 {
    match ev.eval("view.cut_height") {
        Ok(Value::Number(x)) => x,
        _ => 1.2,
    }
}

/// The height a derived plan is cut at: its own `derive.cut_height` where it has one and it
/// gives a number (proposal 0056), else the view's ([`cut_height`]).
pub fn plan_cut_height(ev: &Evaluation, d: &Derive) -> f64 {
    if let Some(expr) = &d.cut_height {
        if let Ok(Value::Number(x)) = ev.eval(expr) {
            if x.is_finite() && x >= 0.0 {
                return x;
            }
        }
    }
    cut_height(ev)
}

/// The items of the source representation a derived representation is made from: every item
/// except voids, excluded parts, and
/// parts whose category the level-of-detail table hides or draws as a symbol in `view`
/// (proposal 0005). The level is the source representation's.
pub fn source_items<'a>(
    def: &'a TypeDefinition,
    d: &'a Derive,
    view: Option<DrawingView>,
    table: &'a LodTable,
) -> Result<Vec<&'a RepresentationItem>, Error> {
    items_of(def, d, view, table)
}

fn items_of<'a>(
    def: &'a TypeDefinition,
    d: &'a Derive,
    view: Option<DrawingView>,
    table: &'a LodTable,
) -> Result<Vec<&'a RepresentationItem>, Error> {
    let from = def
        .representation(&d.from)
        .ok_or_else(|| Error::Op(format!("derived from a missing representation {}", d.from)))?;
    // Where the source has layer items (`role: layer_solid`, decision 0031) its cuts are made of them
    // alone: the body of the 3D is one solid whose layers are hatched, not cut twice.
    let has_layers = from
        .items
        .iter()
        .flatten()
        .any(|i| i.role.as_deref() == Some("layer_solid"));
    Ok(from
        .items
        .iter()
        .flatten()
        .filter(|item| {
            (!has_layers || item.role.as_deref() == Some("layer_solid")) && {
                let hidden = view.is_some_and(|v| {
                    table.resolve(item.category, v, from.lod, d.lod_exceptions.as_ref())
                        != Visibility::Show
                });
                !hidden
                    && item.role.as_deref() != Some("void")
                    && !d
                        .exclude_parts
                        .iter()
                        .flatten()
                        .any(|p| item.part.as_deref() == Some(p.as_str()))
            }
        })
        .collect())
}

/// The solids a derived representation is made from, with their material keys: the solids of
/// [`source_items`].
pub fn source_solids(
    def: &TypeDefinition,
    ev: &Evaluation,
    d: &Derive,
    view: Option<DrawingView>,
    table: &LodTable,
) -> Result<Vec<(Solid, Option<String>)>, Error> {
    let mut out = Vec::new();
    for item in source_items(def, d, view, table)? {
        for g in ev.items(&item.geometry)? {
            let Some(s) = g.solid() else { continue };
            let key = match resolve_material(item, &ev.env, &g)? {
                Some(Value::String(k)) if !k.is_empty() => Some(k),
                _ => None,
            };
            out.push((s.clone(), key));
        }
    }
    Ok(out)
}

/// The solids a derived elevation is made from, in groups that are one surface each (see
/// [`visible_edges_below_groups`]): the solids of one item are a group; so are the layer solids
/// of a wall, a slab or a roof (one body whose layers are hatched), and so are the items of one
/// category and one material that is concrete (cast in one piece: a flight and its landing, a
/// footing under its wall). Everything else is a group of its own, so the joints between parts of
/// an object (a frame and a sash, a door and its carcass) are lines.
pub fn source_groups(
    def: &TypeDefinition,
    ev: &Evaluation,
    d: &Derive,
    view: Option<DrawingView>,
    table: &LodTable,
) -> Result<Vec<Vec<Solid>>, Error> {
    groups_of_items(def, ev, &source_items(def, d, view, table)?)
}

/// The solids of some representation items in groups (see [`source_groups`]).
pub fn groups_of_items(
    def: &TypeDefinition,
    ev: &Evaluation,
    items: &[&RepresentationItem],
) -> Result<Vec<Vec<Solid>>, Error> {
    let mut keys: Vec<String> = Vec::new();
    let mut groups: Vec<Vec<Solid>> = Vec::new();
    for (n, item) in items.iter().copied().enumerate() {
        for g in ev.items(&item.geometry)? {
            let Some(s) = g.solid() else { continue };
            let material = match resolve_material(item, &ev.env, &g)? {
                Some(Value::String(k)) if !k.is_empty() => Some(k),
                _ => None,
            };
            let cast = material.as_ref().is_some_and(|m| {
                def.materials
                    .iter()
                    .flatten()
                    .any(|(k, mat)| k == m && mat.category == opo_model::MaterialCategory::Concrete)
            });
            let key = if item.role.as_deref() == Some("layer_solid") {
                "layers".to_string()
            } else if cast {
                format!("cast:{}:{:?}", material.unwrap_or_default(), item.category)
            } else {
                format!("item:{n}")
            };
            match keys.iter().position(|k| *k == key) {
                Some(i) => groups[i].push(s.clone()),
                None => {
                    keys.push(key);
                    groups.push(vec![s.clone()]);
                }
            }
        }
    }
    Ok(groups)
}

/// Whether an overlay item of a derived representation is drawn: an item with a category is
/// the symbol for that category, drawn only where the table says `symbol` (proposal 0005);
/// an item without one is always drawn.
pub fn overlay_shown(
    item: &RepresentationItem,
    d: &Derive,
    view: Option<DrawingView>,
    lod: Lod,
    table: &LodTable,
) -> bool {
    match (item.category, view) {
        (Some(_), Some(v)) => {
            table.resolve(item.category, v, lod, d.lod_exceptions.as_ref()) == Visibility::Symbol
        }
        _ => true,
    }
}

/// A representation's items and the overlay items it draws (see [`overlay_shown`]).
pub fn drawn_items<'a>(
    rep: &'a Representation,
    table: &'a LodTable,
) -> impl Iterator<Item = &'a RepresentationItem> + 'a {
    let view = DrawingView::of(rep.context);
    rep.items
        .iter()
        .flatten()
        .chain(
            rep.overlay
                .iter()
                .flatten()
                .filter(move |i| match &rep.derive {
                    Some(d) => overlay_shown(i, d, view, rep.lod, table),
                    None => true,
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::Area;

    #[test]
    fn a_seam_inside_a_flat_face_is_not_a_feature_edge() {
        // A square sheet of two triangles with a zero-thickness wall standing on its diagonal
        // (two faces back to back): the diagonal is not an edge of the shape.
        let s = Solid {
            points: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.5, 0.5, 1.0],
            ],
            faces: vec![[0, 1, 2], [0, 2, 3], [0, 2, 4], [2, 0, 4]],
        };
        let edges = feature_edges(&s, 20.0);
        let diagonal = |e: &[[f64; 3]; 2]| {
            e.iter().any(|p| p[0] == 0.0 && p[1] == 0.0)
                && e.iter().any(|p| p[0] == 1.0 && p[1] == 1.0)
        };
        assert!(!edges.iter().any(diagonal), "{edges:?}");
        // The sheet's own border is still there.
        assert!(edges.iter().any(|e| e.iter().all(|p| p[1] == 0.0)));
    }

    fn cube(x0: f64, z0: f64, size: f64) -> Solid {
        let p = |x: f64, y: f64, z: f64| [x0 + x * size, x0 + y * size, z0 + z * size];
        let points = vec![
            p(0.0, 0.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(1.0, 1.0, 0.0),
            p(0.0, 1.0, 0.0),
            p(0.0, 0.0, 1.0),
            p(1.0, 0.0, 1.0),
            p(1.0, 1.0, 1.0),
            p(0.0, 1.0, 1.0),
        ];
        let faces = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        Solid::new(points, faces)
    }

    fn slab(x0: f64, x1: f64) -> Solid {
        let mut c = cube(0.0, 0.0, 1.0);
        for p in &mut c.points {
            p[0] = x0 + p[0] * (x1 - x0);
        }
        c
    }

    #[test]
    fn pieces_that_meet_on_one_plane_with_unmatched_corners_have_no_edge_between_them() {
        // A square and, beside it, two rectangles that split its side in two (a T-junction): the
        // line between them is inside a flat patch, so it is not an edge.
        let pts = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 0.5, 0.0],
            [1.0, 0.5, 0.0],
            [2.0, 1.0, 0.0],
        ];
        let faces = vec![
            [0, 1, 2],
            [0, 2, 3],
            [1, 4, 5],
            [1, 5, 6],
            [6, 5, 7],
            [6, 7, 2],
        ];
        let s = Solid::new(pts, faces);
        let lines = feature_edges(&s, 20.0);
        let seam = |l: &[[f64; 3]; 2]| l.iter().all(|p| (p[0] - 1.0).abs() < 1e-9);
        assert!(!lines.iter().any(seam), "{lines:?}");
        // Its outline is still there.
        assert!(lines.iter().any(|l| l.iter().all(|p| p[1].abs() < 1e-9)));
    }

    #[test]
    fn two_bodies_that_meet_in_one_surface_have_no_edge_at_the_seam() {
        // Two blocks side by side, as the steps of a stair with a smooth underside: the line
        // where their tops meet is not an edge.
        let (a, b) = (slab(0.0, 1.0), slab(1.0, 2.0));
        let lines = visible_edges_below(&[&a, &b], 10.0);
        let seam = |l: &[[f64; 2]; 2]| (l[0][0] - 1.0).abs() < 1e-6 && (l[1][0] - 1.0).abs() < 1e-6;
        assert!(!lines.iter().any(seam), "{lines:?}");
        // The outline of the two together is still drawn.
        assert!(lines.iter().any(|l| l.iter().all(|p| p[0].abs() < 1e-6)));
        assert!(
            lines
                .iter()
                .any(|l| l.iter().all(|p| (p[0] - 2.0).abs() < 1e-6))
        );
    }

    #[test]
    fn two_groups_that_meet_in_one_surface_have_their_joint_drawn_once() {
        // The same two blocks as two parts (a sash against a mullion): the joint is an edge, and
        // the two groups that both draw it give one line.
        let (a, b) = (slab(0.0, 1.0), slab(1.0, 2.0));
        let lines = visible_edges_below_groups(&[vec![&a], vec![&b]], 10.0);
        let seam = |l: &[[f64; 2]; 2]| (l[0][0] - 1.0).abs() < 1e-6 && (l[1][0] - 1.0).abs() < 1e-6;
        assert_eq!(lines.iter().filter(|l| seam(l)).count(), 1, "{lines:?}");
        // As one group they are one surface again.
        let one = visible_edges_below_groups(&[vec![&a, &b]], 10.0);
        assert!(!one.iter().any(seam), "{one:?}");
        // The outline is the same either way.
        assert!(lines.iter().any(|l| l.iter().all(|p| p[0].abs() < 1e-6)));
    }

    #[test]
    fn no_line_of_a_grouped_view_lies_outside_the_outline_of_the_solids() {
        // Parts of different length, one sticking out at the end: every line stays inside the
        // box of the solids (x and y of the view).
        let (a, b, c) = (slab(0.0, 2.0), slab(2.0, 3.0), slab(-0.5, 0.0));
        let lines = visible_edges_below_groups(&[vec![&a], vec![&b], vec![&c]], 10.0);
        assert!(!lines.is_empty());
        for l in &lines {
            for p in l {
                assert!(p[0] >= -0.5 - 1e-9 && p[0] <= 3.0 + 1e-9, "{l:?}");
            }
        }
    }

    #[test]
    fn a_cut_through_a_cube_is_its_square() {
        let c = cube(0.0, 0.0, 2.0);
        assert!((section(&c, 1.0).unsigned_area() - 4.0).abs() < 1e-9);
        assert_eq!(section(&c, 3.0).0.len(), 0, "above the cube");
        assert_eq!(
            feature_edges(&c, 20.0).len(),
            12,
            "the diagonals are not drawn"
        );
    }

    #[test]
    fn hidden_edges_are_left_out() {
        // A small cube under a big one's overhang is hidden; the big one's outline is seen.
        let big = cube(0.0, 1.0, 2.0);
        let small = cube(0.5, 0.0, 0.5);
        let lines = visible_edges_below(&[&big, &small], 10.0);
        let total: f64 = lines
            .iter()
            .map(|[p, q]| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt())
            .sum();
        assert!(
            (total - 16.0).abs() < 0.05,
            "two squares of 2 m seen from above: {total}"
        );
        let no_cut = visible_edges_below(&[&small], 10.0);
        assert!(!no_cut.is_empty(), "alone, the small cube is seen");
    }

    #[test]
    fn a_smooth_round_rail_is_drawn_by_its_outline() {
        // A rail of 32 flat sides (11 degrees between them, so no edge of its own is drawn), 1 m
        // long along x: seen from above it is the two lines of its outline, 0.1 m apart.
        let (n, r) = (32, 0.05);
        let mut points = Vec::new();
        for end in [0.0, 1.0] {
            for i in 0..n {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                points.push([end, r * a.cos(), 1.0 + r * a.sin()]);
            }
        }
        let mut faces = Vec::new();
        for i in 0..n {
            let j = (i + 1) % n;
            faces.push([i, j, n + i]);
            faces.push([j, n + j, n + i]);
        }
        let rail = Solid::new(points, faces);
        let lines = visible_edges_below(&[&rail], 10.0);
        let along: f64 = lines
            .iter()
            .filter(|[p, q]| (p[1] - q[1]).abs() < 1e-9 && p[1].abs() > r * 0.99)
            .map(|[p, q]| (p[0] - q[0]).abs())
            .sum();
        assert!(
            (along - 2.0).abs() < 0.05,
            "two outline lines of 1 m: {along}"
        );
    }

    #[test]
    fn the_sides_of_a_thin_post_cut_through_are_still_drawn() {
        // A post 2 cm square, cut at half its height: its sides lie on the outline of the cut,
        // not inside it, so they are drawn (a baluster in a plan of a stair).
        let post = cube(0.0, 0.0, 0.02);
        let tall = {
            let mut p = post.clone();
            for v in &mut p.points {
                v[2] *= 50.0;
            }
            p
        };
        let lines = visible_edges_below(&[&tall], 0.5);
        let total: f64 = lines
            .iter()
            .map(|[p, q]| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt())
            .sum();
        assert!((total - 0.08).abs() < 0.005, "four sides of 2 cm: {total}");
    }

    #[test]
    fn edges_under_a_slab_are_covered_and_those_under_a_hole_are_not() {
        // A slab 0..4 square with its top at z 3 and a hole 1..2 square, and two edges below
        // it: one under the slab (x 0.2..0.8) and one under the hole (x 1.2..1.8).
        let (lo, hi, h1) = (0.0, 4.0, 3.0);
        let mut pts = Vec::new();
        let mut faces = Vec::new();
        // Top and underside as two rings of triangles around the hole: a quad strip is enough.
        let quad =
            |pts: &mut Vec<[f64; 3]>, faces: &mut Vec<[usize; 3]>, a: [f64; 2], b: [f64; 2]| {
                let base = pts.len();
                for (x, y) in [(a[0], a[1]), (b[0], a[1]), (b[0], b[1]), (a[0], b[1])] {
                    pts.push([x, y, h1]);
                }
                faces.push([base, base + 1, base + 2]);
                faces.push([base, base + 2, base + 3]);
            };
        // The top face in four rectangles around the hole.
        quad(&mut pts, &mut faces, [lo, lo], [hi, 1.0]);
        quad(&mut pts, &mut faces, [lo, 2.0], [hi, hi]);
        quad(&mut pts, &mut faces, [lo, 1.0], [1.0, 2.0]);
        quad(&mut pts, &mut faces, [2.0, 1.0], [hi, 2.0]);
        let slab = Solid { points: pts, faces };
        let under_slab = [[0.2, 0.5, 0.0], [0.8, 0.5, 0.0]];
        let under_hole = [[1.2, 1.5, 0.0], [1.8, 1.5, 0.0]];
        let (seen, covered) = split_edges_by_cover(&[under_slab, under_hole], &[&slab]);
        let length = |l: &[[[f64; 2]; 2]]| -> f64 {
            l.iter()
                .map(|[p, q]| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt())
                .sum()
        };
        assert!((length(&covered) - 0.6).abs() < 0.02, "covered {covered:?}");
        assert!((length(&seen) - 0.6).abs() < 0.02, "seen {seen:?}");
        assert!(covered.iter().all(|[p, _]| p[0] < 1.0), "{covered:?}");
        assert!(seen.iter().all(|[p, _]| p[0] > 1.0), "{seen:?}");
    }

    #[test]
    fn edges_inside_the_cut_are_covered_by_it() {
        // A small cube inside a big one: the cut through the big one is a face between the eye
        // and the small cube, so its edges are not drawn (they were, as the mesh below the cut
        // has no face over the opening). Only the big cube's outline at the bottom is seen.
        let big = cube(0.0, 0.0, 4.0);
        let small = cube(1.0, 0.0, 1.0);
        let lines = visible_edges_below(&[&big, &small], 2.0);
        let total: f64 = lines
            .iter()
            .map(|[p, q]| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt())
            .sum();
        assert!(
            (total - 16.0).abs() < 0.05,
            "the outline of a square of 4 m only: {total}"
        );
        // Alone, with no cut over it, the small cube is seen.
        assert!(!visible_edges_below(&[&small], 2.0).is_empty());
    }
}
