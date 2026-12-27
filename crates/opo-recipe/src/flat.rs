//! Flat-faced solids handed over as closed solids, on request (proposal 0060).
//!
//! With the evaluation option `flat_solids` set to `closed` ([`FlatSolids::Closed`]), a
//! `difference` or `union` body whose faces are all flat is worked out by the engine and
//! returned as closed polyhedra ([`Body::FlatSolid`]) in place of the boolean. The work is
//! done on the convex pieces the engine already cuts exactly ([`exact_pieces`]):
//!
//! 1. pieces that share a face area of positive size are one connected piece; pieces that
//!    touch only along an edge or at a point are separate ones;
//! 2. in each connected piece, the faces of the pieces are put together plane by plane: what
//!    looks outwards on a plane, less what looks the other way, is the boundary there, so the
//!    faces inside the solid cancel and faces on one plane that touch become one face, with
//!    inner loops where needed;
//! 3. the loops are welded, a corner that is no corner of any face is dropped (a point in the
//!    middle of a straight edge), and the result is checked: flat, closed, outward, with the
//!    volume of the pieces.
//!
//! Nothing is meshed and nothing is approximated. A body with a curved face, or that the engine
//! cannot cut exactly, stays as it is, with a reason.

use std::collections::HashMap;

use geo::{Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon};

use crate::convex::{Convex, exact_pieces};
use crate::exact::{Body, PolyFace, area_vector, flat_solid_volume};

type V = [f64; 3];

/// Points closer than this are one point, a point within it of a straight line is on it, and a
/// face is flat within it (metres). The convex pieces are flat to a few nanometres, so a face
/// put together from several is flat to ten.
const TOL: f64 = 1e-8;
/// Faces whose planes differ by less than this (normal and distance) are in one plane.
const PLANE_TOL: f64 = 1e-9;
/// A face area (m²) at or under this is no area: a sliver of rounding. Pieces that share an
/// area of at most this are not connected.
const SLIVER: f64 = 1e-9;

/// The evaluation option `flat_solids` (proposal 0060): what the engine hands over for a
/// `difference` or `union` of solids that have only flat faces.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FlatSolids {
    /// The bodies as the recipe builds them: a difference stays a difference. The default; no
    /// result changes.
    #[default]
    AsGiven,
    /// A difference or union of flat-faced solids is handed over as one closed polyhedron for
    /// each connected piece.
    Closed,
}

impl FlatSolids {
    /// The option from its name in a file or on a command line: `as_given` or `closed`.
    pub fn from_name(name: &str) -> Option<FlatSolids> {
        match name {
            "as_given" => Some(FlatSolids::AsGiven),
            "closed" => Some(FlatSolids::Closed),
            _ => None,
        }
    }

    /// The name of the option value: `as_given` or `closed`.
    pub fn name(self) -> &'static str {
        match self {
            FlatSolids::Closed => "closed",
            _ => "as_given",
        }
    }
}

/// What [`close`] made of a body.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Closing {
    /// One closed polyhedron for each connected piece, ordered by the lowest corner (x, then
    /// y, then z).
    Closed(Vec<Body>),
    /// Nothing is left of the body (a box minus a larger box): it stays as it is, with no
    /// warning, and its exact volume is 0.
    Empty,
    /// The body stays as it is, for this reason (a warning of the evaluation).
    Stays(String),
}

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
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
fn norm(a: V) -> f64 {
    dot(a, a).sqrt()
}
fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Why a body has no exact cut into flat faces, in words: the first curved or unsupported part.
fn why_not(body: &Body) -> String {
    match body {
        Body::Extrusion { outer, holes, .. } => {
            let curved = std::iter::once(outer)
                .chain(holes.iter())
                .any(|l| l.0.iter().any(|c| c.degree != 1 || c.points.len() != 2));
            if curved {
                "it has a curved face (an extrusion with an arc, circle or spline edge)".into()
            } else {
                "the engine cannot cut it exactly".into()
            }
        }
        Body::Revolution { .. } => "it has a curved face (a revolution)".into(),
        Body::SpiralStep { .. } => "it has a curved face (a spiral step)".into(),
        Body::Loft { .. } => {
            "it holds a loft body, which the engine does not cut into flat faces".into()
        }
        Body::Face { .. } => "it holds a face, which has no volume".into(),
        Body::FlatSolid { .. } | Body::Polyhedron { .. } => "it holds a polyhedron".into(),
        Body::Union { of } => of
            .iter()
            .map(|b| (b, why_not(b)))
            .find(|(_, w)| !w.starts_with("the engine cannot"))
            .map(|(_, w)| w)
            .unwrap_or_else(|| "the engine cannot cut it exactly".into()),
        Body::Difference { from, minus } => std::iter::once(&**from)
            .chain(minus.iter())
            .map(why_not)
            .find(|w| !w.starts_with("the engine cannot"))
            .unwrap_or_else(|| "the engine cannot cut it exactly".into()),
    }
}

fn has_face(body: &Body) -> bool {
    match body {
        Body::Face { .. } => true,
        Body::Union { of } => of.iter().any(has_face),
        Body::Difference { from, minus } => has_face(from) || minus.iter().any(has_face),
        _ => false,
    }
}

/// A plane that faces lie on, with the frame the faces are put together in.
struct PlaneFrame {
    n: V,
    d: f64,
    o: V,
    u: V,
    v: V,
}

impl PlaneFrame {
    fn new(n: V, d: f64) -> PlaneFrame {
        let o = scale(n, d);
        // The axis the normal is least along gives the first direction in the plane.
        let k = (0..3)
            .min_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs()))
            .expect("three axes");
        let mut e = [0.0; 3];
        e[k] = 1.0;
        let c = cross(n, e);
        let u = scale(c, 1.0 / norm(c));
        let v = cross(n, u);
        PlaneFrame { n, d, o, u, v }
    }

    fn to2(&self, p: V) -> Coord<f64> {
        let q = sub(p, self.o);
        Coord {
            x: dot(q, self.u),
            y: dot(q, self.v),
        }
    }

    fn to3(&self, c: Coord<f64>) -> V {
        add(self.o, add(scale(self.u, c.x), scale(self.v, c.y)))
    }
}

/// One face of one piece, on a plane.
struct Item {
    piece: usize,
    plane: usize,
    /// +1: the face looks along the plane's normal, -1: against it.
    sign: i8,
    /// The face as a polygon in the plane's frame, counter-clockwise there.
    poly: Polygon<f64>,
    /// Its corners in space, in the order of `poly`.
    pts: Vec<V>,
}

fn ring2(frame: &PlaneFrame, pts: &[V], reverse: bool) -> Polygon<f64> {
    let mut c: Vec<Coord<f64>> = pts.iter().map(|&p| frame.to2(p)).collect();
    if reverse {
        c.reverse();
    }
    Polygon::new(LineString::new(c), vec![])
}

fn clean(m: MultiPolygon<f64>) -> MultiPolygon<f64> {
    MultiPolygon::new(
        m.0.into_iter()
            .filter(|p| p.unsigned_area() > SLIVER)
            .map(|p| {
                let (e, i) = p.into_inner();
                let i: Vec<LineString<f64>> = i
                    .into_iter()
                    .filter(|h| Polygon::new(h.clone(), vec![]).unsigned_area() > SLIVER)
                    .collect();
                Polygon::new(e, i)
            })
            .collect(),
    )
}

fn union_all(polys: &[&Polygon<f64>]) -> MultiPolygon<f64> {
    geo::unary_union(polys.iter().copied())
}

fn signed_area(r: &[Coord<f64>]) -> f64 {
    let n = r.len();
    (0..n)
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        / 2.0
}

/// A ring with its spikes taken out: a point where the ring turns back along the line it came
/// by (a sliver of no width left by the polygon operations) and points that repeat.
fn despike(mut r: Vec<Coord<f64>>) -> Vec<Coord<f64>> {
    loop {
        let n = r.len();
        if n < 3 {
            return Vec::new();
        }
        let mut cut = None;
        for i in 0..n {
            let (a, b, c) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
            let (ab, bc) = ((b.x - a.x, b.y - a.y), (c.x - b.x, c.y - b.y));
            let len = ab.0.hypot(ab.1);
            let repeat = len < TOL;
            // c is on the line through a and b, and the ring turns back at b: a to b and back
            // is a spike, whether it ends before a or goes on past it.
            let back = len >= TOL
                && (ab.0 * (c.y - a.y) - ab.1 * (c.x - a.x)).abs() / len < TOL
                && ab.0 * bc.0 + ab.1 * bc.1 < 0.0;
            if repeat || back {
                cut = Some(i);
                break;
            }
        }
        match cut {
            Some(i) => {
                r.remove(i);
            }
            None => return r,
        }
    }
}

/// A ring without its closing point, cut into simple loops where it touches itself at a point.
fn simple_loops(ring: Vec<Coord<f64>>) -> Vec<Vec<Coord<f64>>> {
    let same = |a: Coord<f64>, b: Coord<f64>| (a.x - b.x).abs() < TOL && (a.y - b.y).abs() < TOL;
    for i in 0..ring.len() {
        for j in i + 1..ring.len() {
            if same(ring[i], ring[j]) {
                let inner: Vec<Coord<f64>> = ring[i..j].to_vec();
                let mut outer: Vec<Coord<f64>> = ring[..i].to_vec();
                outer.extend_from_slice(&ring[j..]);
                let mut out = simple_loops(inner);
                out.extend(simple_loops(outer));
                return out;
            }
        }
    }
    if ring.len() >= 3 {
        vec![ring]
    } else {
        Vec::new()
    }
}

fn inside(poly: &[Coord<f64>], p: Coord<f64>) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
    }
    c
}

/// The faces of a region on a plane, as loops of 2D points: each polygon is a face whose outer
/// loop turns counter-clockwise and whose holes turn clockwise. Rings that touch themselves at
/// a point are cut into simple loops there.
/// A face of a region in the plane: its outer loop and its holes.
type Face2 = (Vec<Coord<f64>>, Vec<Vec<Coord<f64>>>);

fn region_faces(m: &MultiPolygon<f64>) -> Vec<Face2> {
    let mut out = Vec::new();
    for p in &m.0 {
        let open = |l: &LineString<f64>| -> Vec<Coord<f64>> {
            let mut c: Vec<Coord<f64>> = l.0.clone();
            if c.len() > 1 && c.first() == c.last() {
                c.pop();
            }
            c
        };
        let mut outers: Vec<Vec<Coord<f64>>> = Vec::new();
        let mut inners: Vec<Vec<Coord<f64>>> = Vec::new();
        let mut ext = open(p.exterior());
        if signed_area(&ext) < 0.0 {
            ext.reverse();
        }
        let mut rings = vec![ext];
        for h in p.interiors() {
            let mut h = open(h);
            if signed_area(&h) > 0.0 {
                h.reverse();
            }
            rings.push(h);
        }
        for r in rings {
            for l in simple_loops(despike(r)) {
                if signed_area(&l) > 0.0 {
                    outers.push(l);
                } else {
                    inners.push(l);
                }
            }
        }
        let mut faces: Vec<Face2> = outers.into_iter().map(|o| (o, Vec::new())).collect();
        for h in inners {
            // A point on the middle of the hole's first edge is inside the face it belongs to.
            let mid = Coord {
                x: (h[0].x + h[1].x) / 2.0,
                y: (h[0].y + h[1].y) / 2.0,
            };
            let best = faces
                .iter()
                .enumerate()
                .filter(|(_, (o, _))| inside(o, mid))
                .min_by(|a, b| signed_area(&a.1.0).total_cmp(&signed_area(&b.1.0)))
                .map(|(k, _)| k);
            if let Some(k) = best {
                faces[k].1.push(h);
            }
        }
        out.extend(faces);
    }
    out
}

/// Welds points closer than [`TOL`]: the index of the point's cluster.
struct Weld {
    pts: Vec<V>,
    cells: HashMap<[i64; 3], Vec<usize>>,
}

impl Weld {
    fn new() -> Weld {
        Weld {
            pts: Vec::new(),
            cells: HashMap::new(),
        }
    }

    fn cell(p: V) -> [i64; 3] {
        [
            (p[0] / (4.0 * TOL)).floor() as i64,
            (p[1] / (4.0 * TOL)).floor() as i64,
            (p[2] / (4.0 * TOL)).floor() as i64,
        ]
    }

    fn id(&mut self, p: V) -> usize {
        let c = Weld::cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(l) = self.cells.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) {
                        for &k in l {
                            if norm(sub(self.pts[k], p)) < TOL {
                                return k;
                            }
                        }
                    }
                }
            }
        }
        self.pts.push(p);
        self.cells.entry(c).or_default().push(self.pts.len() - 1);
        self.pts.len() - 1
    }
}

/// A face as loops of welded point numbers, outer first.
struct IdFace {
    loops: Vec<Vec<usize>>,
}

/// Whether point `b`, between its neighbours `a` and `c`, is on the straight line through
/// them, and goes on the same way (it is no corner).
fn collinear(a: V, b: V, c: V) -> bool {
    let ac = sub(c, a);
    let len = norm(ac);
    if len < TOL {
        return false;
    }
    norm(cross(sub(b, a), ac)) / len < TOL && dot(sub(b, a), sub(c, b)) > 0.0
}

/// The polyhedron of the faces of one connected piece, checked.
fn assemble(faces: Vec<(usize, Vec<Vec<V>>)>, want_volume: f64) -> Result<Body, String> {
    let mut weld = Weld::new();
    let mut idf: Vec<IdFace> = faces
        .into_iter()
        .map(|(_, loops)| IdFace {
            loops: loops
                .into_iter()
                .map(|l| {
                    let mut ids: Vec<usize> = Vec::new();
                    for p in l {
                        let k = weld.id(p);
                        if ids.last() != Some(&k) {
                            ids.push(k);
                        }
                    }
                    if ids.len() > 1 && ids.first() == ids.last() {
                        ids.pop();
                    }
                    ids
                })
                .collect(),
        })
        .collect();
    // A point that another face has in the middle of one of its edges splits that edge, so
    // that the two faces share the edge's pieces.
    let pts = weld.pts.clone();
    let mut order: [Vec<usize>; 3] = [
        (0..pts.len()).collect(),
        (0..pts.len()).collect(),
        (0..pts.len()).collect(),
    ];
    for (k, o) in order.iter_mut().enumerate() {
        o.sort_by(|&a, &b| pts[a][k].total_cmp(&pts[b][k]));
    }
    for f in &mut idf {
        for l in &mut f.loops {
            let mut out: Vec<usize> = Vec::with_capacity(l.len());
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                out.push(a);
                let (pa, pb) = (pts[a], pts[b]);
                let ab = sub(pb, pa);
                let len = norm(ab);
                if len < TOL {
                    continue;
                }
                let k = (0..3)
                    .max_by(|&x, &y| ab[x].abs().total_cmp(&ab[y].abs()))
                    .expect("three axes");
                let (lo, hi) = (pa[k].min(pb[k]) - TOL, pa[k].max(pb[k]) + TOL);
                let o = &order[k];
                let start = o.partition_point(|&q| pts[q][k] < lo);
                let mut between: Vec<(f64, usize)> = Vec::new();
                for &q in &o[start..] {
                    if pts[q][k] > hi {
                        break;
                    }
                    if q == a || q == b {
                        continue;
                    }
                    let t = dot(sub(pts[q], pa), ab) / (len * len);
                    if t <= 0.0 || t >= 1.0 {
                        continue;
                    }
                    let foot = add(pa, scale(ab, t));
                    if norm(sub(pts[q], foot)) < TOL {
                        between.push((t, q));
                    }
                }
                between.sort_by(|x, y| x.0.total_cmp(&y.0));
                out.extend(between.into_iter().map(|(_, q)| q));
            }
            *l = out;
        }
    }
    // Corners: a point that turns in some loop. The others lie on a straight edge in every loop
    // they are in and are dropped.
    let mut corner = vec![false; pts.len()];
    for f in &idf {
        for l in &f.loops {
            let n = l.len();
            for i in 0..n {
                let (a, b, c) = (l[(i + n - 1) % n], l[i], l[(i + 1) % n]);
                if !collinear(pts[a], pts[b], pts[c]) {
                    corner[b] = true;
                }
            }
        }
    }
    for f in &mut idf {
        for l in &mut f.loops {
            l.retain(|&k| corner[k]);
        }
    }
    let faces: Vec<PolyFace> = idf
        .iter()
        .map(|f| {
            let pts_of = |l: &Vec<usize>| l.iter().map(|&k| pts[k]).collect::<Vec<V>>();
            PolyFace {
                outer: pts_of(&f.loops[0]),
                inner: f.loops[1..].iter().map(pts_of).collect(),
            }
        })
        .collect();
    check(&idf, &pts, &faces, want_volume)?;
    Ok(Body::FlatSolid { faces })
}

/// The checks made on the output (proposal 0060): loops of three points at least, flat within
/// 1e-8 m, closed, outward, the volume of the pieces. A failure is an engine error.
fn check(idf: &[IdFace], pts: &[V], faces: &[PolyFace], want_volume: f64) -> Result<(), String> {
    for (i, f) in faces.iter().enumerate() {
        if f.loops().any(|l| l.len() < 3) {
            return Err(format!("face {}: a loop has fewer than 3 corners", i + 1));
        }
        let a = f.area_vector();
        let len = norm(a);
        if len < SLIVER {
            return Err(format!("face {}: no area", i + 1));
        }
        let n = scale(a, 1.0 / len);
        let p0 = f.outer[0];
        for p in f.loops().flatten() {
            if dot(sub(*p, p0), n).abs() > TOL {
                return Err(format!(
                    "face {}: not flat (a corner is {:e} m off its plane, over {} corners; 1e-8 m is allowed)",
                    i + 1,
                    dot(sub(*p, p0), n).abs(),
                    f.outer.len()
                ));
            }
        }
    }
    // Closed: for every pair of points the loops that run a to b are as many as those that run
    // b to a. A solid that touches itself along an edge has two of each.
    let mut count: HashMap<(usize, usize), i32> = HashMap::new();
    for f in idf {
        let mut own: Vec<(usize, usize)> = Vec::new();
        for l in &f.loops {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                *count.entry((a, b)).or_insert(0) += 1;
                own.push((a.min(b), a.max(b)));
            }
        }
        own.sort_unstable();
        if let Some(w) = own.windows(2).find(|w| w[0] == w[1]) {
            if std::env::var_os("OPO_FLAT_DEBUG").is_some() {
                for l in &f.loops {
                    eprintln!("loop {:?}", l.iter().map(|&k| pts[k]).collect::<Vec<_>>());
                }
            }
            return Err(format!(
                "two loops of one face share an edge (points {} and {})",
                w[0].0, w[0].1
            ));
        }
    }
    for (&(a, b), &n) in &count {
        if count.get(&(b, a)).copied().unwrap_or(0) != n {
            return Err("the shell is not closed: an edge has no face on its other side".into());
        }
    }
    let v = flat_solid_volume(faces);
    if v <= 1e-12 {
        return Err(format!(
            "the faces do not look outwards or the solid has no volume ({v} m3)"
        ));
    }
    if (v - want_volume).abs() > 1e-9 * want_volume.abs().max(1.0) {
        return Err(format!(
            "its volume {v} m3 is not that of the pieces it is made of, {want_volume} m3"
        ));
    }
    Ok(())
}

/// Hands a `difference` or `union` body over as closed polyhedra, if every face is flat and
/// the engine can cut it exactly (proposal 0060). `Err` is an engine error: the result made
/// failed its checks (never repaired quietly).
pub fn close(body: &Body) -> Result<Closing, String> {
    if has_face(body) {
        return Ok(Closing::Stays(
            "it holds a face, which has no volume".into(),
        ));
    }
    let Some(pieces) = exact_pieces(body) else {
        return Ok(Closing::Stays(why_not(body)));
    };
    close_pieces(pieces)
}

/// Hands convex pieces that together make one solid over as closed polyhedra, as [`close`]
/// does for a body: the faces inside cancel, coplanar faces that touch become one face. Used by
/// steps that build their solid from convex pieces themselves (`falls_solid`).
pub(crate) fn close_pieces(pieces: Vec<Convex>) -> Result<Closing, String> {
    let pieces: Vec<Convex> = pieces.into_iter().filter(|p| p.volume() > 1e-12).collect();
    if pieces.is_empty() {
        return Ok(Closing::Empty);
    }
    // The faces of every piece, on planes.
    let mut planes: Vec<PlaneFrame> = Vec::new();
    let mut items: Vec<Item> = Vec::new();
    for (pi, piece) in pieces.iter().enumerate() {
        for f in piece.faces() {
            let a = area_vector(f);
            let len = norm(a);
            if len < SLIVER {
                continue;
            }
            let n = scale(a, 1.0 / len);
            let d = dot(n, f[0]);
            let found = planes.iter().position(|q| {
                (norm(sub(q.n, n)) < PLANE_TOL && (q.d - d).abs() < PLANE_TOL)
                    || (norm(add(q.n, n)) < PLANE_TOL && (q.d + d).abs() < PLANE_TOL)
            });
            let k = found.unwrap_or_else(|| {
                planes.push(PlaneFrame::new(n, d));
                planes.len() - 1
            });
            let sign: i8 = if dot(planes[k].n, n) > 0.0 { 1 } else { -1 };
            let poly = ring2(&planes[k], f, sign < 0);
            let mut pts = f.clone();
            if sign < 0 {
                pts.reverse();
            }
            items.push(Item {
                piece: pi,
                plane: k,
                sign,
                poly,
                pts,
            });
        }
    }
    // Connected pieces: those that share a face area of positive size.
    let mut parent: Vec<usize> = (0..pieces.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut by_plane: Vec<(Vec<usize>, Vec<usize>)> = vec![(Vec::new(), Vec::new()); planes.len()];
    for (i, it) in items.iter().enumerate() {
        if it.sign > 0 {
            by_plane[it.plane].0.push(i);
        } else {
            by_plane[it.plane].1.push(i);
        }
    }
    for (pos, neg) in &by_plane {
        for &a in pos {
            for &b in neg {
                let (ia, ib) = (&items[a], &items[b]);
                let (ra, rb) = (root(&mut parent, ia.piece), root(&mut parent, ib.piece));
                if ra == rb {
                    continue;
                }
                if ia.poly.intersection(&ib.poly).unsigned_area() > SLIVER {
                    parent[ra] = rb;
                }
            }
        }
    }
    let mut comps: Vec<(usize, Vec<usize>)> = Vec::new();
    for i in 0..pieces.len() {
        let r = root(&mut parent, i);
        match comps.iter_mut().find(|(k, _)| *k == r) {
            Some((_, v)) => v.push(i),
            None => comps.push((r, vec![i])),
        }
    }
    // Each connected piece: its boundary, plane by plane.
    let mut out: Vec<(V, Body)> = Vec::new();
    for (_, members) in &comps {
        let want: f64 = members.iter().map(|&i| pieces[i].volume()).sum();
        let mut faces: Vec<(usize, Vec<Vec<V>>)> = Vec::new();
        for (k, (pos, neg)) in by_plane.iter().enumerate() {
            let mine = |v: &Vec<usize>| -> Vec<&Polygon<f64>> {
                v.iter()
                    .filter(|&&i| members.contains(&items[i].piece))
                    .map(|&i| &items[i].poly)
                    .collect()
            };
            let (p, n) = (mine(pos), mine(neg));
            if p.is_empty() && n.is_empty() {
                continue;
            }
            let (up, un) = (union_all(&p), union_all(&n));
            let frame = &planes[k];
            // The polygon operations are good to a few nanometres of coordinate: a point they
            // give that lies at a corner of a face that went in is that corner, exactly.
            let corners: Vec<(Coord<f64>, V)> = (pos.iter().chain(neg))
                .filter(|&&i| members.contains(&items[i].piece))
                .flat_map(|&i| {
                    items[i]
                        .poly
                        .exterior()
                        .0
                        .iter()
                        .copied()
                        .zip(items[i].pts.iter().copied())
                        .collect::<Vec<_>>()
                })
                .collect();
            let extent = corners
                .iter()
                .fold(1.0f64, |m, (c, _)| m.max(c.x.abs()).max(c.y.abs()));
            let radius = 1e-8 * extent;
            let snap = |c: Coord<f64>| -> Coord<f64> {
                corners
                    .iter()
                    .map(|(q, _)| (((q.x - c.x).powi(2) + (q.y - c.y).powi(2)).sqrt(), *q))
                    .filter(|(d, _)| *d < radius)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, q)| q)
                    .unwrap_or(c)
            };
            let exact = |c: Coord<f64>| -> V {
                corners
                    .iter()
                    .find(|(q, _)| q.x == c.x && q.y == c.y)
                    .map(|(_, p)| *p)
                    .unwrap_or_else(|| frame.to3(c))
            };
            for (region, flip) in [(up.difference(&un), false), (un.difference(&up), true)] {
                let region = clean(region);
                let region = MultiPolygon::new(
                    region
                        .0
                        .into_iter()
                        .map(|p| {
                            let (e, i) = p.into_inner();
                            let sn = |l: LineString<f64>| {
                                LineString::new(l.0.into_iter().map(snap).collect())
                            };
                            Polygon::new(sn(e), i.into_iter().map(sn).collect())
                        })
                        .collect(),
                );
                for (outer, inner) in region_faces(&region) {
                    let lift = |l: &Vec<Coord<f64>>| -> Vec<V> {
                        let mut v: Vec<V> = l.iter().map(|&c| exact(c)).collect();
                        if flip {
                            v.reverse();
                        }
                        v
                    };
                    let mut loops = vec![lift(&outer)];
                    loops.extend(inner.iter().map(lift));
                    faces.push((k, loops));
                }
            }
        }
        let body = assemble(faces, want)?;
        let low = match &body {
            Body::FlatSolid { faces } => faces
                .iter()
                .flat_map(|f| f.outer.iter().copied())
                .min_by(|a, b| {
                    let c = |x: f64, y: f64| {
                        if (x - y).abs() < TOL {
                            std::cmp::Ordering::Equal
                        } else {
                            x.total_cmp(&y)
                        }
                    };
                    c(a[0], b[0]).then(c(a[1], b[1])).then(c(a[2], b[2]))
                })
                .unwrap_or([0.0; 3]),
            _ => [0.0; 3],
        };
        out.push((low, body));
    }
    let cmp = |x: f64, y: f64| {
        if (x - y).abs() < TOL {
            std::cmp::Ordering::Equal
        } else {
            x.total_cmp(&y)
        }
    };
    out.sort_by(|a, b| {
        cmp(a.0[0], b.0[0])
            .then(cmp(a.0[1], b.0[1]))
            .then(cmp(a.0[2], b.0[2]))
    });
    Ok(Closing::Closed(out.into_iter().map(|(_, b)| b).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exact::Loop;

    fn boxb(lo: V, hi: V) -> Body {
        Body::cuboid(lo, hi)
    }

    fn diff(from: Body, minus: Vec<Body>) -> Body {
        Body::Difference {
            from: Box::new(from),
            minus,
        }
    }

    fn polys(c: Closing) -> Vec<Vec<PolyFace>> {
        match c {
            Closing::Closed(v) => v
                .into_iter()
                .map(|b| match b {
                    Body::FlatSolid { faces } => faces,
                    other => panic!("{other:?}"),
                })
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    fn corners(f: &[PolyFace]) -> usize {
        let mut w = Weld::new();
        for p in f.iter().flat_map(|f| f.loops().flatten()) {
            w.id(*p);
        }
        w.pts.len()
    }

    #[test]
    fn a_box_minus_a_corner_box_is_one_l_shaped_solid() {
        let b = diff(
            boxb([0., 0., 0.], [2., 2., 1.]),
            vec![boxb([1., 1., 0.], [2., 2., 1.])],
        );
        let p = polys(close(&b).unwrap());
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].len(), 8, "bottom, top, six sides");
        assert!(p[0].iter().all(|f| f.inner.is_empty()));
        assert!((flat_solid_volume(&p[0]) - 3.0).abs() < 1e-12);
        assert_eq!(corners(&p[0]), 12);
    }

    #[test]
    fn a_hole_through_a_slab_is_an_inner_loop_of_top_and_bottom() {
        let b = diff(
            boxb([0., 0., 0.], [4., 4., 0.2]),
            vec![boxb([1.5, 1.5, -1.], [2.5, 2.5, 1.])],
        );
        let p = polys(close(&b).unwrap());
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].len(), 10);
        assert_eq!(p[0].iter().filter(|f| f.inner.len() == 1).count(), 2);
        assert!((flat_solid_volume(&p[0]) - 3.0).abs() < 1e-12);
    }

    #[test]
    fn two_boxes_that_share_a_face_are_one_box() {
        let b = Body::Union {
            of: vec![
                boxb([0., 0., 0.], [1., 1., 1.]),
                boxb([1., 0., 0.], [2., 1., 1.]),
            ],
        };
        let p = polys(close(&b).unwrap());
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].len(), 6);
        assert_eq!(corners(&p[0]), 8);
        assert!((flat_solid_volume(&p[0]) - 2.0).abs() < 1e-12);
    }

    #[test]
    fn a_full_width_slot_splits_the_solid_in_two_ordered_by_x() {
        let b = diff(
            boxb([0., 0., 0.], [6., 1., 0.5]),
            vec![boxb([2., -1., -1.], [3., 2., 1.])],
        );
        let p = polys(close(&b).unwrap());
        assert_eq!(p.len(), 2);
        assert!((flat_solid_volume(&p[0]) - 1.0).abs() < 1e-12);
        assert!((flat_solid_volume(&p[1]) - 1.5).abs() < 1e-12);
    }

    #[test]
    fn nothing_left_is_empty_and_pieces_that_touch_at_an_edge_or_corner_are_apart() {
        let none = diff(
            boxb([0., 0., 0.], [1., 1., 1.]),
            vec![boxb([-1., -1., -1.], [2., 2., 2.])],
        );
        assert_eq!(close(&none).unwrap(), Closing::Empty);
        let edge = Body::Union {
            of: vec![
                boxb([0., 0., 0.], [1., 1., 1.]),
                boxb([1., 1., 0.], [2., 2., 1.]),
            ],
        };
        assert_eq!(polys(close(&edge).unwrap()).len(), 2);
        let corner = Body::Union {
            of: vec![
                boxb([0., 0., 0.], [1., 1., 1.]),
                boxb([1., 1., 1.], [2., 2., 2.]),
            ],
        };
        assert_eq!(polys(close(&corner).unwrap()).len(), 2);
    }

    #[test]
    fn two_holes_that_touch_at_a_corner_leave_one_slab_with_two_inner_loops() {
        let b = diff(
            boxb([0., 0., 0.], [4., 4., 0.2]),
            vec![
                boxb([1., 1., -1.], [2., 2., 1.]),
                boxb([2., 2., -1.], [3., 3., 1.]),
            ],
        );
        let p = polys(close(&b).unwrap());
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].len(), 14);
        assert_eq!(p[0].iter().filter(|f| f.inner.len() == 2).count(), 2);
        assert!((flat_solid_volume(&p[0]) - 2.8).abs() < 1e-12);
    }

    #[test]
    fn an_l_of_two_boxes_has_one_top_and_no_point_in_the_middle_of_an_edge() {
        let b = Body::Union {
            of: vec![
                boxb([0., 0., 0.], [4., 2., 0.2]),
                boxb([0., 2., 0.], [2., 4., 0.2]),
            ],
        };
        let p = polys(close(&b).unwrap());
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].len(), 8);
        assert_eq!(corners(&p[0]), 12);
        assert!((flat_solid_volume(&p[0]) - 2.4).abs() < 1e-12);
    }

    #[test]
    fn a_curved_cutter_leaves_the_difference_with_a_reason() {
        let round = Body::Extrusion {
            outer: Loop::circle([2., 2.], 0.25, -1.),
            holes: vec![],
            direction: [0., 0., 2.],
        };
        let b = diff(boxb([0., 0., 0.], [4., 4., 0.2]), vec![round]);
        match close(&b).unwrap() {
            Closing::Stays(why) => assert!(why.contains("curved"), "{why}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_slab_cut_by_a_sloping_plane_has_one_flat_top_and_one_sloping_face() {
        // The plane z = 0.1 + x tan 30 cuts the top of a slab 4 x 4 x 0.2 m.
        let t = 30f64.to_radians().tan();
        let cutter = Body::Extrusion {
            outer: Loop::polygon(&[
                [-1.0, -1.0, 0.1 - t],
                [-1.0, -1.0, 0.1 + 2.0 * t],
                [2.0, -1.0, 0.1 + 2.0 * t],
            ]),
            holes: vec![],
            direction: [0.0, 6.0, 0.0],
        };
        let b = diff(boxb([0., 0., 0.], [4., 4., 0.2]), vec![cutter]);
        let p = polys(close(&b).unwrap());
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].len(), 7);
        assert_eq!(corners(&p[0]), 10);
        let want = 3.2 - 0.02 * 3f64.sqrt();
        assert!((flat_solid_volume(&p[0]) - want).abs() < 1e-9);
    }

    #[test]
    fn a_mirrored_polyhedron_with_holes_keeps_its_faces_outward() {
        let b = diff(
            boxb([0., 0., 0.], [4., 4., 0.2]),
            vec![boxb([1.5, 1.5, -1.], [2.5, 2.5, 1.])],
        );
        let body = match close(&b).unwrap() {
            Closing::Closed(mut v) => v.remove(0),
            other => panic!("{other:?}"),
        };
        let m = body.mapped(&|p| [-p[0], p[1], p[2]]);
        assert!((m.volume() - 3.0).abs() < 1e-12);
        let Body::FlatSolid { faces } = &m else {
            panic!()
        };
        let mut w = Weld::new();
        let ids: Vec<IdFace> = faces
            .iter()
            .map(|f| IdFace {
                loops: f
                    .loops()
                    .map(|l| l.iter().map(|&p| w.id(p)).collect())
                    .collect(),
            })
            .collect();
        check(&ids, &w.pts, faces, 3.0).unwrap();
    }

    #[test]
    fn a_shell_that_is_open_or_looks_inwards_fails_the_check() {
        let cube = |rev: bool, drop_top: bool| {
            let p = |x: f64, y: f64, z: f64| [x, y, z];
            let mut f = vec![
                vec![p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)],
                vec![p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)],
                vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)],
                vec![p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)],
                vec![p(1., 1., 0.), p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.)],
                vec![p(0., 1., 0.), p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.)],
            ];
            if drop_top {
                f.remove(1);
            }
            if rev {
                f.iter_mut().for_each(|l| l.reverse());
            }
            let faces: Vec<PolyFace> = f.into_iter().map(PolyFace::new).collect();
            let mut w = Weld::new();
            let ids: Vec<IdFace> = faces
                .iter()
                .map(|f| IdFace {
                    loops: f
                        .loops()
                        .map(|l| l.iter().map(|&q| w.id(q)).collect())
                        .collect(),
                })
                .collect();
            check(&ids, &w.pts, &faces, 1.0)
        };
        assert!(cube(false, false).is_ok());
        assert!(cube(false, true).unwrap_err().contains("not closed"));
        assert!(cube(true, false).unwrap_err().contains("outwards"));
    }

    #[test]
    fn a_spike_of_no_width_is_taken_out_of_a_ring() {
        let c = |x: f64, y: f64| Coord { x, y };
        // A square whose top edge has a spike that goes out and back past its own start.
        let ring = vec![
            c(0., 0.),
            c(4., 0.),
            c(4., 4.),
            c(3., 4.),
            c(2., 4.),
            c(2.5, 4.), // turns back along the edge...
            c(3.5, 4.), // ...and goes on past the point it left from
            c(0., 4.),
        ];
        let out = despike(ring);
        assert!(out.len() < 8);
        assert!((signed_area(&out) - 16.0).abs() < 1e-12);
        // Repeated points go too.
        let r = despike(vec![c(0., 0.), c(0., 0.), c(1., 0.), c(1., 1.)]);
        assert_eq!(r.len(), 3);
    }
}
