//! Wall joins where a wall runs along an arc (proposal 0013 §5), first slice: **L joins**, where
//! two path ends meet and at least one of the walls has an arc, directly or through the other
//! walls it is joined to.
//!
//! The rules of proposal 0007 hold, zone by zone (front finish, core, back finish): the walls
//! meet on a cap made of the points where their boundaries cross, outer face with outer face,
//! core face with core face, inner face with inner face. The boundaries are lines and arcs
//! (offsets of the paths), so the crossings and the trimmed faces are exact lines and arcs, and
//! the two walls share the cap with no gap or overlap. A wall that has no join at an end stays
//! square there.
//!
//! The result of each wall is an exact [`Profile`] of its outline and of each of its layers
//! (lines and arcs), and also polygons (tessellated finely, exact for straight walls) so the
//! rest of the engine can treat a straight wall as before.
//!
//! T joins and crossings are in [`join_tees`], which works on the polygons.
//!
//! A wall's path may have kinks (a line meeting an arc at an angle, or two arcs): the faces are
//! cut where they cross, a mitre as for a polyline.
//!
//! Butt joins are cut in [`join_tees`] too.
//!
//! Not yet (the engine refuses them, with a message): three walls at one corner, tight arcs,
//! and walls of different heights that meet.

mod tee;
pub use tee::join_tees;

/// Join every wall of a scene: walls along arcs and the walls they meet end to end through
/// [`join_arcs`], the other walls among themselves through [`crate::joins::join_with`], then the
/// walls that meet a wall along an arc in another way (T joins, crossings) through
/// [`join_tees`]. Returns each wall's join and, for a wall joined through an arc, its exact
/// outline and layers. Any other meeting with a wall along an arc is refused.
pub fn join_all(
    plans: &[WallPlan],
    joins: &[JoinOverride],
) -> Result<(Vec<JoinedWall>, Vec<Option<ArcWall>>), Error> {
    let mut arc_joins = join_arcs(plans, joins)?;
    let straight: Vec<usize> = (0..plans.len())
        .filter(|i| plans[*i].curve.is_none() && arc_joins[*i].is_none())
        .collect();
    let straight_plans: Vec<_> = straight.iter().map(|i| plans[*i].clone()).collect();
    let straight_joins: Vec<_> = joins
        .iter()
        .filter_map(|o| {
            straight
                .iter()
                .position(|i| *i == o.wall)
                .map(|wall| JoinOverride { wall, ..*o })
        })
        .collect();
    let mut joined_straight = crate::joins::join_with(&straight_plans, &straight_joins).into_iter();
    let mut joined: Vec<JoinedWall> = (0..plans.len())
        .map(|i| {
            if let Some(a) = &arc_joins[i] {
                a.joined.clone()
            } else if plans[i].curve.is_none() {
                joined_straight.next().expect("one join per straight wall")
            } else {
                JoinedWall {
                    meetings: Vec::new(),
                    shape: MultiPolygon(Vec::new()),
                    layers: Vec::new(),
                    pieces: Vec::new(),
                }
            }
        })
        .collect();
    join_tees(plans, joins, &mut joined, &mut arc_joins)?;
    Ok((joined, arc_joins))
}

use std::f64::consts::{PI, TAU};

use geo::{Coord, LineString, MultiPolygon, Polygon};
use opo_feel::curve::Piece;

use crate::Error;
use crate::exact::{Loop, NurbsCurve, Profile};
use crate::joins::{
    JoinKind, JoinOverride, JoinedWall, MEET, Meeting, WallEnd, WallPlan, polylines_within,
};

type P2 = [f64; 2];

/// Sag of the polygons made from the arcs, in metres.
const SAG: f64 = 1e-5;

/// A wall that takes part in a group of joined walls with arcs.
#[derive(Debug, Clone)]
pub struct ArcWall {
    /// The wall after joining, as polygons (arcs tessellated at 10 µm; exact for straight
    /// walls), with its meetings.
    pub joined: JoinedWall,
    /// The wall's outline as lines and arcs.
    pub outline: Profile,
    /// Each layer as lines and arcs, front to back, as in `WallPlan::layers`.
    pub layers: Vec<Profile>,
}

#[derive(Clone, Copy, Debug)]
enum Seg {
    Line { a: P2, b: P2 },
    Arc { c: P2, r: f64, a0: f64, sweep: f64 },
}

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn len(a: P2) -> f64 {
    dot(a, a).sqrt()
}
fn dist(a: P2, b: P2) -> f64 {
    len(sub(a, b))
}
fn unit(a: P2) -> P2 {
    let l = len(a);
    if l < 1e-15 {
        [0.0, 0.0]
    } else {
        [a[0] / l, a[1] / l]
    }
}
fn wrap_pi(x: f64) -> f64 {
    (x + PI).rem_euclid(TAU) - PI
}
fn on_circle(c: P2, r: f64, th: f64) -> P2 {
    [c[0] + r * th.cos(), c[1] + r * th.sin()]
}

impl Seg {
    fn start(&self) -> P2 {
        match *self {
            Seg::Line { a, .. } => a,
            Seg::Arc { c, r, a0, .. } => on_circle(c, r, a0),
        }
    }
    fn end(&self) -> P2 {
        match *self {
            Seg::Line { b, .. } => b,
            Seg::Arc { c, r, a0, sweep } => on_circle(c, r, a0 + sweep),
        }
    }
    fn tangent_at(&self, th: f64) -> P2 {
        match *self {
            Seg::Arc { sweep, .. } => {
                let s = sweep.signum();
                [-s * th.sin(), s * th.cos()]
            }
            Seg::Line { a, b } => unit(sub(b, a)),
        }
    }
    /// Unit direction of travel at the start.
    fn dir_start(&self) -> P2 {
        match *self {
            Seg::Arc { a0, .. } => self.tangent_at(a0),
            _ => self.tangent_at(0.0),
        }
    }
    /// Unit direction of travel at the end.
    fn dir_end(&self) -> P2 {
        match *self {
            Seg::Arc { a0, sweep, .. } => self.tangent_at(a0 + sweep),
            _ => self.tangent_at(0.0),
        }
    }
    /// Offset by `d` to the left of the direction of travel.
    fn offset(&self, d: f64) -> Result<Seg, Error> {
        match *self {
            Seg::Line { a, b } => {
                let t = unit(sub(b, a));
                let n = [-t[1] * d, t[0] * d];
                Ok(Seg::Line {
                    a: [a[0] + n[0], a[1] + n[1]],
                    b: [b[0] + n[0], b[1] + n[1]],
                })
            }
            Seg::Arc { c, r, a0, sweep } => {
                // To the left of a counter-clockwise arc is towards its centre.
                let r2 = if sweep > 0.0 { r - d } else { r + d };
                if r2 < 1e-6 {
                    return Err(Error::Op(
                        "a join with a wall along a tight arc (a face with no radius left) is not supported yet".into(),
                    ));
                }
                Ok(Seg::Arc {
                    c,
                    r: r2,
                    a0,
                    sweep,
                })
            }
        }
    }
    fn reversed(&self) -> Seg {
        match *self {
            Seg::Line { a, b } => Seg::Line { a: b, b: a },
            Seg::Arc { c, r, a0, sweep } => Seg::Arc {
                c,
                r,
                a0: a0 + sweep,
                sweep: -sweep,
            },
        }
    }
    fn cut_err() -> Error {
        Error::Op("a join cuts past the first or last piece of a wall's path".into())
    }
    /// The same curve starting at `p` (a point on it, or on its extension).
    fn with_start(&self, p: P2) -> Result<Seg, Error> {
        match *self {
            Seg::Line { a, b } => {
                let d = unit(sub(b, a));
                let na = [
                    a[0] + d[0] * dot(sub(p, a), d),
                    a[1] + d[1] * dot(sub(p, a), d),
                ];
                if dot(sub(b, na), d) < 1e-9 {
                    return Err(Self::cut_err());
                }
                Ok(Seg::Line { a: na, b })
            }
            Seg::Arc { c, r, a0, sweep } => {
                let ang = (p[1] - c[1]).atan2(p[0] - c[0]);
                let delta = wrap_pi(ang - a0);
                let s = sweep - delta;
                if s * sweep < 1e-9 || s.abs() > TAU + 1e-9 {
                    return Err(Self::cut_err());
                }
                Ok(Seg::Arc {
                    c,
                    r,
                    a0: a0 + delta,
                    sweep: s,
                })
            }
        }
    }
    /// The same curve ending at `p`.
    fn with_end(&self, p: P2) -> Result<Seg, Error> {
        match *self {
            Seg::Line { a, b } => {
                let d = unit(sub(b, a));
                let nb = [
                    a[0] + d[0] * dot(sub(p, a), d),
                    a[1] + d[1] * dot(sub(p, a), d),
                ];
                if dot(sub(nb, a), d) < 1e-9 {
                    return Err(Self::cut_err());
                }
                Ok(Seg::Line { a, b: nb })
            }
            Seg::Arc { c, r, a0, sweep } => {
                let ang = (p[1] - c[1]).atan2(p[0] - c[0]);
                let delta = wrap_pi(ang - (a0 + sweep));
                let s = sweep + delta;
                if s * sweep < 1e-9 || s.abs() > TAU + 1e-9 {
                    return Err(Self::cut_err());
                }
                Ok(Seg::Arc { c, r, a0, sweep: s })
            }
        }
    }
    fn nurbs(&self) -> NurbsCurve {
        match *self {
            Seg::Line { a, b } => NurbsCurve::line([a[0], a[1], 0.0], [b[0], b[1], 0.0]),
            Seg::Arc { c, r, a0, sweep } => NurbsCurve::arc(c, r, a0, sweep, 0.0),
        }
    }
    /// Points along the piece, both ends included.
    fn tessellate(&self) -> Vec<P2> {
        match *self {
            Seg::Line { a, b } => vec![a, b],
            Seg::Arc { c, r, a0, sweep } => {
                let step = 2.0 * (1.0 - SAG / r).clamp(-1.0, 1.0).acos();
                let n = ((sweep.abs() / step.max(1e-6)).ceil() as usize).max(1);
                (0..=n)
                    .map(|i| on_circle(c, r, a0 + sweep * i as f64 / n as f64))
                    .collect()
            }
        }
    }
}

/// A line (point, unit direction) or a circle (centre, radius): what a piece lies on.
pub(crate) enum Under {
    Line(P2, P2),
    Circle(P2, f64),
}

impl Seg {
    fn under(&self) -> Under {
        match *self {
            Seg::Line { a, b } => Under::Line(a, unit(sub(b, a))),
            Seg::Arc { c, r, .. } => Under::Circle(c, r),
        }
    }
}

/// Where two lines and circles cross (none where they are parallel, or apart).
pub(crate) fn cross_points(a: &Under, b: &Under) -> Vec<P2> {
    let line_circle = |p: P2, d: P2, c: P2, r: f64| {
        let f = sub(p, c);
        let bb = dot(f, d);
        let disc = bb * bb - (dot(f, f) - r * r);
        if disc < -1e-12 {
            return Vec::new();
        }
        let s = disc.max(0.0).sqrt();
        [-bb - s, -bb + s]
            .iter()
            .map(|t| [p[0] + d[0] * t, p[1] + d[1] * t])
            .collect()
    };
    match (a, b) {
        (Under::Line(p, d), Under::Line(q, e)) => {
            let k = cross(*d, *e);
            if k.abs() < 1e-12 {
                return Vec::new();
            }
            let t = cross(sub(*q, *p), *e) / k;
            vec![[p[0] + d[0] * t, p[1] + d[1] * t]]
        }
        (Under::Line(p, d), Under::Circle(c, r)) | (Under::Circle(c, r), Under::Line(p, d)) => {
            line_circle(*p, *d, *c, *r)
        }
        (Under::Circle(c1, r1), Under::Circle(c2, r2)) => {
            let dd = dist(*c1, *c2);
            if dd < 1e-12 {
                return Vec::new();
            }
            let x = (r1 * r1 - r2 * r2 + dd * dd) / (2.0 * dd);
            let h2 = r1 * r1 - x * x;
            if h2 < -1e-12 {
                return Vec::new();
            }
            let h = h2.max(0.0).sqrt();
            let e = [(c2[0] - c1[0]) / dd, (c2[1] - c1[1]) / dd];
            let base = [c1[0] + e[0] * x, c1[1] + e[1] * x];
            vec![
                [base[0] - e[1] * h, base[1] + e[0] * h],
                [base[0] + e[1] * h, base[1] - e[0] * h],
            ]
        }
    }
}

pub(crate) fn nearest_to(points: Vec<P2>, to: P2) -> Option<P2> {
    points
        .into_iter()
        .min_by(|a, b| dist(*a, to).total_cmp(&dist(*b, to)))
}

/// A cutting line: a point on it and its unit direction.
#[derive(Clone, Copy)]
struct Cut {
    p: P2,
    d: P2,
}

/// A layer: offset of its front and back from the path, its zone, material and function.
type LayerOf = (f64, f64, usize, Option<String>, Option<String>);

struct Wall {
    segs: Vec<Seg>,
    closed: bool,
    /// Offsets of the faces and the core's faces from the path, front to back.
    offs: [f64; 4],
    /// Offset of the front and back of each layer, its zone, material and function.
    layers: Vec<LayerOf>,
    bottom: f64,
    top: f64,
}

fn segs_of(plan: &WallPlan) -> Result<(Vec<Seg>, bool), Error> {
    Ok(match &plan.curve {
        Some(curve) => {
            let mut segs = Vec::new();
            for p in &curve.pieces {
                segs.push(match p {
                    Piece::Line { a, b } => Seg::Line {
                        a: [a[0], a[1]],
                        b: [b[0], b[1]],
                    },
                    Piece::Arc(arc) => {
                        let (a0, sweep) = arc.plan_angles();
                        Seg::Arc {
                            c: [arc.c[0], arc.c[1]],
                            r: arc.r,
                            a0,
                            sweep,
                        }
                    }
                    Piece::Spline(_) => {
                        return Err(Error::Op(
                            "a join with a wall along a free curve is not supported yet".into(),
                        ));
                    }
                });
            }
            (segs, curve.closed)
        }
        None => (
            plan.path
                .windows(2)
                .filter(|p| dist(p[0], p[1]) > 1e-12)
                .map(|p| Seg::Line { a: p[0], b: p[1] })
                .collect(),
            false,
        ),
    })
}

fn wall_of(plan: &WallPlan) -> Result<Wall, Error> {
    let (segs, closed) = segs_of(plan)?;
    let offs = plan.zone_offsets();
    let layers = plan
        .layers
        .iter()
        .map(|(start, t, m, f)| {
            let (l, r) = (plan.left - start, plan.left - start - t);
            let mid = (l + r) / 2.0;
            let zone = if mid >= offs[1] {
                0
            } else if mid >= offs[2] {
                1
            } else {
                2
            };
            (l, r, zone, m.clone(), f.clone())
        })
        .collect();
    Ok(Wall {
        segs,
        closed,
        offs,
        layers,
        bottom: plan.bottom,
        top: plan.top,
    })
}

impl Wall {
    fn end_point(&self, end: WallEnd) -> P2 {
        match end {
            WallEnd::Start => self.segs[0].start(),
            WallEnd::End => self.segs[self.segs.len() - 1].end(),
        }
    }
    /// Direction of travel along the path at an end.
    fn end_dir(&self, end: WallEnd) -> P2 {
        match end {
            WallEnd::Start => self.segs[0].dir_start(),
            WallEnd::End => self.segs[self.segs.len() - 1].dir_end(),
        }
    }
    /// The piece at an end, offset by `d`.
    fn end_boundary(&self, end: WallEnd, d: f64) -> Result<Seg, Error> {
        match end {
            WallEnd::Start => self.segs[0].offset(d),
            WallEnd::End => self.segs[self.segs.len() - 1].offset(d),
        }
    }
    /// The whole path offset by `d` to the left. Where two pieces meet at a corner (a kink), the
    /// offsets of the two are cut where they cross: a mitre on the outer side, an overlap
    /// removed on the inner side, as for the bends of a polyline.
    fn offset_all(&self, d: f64) -> Result<Vec<Seg>, Error> {
        let mut out: Vec<Seg> = self
            .segs
            .iter()
            .map(|s| s.offset(d))
            .collect::<Result<_, _>>()?;
        let n = out.len();
        for i in 0..n {
            let j = (i + 1) % n;
            if i == j || (!self.closed && j == 0) {
                continue;
            }
            if dot(self.segs[i].dir_end(), self.segs[j].dir_start()) >= 1.0 - 1e-9 {
                continue;
            }
            let p = nearest_to(cross_points(&out[i].under(), &out[j].under()), out[i].end())
                .ok_or_else(|| {
                    Error::Op(
                        "the faces of two pieces of a wall's path do not meet at their corner"
                            .into(),
                    )
                })?;
            out[i] = out[i].with_end(p)?;
            out[j] = out[j].with_start(p)?;
        }
        Ok(out)
    }
    /// The thickness of the wall: the distance between its two faces.
    fn thick(&self) -> f64 {
        self.offs[0] - self.offs[3]
    }
    /// The line across the path at an end, square to it.
    fn square(&self, end: WallEnd) -> Cut {
        let d = self.end_dir(end);
        Cut {
            p: self.end_point(end),
            d: [-d[1], d[0]],
        }
    }
}

/// The split lines of the three zones of a wall at its two ends (start, end).
type Lines = [Option<[Cut; 3]>; 2];

fn cut_at(w: &Wall, lines: &Lines, end: WallEnd, zone: usize) -> Cut {
    match &lines[(end == WallEnd::End) as usize] {
        Some(l) => l[zone],
        None => w.square(end),
    }
}

/// The piece of the face `seg` between two points on it (the short way).
fn between(seg: &Seg, u: P2, v: P2) -> Option<Seg> {
    if dist(u, v) < 1e-9 {
        return None;
    }
    Some(match *seg {
        Seg::Line { .. } => Seg::Line { a: u, b: v },
        Seg::Arc { c, r, sweep, .. } => {
            let (au, av) = (
                (u[1] - c[1]).atan2(u[0] - c[0]),
                (v[1] - c[1]).atan2(v[0] - c[0]),
            );
            let _ = sweep;
            Seg::Arc {
                c,
                r,
                a0: au,
                sweep: wrap_pi(av - au),
            }
        }
    })
}

/// The cap of a wall's outline at one end, from the point `front` on its front face to the point
/// `back` on its back face: along each zone's split line, and along the faces between zones
/// where the lines of two zones meet a face at different points.
fn outline_cap(
    w: &Wall,
    end: WallEnd,
    lines: &Lines,
    front: P2,
    back: P2,
) -> Result<Vec<Seg>, Error> {
    let zones: Vec<usize> = (0..3)
        .filter(|z| w.offs[*z] - w.offs[z + 1] > 1e-12)
        .collect();
    let near = w.end_point(end);
    let at = |zone: usize, offset: f64| -> Result<P2, Error> {
        let line = cut_at(w, lines, end, zone);
        let face = w.end_boundary(end, offset)?;
        nearest_to(
            cross_points(&face.under(), &Under::Line(line.p, line.d)),
            near,
        )
        .ok_or_else(|| Error::Op("a join line does not meet a face of the wall".into()))
    };
    let mut out = Vec::new();
    let mut here = front;
    for (k, z) in zones.iter().enumerate() {
        let b = if k + 1 == zones.len() {
            back
        } else {
            at(*z, w.offs[z + 1])?
        };
        if dist(here, b) > 1e-9 {
            out.push(Seg::Line { a: here, b });
        }
        here = b;
        if let Some(next) = zones.get(k + 1) {
            let a = at(*next, w.offs[*next])?;
            if let Some(piece) = between(&w.end_boundary(end, w.offs[*next])?, here, a) {
                out.push(piece);
            }
            here = a;
        }
    }
    if zones.is_empty() && dist(front, back) > 1e-9 {
        out.push(Seg::Line { a: front, b: back });
    }
    // Merge neighbouring lines that run on in one direction.
    let mut merged: Vec<Seg> = Vec::new();
    for s in out {
        if let (Some(Seg::Line { a, b }), Seg::Line { b: nb, .. }) = (merged.last().copied(), s)
            && let Seg::Line { a: sa, b: sb } = s
            && cross(unit(sub(b, a)), unit(sub(sb, sa))).abs() < 1e-9
            && dot(unit(sub(b, a)), unit(sub(sb, sa))) > 0.0
        {
            *merged.last_mut().expect("one") = Seg::Line { a, b: nb };
            continue;
        }
        merged.push(s);
    }
    Ok(merged)
}

/// The ring of a region between the offsets `l` and `r`, cut at the start and the end of the path
/// (`cuts[0]` for the left side and `cuts[1]` for the right, each a start line and an end line).
/// With `caps` the ends are made of the pieces `outline_cap` gives (for the outline of a wall);
/// without, they are straight.
fn ring(
    w: &Wall,
    l: f64,
    r: f64,
    cuts: [[Cut; 2]; 2],
    caps: Option<&Lines>,
) -> Result<Vec<Seg>, Error> {
    let trim = |mut segs: Vec<Seg>, [s, e]: [Cut; 2]| -> Result<Vec<Seg>, Error> {
        let at = |seg: &Seg, cut: Cut, to: P2| {
            nearest_to(
                cross_points(&seg.under(), &Under::Line(cut.p, unit(cut.d))),
                to,
            )
            .ok_or_else(|| Error::Op("a join line does not meet a face of the wall".into()))
        };
        if !w.closed {
            let p = at(&segs[0], s, segs[0].start())?;
            segs[0] = segs[0].with_start(p)?;
            let last = segs.len() - 1;
            let q = at(&segs[last], e, segs[last].end())?;
            segs[last] = segs[last].with_end(q)?;
        }
        Ok(segs)
    };
    let left = trim(w.offset_all(l)?, cuts[0])?;
    let right = trim(w.offset_all(r)?, cuts[1])?;
    let mut out: Vec<Seg> = left.clone();
    let (le, re) = (left[left.len() - 1].end(), right[right.len() - 1].end());
    let (ls, rs) = (left[0].start(), right[0].start());
    match caps {
        Some(c) => out.extend(outline_cap(w, WallEnd::End, c, le, re)?),
        None => {
            if dist(le, re) > 1e-9 {
                out.push(Seg::Line { a: le, b: re });
            }
        }
    }
    out.extend(right.iter().rev().map(Seg::reversed));
    match caps {
        Some(c) => out.extend(
            outline_cap(w, WallEnd::Start, c, ls, rs)?
                .iter()
                .rev()
                .map(Seg::reversed),
        ),
        None => {
            if dist(rs, ls) > 1e-9 {
                out.push(Seg::Line { a: rs, b: ls });
            }
        }
    }
    // Counter-clockwise.
    let pts = polygon_points(&out);
    let area: f64 = pts.windows(2).map(|p| cross(p[0], p[1])).sum::<f64>() / 2.0;
    if area < 0.0 {
        out = out.iter().rev().map(Seg::reversed).collect();
    }
    Ok(out)
}

fn polygon_points(ring: &[Seg]) -> Vec<P2> {
    let mut pts: Vec<P2> = Vec::new();
    for s in ring {
        for p in s
            .tessellate()
            .into_iter()
            .skip(if pts.is_empty() { 0 } else { 1 })
        {
            pts.push(p);
        }
    }
    if let (Some(f), Some(l)) = (pts.first().copied(), pts.last().copied())
        && dist(f, l) > 1e-12
    {
        pts.push(f);
    }
    pts
}

fn profile(ring: &[Seg]) -> Profile {
    Profile::Area {
        outer: Loop(ring.iter().map(Seg::nurbs).collect()),
        holes: Vec::new(),
    }
}

fn multi(ring: &[Seg]) -> MultiPolygon<f64> {
    let pts = polygon_points(ring);
    MultiPolygon(vec![Polygon::new(
        LineString(pts.iter().map(|p| Coord { x: p[0], y: p[1] }).collect()),
        Vec::new(),
    )])
}

/// How two walls meet at a corner, found from their path ends.
struct Corner {
    a: usize,
    ea: WallEnd,
    b: usize,
    eb: WallEnd,
    kind: JoinKind,
}

/// The split lines of two walls meeting at path ends (proposal 0007, with the tangents at the
/// meeting point): zone by zone, outer finish to outer finish, core to core, inner finish to
/// inner finish, the walls are split on the line through the points where the zones' boundaries
/// cross (taken as straight lines along the tangents). Where they do not cross (walls in line)
/// the split is square across. The faces meet each line at its exact crossing with the arcs.
fn corner_lines(wa: &Wall, ea: WallEnd, wb: &Wall, eb: WallEnd) -> ([Cut; 3], [Cut; 3]) {
    let c = wa.end_point(ea);
    let (da, db) = (wa.end_dir(ea), wb.end_dir(eb));
    let into = |d: P2, e: WallEnd| {
        if e == WallEnd::Start {
            d
        } else {
            [-d[0], -d[1]]
        }
    };
    let (ia, ib) = (into(da, ea), into(db, eb));
    // From the outside of the corner to the inside.
    let order = |d: P2, other_into: P2| -> [usize; 4] {
        let left = [-d[1], d[0]];
        if dot(left, other_into) > 0.0 {
            [3, 2, 1, 0]
        } else {
            [0, 1, 2, 3]
        }
    };
    let (oa, ob) = (order(da, ib), order(db, ia));
    // The tangent line of a wall's boundary `o` metres to the left of the path at the corner.
    let tangent = |d: P2, o: f64| Under::Line([c[0] - d[1] * o, c[1] + d[0] * o], d);
    let points: Vec<Option<P2>> = (0..4)
        .map(|k| {
            let p = cross_points(&tangent(da, wa.offs[oa[k]]), &tangent(db, wb.offs[ob[k]]));
            let p = p.first().copied()?;
            // Where a face is an arc the tangent is only an approximation: the split line must
            // pass through the exact crossing of the two faces, so that the joint ends where the
            // outside faces cross and nothing sticks out beyond both of them.
            let exact = match (
                wa.end_boundary(ea, wa.offs[oa[k]]),
                wb.end_boundary(eb, wb.offs[ob[k]]),
            ) {
                (Ok(fa), Ok(fb))
                    if matches!(fa, Seg::Arc { .. }) || matches!(fb, Seg::Arc { .. }) =>
                {
                    nearest_to(cross_points(&fa.under(), &fb.under()), p)
                        .filter(|q| dist(*q, p) < 0.25 * (wa.thick() + wb.thick()).max(1e-3))
                }
                _ => None,
            };
            Some(exact.unwrap_or(p))
        })
        .collect();
    let square = Cut {
        p: c,
        d: [-ia[1], ia[0]],
    };
    let (mut la, mut lb) = ([square; 3], [square; 3]);
    for k in 0..3 {
        let line = match (points[k], points[k + 1]) {
            (Some(p), Some(q)) if dist(p, q) > 1e-9 => Cut {
                p,
                d: unit(sub(q, p)),
            },
            _ => square,
        };
        la[oa[k].min(oa[k + 1])] = line;
        lb[ob[k].min(ob[k + 1])] = line;
    }
    // A zone with no thickness (a wall with no finish on one side) shares its face with the zone
    // beside it, so its line must not be a line along that face: it takes the line of the
    // zone next to it, on the side of the core.
    for (w, l) in [(wa, &mut la), (wb, &mut lb)] {
        for z in [0usize, 2] {
            if w.offs[z] - w.offs[z + 1] < 1e-12 {
                l[z] = l[1];
            }
        }
    }
    (la, lb)
}

/// Join walls where an arc is involved (see the module text): `Ok` has an entry for each wall
/// that is part of a group of walls joined at their ends with at least one arc among them (these
/// walls are to be taken from here, not from [`crate::joins::join_with`]), `None` for the others.
/// A wall along an arc that meets a wall in any other way is refused.
pub fn join_arcs(
    plans: &[WallPlan],
    overrides: &[JoinOverride],
) -> Result<Vec<Option<ArcWall>>, Error> {
    let n = plans.len();
    let mut out: Vec<Option<ArcWall>> = vec![None; n];
    if plans.iter().all(|p| p.curve.is_none()) {
        return Ok(out);
    }
    let curved = |i: usize| plans[i].curve.is_some();
    // Corners: path ends that meet path ends.
    // The path ends of each wall with the direction of travel there.
    let mut ends: Vec<Vec<(WallEnd, P2, P2)>> = Vec::new();
    for p in plans {
        let (segs, closed) = segs_of(p)?;
        ends.push(match (segs.first(), segs.last()) {
            (Some(f), Some(l)) if !closed => vec![
                (WallEnd::Start, f.start(), f.dir_start()),
                (WallEnd::End, l.end(), l.dir_end()),
            ],
            _ => Vec::new(),
        });
    }
    let kind_at = |wall: usize, end: WallEnd| {
        overrides
            .iter()
            .find(|o| o.wall == wall && o.end == end)
            .map(|o| o.kind)
    };
    let mut corners: Vec<Corner> = Vec::new();
    for a in 0..n {
        for b in a + 1..n {
            if !plans[a].meets_in_height(&plans[b]) {
                continue;
            }
            for &(ea, pa, da) in &ends[a] {
                for &(eb, pb, db) in &ends[b] {
                    if dist(pa, pb) > MEET {
                        continue;
                    }
                    // Walls running on along each other from here overlap, they do not join.
                    let into = |d: P2, e: WallEnd| {
                        if e == WallEnd::Start {
                            d
                        } else {
                            [-d[0], -d[1]]
                        }
                    };
                    if dot(into(da, ea), into(db, eb)) > 1.0 - 1e-9 {
                        continue;
                    }
                    let kind = kind_at(a, ea).or(kind_at(b, eb)).unwrap_or_default();
                    corners.push(Corner { a, ea, b, eb, kind });
                }
            }
        }
    }
    // The group: curved walls with a corner, and every wall joined to them.
    let mut in_group = vec![false; n];
    let mut todo: Vec<usize> = Vec::new();
    for c in &corners {
        for w in [c.a, c.b] {
            if (curved(c.a) || curved(c.b)) && !in_group[w] {
                in_group[w] = true;
                todo.push(w);
            }
        }
    }
    while let Some(w) = todo.pop() {
        for c in &corners {
            for (x, y) in [(c.a, c.b), (c.b, c.a)] {
                if x == w && !in_group[y] {
                    in_group[y] = true;
                    todo.push(y);
                }
            }
        }
    }
    // A wall along an arc that meets another wall other than end to end (a T, a crossing) is
    // made here with square ends; `join_tees` then cuts it against the other wall.
    let linked = |a: usize, b: usize| {
        corners
            .iter()
            .any(|c| (c.a == a && c.b == b) || (c.a == b && c.b == a))
    };
    for a in 0..n {
        for b in a + 1..n {
            if !(curved(a) || curved(b)) || !plans[a].meets_in_height(&plans[b]) || linked(a, b) {
                continue;
            }
            let reach = (plans[a].thickness + plans[b].thickness) / 2.0 + MEET;
            if polylines_within(&plans[a].path, &plans[b].path, reach) {
                for w in [a, b] {
                    if curved(w) {
                        in_group[w] = true;
                    }
                }
            }
        }
    }
    let mut count = vec![[0usize; 2]; n];
    for c in &corners {
        if !in_group[c.a] {
            continue;
        }
        count[c.a][(c.ea == WallEnd::End) as usize] += 1;
        count[c.b][(c.eb == WallEnd::End) as usize] += 1;
    }
    if count.iter().flatten().any(|k| *k > 1) {
        return Err(Error::Op(
            "three walls meet at one corner with a wall along an arc: not supported yet".into(),
        ));
    }
    let mut lines: Vec<Lines> = vec![[None, None]; n];
    let mut meetings: Vec<Vec<Meeting>> = vec![Vec::new(); n];
    let walls: Vec<Option<Wall>> = (0..n)
        .map(|i| in_group[i].then(|| wall_of(&plans[i])).transpose())
        .collect::<Result<_, _>>()?;
    for c in &corners {
        if !in_group[c.a] {
            continue;
        }
        let (wa, wb) = (
            walls[c.a].as_ref().expect("group"),
            walls[c.b].as_ref().expect("group"),
        );
        meetings[c.a].push(Meeting {
            end: c.ea,
            other: c.b,
            kind: c.kind,
        });
        meetings[c.b].push(Meeting {
            end: c.eb,
            other: c.a,
            kind: c.kind,
        });
        match c.kind {
            JoinKind::None => continue,
            // A butt join (proposal 0009) is cut by `join_tees`, from walls with square ends.
            JoinKind::Butt
                if cross(
                    tee::into_dir(wa.end_dir(c.ea), c.ea),
                    tee::into_dir(wb.end_dir(c.eb), c.eb),
                )
                .abs()
                    > 1e-9 =>
            {
                continue;
            }
            _ => {}
        }
        let (la, lb) = corner_lines(wa, c.ea, wb, c.eb);
        lines[c.a][(c.ea == WallEnd::End) as usize] = Some(la);
        lines[c.b][(c.eb == WallEnd::End) as usize] = Some(lb);
    }
    for i in 0..n {
        let Some(w) = &walls[i] else { continue };
        let cut = |end: WallEnd, zone: usize| cut_at(w, &lines[i], end, zone);
        // The outline: the front face cut by the front finish's lines, the back face by the
        // back finish's, the caps made of the zones' lines.
        let outline = ring(
            w,
            w.offs[0],
            w.offs[3],
            [
                [cut(WallEnd::Start, 0), cut(WallEnd::End, 0)],
                [cut(WallEnd::Start, 2), cut(WallEnd::End, 2)],
            ],
            Some(&lines[i]),
        )?;
        let mut layers = Vec::new();
        let mut layer_polys = Vec::new();
        for (l, r, zone, material, function) in &w.layers {
            if (l - r).abs() < 1e-12 {
                layers.push(Profile::Union { of: Vec::new() });
                layer_polys.push((MultiPolygon(Vec::new()), material.clone(), function.clone()));
                continue;
            }
            let both = [cut(WallEnd::Start, *zone), cut(WallEnd::End, *zone)];
            let lr = ring(w, *l, *r, [both, both], None)?;
            layers.push(profile(&lr));
            layer_polys.push((multi(&lr), material.clone(), function.clone()));
        }
        let shape = multi(&outline);
        out[i] = Some(ArcWall {
            joined: JoinedWall {
                meetings: std::mem::take(&mut meetings[i]),
                shape: shape.clone(),
                layers: layer_polys,
                pieces: vec![(w.bottom, w.top, shape)],
            },
            outline: profile(&outline),
            layers,
        });
    }
    Ok(out)
}
