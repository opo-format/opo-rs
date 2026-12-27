//! Convex solids for the cuts between elements that are not vertical prisms (proposal 0011):
//! sloped slabs and roofs. A layer is a union of convex polyhedra (a flat loop split into
//! triangles, each swept along the extrusion vector). The part of a convex solid that another
//! convex solid does not cover is a union of convex pieces, found by clipping with the faces
//! of the other; volumes follow from the faces. Straight-edged loops only.

use geo::{Coord, LineString, Polygon};

use crate::exact::{Body, Loop};

const EPS: f64 = 1e-9;

type V = [f64; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn norm(a: V) -> f64 {
    dot(a, a).sqrt()
}

/// A convex polyhedron: faces as polygons of points, counter-clockwise seen from outside.
#[derive(Debug, Clone, PartialEq)]
pub struct Convex {
    faces: Vec<Vec<V>>,
}

/// The outward normal (not unit) of a face, by Newell's method.
fn face_normal(f: &[V]) -> V {
    let mut n = [0.0; 3];
    for i in 0..f.len() {
        let (a, b) = (f[i], f[(i + 1) % f.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

impl Convex {
    /// The faces: flat polygons of corners, counter-clockwise seen from outside.
    pub(crate) fn faces(&self) -> &[Vec<V>] {
        &self.faces
    }

    /// A triangle swept along `d`.
    pub fn prism(t: [V; 3], d: V) -> Convex {
        let u: Vec<V> = t.iter().map(|p| add(*p, d)).collect();
        let mut faces = vec![
            vec![t[0], t[1], t[2]],
            vec![u[0], u[1], u[2]],
            vec![t[0], t[1], u[1], u[0]],
            vec![t[1], t[2], u[2], u[1]],
            vec![t[2], t[0], u[0], u[2]],
        ];
        let c = scale(
            t.iter().chain(&u).fold([0.0; 3], |a, p| add(a, *p)),
            1.0 / 6.0,
        );
        for f in &mut faces {
            if dot(face_normal(f), sub(f[0], c)) < 0.0 {
                f.reverse();
            }
        }
        Convex { faces }
    }

    /// A convex flat polygon `ring` (corners in order, either way round) swept along `d`: one
    /// convex solid with a face for each side, for a drawing of a round bar as chords. `None`
    /// if the polygon has fewer than three corners or `d` lies in its plane.
    pub fn polygon_prism(ring: &[V], d: V) -> Option<Convex> {
        if ring.len() < 3 {
            return None;
        }
        let u: Vec<V> = ring.iter().map(|p| add(*p, d)).collect();
        let mut faces = vec![ring.to_vec(), u.clone()];
        for i in 0..ring.len() {
            let j = (i + 1) % ring.len();
            faces.push(vec![ring[i], ring[j], u[j], u[i]]);
        }
        let c = scale(
            ring.iter().chain(&u).fold([0.0; 3], |a, p| add(a, *p)),
            1.0 / (2 * ring.len()) as f64,
        );
        for f in &mut faces {
            let n = face_normal(f);
            if norm(n) < 1e-12 {
                return None;
            }
            if dot(n, sub(f[0], c)) < 0.0 {
                f.reverse();
            }
        }
        let s = Convex { faces };
        (s.volume() > 1e-12).then_some(s)
    }

    /// The convex hull of a few points (at most a dozen: every triple is tried as a face), or
    /// `None` if they lie in one plane. For measuring bodies that are nearly convex pieces, a
    /// slice of a revolution or of a loft.
    pub fn hull(points: &[V]) -> Option<Convex> {
        let mut pts: Vec<V> = Vec::new();
        for p in points {
            if !pts.iter().any(|q| norm(sub(*q, *p)) < 1e-9) {
                pts.push(*p);
            }
        }
        let n = pts.len();
        let mut seen: Vec<Vec<usize>> = Vec::new();
        let mut faces: Vec<Vec<V>> = Vec::new();
        for i in 0..n {
            for j in i + 1..n {
                for k in j + 1..n {
                    let nv = cross(sub(pts[j], pts[i]), sub(pts[k], pts[i]));
                    let len = norm(nv);
                    if len < 1e-12 {
                        continue;
                    }
                    let nv = scale(nv, 1.0 / len);
                    let side = |p: &V| dot(nv, sub(*p, pts[i]));
                    let (above, below) = (
                        pts.iter().any(|p| side(p) > 1e-9),
                        pts.iter().any(|p| side(p) < -1e-9),
                    );
                    if above && below {
                        continue;
                    }
                    let on: Vec<usize> = (0..n).filter(|&m| side(&pts[m]).abs() <= 1e-9).collect();
                    if seen.contains(&on) {
                        continue;
                    }
                    seen.push(on.clone());
                    // Outward normal: away from the other points.
                    let out = if above { scale(nv, -1.0) } else { nv };
                    let c = scale(
                        on.iter().fold([0.0; 3], |a, &m| add(a, pts[m])),
                        1.0 / on.len() as f64,
                    );
                    let u = {
                        let e = sub(pts[on[0]], c);
                        scale(e, 1.0 / norm(e).max(1e-12))
                    };
                    let v = cross(out, u);
                    let mut ring: Vec<(f64, V)> = on
                        .iter()
                        .map(|&m| {
                            let d = sub(pts[m], c);
                            (dot(d, v).atan2(dot(d, u)), pts[m])
                        })
                        .collect();
                    ring.sort_by(|a, b| a.0.total_cmp(&b.0));
                    faces.push(ring.into_iter().map(|(_, p)| p).collect());
                }
            }
        }
        (faces.len() >= 4).then_some(Convex { faces })
    }

    /// The volume.
    pub fn volume(&self) -> f64 {
        let mut v = 0.0;
        for f in &self.faces {
            for i in 1..f.len().saturating_sub(1) {
                v += dot(f[0], cross(f[i], f[i + 1]));
            }
        }
        v / 6.0
    }

    /// The faces as triangles, counter-clockwise seen from outside.
    pub fn triangles(&self) -> Vec<[V; 3]> {
        let mut out = Vec::new();
        for f in &self.faces {
            for i in 1..f.len().saturating_sub(1) {
                out.push([f[0], f[i], f[i + 1]]);
            }
        }
        out
    }

    /// Lowest and highest corner, and the box in plan: `[min, max]`.
    pub fn bounds(&self) -> [V; 2] {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in self.faces.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        [lo, hi]
    }

    /// The corners of the solid.
    pub fn points(&self) -> impl Iterator<Item = V> + '_ {
        self.faces.iter().flatten().copied()
    }

    /// The part with `n·p <= c`, if it has volume.
    pub fn clipped(&self, n: V, c: f64) -> Option<Convex> {
        self.clip(n, c)
    }

    /// The part with `n·p <= c`, if it has volume.
    fn clip(&self, n: V, c: f64) -> Option<Convex> {
        let mut faces: Vec<Vec<V>> = Vec::new();
        let mut on: Vec<V> = Vec::new();
        for f in &self.faces {
            let s: Vec<f64> = f.iter().map(|p| dot(n, *p) - c).collect();
            let mut out: Vec<V> = Vec::new();
            for i in 0..f.len() {
                let j = (i + 1) % f.len();
                let (a, b, sa, sb) = (f[i], f[j], s[i], s[j]);
                if sa <= EPS {
                    out.push(a);
                    if sa.abs() <= EPS {
                        on.push(a);
                    }
                }
                if (sa < -EPS && sb > EPS) || (sa > EPS && sb < -EPS) {
                    let t = sa / (sa - sb);
                    let p = add(a, scale(sub(b, a), t));
                    out.push(p);
                    on.push(p);
                }
            }
            if out.len() >= 3 && norm(face_normal(&out)) > EPS * EPS {
                faces.push(out);
            }
        }
        // The cap on the plane.
        let mut pts: Vec<V> = Vec::new();
        for p in on {
            if !pts.iter().any(|q| norm(sub(*q, p)) < 1e-7) {
                pts.push(p);
            }
        }
        // A face of the solid already lies on the plane: it is the cap.
        let capped = self.faces.iter().any(|f| {
            f.iter()
                .all(|p| (dot(n, *p) - c).abs() <= EPS * norm(n).max(1.0))
                && dot(face_normal(f), n) > 0.0
        });
        if pts.len() >= 3 && !capped {
            let k = 1.0 / pts.len() as f64;
            let m = scale(pts.iter().fold([0.0; 3], |a, p| add(a, *p)), k);
            let nu = scale(n, 1.0 / norm(n));
            let e0 = sub(pts[0], m);
            let e0 = if norm(e0) > 0.0 { e0 } else { sub(pts[1], m) };
            let a = scale(e0, 1.0 / norm(e0));
            let b = cross(nu, a);
            pts.sort_by(|p, q| {
                let ang = |r: &V| dot(sub(*r, m), b).atan2(dot(sub(*r, m), a));
                ang(p).total_cmp(&ang(q))
            });
            if norm(face_normal(&pts)) > EPS * EPS {
                if dot(face_normal(&pts), nu) < 0.0 {
                    pts.reverse();
                }
                faces.push(pts);
            }
        }
        if faces.len() < 4 {
            return None;
        }
        let r = Convex { faces };
        (r.volume() > 1e-12).then_some(r)
    }

    /// The face planes: outward unit normal and offset.
    fn planes(&self) -> Vec<(V, f64)> {
        self.faces
            .iter()
            .filter_map(|f| {
                let n = face_normal(f);
                let l = norm(n);
                (l > EPS * EPS).then(|| {
                    let u = scale(n, 1.0 / l);
                    (u, dot(u, f[0]))
                })
            })
            .collect()
    }

    /// Where the segment from `p0` along `d` (parameter 0 to 1) is inside the solid: the range
    /// of the parameter, or `None` if the segment misses it or only touches it.
    pub fn chord(&self, p0: V, d: V) -> Option<[f64; 2]> {
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        for (n, c) in self.planes() {
            let a = dot(n, d);
            let b = c - dot(n, p0);
            if a.abs() < 1e-12 {
                if b < -1e-12 {
                    return None;
                }
            } else if a > 0.0 {
                t1 = t1.min(b / a);
            } else {
                t0 = t0.max(b / a);
            }
        }
        (t1 - t0 > 1e-12).then_some([t0, t1])
    }

    /// What of `self` is not in `other`: convex pieces that fill it. The solids share space
    /// only where they overlap in volume; touching faces leave `self` whole.
    pub fn minus(&self, other: &Convex) -> Vec<Convex> {
        // Boxes that do not reach each other cannot share space (a wall cut by the many slices
        // of an arch leaves most of its pieces far from most slices).
        let (a, b) = (self.bounds(), other.bounds());
        if (0..3).any(|i| a[0][i] >= b[1][i] - EPS || b[0][i] >= a[1][i] - EPS) {
            return vec![self.clone()];
        }
        let planes = other.planes();
        // Does anything of self lie inside other?
        let mut inside = Some(self.clone());
        for (n, c) in &planes {
            inside = inside.and_then(|s| s.clip(*n, *c));
        }
        if inside.is_none() {
            return vec![self.clone()];
        }
        let mut out = Vec::new();
        let mut rest = self.clone();
        for (n, c) in &planes {
            // The part outside this plane is left; the part inside goes on.
            if let Some(o) = rest.clip(scale(*n, -1.0), -*c) {
                out.push(o);
            }
            match rest.clip(*n, *c) {
                Some(r) => rest = r,
                None => break,
            }
        }
        out
    }

    /// Where the plane `n·p = c` cuts the solid: the corners of that flat convex polygon, in
    /// no particular order. `None` when the solid has no volume on the far side of the plane
    /// (`n·p > c`): a solid that only touches the plane from the near side is not cut, and
    /// a face lying on the plane counts only for the solid beyond it, so two solids that meet
    /// on the plane give one section, not two.
    pub fn section(&self, n: V, c: f64) -> Option<Vec<V>> {
        let tol = EPS * norm(n).max(1.0);
        let side = |p: &V| dot(n, *p) - c;
        if !self.points().any(|p| side(&p) > tol) {
            return None;
        }
        let mut pts: Vec<V> = Vec::new();
        let mut keep = |p: V| {
            if !pts.iter().any(|q| norm(sub(*q, p)) < 1e-9) {
                pts.push(p);
            }
        };
        for f in &self.faces {
            for i in 0..f.len() {
                let (a, b) = (f[i], f[(i + 1) % f.len()]);
                let (sa, sb) = (side(&a), side(&b));
                if sa.abs() <= tol {
                    keep(a);
                }
                if (sa < -tol && sb > tol) || (sa > tol && sb < -tol) {
                    keep(add(a, scale(sub(b, a), sa / (sa - sb))));
                }
            }
        }
        (pts.len() >= 3).then_some(pts)
    }

    /// The part of `self` inside `other`.
    pub fn meet(&self, other: &Convex) -> Option<Convex> {
        let mut s = self.clone();
        for (n, c) in other.planes() {
            s = s.clip(n, c)?;
        }
        Some(s)
    }
}

/// The triangles of a flat polygon given by its corners in 3D (no holes), or `None` if it is
/// not flat or has no area.
pub fn flat_triangles(pts: &[V]) -> Option<Vec<[V; 3]>> {
    if pts.len() < 3 {
        return None;
    }
    let n = face_normal(pts);
    let len = norm(n);
    if len < EPS * EPS {
        return None;
    }
    let n = scale(n, 1.0 / len);
    let p0 = pts[0];
    let e = pts.iter().map(|p| sub(*p, p0)).find(|e| norm(*e) > 1e-9)?;
    let u = scale(e, 1.0 / norm(e));
    let v = cross(n, u);
    if pts.iter().any(|p| dot(sub(*p, p0), n).abs() > 1e-6) {
        return None;
    }
    let to2 = |p: &V| Coord {
        x: dot(sub(*p, p0), u),
        y: dot(sub(*p, p0), v),
    };
    let poly = Polygon::new(LineString::new(pts.iter().map(to2).collect()), vec![]);
    let t = crate::mesh::triangulate(&poly).ok()?;
    let from2 = |q: [f64; 2]| add(p0, add(scale(u, q[0]), scale(v, q[1])));
    Some(
        t.tris
            .iter()
            .map(|&[a, b, c]| [from2(t.verts[a]), from2(t.verts[b]), from2(t.verts[c])])
            .collect(),
    )
}

/// A flat straight-edged loop as 3D points, or `None` if a curve is not a line.
fn loop_points(l: &Loop) -> Option<Vec<V>> {
    let mut pts = Vec::new();
    for c in &l.0 {
        if c.degree != 1 || c.points.len() != 2 {
            return None;
        }
        pts.push(c.points[0]);
    }
    (pts.len() >= 3).then_some(pts)
}

/// The convex pieces of a solid of straight edges, with differences cut out piece by piece and
/// the parts of a union that overlap counted once: each is cut by those before it. `None` for
/// anything with a curve, a loft or a revolution, which are not measured exactly this way.
pub fn exact_pieces(body: &Body) -> Option<Vec<Convex>> {
    match body {
        Body::Difference { from, minus } => {
            let mut left = exact_pieces(from)?;
            for m in minus {
                for c in exact_pieces(m)? {
                    left = left.iter().flat_map(|p| p.minus(&c)).collect();
                }
            }
            Some(left)
        }
        Body::Union { of } => {
            let mut all: Vec<Convex> = Vec::new();
            for x in of {
                let mut fresh = exact_pieces(x)?;
                for old in &all {
                    fresh = fresh.iter().flat_map(|p| p.minus(old)).collect();
                }
                all.extend(fresh);
            }
            Some(all)
        }
        Body::Face { .. } => Some(Vec::new()),
        _ => from_body(body),
    }
}

/// The volume of several solids together, where space they share counts once. Exact (to
/// rounding) because every solid is cut into convex pieces with straight faces; `None` as soon
/// as one solid has a curved edge or is a loft or a revolution.
pub fn union_volume(bodies: &[&Body]) -> Option<f64> {
    let mut all: Vec<Convex> = Vec::new();
    for b in bodies {
        let mut fresh = exact_pieces(b)?;
        // The pieces must add up to the solid's own volume; a cut that does not is not used.
        let want = match b {
            Body::Difference { .. } => b.exact_volume().ok()?,
            _ => b.volume(),
        };
        let got: f64 = fresh.iter().map(Convex::volume).sum();
        if (got - want).abs() > 1e-9 * want.abs().max(1e-3) {
            return None;
        }
        for old in &all {
            fresh = fresh.iter().flat_map(|p| p.minus(old)).collect();
        }
        all.extend(fresh);
    }
    Some(all.iter().map(Convex::volume).sum())
}

/// The convex pieces of a solid made of extrusions of flat straight-edged loops (with holes)
/// and unions of them. `None` for anything else (curves, differences).
pub fn from_body(body: &Body) -> Option<Vec<Convex>> {
    match body {
        Body::Union { of } => {
            let mut all = Vec::new();
            for b in of {
                all.extend(from_body(b)?);
            }
            Some(all)
        }
        Body::Difference { .. }
        | Body::Revolution { .. }
        | Body::Loft { .. }
        | Body::FlatSolid { .. }
        | Body::Polyhedron { .. }
        | Body::SpiralStep { .. }
        | Body::Face { .. } => None,
        Body::Extrusion {
            outer,
            holes,
            direction,
        } => {
            let o = loop_points(outer)?;
            let hs = holes.iter().map(loop_points).collect::<Option<Vec<_>>>()?;
            let n = face_normal(&o);
            let len = norm(n);
            if len < EPS * EPS {
                return None;
            }
            let n = scale(n, 1.0 / len);
            let p0 = o[0];
            let e = o.iter().map(|p| sub(*p, p0)).find(|e| norm(*e) > 1e-9)?;
            let u = scale(e, 1.0 / norm(e));
            let v = cross(n, u);
            // Flat?
            if o.iter()
                .chain(hs.iter().flatten())
                .any(|p| dot(sub(*p, p0), n).abs() > 1e-7)
            {
                return None;
            }
            let to2 = |p: &V| Coord {
                x: dot(sub(*p, p0), u),
                y: dot(sub(*p, p0), v),
            };
            let poly = Polygon::new(
                LineString::new(o.iter().map(to2).collect()),
                hs.iter()
                    .map(|h| LineString::new(h.iter().map(to2).collect()))
                    .collect(),
            );
            let t = crate::mesh::triangulate(&poly).ok()?;
            let from2 = |q: [f64; 2]| add(p0, add(scale(u, q[0]), scale(v, q[1])));
            Some(
                t.tris
                    .iter()
                    .filter(|&&[a, b, c]| {
                        // Three corners in a line (the nosings of a stair's stringer) make a
                        // triangle with no area, whose prism has no volume but whose faces
                        // would be given a wrong side: it is left out.
                        let (p, q, r) = (t.verts[a], t.verts[b], t.verts[c]);
                        let twice = (q[0] - p[0]) * (r[1] - p[1]) - (r[0] - p[0]) * (q[1] - p[1]);
                        twice.abs() > 1e-12
                    })
                    .map(|&[a, b, c]| {
                        Convex::prism(
                            [from2(t.verts[a]), from2(t.verts[b]), from2(t.verts[c])],
                            *direction,
                        )
                    })
                    .filter(|c| c.volume() > 1e-12)
                    .collect(),
            )
        }
    }
}

#[cfg(test)]
mod hull_tests {
    use super::*;

    #[test]
    fn the_hull_of_a_cube_and_of_a_wedge() {
        let cube: Vec<V> = (0..8)
            .map(|i| [(i & 1) as f64, ((i >> 1) & 1) as f64, ((i >> 2) & 1) as f64])
            .collect();
        let h = Convex::hull(&cube).unwrap();
        assert!((h.volume() - 1.0).abs() < 1e-9, "{}", h.volume());
        let wedge = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 2.0],
            [1.0, 0.0, 2.0],
            [0.0, 1.0, 2.0],
        ];
        assert!((Convex::hull(&wedge).unwrap().volume() - 1.0).abs() < 1e-9);
        assert!(Convex::hull(&cube[..4]).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(x: f64, y: f64, z: f64, s: f64) -> Vec<Convex> {
        let body = Body::Extrusion {
            outer: Loop::polygon(&[[x, y, z], [x + s, y, z], [x + s, y + s, z], [x, y + s, z]]),
            holes: vec![],
            direction: [0.0, 0.0, s],
        };
        from_body(&body).unwrap()
    }

    fn vol(v: &[Convex]) -> f64 {
        v.iter().map(Convex::volume).sum()
    }

    fn cube_body(x: f64, y: f64, z: f64, s: f64) -> Body {
        Body::Extrusion {
            outer: Loop::polygon(&[[x, y, z], [x + s, y, z], [x + s, y + s, z], [x, y + s, z]]),
            holes: vec![],
            direction: [0.0, 0.0, s],
        }
    }

    #[test]
    fn solids_together_count_shared_space_once() {
        let (a, b) = (cube_body(0.0, 0.0, 0.0, 2.0), cube_body(1.0, 1.0, 1.0, 2.0));
        // 8 + 8 less the 1 they share.
        assert!((union_volume(&[&a, &b]).unwrap() - 15.0).abs() < 1e-9);
        // Apart or touching: the sum.
        let c = cube_body(2.0, 0.0, 0.0, 2.0);
        assert!((union_volume(&[&a, &c]).unwrap() - 16.0).abs() < 1e-9);
        // One cut by another.
        let d = Body::Difference {
            from: Box::new(a.clone()),
            minus: vec![cube_body(1.0, 1.0, 1.0, 1.0)],
        };
        assert!((union_volume(&[&d]).unwrap() - 7.0).abs() < 1e-9);
    }

    #[test]
    fn a_curved_solid_is_not_measured() {
        let round = Body::Revolution {
            outer: Loop::polygon(&[
                [1.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [2.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
            ]),
            holes: vec![],
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise: 0.0,
        };
        assert!(union_volume(&[&round]).is_none());
    }

    #[test]
    fn corners_in_a_line_leave_no_phantom_volume() {
        // The side of a stair's stringer: a sawtooth whose nosings lie on one line.
        let pts: Vec<V> = vec![
            [3.24, 0.49999999999999994, 1.5882352941176472],
            [3.24, 0.49999999999999994, 1.4382352941176473],
            [3.24, 0.5433254343282882, 1.4382352941176473],
            [3.24, 2.74, 2.8226940539947765],
            [3.24, 2.74, 3.0],
            [3.24, 2.46, 3.0],
            [3.24, 2.46, 2.823529411764706],
            [3.24, 2.18, 2.823529411764706],
            [3.24, 2.18, 2.647058823529412],
            [3.24, 1.9000000000000001, 2.647058823529412],
            [3.24, 1.9000000000000001, 2.4705882352941178],
            [3.24, 1.62, 2.4705882352941178],
            [3.24, 1.62, 2.294117647058824],
            [3.24, 1.34, 2.294117647058824],
            [3.24, 1.34, 2.1176470588235294],
            [3.24, 1.06, 2.1176470588235294],
            [3.24, 1.06, 1.9411764705882355],
            [3.24, 0.78, 1.9411764705882355],
            [3.24, 0.78, 1.7647058823529413],
            [3.24, 0.49999999999999994, 1.7647058823529413],
        ];
        let body = Body::Extrusion {
            outer: Loop::polygon(&pts),
            holes: vec![],
            direction: [-1.0, 0.0, 0.0],
        };
        let pieces = from_body(&body).unwrap();
        assert!(
            (vol(&pieces) - body.volume()).abs() < 1e-9,
            "{} {}",
            vol(&pieces),
            body.volume()
        );
        assert!((union_volume(&[&body]).unwrap() - body.volume()).abs() < 1e-9);
    }

    #[test]
    fn a_cube_has_its_volume() {
        assert!((vol(&cube(0.0, 0.0, 0.0, 2.0)) - 8.0).abs() < 1e-9);
    }

    #[test]
    fn an_overlap_is_taken_away() {
        let a = cube(0.0, 0.0, 0.0, 2.0);
        let b = cube(1.0, 1.0, 1.0, 2.0);
        let mut left = a;
        for p in &b {
            left = left.iter().flat_map(|q| q.minus(p)).collect();
        }
        assert!((vol(&left) - 7.0).abs() < 1e-9, "{}", vol(&left));
    }

    #[test]
    fn touching_solids_leave_each_other_whole() {
        let a = cube(0.0, 0.0, 0.0, 2.0);
        let b = cube(2.0, 0.0, 0.0, 2.0);
        let left: Vec<Convex> = a
            .iter()
            .flat_map(|q| {
                b.iter().fold(vec![q.clone()], |acc, c| {
                    acc.iter().flat_map(|p| p.minus(c)).collect()
                })
            })
            .collect();
        assert!((vol(&left) - 8.0).abs() < 1e-9);
    }

    /// The area of a flat convex polygon given as unordered corners.
    fn flat_area(pts: &[V], n: V) -> f64 {
        let m = scale(
            pts.iter().fold([0.0; 3], |a, p| add(a, *p)),
            1.0 / pts.len() as f64,
        );
        let a = sub(pts[0], m);
        let b = cross(scale(n, 1.0 / norm(n)), a);
        let mut s = pts.to_vec();
        s.sort_by(|p, q| {
            let ang = |r: &V| dot(sub(*r, m), b).atan2(dot(sub(*r, m), a));
            ang(p).total_cmp(&ang(q))
        });
        norm(face_normal(&s)) / 2.0
    }

    #[test]
    fn a_plane_through_a_wedge_cuts_a_rectangle() {
        // Right triangle prism: legs 2 along x and z, 1 deep along y. At x = 0.5 the section
        // is 1.5 high and 1 deep.
        let t = Convex::prism(
            [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 0.0, 2.0]],
            [0.0, 1.0, 0.0],
        );
        let s = t.section([1.0, 0.0, 0.0], 0.5).unwrap();
        assert_eq!(s.len(), 4);
        assert!((flat_area(&s, [1.0, 0.0, 0.0]) - 1.5).abs() < 1e-12);
        // A slanted plane x + z = 1 cuts a rectangle sqrt(2) wide and 1 deep.
        let s = t.section([1.0, 0.0, 1.0], 1.0).unwrap();
        assert!((flat_area(&s, [1.0, 0.0, 1.0]) - 2f64.sqrt()).abs() < 1e-12);
        // Planes outside it cut nothing.
        assert!(t.section([1.0, 0.0, 0.0], 3.0).is_none());
        assert!(t.section([1.0, 0.0, 0.0], -1.0).is_none());
    }

    #[test]
    fn a_face_on_the_plane_belongs_to_the_solid_beyond_it() {
        let a = &cube(0.0, 0.0, 0.0, 1.0);
        let b = &cube(1.0, 0.0, 0.0, 1.0);
        let n = [1.0, 0.0, 0.0];
        let area = |v: &[Convex]| -> f64 {
            v.iter()
                .filter_map(|q| q.section(n, 1.0))
                .map(|s| flat_area(&s, n))
                .sum()
        };
        assert_eq!(area(a), 0.0);
        assert!((area(b) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_wedge_is_cut_by_a_slanted_plane() {
        // Right triangle prism: base 2 × 2, height 1 along y: volume 2.
        let t = Convex::prism(
            [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 0.0, 2.0]],
            [0.0, 1.0, 0.0],
        );
        // A box over its upper half (z from 1): the wedge keeps 2 - 0.5.
        let b = cube(-1.0, -1.0, 1.0, 4.0);
        let mut left = vec![t];
        for c in &b {
            left = left.iter().flat_map(|p| p.minus(c)).collect();
        }
        assert!((vol(&left) - 1.5).abs() < 1e-9, "{}", vol(&left));
    }
}
