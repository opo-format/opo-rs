//! T joins and crossings where a wall runs along an arc (proposal 0013 §5, second slice).
//!
//! The rules are those of proposal 0007, as in [`crate::joins`] for straight walls:
//!
//! - **T** (a path end meets another wall's path away from its ends): the stem's core runs on to
//!   the through wall's core and interrupts the through wall's finish on that side; the stem's
//!   finishes stop at the through wall's face;
//! - **crossing**: the wall listed first keeps its core whole; the other's core runs to it and
//!   cuts its finishes; where the finishes of the two overlap, they are split on the line from
//!   the outer to the inner crossing of their faces.
//!
//! The faces of an arc are circles, so "the side of a face" is a disc or the outside of one. The
//! work is done on the walls' polygons (arcs tessellated at 10 µm), zone by zone (front finish,
//! core, back finish); a wall that is changed here has polygon faces afterwards, not exact arcs.

use geo::{Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon};

use super::*;
use crate::joins::{JoinedWall, polylines_within};

/// The zones of a wall (front finish, core, back finish) as polygons, and which zone each layer
/// is in.
struct State {
    zones: [MultiPolygon<f64>; 3],
    original: [MultiPolygon<f64>; 3],
    layer_zone: Vec<usize>,
    /// Material a butt join adds to each layer: the layer run on past its path end.
    extra: Vec<MultiPolygon<f64>>,
    touched: bool,
}

/// The paths and zone offsets of a wall, whatever its path is made of.
struct Geo {
    segs: Vec<Seg>,
    closed: bool,
    offs: [f64; 4],
}

fn geo_of(plan: &WallPlan) -> Result<Geo, Error> {
    let (segs, closed) = segs_of(plan)?;
    Ok(Geo {
        segs,
        closed,
        offs: plan.zone_offsets(),
    })
}

fn empty() -> MultiPolygon<f64> {
    MultiPolygon(Vec::new())
}

fn poly(points: &[P2]) -> MultiPolygon<f64> {
    let mut ring: Vec<Coord<f64>> = points.iter().map(|p| Coord { x: p[0], y: p[1] }).collect();
    if let Some(f) = ring.first().copied() {
        ring.push(f);
    }
    MultiPolygon(vec![Polygon::new(LineString(ring), Vec::new())])
}

fn square(c: P2, r: f64) -> MultiPolygon<f64> {
    poly(&[
        [c[0] - r, c[1] - r],
        [c[0] + r, c[1] - r],
        [c[0] + r, c[1] + r],
        [c[0] - r, c[1] + r],
    ])
}

/// Points along the circle of radius `r` about `c` from angle `a0` by `sweep`, fine to 0.1 µm
/// of sag (the regions here are cut against faces tessellated at 10 µm: this one should not
/// add to the difference).
fn arc_points(c: P2, r: f64, a0: f64, sweep: f64) -> Vec<P2> {
    let step = 2.0 * (1.0 - 1e-7 / r.max(1e-6)).clamp(-1.0, 1.0).acos();
    let n = ((sweep.abs() / step.max(1e-5)).ceil() as usize).clamp(1, 200_000);
    (0..=n)
        .map(|i| on_circle(c, r, a0 + sweep * i as f64 / n as f64))
        .collect()
}

/// The side of a face (`face`, a line or an arc) that contains `toward`, near `at`, as a polygon
/// reaching `big` away from the face; `grow` moves the face that far away from `toward`.
fn side_region(face: &Seg, at: P2, toward: P2, big: f64, grow: f64) -> MultiPolygon<f64> {
    match *face {
        Seg::Line { a, b } => {
            let d = unit(sub(b, a));
            let mut n = [-d[1], d[0]];
            if dot(sub(toward, a), n) < 0.0 {
                n = [-n[0], -n[1]];
            }
            let on = [
                a[0] + d[0] * dot(sub(at, a), d) - n[0] * grow,
                a[1] + d[1] * dot(sub(at, a), d) - n[1] * grow,
            ];
            let (p, q) = (
                [on[0] - d[0] * big, on[1] - d[1] * big],
                [on[0] + d[0] * big, on[1] + d[1] * big],
            );
            poly(&[
                p,
                q,
                [q[0] + n[0] * big, q[1] + n[1] * big],
                [p[0] + n[0] * big, p[1] + n[1] * big],
            ])
        }
        Seg::Arc { c, r, .. } => {
            let inside = dist(toward, c) < r;
            let (r_in, r_out) = if inside {
                (0.0, r + grow)
            } else {
                ((r - grow).max(0.0), r + big)
            };
            let theta = (at[1] - c[1]).atan2(at[0] - c[0]);
            let w = (2.0 * big / r.max(1e-3)).min(PI);
            let (a0, sweep) = if w > 1.5 {
                (0.0, TAU)
            } else {
                (theta - w, 2.0 * w)
            };
            let mut outer = arc_points(c, r_out, a0, sweep);
            if sweep >= TAU - 1e-9 {
                outer.pop();
                let mut region = poly(&outer);
                if r_in > 1e-9 {
                    let mut hole = arc_points(c, r_in, 0.0, TAU);
                    hole.pop();
                    region = region.difference(&poly(&hole));
                }
                region
            } else if r_in > 1e-9 {
                let mut ring = outer;
                ring.extend(arc_points(c, r_in, a0 + sweep, -sweep));
                poly(&ring)
            } else {
                let mut ring = vec![c];
                ring.extend(outer);
                poly(&ring)
            }
        }
    }
}

/// The distance from `p` to a piece of a path.
fn dist_to(seg: &Seg, p: P2) -> f64 {
    match *seg {
        Seg::Line { a, b } => {
            let d = sub(b, a);
            let l2 = dot(d, d);
            let t = if l2 < 1e-18 {
                0.0
            } else {
                (dot(sub(p, a), d) / l2).clamp(0.0, 1.0)
            };
            dist(p, [a[0] + d[0] * t, a[1] + d[1] * t])
        }
        Seg::Arc { c, r, a0, sweep } => {
            // How far round the arc, in its direction, the point's angle lies: from 0 to a full
            // turn (a circle is one arc of a full turn, so wrapping to half a turn would lose
            // the other half of it).
            let ang = (p[1] - c[1]).atan2(p[0] - c[0]);
            let tau = std::f64::consts::TAU;
            let d = if sweep > 0.0 {
                (ang - a0).rem_euclid(tau)
            } else {
                (a0 - ang).rem_euclid(tau)
            };
            let t = (d <= sweep.abs() + 1e-12 || d >= tau - 1e-12).then_some(d);
            match t {
                Some(_) => (dist(p, c) - r).abs(),
                None => dist(p, seg.start()).min(dist(p, seg.end())),
            }
        }
    }
}

/// The point of a piece's line (or circle) nearest to `p`.
fn foot(seg: &Seg, p: P2) -> P2 {
    match *seg {
        Seg::Line { a, b } => {
            let d = unit(sub(b, a));
            let t = dot(sub(p, a), d);
            [a[0] + d[0] * t, a[1] + d[1] * t]
        }
        Seg::Arc { c, r, .. } => {
            let v = sub(p, c);
            let l = len(v);
            if l < 1e-12 {
                p
            } else {
                [c[0] + v[0] / l * r, c[1] + v[1] / l * r]
            }
        }
    }
}

/// The unit direction of travel along a piece at the point of it nearest to `p`.
fn tangent_near(seg: &Seg, p: P2) -> P2 {
    match *seg {
        Seg::Line { .. } => seg.dir_start(),
        Seg::Arc { c, .. } => seg.tangent_at((p[1] - c[1]).atan2(p[0] - c[0])),
    }
}

/// The direction into a wall from its path end, given the direction of travel there.
pub(super) fn into_dir(travel: P2, end: WallEnd) -> P2 {
    if end == WallEnd::Start {
        travel
    } else {
        [-travel[0], -travel[1]]
    }
}

/// Where the walls' paths meet other than end to end (and the butt joins, which are cut here).
enum Meets {
    /// A butt join (proposal 0009) of the path ends `ea` of `a` and `eb` of `b` (`a` < `b`):
    /// `a` runs through.
    Butt {
        a: usize,
        ea: WallEnd,
        b: usize,
        eb: WallEnd,
    },
    /// The path end `end` of `stem` meets the path of `through` away from its ends.
    Tee {
        stem: usize,
        end: WallEnd,
        through: usize,
    },
    /// The paths of `first` and `second` (`first` < `second`) cross at the given point, on the
    /// given pieces.
    Cross {
        first: usize,
        second: usize,
        at: P2,
        pieces: (usize, usize),
    },
}

fn crossing_of(a: &Geo, b: &Geo) -> Option<(P2, usize, usize)> {
    for (i, sa) in a.segs.iter().enumerate() {
        for (j, sb) in b.segs.iter().enumerate() {
            for p in cross_points(&sa.under(), &sb.under()) {
                // Inside both pieces, not at an end.
                let inner = |s: &Seg| {
                    dist_to(s, p) < 1e-9 && dist(p, s.start()) > 1e-6 && dist(p, s.end()) > 1e-6
                };
                if inner(sa) && inner(sb) {
                    return Some((p, i, j));
                }
            }
        }
    }
    None
}

fn end_dir(g: &Geo, end: WallEnd) -> P2 {
    match end {
        WallEnd::Start => g.segs[0].dir_start(),
        WallEnd::End => g.segs[g.segs.len() - 1].dir_end(),
    }
}

fn end_seg(g: &Geo, end: WallEnd) -> &Seg {
    match end {
        WallEnd::Start => &g.segs[0],
        WallEnd::End => &g.segs[g.segs.len() - 1],
    }
}

/// Join the walls that meet other than end to end, where a wall along an arc is involved. `joined`
/// holds every wall as the end-to-end joins left it; walls that change get their new shape and
/// layers (and, for a wall along an arc, polygon profiles in `arcs`).
pub fn join_tees(
    plans: &[WallPlan],
    overrides: &[JoinOverride],
    joined: &mut [JoinedWall],
    arcs: &mut [Option<ArcWall>],
) -> Result<(), Error> {
    let n = plans.len();
    let curved = |i: usize| plans[i].curve.is_some();
    let kind_at = |wall: usize, end: WallEnd| {
        overrides
            .iter()
            .find(|o| o.wall == wall && o.end == end)
            .map(|o| o.kind)
    };
    let geos: Vec<Option<Geo>> = (0..n)
        .map(|i| {
            (plans[i].path.len() >= 2)
                .then(|| geo_of(&plans[i]))
                .transpose()
        })
        .collect::<Result<_, _>>()?;
    let mut meets: Vec<Meets> = Vec::new();
    for a in 0..n {
        for b in a + 1..n {
            let (Some(ga), Some(gb)) = (&geos[a], &geos[b]) else {
                continue;
            };
            if !(curved(a) || curved(b)) || !plans[a].meets_in_height(&plans[b]) {
                continue;
            }
            let ends = |g: &Geo| -> Vec<(WallEnd, P2)> {
                if g.closed || g.segs.is_empty() {
                    Vec::new()
                } else {
                    vec![
                        (WallEnd::Start, g.segs[0].start()),
                        (WallEnd::End, g.segs[g.segs.len() - 1].end()),
                    ]
                }
            };
            let (ea, eb) = (ends(ga), ends(gb));
            // Path ends that meet are joined end to end (`join_arcs`); a butt join is cut here.
            let mut linked = false;
            for &(end_a, p) in &ea {
                for &(end_b, q) in &eb {
                    if dist(p, q) > MEET {
                        continue;
                    }
                    linked = true;
                    let kind = kind_at(a, end_a).or(kind_at(b, end_b)).unwrap_or_default();
                    let (da, db) = (end_dir(ga, end_a), end_dir(gb, end_b));
                    let (ia, ib) = (into_dir(da, end_a), into_dir(db, end_b));
                    if kind == JoinKind::Butt && cross(ia, ib).abs() > 1e-9 {
                        meets.push(Meets::Butt {
                            a,
                            ea: end_a,
                            b,
                            eb: end_b,
                        });
                    }
                }
            }
            if linked {
                continue;
            }
            let mut found = false;
            for (stem, through, g_stem, g_through) in [(a, b, ga, gb), (b, a, gb, ga)] {
                for (end, p) in ends(g_stem) {
                    let near = g_through
                        .segs
                        .iter()
                        .map(|s| dist_to(s, p))
                        .fold(f64::INFINITY, f64::min);
                    // On the through wall's path, or anywhere in its thickness (a stem that
                    // ends on its face or between its face and its core).
                    if near <= plans[through].thickness / 2.0 + MEET {
                        meets.push(Meets::Tee { stem, end, through });
                        found = true;
                    }
                }
            }
            if found {
                continue;
            }
            if let Some((at, i, j)) = crossing_of(ga, gb) {
                meets.push(Meets::Cross {
                    first: a,
                    second: b,
                    at,
                    pieces: (i, j),
                });
                continue;
            }
            let reach = (plans[a].thickness + plans[b].thickness) / 2.0 + MEET;
            // Walls that come near each other without touching are not refused: only walls whose
            // plans overlap (where both are known) lie along each other in a way not supported.
            let footprint = |i: usize| {
                if joined[i].shape.0.is_empty() {
                    // A wall along an arc that nothing has joined yet: its own plan, from its path.
                    let mut own = plans[i].clone();
                    own.curve = None;
                    crate::joins::join(&[own])
                        .pop()
                        .map(|j| j.shape)
                        .unwrap_or_else(empty)
                } else {
                    joined[i].shape.clone()
                }
            };
            let overlap = footprint(a).intersection(&footprint(b)).unsigned_area();
            if overlap > 1e-6 && polylines_within(&plans[a].path, &plans[b].path, reach) {
                let (x, y) = if curved(a) { (a, b) } else { (b, a) };
                return Err(Error::Op(format!(
                    "wall {x} runs along an arc and lies along wall {y} without crossing it or ending on it: not supported"
                )));
            }
        }
    }
    if meets.is_empty() {
        return Ok(());
    }
    // The zones of the walls that are involved.
    let mut states: Vec<Option<State>> = (0..n).map(|_| None).collect();
    let mut involved = vec![false; n];
    for m in &meets {
        match *m {
            Meets::Tee { stem, through, .. } => {
                involved[stem] = true;
                involved[through] = true;
            }
            Meets::Cross { first, second, .. } => {
                involved[first] = true;
                involved[second] = true;
            }
            Meets::Butt { a, b, .. } => {
                involved[a] = true;
                involved[b] = true;
            }
        }
    }
    for i in (0..n).filter(|i| involved[*i]) {
        let offs = plans[i].zone_offsets();
        let layer_zone: Vec<usize> = plans[i]
            .layers
            .iter()
            .map(|(start, t, _, _)| {
                let mid = plans[i].left - start - t / 2.0;
                if mid >= offs[1] {
                    0
                } else if mid >= offs[2] {
                    1
                } else {
                    2
                }
            })
            .collect();
        let mut zones = [empty(), empty(), empty()];
        for ((poly, _, _), z) in joined[i].layers.iter().zip(&layer_zone) {
            zones[*z] = zones[*z].union(poly);
        }
        states[i] = Some(State {
            original: zones.clone(),
            zones,
            extra: vec![empty(); layer_zone.len()],
            layer_zone,
            touched: false,
        });
    }
    let geo = |i: usize| geos[i].as_ref().expect("a wall with a path");
    // Butt joins, then T joins, then crossings, as for straight walls.
    for m in &meets {
        if let Meets::Butt { a, ea, b, eb } = *m {
            butt(&mut states, plans, geo(a), geo(b), a, ea, b, eb)?;
        }
    }
    for m in &meets {
        if let Meets::Tee { stem, end, through } = *m {
            let kind = kind_at(stem, end).unwrap_or_default();
            joined[stem].meetings.push(Meeting {
                end,
                other: through,
                kind,
            });
            if kind == JoinKind::None {
                continue;
            }
            tee(
                &mut states,
                plans,
                geo(stem),
                geo(through),
                stem,
                end,
                through,
            )?;
        }
    }
    for m in &meets {
        if let Meets::Cross {
            first,
            second,
            at,
            pieces,
        } = *m
        {
            cross_walls(
                &mut states,
                plans,
                geo(first),
                geo(second),
                first,
                second,
                at,
                pieces,
            )?;
        }
    }
    // What each wall lost goes from its shape, its pieces and its layers.
    for i in 0..n {
        let Some(st) = &states[i] else { continue };
        if !st.touched {
            continue;
        }
        let (mut removed, mut added) = (empty(), empty());
        for z in 0..3 {
            removed = removed.union(&st.original[z].difference(&st.zones[z]));
            added = added.union(&st.zones[z].difference(&st.original[z]));
        }
        let j = &mut joined[i];
        j.shape = prune(j.shape.difference(&removed).union(&added));
        for (_, _, shape) in j.pieces.iter_mut() {
            *shape = prune(shape.difference(&removed).union(&added));
        }
        for (k, ((layer, _, _), z)) in j.layers.iter_mut().zip(&st.layer_zone).enumerate() {
            let lost = st.original[*z].difference(&st.zones[*z]);
            let gained = st.extra[k].intersection(&st.zones[*z]);
            *layer = prune(layer.difference(&lost).union(&gained));
        }
        if let Some(a) = arcs[i].as_mut() {
            // The arcs the polygon work cut at are arcs again (about the centre of each arc of
            // the walls), so that a full round wall does not come out of a join as thousands
            // of short lines.
            let circles: Vec<P2> = geos
                .iter()
                .flatten()
                .flat_map(|g| g.segs.iter())
                .filter_map(|sg| match *sg {
                    Seg::Arc { c, .. } => Some(c),
                    Seg::Line { .. } => None,
                })
                .collect();
            a.outline = Profile::polygons_on_arcs(&j.shape, &circles);
            a.layers = j
                .layers
                .iter()
                .map(|(l, _, _)| {
                    if l.0.is_empty() {
                        Profile::Union { of: Vec::new() }
                    } else {
                        Profile::polygons_on_arcs(l, &circles)
                    }
                })
                .collect();
            a.joined = j.clone();
        }
    }
    Ok(())
}

/// Drop the specks that a polygon operation leaves along coinciding edges.
fn prune(m: MultiPolygon<f64>) -> MultiPolygon<f64> {
    MultiPolygon(
        m.0.into_iter()
            .filter(|p| p.unsigned_area() > 1e-9)
            .map(|p| {
                let (outer, holes) = p.into_inner();
                Polygon::new(
                    outer,
                    holes
                        .into_iter()
                        .filter(|h| Polygon::new(h.clone(), Vec::new()).unsigned_area() > 1e-9)
                        .collect(),
                )
            })
            .collect(),
    )
}

#[allow(clippy::too_many_arguments)]
fn tee(
    states: &mut [Option<State>],
    plans: &[WallPlan],
    stem_geo: &Geo,
    through_geo: &Geo,
    stem: usize,
    end: WallEnd,
    through: usize,
) -> Result<(), Error> {
    let p = match end {
        WallEnd::Start => stem_geo.segs[0].start(),
        WallEnd::End => stem_geo.segs[stem_geo.segs.len() - 1].end(),
    };
    // Direction of travel along the stem at its end, and into the stem from the end.
    let travel = match end {
        WallEnd::Start => stem_geo.segs[0].dir_start(),
        WallEnd::End => stem_geo.segs[stem_geo.segs.len() - 1].dir_end(),
    };
    let into = if end == WallEnd::Start {
        travel
    } else {
        [-travel[0], -travel[1]]
    };
    let seg = through_geo
        .segs
        .iter()
        .min_by(|a, b| dist_to(a, p).total_cmp(&dist_to(b, p)))
        .expect("a path");
    let d = tangent_near(seg, p);
    let sine = d[0] * into[1] - d[1] * into[0];
    if sine.abs() < 1e-9 {
        // A wall running along the other from here overlaps it: no join.
        return Ok(());
    }
    let near_front = sine > 0.0;
    let (face, core) = if near_front { (0, 1) } else { (3, 2) };
    let offs = through_geo.offs;
    let n_left = [-d[1], d[0]];
    let sgn = sine.signum();
    // The offsets are measured from the through wall's path, and a stem may end anywhere in
    // that wall's thickness: from the point of the path nearest to the end.
    let on_path = foot(seg, p);
    let at = |o: f64| [on_path[0] + n_left[0] * o, on_path[1] + n_left[1] * o];
    let q_face = at(offs[face] + sgn * 0.01);
    let q_core = at(offs[core] + sgn * 0.01);
    let both = plans[stem].thickness + plans[through].thickness;
    let reach = (3.0 * both).max(both / sine.abs()).min(100.0);
    let big = 2.0 * reach;
    let face_seg = seg.offset(offs[face])?;
    let core_seg = seg.offset(offs[core])?;
    let at_face = side_region(&face_seg, p, q_face, big, 0.0);
    let at_core = side_region(&core_seg, p, q_core, big, 0.0);
    let past = side_region(&core_seg, p, q_core, big, 1e-6);
    let sq = square(p, reach);
    let stem_core_before = states[stem].as_ref().expect("involved").zones[1].clone();
    {
        let st = states[stem].as_mut().expect("involved");
        for z in [0, 2] {
            st.zones[z] = st.zones[z].difference(&sq.difference(&at_face));
        }
        st.zones[1] = st.zones[1].difference(&sq.difference(&at_core));
        st.touched = true;
    }
    // The stem's core, run on past the end of its path, cuts the through wall's finish on the
    // stem's side.
    let o = stem_geo.offs;
    let nl = [-travel[1], travel[0]];
    let out = [-into[0] * both, -into[1] * both];
    let strip = poly(&[
        [p[0] + nl[0] * o[1], p[1] + nl[1] * o[1]],
        [p[0] + nl[0] * o[2], p[1] + nl[1] * o[2]],
        [p[0] + nl[0] * o[2] + out[0], p[1] + nl[1] * o[2] + out[1]],
        [p[0] + nl[0] * o[1] + out[0], p[1] + nl[1] * o[1] + out[1]],
    ]);
    let cut = stem_core_before
        .union(&strip)
        .intersection(&past)
        .intersection(&sq);
    let st = states[through].as_mut().expect("involved");
    let near = if near_front { 0 } else { 2 };
    st.zones[near] = st.zones[near].difference(&cut);
    st.touched = true;
    Ok(())
}

/// A butt join (proposal 0009): `a`, placed first, runs through. Its zone `k` (from the outside
/// of the corner) runs on to the outer face of `b`'s zone `k`, and `b`'s zone `k` starts at the
/// inner face of `a`'s zone `k`. Both walls start from their square ends.
#[allow(clippy::too_many_arguments)]
fn butt(
    states: &mut [Option<State>],
    plans: &[WallPlan],
    ga: &Geo,
    gb: &Geo,
    a: usize,
    ea: WallEnd,
    b: usize,
    eb: WallEnd,
) -> Result<(), Error> {
    let seg_a = end_seg(ga, ea);
    let seg_b = end_seg(gb, eb);
    let c = match ea {
        WallEnd::Start => seg_a.start(),
        WallEnd::End => seg_a.end(),
    };
    let (da, db) = (end_dir(ga, ea), end_dir(gb, eb));
    let (ia, ib) = (into_dir(da, ea), into_dir(db, eb));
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
    let both = plans[a].thickness + plans[b].thickness;
    let reach = 4.0 * both;
    let big = 2.0 * reach;
    let sq = square(c, reach);
    let far = |into: P2, t: f64| {
        [
            c[0] + into[0] * (4.0 * both + t),
            c[1] + into[1] * (4.0 * both + t),
        ]
    };
    // The zone of a wall between two of its offsets, run on past the path end by `reach`.
    let strip = |travel: P2, into: P2, o1: f64, o2: f64| {
        if (o1 - o2).abs() < 1e-12 {
            return empty();
        }
        let nl = [-travel[1], travel[0]];
        let out = [-into[0] * reach, -into[1] * reach];
        poly(&[
            [c[0] + nl[0] * o1, c[1] + nl[1] * o1],
            [c[0] + nl[0] * o2, c[1] + nl[1] * o2],
            [c[0] + nl[0] * o2 + out[0], c[1] + nl[1] * o2 + out[1]],
            [c[0] + nl[0] * o1 + out[0], c[1] + nl[1] * o1 + out[1]],
        ])
    };
    for k in 0..3 {
        let (za, zb) = (oa[k].min(oa[k + 1]), ob[k].min(ob[k + 1]));
        let face_b = seg_b.offset(gb.offs[ob[k]])?;
        let face_a = seg_a.offset(ga.offs[oa[k + 1]])?;
        let keep_a = side_region(&face_b, c, far(ia, plans[a].thickness), big, 0.0);
        let keep_b = side_region(&face_a, c, far(ib, plans[b].thickness), big, 0.0);
        for (w, travel, into) in [(a, da, ia), (b, db, ib)] {
            let zone = if w == a { za } else { zb };
            let st = states[w].as_mut().expect("involved");
            for (idx, (start, t, _, _)) in plans[w].layers.iter().enumerate() {
                if st.layer_zone[idx] == zone {
                    let (l, r) = (plans[w].left - start, plans[w].left - start - t);
                    let ext = strip(travel, into, l, r);
                    st.extra[idx] = st.extra[idx].union(&ext);
                }
            }
        }
        let sa = states[a].as_mut().expect("involved");
        let ext = strip(da, ia, ga.offs[za], ga.offs[za + 1]);
        sa.zones[za] = sa.zones[za].union(&ext).difference(&sq.difference(&keep_a));
        sa.touched = true;
        let sb = states[b].as_mut().expect("involved");
        let ext = strip(db, ib, gb.offs[zb], gb.offs[zb + 1]);
        sb.zones[zb] = sb.zones[zb].union(&ext).difference(&sq.difference(&keep_b));
        sb.touched = true;
    }
    Ok(())
}

/// The half-plane (as a big polygon) on the side of the line through `c` along `d` that
/// contains `inside`.
fn half_plane(c: P2, d: P2, inside: P2, big: f64) -> MultiPolygon<f64> {
    side_region(
        &Seg::Line {
            a: c,
            b: [c[0] + d[0], c[1] + d[1]],
        },
        c,
        inside,
        big,
        0.0,
    )
}

#[allow(clippy::too_many_arguments)]
fn cross_walls(
    states: &mut [Option<State>],
    plans: &[WallPlan],
    ga: &Geo,
    gb: &Geo,
    first: usize,
    second: usize,
    x: P2,
    pieces: (usize, usize),
) -> Result<(), Error> {
    // `b` is the wall listed first: it keeps its core whole.
    let (b, a, gb, ga, pb, pa) = (first, second, ga, gb, pieces.0, pieces.1);
    let (seg_b, seg_a) = (&gb.segs[pb], &ga.segs[pa]);
    let core_b = states[b].as_ref().expect("involved").zones[1].clone();
    let whole_core_a = states[a].as_ref().expect("involved").zones[1].clone();
    for z in [0, 2] {
        let sb = states[b].as_mut().expect("involved");
        sb.zones[z] = sb.zones[z].difference(&whole_core_a);
        let sa = states[a].as_mut().expect("involved");
        sa.zones[z] = sa.zones[z].difference(&core_b);
    }
    {
        let sa = states[a].as_mut().expect("involved");
        sa.zones[1] = whole_core_a.difference(&core_b);
        sa.touched = true;
        states[b].as_mut().expect("involved").touched = true;
    }
    let (d, e) = (tangent_near(seg_a, x), tangent_near(seg_b, x));
    let t = plans[a].thickness + plans[b].thickness;
    let big = 4.0 * t;
    // Each wall keeps the side of the corner line towards its own run into this corner.
    let toward = |dir: P2, h: P2, zone: usize| {
        let left = [-h[1], h[0]];
        let s = dot(left, dir);
        let want = if zone == 0 { 1.0 } else { -1.0 };
        if s * want >= 0.0 {
            dir
        } else {
            [-dir[0], -dir[1]]
        }
    };
    for (za, fa, ca) in [(0, 0, 1), (2, 3, 2)] {
        for (zb, fb, cb) in [(0, 0, 1), (2, 3, 2)] {
            let shared = states[a].as_ref().expect("involved").zones[za]
                .intersection(&states[b].as_ref().expect("involved").zones[zb]);
            if shared.0.is_empty() {
                continue;
            }
            let corner = |oa: f64, ob: f64| -> Result<Option<P2>, Error> {
                let (sa, sb) = (seg_a.offset(oa)?, seg_b.offset(ob)?);
                Ok(nearest_to(cross_points(&sa.under(), &sb.under()), x))
            };
            let (Some(outer), Some(inner)) = (
                corner(ga.offs[fa], gb.offs[fb])?,
                corner(ga.offs[ca], gb.offs[cb])?,
            ) else {
                continue;
            };
            let da = toward(d, e, zb);
            let db = toward(e, d, za);
            let line = sub(outer, inner);
            if len(line) < 1e-12 {
                continue;
            }
            let side_a = half_plane(
                inner,
                line,
                [inner[0] + da[0] * t, inner[1] + da[1] * t],
                big,
            );
            let side_b = half_plane(
                inner,
                line,
                [inner[0] + db[0] * t, inner[1] + db[1] * t],
                big,
            );
            let sa = states[a].as_mut().expect("involved");
            sa.zones[za] = sa.zones[za].difference(&shared.intersection(&side_b));
            let sb = states[b].as_mut().expect("involved");
            sb.zones[zb] = sb.zones[zb].difference(&shared.intersection(&side_a));
        }
    }
    Ok(())
}
