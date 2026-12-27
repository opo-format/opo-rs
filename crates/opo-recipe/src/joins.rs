//! Wall joins (decision 0026, proposals 0006 and 0007): the application says which walls are
//! in the project; this module finds where their paths meet and trims their plan shapes so
//! they join cleanly. A wall is one solid (decision 0028), and its plan shape is the union of
//! its joined layers, so the 3D corner and the plan agree. Each wall has three zones: its
//! front finish, its core (the run of `structure` layers) and its back finish.
//!
//! - **L** (two path ends meet): zone by zone, outer finish to outer finish, core to core,
//!   inner finish to inner finish, the two walls are split on the line through the points
//!   where the zones' boundaries cross. Outer faces meet outer faces, also for walls of two
//!   thicknesses;
//! - **T** (a path end meets another wall's path away from its ends): the meeting wall's
//!   core runs on to the other's core and interrupts its finish on that side; its finishes
//!   stop at the other's face;
//! - **crossing**: the wall listed first keeps its core whole; the other's core runs to it,
//!   cutting the first's finishes, and the finishes of the two meet in each corner;
//! - **any other overlap**: the wall listed first runs through.
//!
//! Walls join only where they share height.

use geo::{Area, BooleanOps, LineString, MultiPolygon, Polygon};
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
    /// The true path when it has arcs (proposal 0013); `path` is then its polyline, fine
    /// enough to find where walls meet. `None` for a path of straight segments.
    pub curve: Option<opo_feel::curve::Curve>,
    /// The top line of a wall with a straight path (proposal 0019); `top` is then its highest
    /// point. Walls join over the part where both are high enough.
    pub top_line: Option<crate::top_line::TopLine>,
}

impl WallPlan {
    /// The offsets from the path (positive to the left) of the wall's front face, the front
    /// and back of its core, and its back face (proposal 0007). The core is the run of
    /// `structure` layers; a wall without one is all core.
    pub fn zone_offsets(&self) -> [f64; 4] {
        let (front, back) = (self.left, self.left - self.thickness);
        let core: Vec<_> = self
            .layers
            .iter()
            .filter(|l| l.3.as_deref() == Some("structure"))
            .collect();
        match (core.first(), core.last()) {
            (Some(f), Some(l)) => [front, self.left - f.0, self.left - l.0 - l.1, back],
            _ => [front, front, back, back],
        }
    }

    /// Whether two walls share some height, so they can join.
    pub fn meets_in_height(&self, other: &WallPlan) -> bool {
        self.top.min(other.top) - self.bottom.max(other.bottom) > 1e-9
    }

    /// Whether the wall is higher than `level` where a point `p` in plan meets its path. A wall
    /// without a top line is as high everywhere as its `top`; with one, the height there is the
    /// lowest of the two sides of a step. Beyond the ends of the path the line is level.
    pub fn high_at(&self, p: [f64; 2], level: f64) -> bool {
        let Some(line) = &self.top_line else {
            return self.top > level + 1e-9;
        };
        let (a, b) = (self.path[0], self.path[self.path.len() - 1]);
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-12);
        let s = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len;
        self.bottom + line.at_left(s).min(line.at_right(s)) > level + 1e-9
    }

    /// The strips across a wall with a top line (as wide as the plan can be) where its line is
    /// higher than `level`; `None` for a wall without one (proposal 0019).
    fn high_strips(&self, level: f64) -> Option<MultiPolygon<f64>> {
        let line = self.top_line.as_ref()?;
        let p0 = self.path[0];
        let p1 = self.path[self.path.len() - 1];
        let (dx, dy) = (p1[0] - p0[0], p1[1] - p0[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-12);
        let (u, n) = ([dx / len, dy / len], [-dy / len, dx / len]);
        let (reach, across) = (len + 1e4, 1e4);
        let world = |s: f64, t: f64| (p0[0] + u[0] * s + n[0] * t, p0[1] + u[1] * s + n[1] * t);
        Some(MultiPolygon(
            line.above(level - self.bottom, -reach, reach)
                .into_iter()
                .map(|[a, b]| {
                    Polygon::new(
                        LineString::from(vec![
                            world(a, -across),
                            world(b, -across),
                            world(b, across),
                            world(a, across),
                            world(a, -across),
                        ]),
                        vec![],
                    )
                })
                .collect(),
        ))
    }

    /// The heights at which a wall with a top line changes where it meets the ends of other
    /// walls: its own height there, from the base up (proposal 0019).
    fn heights_at_meetings(&self, others: &[WallPlan], me: usize) -> Vec<f64> {
        let Some(line) = &self.top_line else {
            return Vec::new();
        };
        let (a, b) = (self.path[0], self.path[self.path.len() - 1]);
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-12);
        let mut out = Vec::new();
        for o in others
            .iter()
            .enumerate()
            .filter(|(k, _)| *k != me)
            .map(|(_, o)| o)
        {
            for p in [o.path[0], o.path[o.path.len().saturating_sub(1)]] {
                if o.path.len() < 2 || nearest(p, &self.path).0 > MEET {
                    continue;
                }
                let s = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len;
                out.push(self.bottom + line.at_left(s));
                out.push(self.bottom + line.at_right(s));
            }
        }
        out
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
        let mut curve = None;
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
            // A path given as a curve value: lines are a polyline; arcs keep the true curve.
            v @ Value::Context(_) => match opo_feel::curve::Curve::from_value(&v, false) {
                Ok(c) if c.straight() => {
                    let mut pts: Vec<[f64; 2]> = c
                        .pieces
                        .iter()
                        .map(|p| {
                            let a = p.start();
                            [a[0], a[1]]
                        })
                        .collect();
                    if let Some(last) = c.pieces.last() {
                        let e = last.end();
                        pts.push([e[0], e[1]]);
                    }
                    pts
                }
                Ok(c) => {
                    let pts = c.polyline(1e-4).iter().map(|p| [p[0], p[1]]).collect();
                    curve = Some(c);
                    pts
                }
                Err(e) => return Err(Error::Op(format!("wall join: path: {e}"))),
            },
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
            curve,
            top_line: None,
        })
    }
}

/// How the walls meet at one wall end (proposal 0009).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JoinKind {
    /// What the engine does under proposals 0006 and 0007; the default.
    #[default]
    Automatic,
    /// Not joined: each wall keeps the shape it would have alone, ends square on its path end,
    /// and the two may overlap.
    None,
    /// At an L, the zones meet on the lines of proposal 0007. At a T or a crossing the same as
    /// [`JoinKind::Automatic`].
    Mitre,
    /// At an L, the wall placed first runs through and the other stops against it, zone by
    /// zone, core to core. At a T or a crossing the same as [`JoinKind::Automatic`].
    Butt,
}

/// An end of a wall's path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallEnd {
    /// The first point of the path.
    Start,
    /// The last point of the path.
    End,
}

/// The application's choice of [`JoinKind`] for one wall end (proposal 0009).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JoinOverride {
    /// The wall's position in the list given to [`join_with`].
    pub wall: usize,
    /// Which end of its path.
    pub end: WallEnd,
    /// How the walls meet there.
    pub kind: JoinKind,
}

impl JoinOverride {
    /// The choice of `kind` for the `end` of the wall at position `wall`.
    pub fn new(wall: usize, end: WallEnd, kind: JoinKind) -> Self {
        JoinOverride { wall, end, kind }
    }
}

impl JoinKind {
    /// Read a saved join value (`join_start` or `join_end` of a wall, proposal 0046):
    /// `none`, `mitre` or `butt`; `automatic`, anything else and a missing value are
    /// [`JoinKind::Automatic`].
    pub fn from_value(v: Option<&Value>) -> JoinKind {
        match v {
            Some(Value::String(s)) => match s.as_str() {
                "none" => JoinKind::None,
                "mitre" => JoinKind::Mitre,
                "butt" => JoinKind::Butt,
                _ => JoinKind::Automatic,
            },
            _ => JoinKind::Automatic,
        }
    }
}

/// The joins saved on a wall (proposal 0046): its `join_start` and `join_end` values, in that
/// order. A wall without them has [`JoinKind::Automatic`] at both ends.
pub fn saved_joins(ev: &Evaluation) -> [JoinKind; 2] {
    [
        JoinKind::from_value(ev.eval("join_start").ok().as_ref()),
        JoinKind::from_value(ev.eval("join_end").ok().as_ref()),
    ]
}

/// The overrides that the walls' saved joins give (proposal 0046), then the application's own.
/// `saved[i]` is the `[start, end]` of wall `i` (see [`saved_joins`]). An end saved as
/// [`JoinKind::Automatic`] gives none; an application override for the same wall end replaces
/// the saved one.
pub fn with_saved_joins(saved: &[[JoinKind; 2]], overrides: &[JoinOverride]) -> Vec<JoinOverride> {
    let mut out = Vec::new();
    for (wall, kinds) in saved.iter().enumerate() {
        for (end, kind) in [(WallEnd::Start, kinds[0]), (WallEnd::End, kinds[1])] {
            if kind != JoinKind::Automatic
                && !overrides.iter().any(|o| o.wall == wall && o.end == end)
            {
                out.push(JoinOverride::new(wall, end, kind));
            }
        }
    }
    out.extend_from_slice(overrides);
    out
}

/// A meeting found at a wall's path end: reported also when the kind is [`JoinKind::None`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meeting {
    /// The end of this wall's path that meets.
    pub end: WallEnd,
    /// The wall it meets (its position in the list).
    pub other: usize,
    /// The kind applied (an override, or [`JoinKind::Automatic`]).
    pub kind: JoinKind,
}

/// One wall after joining: its share of the plan, and its layer bands inside it.
#[derive(Debug, Clone)]
pub struct JoinedWall {
    /// The meetings at this wall's path ends, in the order found.
    pub meetings: Vec<Meeting>,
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
pub(crate) struct Lines(Vec<([f64; 2], [f64; 2])>, std::cell::OnceCell<LineIndex>);

/// Lines of one direction (its bits), each with its offset from the origin, sorted by offset.
type LineIndex = std::collections::HashMap<[u64; 2], Vec<(f64, usize)>>;

impl Lines {
    pub(crate) fn add(&mut self, p: [f64; 2], d: [f64; 2]) {
        let d = unit(d);
        if d != [0.0, 0.0] {
            self.0.push((p, d));
            self.1 = std::cell::OnceCell::new();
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
        Self::snap_near(&near, v, tol)
    }

    /// [`Lines::snap`] with the lines that lie within `tol` of `v` already found, in order.
    fn snap_near(near: &[&([f64; 2], [f64; 2])], v: [f64; 2], tol: f64) -> [f64; 2] {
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
    pub(crate) fn snapped(&self, shape: &MultiPolygon<f64>, tol: f64) -> MultiPolygon<f64> {
        // Lines of one direction, by their offset from the origin: the lines within `tol` of a
        // point are found by a search in each group, not by going through all of them. (Only
        // for many lines; the result is the same lines in the same order.)
        let index: Option<&LineIndex> = (self.0.len() > 32).then(|| {
            self.1.get_or_init(|| {
                let mut g = LineIndex::new();
                for (i, (p, d)) in self.0.iter().enumerate() {
                    g.entry([d[0].to_bits(), d[1].to_bits()])
                        .or_default()
                        .push((p[0] * d[1] - p[1] * d[0], i));
                }
                for v in g.values_mut() {
                    v.sort_by(|a, b| a.0.total_cmp(&b.0));
                }
                g
            })
        });
        let snap = |v: [f64; 2]| -> [f64; 2] {
            let Some(index) = index else {
                return self.snap(v, tol);
            };
            let mut hits: Vec<usize> = Vec::new();
            for (key, offs) in index {
                let d = [f64::from_bits(key[0]), f64::from_bits(key[1])];
                let at = v[0] * d[1] - v[1] * d[0];
                let slack = tol + 1e-9;
                let from = offs.partition_point(|o| o.0 < at - slack);
                for &(_, i) in offs[from..].iter().take_while(|o| o.0 <= at + slack) {
                    let (p, d) = &self.0[i];
                    if ((v[0] - p[0]) * d[1] - (v[1] - p[1]) * d[0]).abs() < tol {
                        hits.push(i);
                    }
                }
            }
            hits.sort_unstable();
            let near: Vec<_> = hits.iter().map(|&i| &self.0[i]).collect();
            Self::snap_near(&near, v, tol)
        };
        let ring = |ls: &LineString<f64>| {
            let mut pts: Vec<(f64, f64)> = Vec::new();
            for c in ls.coords() {
                let q = snap([c.x, c.y]);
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

/// Whether the bounding boxes of two shapes are apart (an empty shape has none).
pub fn boxes_apart(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> bool {
    use geo::BoundingRect;
    match (a.bounding_rect(), b.bounding_rect()) {
        (Some(p), Some(q)) => {
            p.max().x < q.min().x
                || q.max().x < p.min().x
                || p.max().y < q.min().y
                || q.max().y < p.min().y
        }
        _ => true,
    }
}

/// `a` with every vertex put back on the lines of its own edges (see [`difference_exact`]):
/// what it returns for a shape that nothing is cut from.
pub fn snapped_exact(a: &MultiPolygon<f64>) -> MultiPolygon<f64> {
    difference_exact(a, &MultiPolygon::new(Vec::new()))
}

/// `a` united with `b`, with every vertex put back on the lines of the two shapes' edges (see
/// [`difference_exact`]).
pub fn union_exact(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> MultiPolygon<f64> {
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
    lines.snapped(&a.union(b), tol)
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Where two lines (a point and a direction each) cross; `None` if they are parallel.
fn crossing(p: [f64; 2], d: [f64; 2], q: [f64; 2], e: [f64; 2]) -> Option<[f64; 2]> {
    let cross = d[0] * e[1] - d[1] * e[0];
    if cross.abs() < 1e-9 {
        return None;
    }
    let t = ((q[0] - p[0]) * e[1] - (q[1] - p[1]) * e[0]) / cross;
    Some([p[0] + d[0] * t, p[1] + d[1] * t])
}

/// The segments of two paths that cross each other inside both (not at an end), if any.
/// Whether two polylines come within `reach` of each other, or cross.
pub fn polylines_within(a: &[[f64; 2]], b: &[[f64; 2]], reach: f64) -> bool {
    path_crossing(a, b).is_some()
        || a.iter().any(|p| nearest(*p, b).0 <= reach)
        || b.iter().any(|p| nearest(*p, a).0 <= reach)
}

fn path_crossing(a: &[[f64; 2]], b: &[[f64; 2]]) -> Option<(usize, usize)> {
    for (i, s) in a.windows(2).enumerate() {
        for (j, t) in b.windows(2).enumerate() {
            let (d, e) = (sub(s[1], s[0]), sub(t[1], t[0]));
            let cross = d[0] * e[1] - d[1] * e[0];
            if cross.abs() < 1e-12 {
                continue;
            }
            let w = sub(t[0], s[0]);
            let u = (w[0] * e[1] - w[1] * e[0]) / cross;
            let v = (w[0] * d[1] - w[1] * d[0]) / cross;
            if u > 1e-9 && u < 1.0 - 1e-9 && v > 1e-9 && v < 1.0 - 1e-9 {
                return Some((i, j));
            }
        }
    }
    None
}

/// A square of half-size `r` round a point.
fn square(c: [f64; 2], r: f64) -> MultiPolygon<f64> {
    MultiPolygon(vec![Polygon::new(
        LineString::from(vec![
            (c[0] - r, c[1] - r),
            (c[0] + r, c[1] - r),
            (c[0] + r, c[1] + r),
            (c[0] - r, c[1] + r),
            (c[0] - r, c[1] - r),
        ]),
        vec![],
    )])
}

/// A shape cut to a half-plane only near a join (within `r` of `c`), so the rest of a long
/// or bent wall is untouched.
fn clip_near(
    shape: &MultiPolygon<f64>,
    c: [f64; 2],
    r: f64,
    keep: &MultiPolygon<f64>,
) -> MultiPolygon<f64> {
    shape.difference(&square(c, r).difference(keep))
}

/// An L corner found: (wall, other wall, corner point, direction into the wall, kind).
type Corner = (usize, usize, [f64; 2], [f64; 2], JoinKind);

/// Whether two directions into walls lie along one line (walls end to end, straight).
fn in_line(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] * b[1] - a[1] * b[0]).abs() < 1e-9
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
    join_with(walls, &[])
}

/// [`join`] with the application's choice of how walls meet at some wall ends (proposal 0009).
/// An end without an override is [`JoinKind::Automatic`]; an override on an end that meets
/// nothing is ignored. The wall placed first in `walls` runs through at a butt.
pub fn join_with(walls: &[WallPlan], overrides: &[JoinOverride]) -> Vec<JoinedWall> {
    // A wall whose path comes back to its start (a closed room, one wall for its four sides) is
    // joined at the closing corner like any other corner: it is cut at a vertex into two walls
    // that meet at both ends, and their results are put back together.
    let closed = |w: &WallPlan| {
        w.curve.is_none()
            && w.top_line.is_none()
            && w.path.len() >= 4
            && w.path
                .first()
                .zip(w.path.last())
                .is_some_and(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) <= MEET)
    };
    if !walls.iter().any(closed) {
        return join_with_open(walls, overrides);
    }
    // For each original wall, the positions of its parts in the split list.
    let mut split: Vec<WallPlan> = Vec::new();
    let mut parts: Vec<Vec<usize>> = Vec::new();
    for w in walls {
        if closed(w) {
            let k = w.path.len() / 2;
            let (mut a, mut b) = (w.clone(), w.clone());
            a.path = w.path[..=k].to_vec();
            b.path = w.path[k..].to_vec();
            parts.push(vec![split.len(), split.len() + 1]);
            split.extend([a, b]);
        } else {
            parts.push(vec![split.len()]);
            split.push(w.clone());
        }
    }
    let of_part: Vec<usize> = parts
        .iter()
        .enumerate()
        .flat_map(|(i, p)| p.iter().map(move |_| i))
        .collect();
    let overrides: Vec<JoinOverride> = overrides
        .iter()
        .filter_map(|o| {
            let p = parts.get(o.wall)?;
            let wall = match (o.end, p.len()) {
                (WallEnd::Start, _) => p[0],
                (WallEnd::End, n) => p[n - 1],
            };
            Some(JoinOverride { wall, ..*o })
        })
        .collect();
    let done = join_with_open(&split, &overrides);
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut first = done[p[0]].clone();
            first.meetings.retain(|m| of_part[m.other] != i);
            for m in &mut first.meetings {
                m.other = of_part[m.other];
            }
            for &q in &p[1..] {
                let more = &done[q];
                first.shape = crate::cuts::union_welded([&first.shape, &more.shape]);
                for (l, m) in first.layers.iter_mut().zip(&more.layers) {
                    l.0 = crate::cuts::union_welded([&l.0, &m.0]);
                }
                for (a, b) in first.pieces.iter_mut().zip(&more.pieces) {
                    a.2 = crate::cuts::union_welded([&a.2, &b.2]);
                }
                first
                    .meetings
                    .extend(
                        more.meetings
                            .iter()
                            .filter(|m| of_part[m.other] != i)
                            .map(|m| Meeting {
                                other: of_part[m.other],
                                ..*m
                            }),
                    );
            }
            first
        })
        .collect()
}

fn join_with_open(walls: &[WallPlan], overrides: &[JoinOverride]) -> Vec<JoinedWall> {
    let walls = shared_corners(walls);
    let n = walls.len();
    let mut out = join_active(&walls, &vec![true; n], overrides, None);
    // Heights where the set of walls present changes.
    let mut zs: Vec<f64> = walls
        .iter()
        .flat_map(|w| [w.bottom, w.top])
        .filter(|z| z.is_finite())
        .collect();
    for (i, w) in walls.iter().enumerate() {
        zs.extend(
            w.heights_at_meetings(&walls, i)
                .into_iter()
                .filter(|z| z.is_finite()),
        );
    }
    zs.sort_by(f64::total_cmp);
    zs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let lined = walls.iter().any(|w| w.top_line.is_some());
    let mut cache: Vec<(Vec<bool>, u64, Vec<JoinedWall>)> = Vec::new();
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
            let shape = if !lined && active.iter().all(|a| *a) {
                out[i].shape.clone()
            } else {
                // Walls with top lines join differently at each height (proposal 0019).
                let level = lined.then_some(mid);
                let key = level.map_or(0, f64::to_bits);
                let k = match cache.iter().position(|(a, l, _)| *a == active && *l == key) {
                    Some(k) => k,
                    None => {
                        cache.push((
                            active.clone(),
                            key,
                            join_active(&walls, &active, overrides, level),
                        ));
                        cache.len() - 1
                    }
                };
                cache[k].2[i].shape.clone()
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
///
/// With a `level`, walls with top lines meet only where both are higher than it at the joint
/// (proposal 0019).
/// The sets of active walls that share height, one for each stretch of height between the
/// bottoms and tops of the walls, without repeats and with three or more walls (the repair of
/// gaps at corners needs three).
fn height_sets(walls: &[WallPlan], active: &[bool]) -> Vec<Vec<usize>> {
    let mut levels: Vec<f64> = (0..walls.len())
        .filter(|&i| active[i])
        .flat_map(|i| [walls[i].bottom, walls[i].top])
        .collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut sets: Vec<Vec<usize>> = Vec::new();
    for w in levels.windows(2) {
        let set: Vec<usize> = (0..walls.len())
            .filter(|&i| active[i] && walls[i].bottom <= w[0] + 1e-9 && walls[i].top >= w[1] - 1e-9)
            .collect();
        if set.len() >= 3 && !sets.contains(&set) {
            sets.push(set);
        }
    }
    sets
}

/// Join the walls marked active (see [`join_active_once`]). Where butt overrides leave a piece
/// of the plan that the same walls cover without them (three or more walls meeting at one point,
/// opo-rs#452), that piece goes to the wall that has it without the overrides, so the outline of
/// the walls together does not depend on the order of the list; the order still decides which
/// wall runs through.
fn join_active(
    walls: &[WallPlan],
    active: &[bool],
    overrides: &[JoinOverride],
    level: Option<f64>,
) -> Vec<JoinedWall> {
    let mut out = join_active_once(walls, active, overrides, level);
    if !overrides.iter().any(|o| o.kind == JoinKind::Butt) {
        return out;
    }
    let plain: Vec<JoinOverride> = overrides
        .iter()
        .map(|o| JoinOverride {
            kind: if o.kind == JoinKind::Butt {
                JoinKind::Automatic
            } else {
                o.kind
            },
            ..*o
        })
        .collect();
    let auto = join_active_once(walls, active, &plain, level);
    let union_of = |j: &[JoinedWall]| {
        j.iter().fold(MultiPolygon::<f64>(Vec::new()), |acc, w| {
            union_exact(&acc, &w.shape)
        })
    };
    let missing = difference_exact(&union_of(&auto), &union_of(&out));
    let pieces: Vec<Polygon<f64>> = missing
        .0
        .into_iter()
        .filter(|p| p.unsigned_area() > 1e-6)
        .collect();
    for piece in pieces {
        let piece = MultiPolygon(vec![piece]);
        for i in 0..out.len() {
            let part = piece.intersection(&auto[i].shape);
            if part.unsigned_area() <= 0.0 {
                continue;
            }
            out[i].shape = union_exact(&out[i].shape, &part);
            for (k, layer) in out[i].layers.iter_mut().enumerate() {
                if let Some(al) = auto[i].layers.get(k) {
                    let part = piece.intersection(&al.0);
                    if part.unsigned_area() > 0.0 {
                        layer.0 = union_exact(&layer.0, &part);
                    }
                }
            }
        }
    }
    out
}

fn join_active_once(
    walls: &[WallPlan],
    active: &[bool],
    overrides: &[JoinOverride],
    level: Option<f64>,
) -> Vec<JoinedWall> {
    let meet = |a: usize, b: usize| active[a] && active[b] && walls[a].meets_in_height(&walls[b]);
    let high = |a: usize, b: usize, p: [f64; 2]| {
        level.is_none_or(|z| walls[a].high_at(p, z) && walls[b].high_at(p, z))
    };
    let n = walls.len();
    // Extend each wall's path at ends that meet another wall, so the walls overlap there.
    let mut paths: Vec<Vec<[f64; 2]>> = walls.iter().map(|w| w.path.clone()).collect();
    // (wall, other, corner, direction into the wall from the corner) for L joins.
    let mut corners: Vec<Corner> = Vec::new();
    // Pairs that meet but are not joined (kind `none`).
    let mut unjoined: Vec<(usize, usize)> = Vec::new();
    let mut meetings: Vec<Vec<Meeting>> = vec![Vec::new(); n];
    let kind_at = |wall: usize, end: WallEnd| {
        overrides
            .iter()
            .find(|o| o.wall == wall && o.end == end)
            .map(|o| o.kind)
    };
    // (stem wall, through wall) for T joins.
    let mut tees: Vec<(usize, usize)> = Vec::new();
    // (a, b) where wall a doubles back along wall b from its end: the later one runs behind.
    let mut doubled: Vec<(usize, usize)> = Vec::new();
    for a in 0..n {
        let pa = &walls[a].path;
        if pa.len() < 2 {
            continue;
        }
        for (end, inner) in [(0usize, 1usize), (pa.len() - 1, pa.len() - 2)] {
            let p = pa[end];
            for b in 0..n {
                if a == b || walls[b].path.len() < 2 || !meet(a, b) || !high(a, b, p) {
                    continue;
                }
                let pb = &walls[b].path;
                let (gap, _) = nearest(p, pb);
                if gap > MEET {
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
                // Nearly along the other (a few degrees, within a wall's thickness over its length)
                // is an overlap too: a run that doubles back at a sharp corner is.
                let far = |e: [f64; 2]| ((p[0] - e[0]).powi(2) + (p[1] - e[1]).powi(2)).sqrt();
                let len = far(pb[0]).max(far(pb[pb.len() - 1]));
                let thick = walls[a].thickness.max(walls[b].thickness);
                let overlaps = (cross.abs() < 1e-9
                    || (cross.abs() < 0.05 && cross.abs() * len <= thick))
                    && away.is_none_or(|w| into[0] * w[0] + into[1] * w[1] > 0.0);
                if overlaps {
                    if away.is_some_and(|w| into[0] * w[0] + into[1] * w[1] > 0.0) {
                        doubled.push((a, b));
                    }
                    continue;
                }
                let at_end = [pb[0], pb[pb.len() - 1]]
                    .iter()
                    .any(|e| ((e[0] - p[0]).powi(2) + (e[1] - p[1]).powi(2)).sqrt() <= MEET);
                let this = if end == 0 {
                    WallEnd::Start
                } else {
                    WallEnd::End
                };
                // The kind: at an L, the override of the wall placed first that has one; at a T,
                // the override on the meeting wall's end (proposal 0009).
                let kind = if at_end {
                    let other_end = if dist(pb[0], p) <= dist(pb[pb.len() - 1], p) {
                        WallEnd::Start
                    } else {
                        WallEnd::End
                    };
                    let mine = kind_at(a, this).map(|k| (a, k));
                    let theirs = kind_at(b, other_end).map(|k| (b, k));
                    match (mine, theirs) {
                        (Some(m), Some(t)) => {
                            if m.0 < t.0 {
                                m.1
                            } else {
                                t.1
                            }
                        }
                        (Some(m), None) => m.1,
                        (None, Some(t)) => t.1,
                        (None, None) => JoinKind::Automatic,
                    }
                } else {
                    kind_at(a, this).unwrap_or_default()
                };
                meetings[a].push(Meeting {
                    end: this,
                    other: b,
                    kind,
                });
                if kind == JoinKind::None {
                    unjoined.push((a, b));
                    continue;
                }
                let ext = walls[b].thickness + walls[a].thickness;
                let q = [p[0] - into[0] * ext, p[1] - into[1] * ext];
                paths[a][end] = q;
                if at_end {
                    corners.push((a, b, p, into, kind));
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
    let empty = || MultiPolygon::<f64>(Vec::new());
    let offs: Vec<[f64; 4]> = walls.iter().map(WallPlan::zone_offsets).collect();
    // Each wall's three zones (front finish, core, back finish), each its band along the
    // extended path; empty where a zone has no thickness.
    let mut zones: Vec<[MultiPolygon<f64>; 3]> = (0..n)
        .map(|i| {
            let o = offs[i];
            [0, 1, 2].map(|z| {
                if o[z] - o[z + 1] > 1e-12 {
                    band(i, o[z], o[z + 1])
                } else {
                    empty()
                }
            })
        })
        .collect();
    // The line of a wall's zone boundary `k` (0 front face, 1 core front, 2 core back,
    // 3 back face) along its segment `seg`.
    let boundary = |i: usize, seg: usize, k: usize| -> ([f64; 2], [f64; 2]) {
        let path = &walls[i].path;
        let seg = seg.min(path.len() - 2);
        let d = unit(sub(path[seg + 1], path[seg]));
        let o = offs[i][k];
        ([path[seg][0] - d[1] * o, path[seg][1] + d[0] * o], d)
    };
    let end_seg = |i: usize, c: [f64; 2]| {
        let path = &walls[i].path;
        let first = path[0];
        if (first[0] - c[0]).abs() + (first[1] - c[1]).abs() < 2.0 * MEET {
            0
        } else {
            path.len() - 2
        }
    };
    // L joins (proposal 0007): zone by zone, from the outside of the corner to the inside,
    // each pair of zones is split on the line through the points where their outer
    // boundaries cross and where their inner boundaries cross. Outer faces meet outer faces,
    // cores meet cores, inner faces meet inner faces.
    // The other wall's record of the same corner (two walls can meet at both ends).
    let partner = |a: usize, b: usize, c: [f64; 2]| {
        corners
            .iter()
            .find(|t| t.0 == b && t.1 == a && dist(t.2, c) <= 2.0 * MEET)
            .copied()
    };
    for &(a, b, c, into_a, kind) in &corners {
        if a > b && partner(a, b, c).is_some() {
            continue; // each corner once
        }
        let Some((_, _, _, into_b, _)) = partner(a, b, c) else {
            continue;
        };
        let reach = 3.0 * (walls[a].thickness + walls[b].thickness);
        let (sa, sb) = (end_seg(a, c), end_seg(b, c));
        // Boundaries of each wall from the outside of the corner to the inside.
        let order = |i: usize, seg: usize, other_into: [f64; 2]| -> [usize; 4] {
            let (_, d) = boundary(i, seg, 0);
            let left = [-d[1], d[0]];
            if left[0] * other_into[0] + left[1] * other_into[1] > 0.0 {
                [3, 2, 1, 0] // the other wall is on this one's front: the back is outside
            } else {
                [0, 1, 2, 3]
            }
        };
        let (oa, ob) = (order(a, sa, into_b), order(b, sb, into_a));
        let points: Vec<Option<[f64; 2]>> = (0..4)
            .map(|k| {
                let (p, d) = boundary(a, sa, oa[k]);
                let (q, e) = boundary(b, sb, ob[k]);
                crossing(p, d, q, e)
            })
            .collect();
        // Far enough to take in the whole mitre, however sharp the corner.
        let reach = points
            .iter()
            .flatten()
            .map(|p| 1.5 * dist(*p, c))
            .fold(reach, f64::max);
        for k in 0..3 {
            let (za, zb) = (oa[k].min(oa[k + 1]), ob[k].min(ob[k + 1]));
            if kind == JoinKind::Butt && !in_line(into_a, into_b) {
                // Butt (proposal 0009): A, placed first, runs through. Its zone k runs on to
                // the outer face of B's zone k; B's zone k starts at the inner face of A's.
                let (bp, bd) = boundary(b, sb, ob[k]);
                let (ap, ad) = boundary(a, sa, oa[k + 1]);
                lines.add(bp, bd);
                lines.add(ap, ad);
                let far = |into: [f64; 2], i: usize| {
                    let r = 4.0 * (walls[a].thickness + walls[b].thickness) + walls[i].thickness;
                    [c[0] + into[0] * r, c[1] + into[1] * r]
                };
                let keep_a = half_plane(bp, bd, far(into_a, a), big, 0.0);
                let keep_b = half_plane(ap, ad, far(into_b, b), big, 0.0);
                zones[a][za] = clip_near(&zones[a][za], c, reach, &keep_a);
                zones[b][zb] = clip_near(&zones[b][zb], c, reach, &keep_b);
                continue;
            }
            let (line_at, line) = match (points[k], points[k + 1]) {
                (Some(p), Some(q)) if dist(p, q) > 1e-9 => (p, sub(q, p)),
                // Walls in line, or a zone of no thickness on both: square across.
                _ => (c, [-into_a[1], into_a[0]]),
            };
            lines.add(line_at, line);
            let far = |into: [f64; 2], i: usize| {
                let r = 4.0 * (walls[a].thickness + walls[b].thickness) + walls[i].thickness;
                [c[0] + into[0] * r, c[1] + into[1] * r]
            };
            let keep_a = half_plane(line_at, line, far(into_a, a), big, 0.0);
            let keep_b = half_plane(line_at, line, far(into_b, b), big, 0.0);
            zones[a][za] = clip_near(&zones[a][za], c, reach, &keep_a);
            zones[b][zb] = clip_near(&zones[b][zb], c, reach, &keep_b);
        }
    }
    // T joins: the stem's core runs on to the through wall's core and interrupts its finish
    // on that side; the stem's finishes stop at the through wall's face.
    for &(a, b) in &tees {
        let pa = &walls[a].path;
        let (end, inner) = if nearest(pa[0], &walls[b].path).0 <= MEET {
            (0, 1)
        } else {
            (pa.len() - 1, pa.len() - 2)
        };
        let into = unit(sub(pa[inner], pa[end]));
        let (_, t) = nearest(pa[end], &walls[b].path);
        let seg = (t.floor() as usize).min(walls[b].path.len() - 2);
        let (_, d) = boundary(b, seg, 0);
        // How steeply the stem leaves the through wall: the sine of the angle, positive to its front.
        let d = unit(d);
        let sine = d[0] * into[1] - d[1] * into[0];
        let near_front = sine > 0.0;
        let (face, core) = if near_front { (0, 1) } else { (3, 2) };
        // Square to the through wall: along a stem that leaves it at a sharp angle, a point can
        // still lie inside it.
        let off = big / 4.0 * sine.signum();
        let inside = [pa[end][0] - d[1] * off, pa[end][1] + d[0] * off];
        let (fp, fd) = boundary(b, seg, face);
        let (cp, cd) = boundary(b, seg, core);
        let at_face = half_plane(fp, fd, inside, big, 0.0);
        let at_core = half_plane(cp, cd, inside, big, 0.0);
        // Far enough for the stem to come clear of the through wall, however sharp the angle.
        let both = walls[a].thickness + walls[b].thickness;
        let reach = (3.0 * both).max(both / sine.abs()).min(big);
        let here = pa[end];
        for z in [0, 2] {
            zones[a][z] = clip_near(&zones[a][z], here, reach, &at_face);
        }
        zones[a][1] = clip_near(&zones[a][1], here, reach, &at_core);
        let near = if near_front { 0 } else { 2 };
        // Cut with the core reaching a hair past the through wall's core face, so the finish
        // falls cleanly into two pieces.
        let past = half_plane(cp, cd, inside, big, 1e-6);
        let cut = band(a, offs[a][1], offs[a][2])
            .intersection(&past)
            .intersection(&square(here, reach));
        zones[b][near] = zones[b][near].difference(&cut);
    }
    // Any other overlap: the wall listed first runs through. Where two walls cross, only its
    // core runs through: the other's core runs to it, cutting its finishes, and the
    // finishes of the two meet in each corner of the crossing.
    for a in 0..n {
        for b in 0..a {
            if doubled
                .iter()
                .any(|&(x, y)| (x == a && y == b) || (x == b && y == a))
            {
                // Doubled back along the other: the later wall is behind it, and gives up its zones.
                for layer in zones[a].iter_mut() {
                    *layer = MultiPolygon::new(vec![]);
                }
                continue;
            }
            if !meet(a, b)
                || tees.contains(&(a, b))
                || tees.contains(&(b, a))
                || corners.iter().any(|c| c.0 == a && c.1 == b)
                || unjoined.contains(&(a, b))
                || unjoined.contains(&(b, a))
            {
                continue;
            }
            match path_crossing(&walls[a].path, &walls[b].path) {
                Some((sa, sb)) => {
                    let core_b = zones[b][1].clone();
                    let whole_core_a = zones[a][1].clone();
                    let core_a = whole_core_a.difference(&core_b);
                    for z in [0, 2] {
                        zones[b][z] = zones[b][z].difference(&whole_core_a);
                        zones[a][z] = zones[a][z].difference(&core_b);
                    }
                    zones[a][1] = core_a;
                    for (za, fa, ca) in [(0, 0, 1), (2, 3, 2)] {
                        for (zb, fb, cb) in [(0, 0, 1), (2, 3, 2)] {
                            let shared = zones[a][za].intersection(&zones[b][zb]);
                            if shared.0.is_empty() {
                                continue;
                            }
                            let (p, d) = boundary(a, sa, fa);
                            let (q, e) = boundary(b, sb, fb);
                            let (r, f) = boundary(a, sa, ca);
                            let (u, g) = boundary(b, sb, cb);
                            let (Some(outer), Some(inner)) =
                                (crossing(p, d, q, e), crossing(r, f, u, g))
                            else {
                                continue;
                            };
                            // Each wall keeps the side of the corner line towards its own
                            // run into this corner.
                            let toward = |dir: [f64; 2], side_of: usize, zone: usize| {
                                let (_, h) = if side_of == a {
                                    boundary(a, sa, 0)
                                } else {
                                    boundary(b, sb, 0)
                                };
                                let left = [-h[1], h[0]];
                                let s = left[0] * dir[0] + left[1] * dir[1];
                                let want = if zone == 0 { 1.0 } else { -1.0 };
                                if s * want >= 0.0 {
                                    dir
                                } else {
                                    [-dir[0], -dir[1]]
                                }
                            };
                            let da = toward(d, b, zb);
                            let db = toward(e, a, za);
                            let line = sub(outer, inner);
                            lines.add(inner, line);
                            let t = walls[a].thickness + walls[b].thickness;
                            let side_a = half_plane(
                                inner,
                                line,
                                [inner[0] + da[0] * t, inner[1] + da[1] * t],
                                big,
                                0.0,
                            );
                            let side_b = half_plane(
                                inner,
                                line,
                                [inner[0] + db[0] * t, inner[1] + db[1] * t],
                                big,
                                0.0,
                            );
                            zones[a][za] = zones[a][za].difference(&shared.intersection(&side_b));
                            zones[b][zb] = zones[b][zb].difference(&shared.intersection(&side_a));
                        }
                    }
                }
                None => {
                    let mut whole_b = zones[b].iter().fold(empty(), |acc, z| acc.union(z));
                    // Under top lines, walls overlap only where both are higher than the level.
                    if let Some(z) = level {
                        for w in [a, b] {
                            if let Some(high) = walls[w].high_strips(z) {
                                whole_b = whole_b.intersection(&high);
                            }
                        }
                    }
                    for zone in zones[a].iter_mut() {
                        *zone = zone.difference(&whole_b);
                    }
                }
            }
        }
    }
    // The polygon library can panic on near-degenerate input; a missed gap is then left as it
    // was, as before this repair existed.
    // The repair is made for the walls that share height, at each height: walls of another storey
    // must not cover a gap or be given its fill. A wall that spans two storeys is in the set of
    // each.
    for set in height_sets(walls, active) {
        let before = zones.clone();
        let repaired = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut zones = zones.clone();
            let on = |i: usize| set.contains(&i);
            // Where three or more walls meet, the cuts of the different pairs need not pass through
            // one point, and a piece can be cut from every wall and belong to none (opo-rs#113).
            // Such a hole lies inside the joined plan: give each part of it to the wall zone whose
            // own band covers it.
            let mut whole = empty();
            for (i, z) in zones.iter().enumerate() {
                if !on(i) {
                    continue;
                }
                for m in z {
                    whole = whole.union(m);
                }
            }
            // What the walls cover by their own paths (not extended): anything of it that the
            // joined zones do not cover is a gap.
            let own = (0..n)
                .filter(|&i| on(i))
                .flat_map(|i| (0..3).map(move |z| (i, z)))
                .filter(|&(i, z)| offs[i][z] - offs[i][z + 1] > 1e-12)
                .fold(empty(), |acc, (i, z)| {
                    acc.union(&crate::ops::band_region(
                        &walls[i].path,
                        offs[i][z],
                        offs[i][z + 1],
                    ))
                });
            let holes: Vec<Polygon<f64>> = own
                .difference(&whole)
                .0
                .into_iter()
                .filter(|p| p.unsigned_area() > 1e-6)
                .collect();
            if !holes.is_empty() {
                let pristine: Vec<[MultiPolygon<f64>; 3]> = (0..n)
                    .map(|i| {
                        let o = offs[i];
                        [0, 1, 2].map(|z| {
                            if o[z] - o[z + 1] > 1e-12 && on(i) {
                                band(i, o[z], o[z + 1])
                            } else {
                                empty()
                            }
                        })
                    })
                    .collect();
                // Each gap goes whole to the wall zone whose own band covers most of it. A wall has
                // one plan shape over all its height, so it only takes a gap that no other wall
                // sharing some of its height covers: a wall that runs up through a floor must not
                // take a gap that a wall of the upper storey fills there.
                for hole in holes {
                    let hole = MultiPolygon(vec![hole]);
                    let mut candidates: Vec<(f64, usize, usize)> = (0..n)
                        .flat_map(|i| (0..3).map(move |z| (i, z)))
                        .map(|(i, z)| (hole.intersection(&pristine[i][z]).unsigned_area(), i, z))
                        .filter(|c| c.0 > 0.0)
                        .collect();
                    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
                    let free = |i: usize| {
                        (0..n)
                            .filter(|&j| j != i && active[j] && walls[i].meets_in_height(&walls[j]))
                            .all(|j| {
                                zones[j]
                                    .iter()
                                    .all(|m| hole.intersection(m).unsigned_area() < 1e-9)
                            })
                    };
                    if let Some(&(_, i, z)) = candidates.iter().find(|c| free(c.1)) {
                        zones[i][z] = zones[i][z].union(&hole);
                    }
                }
            }
            zones
        }));
        zones = repaired.unwrap_or(before);
    }
    // Rounding of the polygon library: far below a micrometre at building sizes.
    let tol = (big * 2e-8).max(1e-7);
    // Zones are put back on their lines first, so neighbouring zones share their edges
    // exactly and the wall's shape is one piece where they touch.
    let zones: Vec<[MultiPolygon<f64>; 3]> = zones
        .iter()
        .map(|z| z.clone().map(|m| lines.snapped(&m, tol)))
        .collect();
    let shapes: Vec<MultiPolygon<f64>> = zones
        .iter()
        .map(|z| z[0].union(&z[1]).union(&z[2]))
        .collect();
    (0..n)
        .map(|i| {
            let w = &walls[i];
            let layers = w
                .layers
                .iter()
                .map(|(s, t, m, f)| {
                    let l = w.left - s;
                    // The zone the layer lies in.
                    let mid = l - t / 2.0;
                    let z = (0..3)
                        .find(|&z| mid <= offs[i][z] + 1e-12 && mid >= offs[i][z + 1] - 1e-12)
                        .unwrap_or(1);
                    (
                        lines.snapped(&band(i, l, l - t).intersection(&zones[i][z]), tol),
                        m.clone(),
                        f.clone(),
                    )
                })
                .collect();
            if !active[i] {
                return JoinedWall {
                    meetings: Vec::new(),
                    shape: MultiPolygon(Vec::new()),
                    layers: Vec::new(),
                    pieces: Vec::new(),
                };
            }
            JoinedWall {
                meetings: meetings[i].clone(),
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
            curve: None,
            top_line: None,
        }
    }

    #[test]
    fn a_run_that_doubles_back_at_a_sharp_corner_lets_the_first_run_through() {
        // Curva's Wall preview: a run that doubles back at its middle point, about 180 degrees,
        // 2.3 mrad off the line it doubles back along. The first wall keeps its solid.
        let j = join(&[
            wall(vec![[0.0, 0.0], [3.0, 0.0]], 0.3),
            wall(vec![[3.0, 0.0], [0.003, 0.007]], 0.3),
        ]);
        assert!(
            (j[0].shape.unsigned_area() - 0.9).abs() < 1e-6,
            "{}",
            j[0].shape.unsigned_area()
        );
        assert!(
            j[1].shape.unsigned_area() < 1e-9,
            "{}",
            j[1].shape.unsigned_area()
        );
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
            curve: None,
            top_line: None,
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
    fn a_stem_is_not_cut_above_the_top_line_it_meets() {
        // Proposal 0019: a T under a through wall whose line steps from 2 m to 4 m.
        let mk = |path: Vec<[f64; 2]>, line: Option<Vec<[f64; 2]>>| WallPlan {
            top: 4.0,
            top_line: line.map(|points| crate::top_line::TopLine { points }),
            ..wall(path, 0.2)
        };
        let j = join(&[
            mk(
                vec![[0.0, 0.0], [6.0, 0.0]],
                Some(vec![[0.0, 2.0], [3.0, 2.0], [3.0, 4.0], [6.0, 4.0]]),
            ),
            mk(vec![[1.5, 3.0], [1.5, 0.0]], None),
        ]);
        let p = &j[1].pieces;
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!((p[0].0, p[0].1, p[1].0, p[1].1), (0.0, 2.0, 2.0, 4.0));
        assert!(
            (p[0].2.unsigned_area() - 0.2 * 2.9).abs() < 1e-6,
            "cut at the face"
        );
        assert!(
            (p[1].2.unsigned_area() - 0.2 * 3.0).abs() < 1e-6,
            "runs to the axis"
        );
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

    /// A wall of 10 mm finish, 100 mm core, 10 mm finish on its centre line.
    fn fcf(path: Vec<[f64; 2]>) -> WallPlan {
        WallPlan {
            path,
            left: 0.06,
            thickness: 0.12,
            layers: vec![
                (0.0, 0.01, Some("plaster".into()), Some("finish".into())),
                (0.01, 0.1, Some("block".into()), Some("structure".into())),
                (0.11, 0.01, Some("plaster".into()), Some("finish".into())),
            ],
            bottom: 0.0,
            top: 3.0,
            curve: None,
            top_line: None,
        }
    }

    /// The bounds of a shape: min x, min y, max x, max y.
    fn bounds(m: &MultiPolygon<f64>) -> [f64; 4] {
        m.0.iter()
            .flat_map(|p| p.exterior().coords())
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, c| {
                [b[0].min(c.x), b[1].min(c.y), b[2].max(c.x), b[3].max(c.y)]
            })
    }

    fn no_overlaps(j: &[JoinedWall]) {
        for a in 0..j.len() {
            for b in 0..a {
                let o = j[a].shape.intersection(&j[b].shape).unsigned_area();
                assert!(o < 1e-9, "walls {a} and {b} overlap by {o}");
            }
        }
    }

    #[test]
    fn at_a_tee_the_core_runs_to_the_core() {
        // Proposal 0007, opo-rs#79 row 1.
        let j = join(&[
            fcf(vec![[0.0, 0.0], [1.0, 0.0]]),
            fcf(vec![[0.5, 0.0], [0.5, 1.0]]),
        ]);
        no_overlaps(&j);
        assert!(
            (bounds(&j[1].layers[1].0)[1] - 0.05).abs() < 1e-12,
            "core to y = 0.05"
        );
        for f in [0, 2] {
            assert!(
                (bounds(&j[1].layers[f].0)[1] - 0.06).abs() < 1e-12,
                "finish to the face"
            );
        }
        // The through wall's front finish is cut where the core arrives: two pieces.
        assert_eq!(j[0].layers[0].0.0.len(), 2);
        assert!((j[0].layers[0].0.unsigned_area() - 0.01 * 0.9).abs() < 1e-9);
        assert_eq!(j[0].layers[2].0.0.len(), 1, "the far finish runs on");
        // Together the two walls cover the T with no gap.
        let total: f64 = j.iter().map(|w| w.shape.unsigned_area()).sum();
        assert!((total - (0.12 * 1.0 + 0.12 * 0.94)).abs() < 1e-9, "{total}");
    }

    #[test]
    fn at_a_crossing_only_the_first_core_runs_through() {
        // Proposal 0007, opo-rs#79 row 2.
        let j = join(&[
            fcf(vec![[0.0, 0.0], [1.0, 0.0]]),
            fcf(vec![[0.5, -0.5], [0.5, 0.5]]),
        ]);
        no_overlaps(&j);
        assert_eq!(j[0].layers[1].0.0.len(), 1, "the first core runs through");
        assert_eq!(j[1].layers[1].0.0.len(), 2, "the second core stops at it");
        assert_eq!(
            j[0].layers[0].0.0.len(),
            2,
            "the first wall's finishes stop"
        );
        assert_eq!(j[1].layers[0].0.0.len(), 2, "and so do the second's");
        let total: f64 = j.iter().map(|w| w.shape.unsigned_area()).sum();
        assert!(
            (total - (0.12 + 0.12 - 0.12 * 0.12)).abs() < 1e-9,
            "{total}"
        );
    }

    #[test]
    fn walls_of_two_thicknesses_meet_at_their_faces() {
        // Proposal 0007, opo-rs#79 row 3 and #67: outer faces meet, and the wall's shape
        // is the union of its joined layers.
        let j = join(&[
            wall(vec![[0.0, 0.0], [1.0, 0.0]], 0.3),
            wall(vec![[1.0, 0.0], [1.0, 1.0]], 0.1),
        ]);
        no_overlaps(&j);
        assert!(
            (bounds(&j[0].shape)[2] - 1.05).abs() < 1e-12,
            "{:?}",
            bounds(&j[0].shape)
        );
        let all = j[0].shape.union(&j[1].shape);
        assert!((bounds(&all)[2] - 1.05).abs() < 1e-9 && (bounds(&all)[1] + 0.15).abs() < 1e-9);
        // The corner is closed: outer 1.05 × 1.15 minus the inner 0.95 × 0.85.
        let total: f64 = j.iter().map(|w| w.shape.unsigned_area()).sum();
        assert!(
            (total - (1.05 * 1.15 - 0.95 * 0.85)).abs() < 1e-9,
            "{total}"
        );
        for w in &j {
            let layers = w
                .layers
                .iter()
                .fold(MultiPolygon(Vec::new()), |a, l| a.union(&l.0));
            assert!((layers.unsigned_area() - w.shape.unsigned_area()).abs() < 1e-9);
        }
    }

    #[test]
    fn at_a_corner_finishes_wrap_and_cores_meet() {
        let j = join(&[
            fcf(vec![[0.0, 0.0], [1.0, 0.0]]),
            fcf(vec![[1.0, 0.0], [1.0, 1.0]]),
        ]);
        no_overlaps(&j);
        // The core of each reaches the other's core corner, the outer finish its face.
        assert!((bounds(&j[0].layers[1].0)[2] - 1.05).abs() < 1e-12);
        assert!(
            (bounds(&j[0].layers[2].0)[2] - 1.06).abs() < 1e-12,
            "outer finish wraps"
        );
        let total: f64 = j.iter().map(|w| w.shape.unsigned_area()).sum();
        assert!(
            (total - (1.06 * 1.06 - 0.94 * 0.94)).abs() < 1e-9,
            "{total}"
        );
    }

    #[test]
    fn a_tee_at_a_sharp_angle_does_not_overlap() {
        let layered = |path| WallPlan {
            layers: vec![
                (0.0, 0.05, None, Some("finish".into())),
                (0.05, 0.2, None, Some("structure".into())),
                (0.25, 0.05, None, Some("finish".into())),
            ],
            ..wall(path, 0.3)
        };
        for angle in [0.2f64, 1.0, 2.0, 3.0, 5.0, 8.0, 10.0, 30.0, 90.0] {
            for side in [1.0, -1.0] {
                let (s, c) = angle.to_radians().sin_cos();
                let through = vec![[0.0, 0.0], [6.0, 0.0]];
                let stem = vec![[3.0, 0.0], [3.0 + 4.0 * c, 4.0 * s * side]];
                let j = join(&[layered(through), layered(stem)]);
                let o = j[0].shape.intersection(&j[1].shape).unsigned_area();
                // Walls this long keep a little of the polygon library's rounding.
                assert!(o < 1e-6, "{angle} degrees: overlap {o}");
            }
        }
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

    fn layered(path: Vec<[f64; 2]>, t: f64) -> WallPlan {
        let f = t / 6.0;
        WallPlan {
            path,
            left: t / 2.0,
            thickness: t,
            layers: vec![
                (0.0, f, Some("a".into()), Some("finish".into())),
                (f, t - 2.0 * f, Some("m".into()), Some("structure".into())),
                (t - f, f, Some("a".into()), Some("finish".into())),
            ],
            bottom: 0.0,
            top: 3.0,
            curve: None,
            top_line: None,
        }
    }

    fn overlap(j: &[JoinedWall]) -> f64 {
        let mut over = 0.0;
        for a in 0..j.len() {
            for b in a + 1..j.len() {
                over += j[a].shape.intersection(&j[b].shape).unsigned_area();
            }
        }
        over
    }

    /// opo-rs#100: three walls at one corner overlapped for some positions. The numbers are
    /// the issue's, as given.
    #[test]
    #[allow(clippy::approx_constant)]
    fn the_plans_of_opo_rs_100_do_not_overlap() {
        let cases: [[([f64; 2], [f64; 2]); 3]; 3] = [
            [
                ([0.0, 0.0], [4.0, -6.0]),
                ([0.0, 0.0], [4.0, 0.0]),
                ([4.0, 0.0], [-2.0, 0.0]),
            ],
            [
                ([6.0, 4.0], [0.0, 0.0]),
                ([6.0, 4.0], [6.0, 0.0]),
                ([6.0, 0.0], [6.0, 6.0]),
            ],
            [
                ([1.414213562, 1.414213562], [7.071067812, -1.414213562]),
                ([5.656854249, 0.0], [8.485281374, 0.0]),
                ([0.0, 0.0], [11.313708499, 0.0]),
            ],
        ];
        for (k, c) in cases.iter().enumerate() {
            for t in [0.2, 0.3] {
                let w: Vec<_> = c.iter().map(|(a, b)| layered(vec![*a, *b], t)).collect();
                let w1: Vec<_> = c.iter().map(|(a, b)| wall(vec![*a, *b], t)).collect();
                let o = overlap(&join(&w));
                assert!(o < 1e-6, "case {k}, layered, {t}: {o:e}");
                let o1 = overlap(&join(&w1));
                assert!(o1 < 1e-6, "case {k}, one layer, {t}: {o1:e}");
            }
        }
    }

    /// opo-rs#113: three walls with uneven layers that end in one point left a hole.
    #[test]
    fn three_walls_with_uneven_layers_leave_no_hole() {
        let uneven = |p: [[f64; 2]; 2]| WallPlan {
            path: p.to_vec(),
            left: 0.175,
            thickness: 0.35,
            layers: vec![
                (0.0, 0.02, None, Some("finish".into())),
                (0.02, 0.12, None, Some("finish".into())),
                (0.14, 0.2, None, Some("structure".into())),
                (0.34, 0.01, None, Some("finish".into())),
            ],
            bottom: 0.0,
            top: 3.0,
            curve: None,
            top_line: None,
        };
        let star = |a: f64| {
            let a = a.to_radians();
            [[3.0, 0.0], [3.0 + 3.0 * a.cos(), 3.0 * a.sin()]]
        };
        type Plan = (&'static str, Vec<[[f64; 2]; 2]>, f64);
        let plans: [Plan; 3] = [
            (
                "T",
                vec![
                    [[0.0, 0.0], [3.0, 0.0]],
                    [[3.0, 0.0], [6.0, 0.0]],
                    [[3.0, 0.0], [3.0, 3.0]],
                ],
                3.088750,
            ),
            (
                "cross",
                vec![
                    [[0.0, 0.0], [3.0, 0.0]],
                    [[3.0, 0.0], [6.0, 0.0]],
                    [[3.0, 0.0], [3.0, 3.0]],
                    [[3.0, 0.0], [3.0, -3.0]],
                ],
                4.077500,
            ),
            ("star", vec![star(0.0), star(120.0), star(240.0)], 3.096956),
        ];
        for (name, p, expected) in plans {
            let j = join(&p.iter().map(|q| uneven(*q)).collect::<Vec<_>>());
            let total = j
                .iter()
                .fold(MultiPolygon::<f64>(vec![]), |u, x| u.union(&x.shape))
                .unsigned_area();
            assert!(
                (total - expected).abs() < 1e-5,
                "{name}: {total} not {expected}"
            );
            assert!(overlap(&j) < 1e-6, "{name}: overlap");
        }
    }

    /// Three walls of three layers meeting at a corner, in random positions and directions.
    #[test]
    fn random_corners_of_three_walls_do_not_overlap() {
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as f64 / (1u64 << 31) as f64) * 12.0 - 6.0
        };
        let mut bad: Vec<String> = Vec::new();
        let n = 1500;
        for k in 0..n {
            let c = [rnd().round(), rnd().round()];
            let e = [
                [rnd().round(), rnd().round()],
                [rnd().round(), rnd().round()],
                [rnd().round(), rnd().round()],
            ];
            if e.iter().any(|p| p == &c) {
                continue;
            }
            // Three walls meeting at c (ends in either direction).
            let mk = |p: [f64; 2], flip: bool| if flip { vec![p, c] } else { vec![c, p] };
            let w: Vec<_> = e
                .iter()
                .enumerate()
                .map(|(i, p)| layered(mk(*p, (k >> i) & 1 == 1), 0.3))
                .collect();
            let o = overlap(&join(&w));
            if o > 1e-6 {
                bad.push(format!(
                    "overlap {o:.4}: corner {c:?}, ends {e:?}, flips {}",
                    k & 7
                ));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    // Proposal 0009: how walls meet.
    fn three(path: Vec<[f64; 2]>, t: f64) -> WallPlan {
        let f = t / 3.0;
        WallPlan {
            path,
            left: t / 2.0,
            thickness: t,
            layers: vec![
                (0.0, f, Some("a".into()), Some("finish".into())),
                (f, f, Some("b".into()), Some("structure".into())),
                (2.0 * f, f, Some("c".into()), Some("finish".into())),
            ],
            bottom: 0.0,
            top: 3.0,
            curve: None,
            top_line: None,
        }
    }
    const A: [[f64; 2]; 2] = [[0.0, 0.0], [5.0, 0.0]];
    const B: [[f64; 2]; 2] = [[0.0, 0.0], [0.0, 4.0]];
    fn ov(wall: usize, end: WallEnd, kind: JoinKind) -> JoinOverride {
        JoinOverride { wall, end, kind }
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    }

    #[test]
    fn one_layer_walls_meet_as_the_proposal_tables_say() {
        let w = [wall(A.to_vec(), 0.3), wall(B.to_vec(), 0.3)];
        // (kind at B's start, A first?) -> areas of A, B and the shared area.
        let cases = [
            (JoinKind::Mitre, false, 1.5, 1.2, 0.0),
            (JoinKind::Butt, false, 1.545, 1.155, 0.0),
            (JoinKind::None, false, 1.5, 1.2, 0.0225),
            (JoinKind::Butt, true, 1.455, 1.245, 0.0),
        ];
        for (kind, swap, area_a, area_b, shared) in cases {
            let (list, o) = if swap {
                ([w[1].clone(), w[0].clone()], ov(0, WallEnd::Start, kind))
            } else {
                ([w[0].clone(), w[1].clone()], ov(0, WallEnd::Start, kind))
            };
            let o = if kind == JoinKind::Butt && !swap {
                ov(1, WallEnd::Start, kind)
            } else {
                o
            };
            let j = join_with(&list, &[o]);
            let (ia, ib) = if swap { (1, 0) } else { (0, 1) };
            close(j[ia].shape.unsigned_area(), area_a);
            close(j[ib].shape.unsigned_area(), area_b);
            close(j[0].shape.intersection(&j[1].shape).unsigned_area(), shared);
        }
    }

    #[test]
    fn a_butt_runs_layer_group_by_layer_group() {
        let w = [three(A.to_vec(), 0.3), three(B.to_vec(), 0.3)];
        let o = [ov(0, WallEnd::Start, JoinKind::Butt)];
        let j = join_with(&w, &o);
        let want_a = [0.495, 0.505, 0.515]; // A lists its inner finish first
        let want_b = [0.405, 0.395, 0.385];
        for k in 0..3 {
            close(j[0].layers[k].0.unsigned_area(), want_a[k]);
            close(j[1].layers[k].0.unsigned_area(), want_b[k]);
        }
        close(j[0].shape.unsigned_area(), 1.515);
        close(j[1].shape.unsigned_area(), 1.185);
        // No two layers share space.
        let all: Vec<&MultiPolygon<f64>> = j
            .iter()
            .flat_map(|x| x.layers.iter().map(|l| &l.0))
            .collect();
        for x in 0..all.len() {
            for y in 0..x {
                assert!(all[x].intersection(all[y]).unsigned_area() < 1e-9);
            }
        }
        // The list order swapped: B runs through, the mirror result.
        let w = [three(B.to_vec(), 0.3), three(A.to_vec(), 0.3)];
        let j = join_with(&w, &o);
        close(j[0].shape.unsigned_area(), 1.215);
        close(j[1].shape.unsigned_area(), 1.485);
    }

    #[test]
    fn a_butt_between_a_thick_and_a_thin_wall_leaves_no_gap_or_overlap() {
        let w = [three(A.to_vec(), 0.3), three(B.to_vec(), 0.1)];
        let j = join_with(&w, &[ov(1, WallEnd::Start, JoinKind::Butt)]);
        close(j[0].shape.intersection(&j[1].shape).unsigned_area(), 0.0);
        // The union is the two walls' own area plus A's overhang past B, minus nothing else.
        let union = j[0].shape.union(&j[1].shape).unsigned_area();
        let outline = 5.05 * 0.3 + 3.85 * 0.1;
        assert!((union - outline).abs() < 1e-6, "{union} vs {outline}");
    }

    #[test]
    fn a_layer_without_a_match_ends_at_the_first_boundary() {
        // A has only a core; B has finish, core, finish.
        let w = [wall(A.to_vec(), 0.3), three(B.to_vec(), 0.3)];
        let j = join_with(&w, &[ov(1, WallEnd::Start, JoinKind::Butt)]);
        close(j[0].shape.intersection(&j[1].shape).unsigned_area(), 0.0);
        assert!(j[1].shape.unsigned_area() > 1.1);
    }

    #[test]
    fn each_end_of_a_wall_has_its_own_kind() {
        // A rectangle's two corners on wall 0: a mitre at its start, a butt at its end.
        let w = [
            wall(vec![[0.0, 0.0], [5.0, 0.0]], 0.3),
            wall(vec![[0.0, 0.0], [0.0, 4.0]], 0.3),
            wall(vec![[5.0, 0.0], [5.0, 4.0]], 0.3),
        ];
        let j = join_with(&w, &[ov(0, WallEnd::End, JoinKind::Butt)]);
        // Wall 0 runs through at its end: 0.15 past x = 5, and a mitre at x = 0.
        close(j[0].shape.unsigned_area(), 1.5 + 0.045);
        let none = join(&w);
        close(none[0].shape.unsigned_area(), 1.5 + 0.0);
        assert_ne!(
            j[0].shape.unsigned_area().to_bits(),
            none[0].shape.unsigned_area().to_bits()
        );
    }

    #[test]
    fn at_an_l_the_first_walls_override_counts() {
        let w = [wall(A.to_vec(), 0.3), wall(B.to_vec(), 0.3)];
        let j = join_with(
            &w,
            &[
                ov(1, WallEnd::Start, JoinKind::None),
                ov(0, WallEnd::Start, JoinKind::Butt),
            ],
        );
        close(j[0].shape.unsigned_area(), 1.545);
        close(j[1].shape.unsigned_area(), 1.155);
    }

    #[test]
    fn none_at_a_t_keeps_both_shapes_and_still_reports_the_meeting() {
        let w = [
            wall(vec![[-2.0, 0.0], [2.0, 0.0]], 0.3),
            wall(vec![[0.0, 0.0], [0.0, 3.0]], 0.2),
        ];
        let j = join_with(&w, &[ov(1, WallEnd::Start, JoinKind::None)]);
        close(j[0].shape.unsigned_area(), 1.2);
        close(j[1].shape.unsigned_area(), 0.6);
        assert_eq!(
            j[1].meetings,
            vec![Meeting {
                end: WallEnd::Start,
                other: 0,
                kind: JoinKind::None
            }]
        );
    }

    #[test]
    fn mitre_and_butt_at_a_t_are_the_same_as_automatic() {
        let w = [
            wall(vec![[-2.0, 0.0], [2.0, 0.0]], 0.3),
            wall(vec![[0.0, 0.0], [0.0, 3.0]], 0.2),
        ];
        let base = join(&w);
        for kind in [JoinKind::Mitre, JoinKind::Butt] {
            let j = join_with(&w, &[ov(1, WallEnd::Start, kind)]);
            for i in 0..2 {
                close(j[i].shape.unsigned_area(), base[i].shape.unsigned_area());
            }
        }
    }

    #[test]
    fn an_override_on_an_end_that_meets_nothing_is_ignored() {
        let w = [wall(A.to_vec(), 0.3), wall(B.to_vec(), 0.3)];
        let base = join(&w);
        let j = join_with(&w, &[ov(0, WallEnd::End, JoinKind::None)]);
        for i in 0..2 {
            close(j[i].shape.unsigned_area(), base[i].shape.unsigned_area());
        }
    }

    /// Three walls that meet at a point, as in opo-rs#293: the second wall has finish layers.
    fn three_walls(bottom: f64) -> Vec<WallPlan> {
        let mk = |to: [f64; 2], layers: Vec<(f64, f64, &str, &str)>| {
            let t: f64 = layers.iter().map(|l| l.1).sum();
            WallPlan {
                path: vec![[0.0, 0.0], to],
                left: t / 2.0,
                thickness: t,
                layers: layers
                    .into_iter()
                    .map(|(s, t, m, f)| (s, t, Some(m.to_string()), Some(f.to_string())))
                    .collect(),
                bottom,
                top: bottom + 3.0,
                curve: None,
                top_line: None,
            }
        };
        vec![
            mk([-3.290896534, 1.9], vec![(0.0, 0.3, "block", "structure")]),
            mk(
                [2.61629509, -2.61629509],
                vec![
                    (0.0, 0.02, "plaster", "finish"),
                    (0.02, 0.12, "insulation", "finish"),
                    (0.14, 0.2, "block", "structure"),
                    (0.34, 0.01, "plaster", "finish"),
                ],
            ),
            mk(
                [1.767766953, 1.767766953],
                vec![(0.0, 0.3, "block", "structure")],
            ),
        ]
    }

    #[test]
    fn walls_of_another_storey_do_not_change_how_walls_join() {
        // The gap repair at a corner of three walls ran over every wall, whatever its height, so
        // a wall of another storey covered a gap or was given its fill (opo-rs#293).
        let alone = join(&three_walls(0.0));
        let mut both = three_walls(0.0);
        both.extend(three_walls(3.0));
        let two = join(&both);
        for i in 0..3 {
            for (a, b) in alone[i].layers.iter().zip(&two[i].layers) {
                close(a.0.unsigned_area(), b.0.unsigned_area());
            }
            // The upper storey joins the same way.
            for (a, b) in alone[i].layers.iter().zip(&two[i + 3].layers) {
                close(a.0.unsigned_area(), b.0.unsigned_area());
            }
        }
    }

    #[test]
    fn a_wall_through_a_floor_does_not_take_a_gap_that_an_upper_wall_fills() {
        // The example house: the south and east walls run up through the floor, the west wall
        // is of the upper storey only. At the south-west corner the ground floor has no west
        // wall, so the south wall's corner is bare there, but the south wall has one plan shape
        // over its whole height: it must not take the corner that the upper west wall mitres.
        let mut walls = vec![
            wall(vec![[9.0, 0.0], [0.0, 0.0]], 0.3),
            wall(vec![[9.0, 6.0], [9.0, 0.0]], 0.3),
            wall(vec![[0.0, 6.0], [9.0, 6.0]], 0.3),
            wall(vec![[0.0, 0.0], [0.0, 6.0]], 0.3),
        ];
        for w in &mut walls[..3] {
            w.top = 6.0;
        }
        walls[3].bottom = 3.0;
        walls[3].top = 6.0;
        let j = join(&walls);
        let shared = j[0].shape.intersection(&j[3].shape).unsigned_area();
        assert!(shared < 1e-9, "{shared}");
    }

    #[test]
    fn a_wall_whose_path_comes_back_to_its_start_joins_at_the_closing_corner() {
        // One wall for the four sides of a room is the same as four walls: same plan, same
        // layers, a mitre at every corner including the closing one.
        let wall = |path: Vec<[f64; 2]>| WallPlan {
            path,
            left: 0.15,
            thickness: 0.3,
            layers: vec![
                (0.0, 0.1, Some("brick".into()), Some("finish".into())),
                (0.1, 0.1, Some("wool".into()), Some("insulation".into())),
                (0.2, 0.1, Some("block".into()), Some("structure".into())),
            ],
            bottom: 0.0,
            top: 3.0,
            curve: None,
            top_line: None,
        };
        let corners = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [0.0, 0.0]];
        let one = join(&[wall(corners.to_vec())]);
        let four = join(
            &(0..4)
                .map(|i| wall(vec![corners[i], corners[i + 1]]))
                .collect::<Vec<_>>(),
        );
        assert_eq!(one.len(), 1);
        for k in 0..3 {
            let a = one[0].layers[k].0.unsigned_area();
            let b: f64 = four.iter().map(|j| j.layers[k].0.unsigned_area()).sum();
            assert!((a - b).abs() < 1e-6, "layer {k}: {a} against {b}");
        }
        let (a, b) = (
            one[0].shape.unsigned_area(),
            four.iter().map(|j| j.shape.unsigned_area()).sum::<f64>(),
        );
        assert!((a - b).abs() < 1e-6, "shape {a} against {b}");
        // The room is one ring: the shape has a hole, and no wall end is left open.
        assert_eq!(one[0].shape.0.len(), 1);
        assert_eq!(one[0].shape.0[0].interiors().len(), 1);
    }
    /// opo-rs#452: three walls that meet at one point, with butt joins on any of their starts,
    /// give the same outline whatever the order of the list, and share no space. The order
    /// still decides which wall runs through.
    #[test]
    fn three_butted_walls_give_one_outline_in_every_order() {
        let perms = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        for end in [[-3.0, -3.0], [3.0, -3.0]] {
            let base = [
                vec![[0.0, 0.0], [3.0, 0.0]],
                vec![[0.0, 0.0], [0.0, 3.0]],
                vec![[0.0, 0.0], end],
            ];
            for mask in 0..8u32 {
                for layers in [false, true] {
                    let mut areas = Vec::new();
                    for p in perms {
                        let list: Vec<_> = p
                            .iter()
                            .map(|&i| {
                                if layers {
                                    three(base[i].clone(), 0.3)
                                } else {
                                    wall(base[i].clone(), 0.3)
                                }
                            })
                            .collect();
                        let ovs: Vec<_> = (0..3)
                            .filter(|i| mask >> i & 1 == 1)
                            .map(|i| ov(i, WallEnd::Start, JoinKind::Butt))
                            .collect();
                        let j = join_with(&list, &ovs);
                        let u = j.iter().fold(MultiPolygon::<f64>(Vec::new()), |u, w| {
                            union_exact(&u, &w.shape)
                        });
                        assert!(overlap(&j) < 1e-6, "end {end:?} mask {mask} order {p:?}");
                        areas.push(u.unsigned_area());
                    }
                    for a in &areas {
                        assert!(
                            (a - areas[0]).abs() < 1e-6,
                            "end {end:?} mask {mask} layers {layers}: {areas:?}"
                        );
                    }
                }
            }
        }
    }
}
