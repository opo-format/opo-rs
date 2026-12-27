//! Curve values in recipe operations (proposal 0012): `region` from a closed curve, curve
//! paths for `polyline`, `path3`, `band` and `sweep`. Kept apart from `ops.rs` so the two
//! change independently.
//!
//! A curve value (see [`opo_feel::curve`]) is read into lines, arcs and splines. A region keeps
//! its true edges in its exact profile ([`Profile`], decision 0029) and gets a mesh whose
//! chords are no more than [`PLAN_SAG`] from the curve; a sweep along a curve is a mesh of rings
//! at most [`PATH_SAG`] from the path (a volume within 1e-6 for arcs of a metre or more).

use geo::{MultiPolygon, Polygon};
use opo_feel::Value;
use opo_feel::curve::{Arc, Curve, Piece};

use crate::Error;
use crate::curve_join::{Under, cross_points, nearest_to};
use crate::exact::{Body, Exact, Loop, NurbsCurve, Profile};
use crate::geometry::{Geometry, Plane, Shape, Solid, flatten, list_value};
use crate::mesh::{polygon, triangulate};
use crate::ops::{CutPlane, EndCut, Ends};

type V3 = [f64; 3];

/// Largest distance of a region's mesh edge from its true curve, in metres.
pub(crate) const PLAN_SAG: f64 = 1e-4;
/// Largest distance of a swept path's rings from the true path, in metres.
pub(crate) const PATH_SAG: f64 = 1e-6;

/// Whether `v` is a curve given as a context (a `{start, segments}` or `{circle}` value), not
/// a point list.
pub(crate) fn is_curve_context(v: &Value) -> bool {
    matches!(v, Value::Context(_))
}

/// Whether a curve value has only straight pieces (it is then an ordinary polyline).
pub(crate) fn is_straight(v: &Value) -> bool {
    Curve::from_value(v, false).is_ok_and(|c| c.straight())
}

/// Read a curve value, naming the argument in the error.
pub(crate) fn read(what: &str, v: &Value, closed: bool) -> Result<Curve, Error> {
    Curve::from_value(v, closed).map_err(|e| Error::Op(format!("{what}: {e}")))
}

/// The NURBS form of a circular arc: rational quadratic spans of at most a quarter turn, the
/// parameter the angle turned.
fn arc_nurbs(a: &Arc) -> NurbsCurve {
    let quarter = std::f64::consts::FRAC_PI_2;
    let spans = ((a.sweep / quarter) - 1e-9).ceil().max(1.0) as usize;
    let step = a.sweep / spans as f64;
    let w = (step / 2.0).cos();
    let mut points = vec![a.at_angle(0.0)];
    let mut weights = vec![1.0];
    let mut knots = vec![0.0; 3];
    for i in 0..spans {
        let t = step * i as f64;
        let mid = a.at_angle(t + step / 2.0);
        let m = [
            a.c[0] + (mid[0] - a.c[0]) / w,
            a.c[1] + (mid[1] - a.c[1]) / w,
            a.c[2] + (mid[2] - a.c[2]) / w,
        ];
        points.push(m);
        weights.push(w);
        points.push(if i + 1 == spans {
            a.at_angle(a.sweep)
        } else {
            a.at_angle(step * (i + 1) as f64)
        });
        weights.push(1.0);
        let k = step * (i + 1) as f64;
        if i + 1 < spans {
            knots.extend([k, k]);
        } else {
            knots.extend([k, k, k]);
        }
    }
    NurbsCurve {
        degree: 2,
        knots,
        points,
        weights,
    }
}

/// The exact NURBS form of every piece of a curve.
pub(crate) fn nurbs(curve: &Curve) -> Vec<NurbsCurve> {
    curve
        .pieces
        .iter()
        .map(|p| match p {
            Piece::Line { a, b } => NurbsCurve::line(*a, *b),
            Piece::Arc(a) => arc_nurbs(a),
            Piece::Spline(s) => NurbsCurve {
                degree: s.degree,
                knots: s.knots.clone(),
                points: s.points(),
                weights: s.weights(),
            },
        })
        .collect()
}

/// A region from a closed curve: mesh and exact profile.
fn one_region(plane: Plane, what: &str, v: &Value) -> Result<Geometry, Error> {
    let curve = read(what, v, true)?;
    if !curve.closed {
        return Err(Error::Op(format!("{what}: a region needs a closed curve")));
    }
    if !curve.plan {
        return Err(Error::Op(format!(
            "{what}: a region is flat: use [x, y] points"
        )));
    }
    let mut ring: Vec<[f64; 2]> = curve
        .polyline(PLAN_SAG)
        .into_iter()
        .map(|p| [p[0], p[1]])
        .collect();
    // Points that coincide to rounding (the end of an offset loop that misses its start by
    // 1e-16) are one point: a ring with such a sliver edge is not valid, and making it valid
    // can lose the whole ring.
    ring.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-9);
    while ring.len() > 1 {
        let (f, l) = (ring[0], ring[ring.len() - 1]);
        if (f[0] - l[0]).hypot(f[1] - l[1]) < 1e-9 {
            ring.pop();
        } else {
            break;
        }
    }
    if ring.len() < 3 {
        return Err(Error::Op(format!(
            "{what}: a region needs at least three corners"
        )));
    }
    let poly = polygon(&ring);
    let shape = crate::ops::normalise(&[poly]);
    let turn: f64 = curve.pieces.iter().map(Piece::plan_area_term).sum();
    let mut lp = Loop(nurbs(&curve));
    if turn < 0.0 {
        lp = lp.reversed();
    }
    let exact = Exact::Profile {
        plane,
        profile: Profile::Area {
            outer: lp,
            holes: Vec::new(),
        },
    };
    Ok(Geometry::new(Shape::Region { plane, shape }).with_exact(Some(exact)))
}

/// Whether a value is one curve (a point list, or a context) rather than a list of curves.
fn is_one_curve(v: &Value) -> bool {
    match v {
        Value::Context(_) => true,
        Value::List(l) => l.first().is_some_and(|p| {
            p.as_list()
                .is_some_and(|c| c.first().is_some_and(|x| x.as_number().is_some()))
        }),
        _ => false,
    }
}

/// `region(curve)`: a closed curve value, or a list of them, to a 2D region (a list of regions).
pub(crate) fn region(plane: Plane, v: &Value) -> Result<Value, Error> {
    match v {
        Value::Null => Ok(Value::List(Vec::new())),
        v if is_one_curve(v) => Ok(one_region(plane, "region", v)?.into_value()),
        Value::List(items) => {
            let regions = items
                .iter()
                .enumerate()
                .map(|(i, c)| one_region(plane, &format!("region {}", i + 1), c))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(list_value(regions))
        }
        other => Err(Error::Op(format!(
            "region: 'curve' must be a closed curve or a list of them, got {other:?}"
        ))),
    }
}

/// The points of a curve value for an operation that works on point lists: no point is
/// further than the sag from the true curve.
pub(crate) fn points(what: &str, v: &Value, sag: f64) -> Result<Vec<V3>, Error> {
    Ok(read(what, v, false)?.polyline(sag))
}

/// The exact curves of a curve value in a plane (z = 0 in plane coordinates), if it is flat.
pub(crate) fn exact_plan_curves(what: &str, v: &Value) -> Result<Option<Vec<NurbsCurve>>, Error> {
    let c = read(what, v, false)?;
    Ok(c.plan.then(|| nurbs(&c)))
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V3) -> V3 {
    let n = dot(a, a).sqrt();
    if n < 1e-300 { a } else { scale(a, 1.0 / n) }
}

/// Rotate `x` about the unit `axis` by the angle whose sine is `s` and cosine `c`.
fn rotate(x: V3, axis: V3, s: f64, c: f64) -> V3 {
    add(
        add(scale(x, c), scale(cross(axis, x), s)),
        scale(axis, dot(axis, x) * (1.0 - c)),
    )
}

/// The frame of a sweep at the start (proposal 0012 §3): `v` is world up squared to the path;
/// if the path starts vertical, +y squared to it. `u` is to the left of the direction of travel.
fn first_frame(t: V3) -> (V3, V3) {
    let up = if t[2].abs() > 1.0 - 1e-9 {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let v = unit(sub(up, scale(t, dot(up, t))));
    (cross(v, t), v)
}

/// `sweep(profile, curve, roll)` for a curve path: the profile (in the `profile` plane: u to the
/// left, v up) carried along the path by parallel transport. Where the tangent changes, the
/// pieces meet in the plane that bisects the tangents. The result is a mesh of rings, no
/// further than [`PATH_SAG`] from the path.
pub(crate) fn sweep(profile: &Value, path: &Value, roll: f64, ends: &Ends) -> Result<Value, Error> {
    let curve = read("sweep: path", path, false)?;
    let cuts = end_cuts(&curve, ends)?;
    let mut pts: Vec<V3> = Vec::new();
    for p in curve.polyline(PATH_SAG) {
        if pts
            .last()
            .is_none_or(|q| dot(sub(p, *q), sub(p, *q)) > 1e-18)
        {
            pts.push(p);
        }
    }
    if pts.len() < 2 {
        return Err(Error::Op("sweep: the path has no length".into()));
    }
    let n_seg = pts.len() - 1;
    let tangents: Vec<V3> = (0..n_seg).map(|i| unit(sub(pts[i + 1], pts[i]))).collect();
    // The frame of every segment, carried along by the rotation that turns one tangent into the
    // next.
    let mut frames = Vec::with_capacity(n_seg);
    frames.push(first_frame(tangents[0]));
    for i in 1..n_seg {
        let (u, v) = frames[i - 1];
        let (a, b) = (tangents[i - 1], tangents[i]);
        let axis = cross(a, b);
        let s = dot(axis, axis).sqrt();
        let c = dot(a, b);
        frames.push(if s < 1e-14 {
            (u, v)
        } else {
            let k = scale(axis, 1.0 / s);
            (rotate(u, k, s, c), rotate(v, k, s, c))
        });
    }
    let (cr, sr) = (roll.to_radians().cos(), roll.to_radians().sin());
    let mut polys: Vec<(Polygon<f64>, Option<Profile>)> = Vec::new();
    for g in flatten(profile)? {
        let Shape::Region { shape, .. } = g.shape else {
            return Err(Error::Op("sweep: 'profile' must be a region".into()));
        };
        let whole = match g.exact {
            Some(Exact::Profile { profile, .. }) => Some(profile),
            _ => None,
        };
        polys.extend(crate::ops::exact_parts(shape, whole));
    }
    let mut out = Vec::new();
    for (poly, exact_profile) in polys {
        let t = triangulate(&poly)?;
        let n = t.verts.len();
        let mut points: Vec<V3> = Vec::with_capacity(n * pts.len());
        for (i, p) in pts.iter().enumerate() {
            let seg_in = i.saturating_sub(1).min(n_seg - 1);
            let t_in = tangents[seg_in];
            let t_out = tangents[i.min(n_seg - 1)];
            let m = unit(add(t_in, t_out));
            let (u0, v0) = frames[seg_in];
            let (u, v) = (
                add(scale(u0, cr), scale(v0, sr)),
                add(scale(u0, -sr), scale(v0, cr)),
            );
            let along = dot(t_in, m);
            for [a, b] in &t.verts {
                let off = add(scale(u, *a), scale(v, *b));
                let lambda = if along.abs() < 1e-12 {
                    0.0
                } else {
                    -dot(off, m) / along
                };
                points.push(add(*p, add(off, scale(t_in, lambda))));
            }
        }
        let mut faces: Vec<[usize; 3]> = t.tris.iter().map(|&[a, b, c]| [a, c, b]).collect();
        let last = n * n_seg;
        faces.extend(
            t.tris
                .iter()
                .map(|&[a, b, c]| [a + last, b + last, c + last]),
        );
        for k in 0..n_seg {
            let mut start = 0;
            for &m in &t.rings {
                for i in 0..m {
                    let (a, b) = (k * n + start + i, k * n + start + (i + 1) % m);
                    faces.push([a, b, b + n]);
                    faces.push([a, b + n, a + n]);
                }
                start += m;
            }
        }
        if let (Some(cuts), Some(p)) = (&cuts, &exact_profile) {
            // A round profile is exact only where the cut end piece is an arc (a revolution).
            if !crate::ops::polygonal(p)
                && ((cuts.0.1.is_some() && !matches!(curve.pieces.first(), Some(Piece::Arc(_))))
                    || (cuts.1.1.is_some() && !matches!(curve.pieces.last(), Some(Piece::Arc(_)))))
            {
                return Err(Error::Op(
                    "sweep: an end cut on a straight end piece needs a profile with straight edges (no exact geometry yet)"
                        .into(),
                ));
            }
        }
        if let Some(cuts) = &cuts {
            for k in 0..n {
                points[k] = move_to_cut(&curve, true, points[k], cuts)?;
                let j = (pts.len() - 1) * n + k;
                points[j] = move_to_cut(&curve, false, points[j], cuts)?;
            }
        }
        let body = match exact_profile {
            Some(p) => exact_sweep(&curve, &p, roll, cuts.as_ref())?,
            None => None,
        };
        out.push(
            Geometry::new(Shape::Solid(Solid::new(points, faces)))
                .with_exact(body.map(|body| Exact::Body { body })),
        );
    }
    Ok(list_value(out))
}

/// The two cut planes of a member (proposal 0025): the start and the end.
pub(crate) type Cuts = (CutPlane, CutPlane);

/// The tangent of the path at the start and at the end (the direction of travel).
fn curve_end_tangents(curve: &Curve) -> Option<(V3, V3)> {
    let first = match curve.pieces.first()? {
        Piece::Line { a, b } => unit(sub(*b, *a)),
        Piece::Arc(a) => unit(a.e2),
        Piece::Spline(_) => return None,
    };
    let last = match curve.pieces.last()? {
        Piece::Line { a, b } => unit(sub(*b, *a)),
        Piece::Arc(a) => {
            let (s, c) = a.sweep.sin_cos();
            unit(add(scale(a.e1, -s), scale(a.e2, c)))
        }
        Piece::Spline(_) => return None,
    };
    Some((first, last))
}

/// The cut planes of a member whose path is a curve (proposal 0025 §1): the plane at each end
/// of the path, from the tangent of the arc or line there. `None` where both ends are square.
fn end_cuts(curve: &Curve, ends: &Ends) -> Result<Option<Cuts>, Error> {
    if ends.start == EndCut::Square && ends.end == EndCut::Square {
        return Ok(None);
    }
    if curve.closed {
        return Err(Error::Op("sweep: a closed path has no ends to cut".into()));
    }
    let Some((t0, t1)) = curve_end_tangents(curve) else {
        return Err(Error::Op(
            "sweep: an end cut on a spline end of the path has no exact geometry yet".into(),
        ));
    };
    let p0 = match curve.pieces.first() {
        Some(Piece::Line { a, .. }) => *a,
        Some(Piece::Arc(a)) => a.at_angle(0.0),
        _ => return Ok(None),
    };
    let p1 = match curve.pieces.last() {
        Some(Piece::Line { b, .. }) => *b,
        Some(Piece::Arc(a)) => a.at_angle(a.sweep),
        _ => return Ok(None),
    };
    Ok(Some((
        ends.start.plane(p0, scale(t0, -1.0), "start")?,
        ends.end.plane(p1, t1, "end")?,
    )))
}

/// The turns `d` (radians, about the axis through `c` along `ax`) at which the circle of `p`
/// meets the plane: the two roots, or none if the circle does not reach it.
fn circle_turns(p: V3, c: V3, ax: V3, plane: &CutPlane) -> Vec<f64> {
    let Some(n) = plane.1 else { return Vec::new() };
    let rel = sub(p, c);
    let s = dot(rel, ax);
    let perp = sub(rel, scale(ax, s));
    let a = dot(n, perp);
    let b = dot(n, cross(ax, perp));
    let k = dot(n, sub(plane.0, c)) - s * dot(n, ax);
    let r = a.hypot(b);
    if r < 1e-12 || k.abs() > r + 1e-12 {
        return Vec::new();
    }
    let (phi, w) = (b.atan2(a), (k / r).clamp(-1.0, 1.0).acos());
    vec![phi + w, phi - w]
}

/// `x` brought into (-pi, pi].
fn wrapped(x: f64) -> f64 {
    let t = std::f64::consts::TAU;
    let y = x.rem_euclid(t);
    if y > std::f64::consts::PI { y - t } else { y }
}

/// The nearest turn to zero at which the circle of `p` meets `plane`.
fn nearest_turn(p: V3, c: V3, ax: V3, plane: &CutPlane) -> Option<f64> {
    circle_turns(p, c, ax, plane)
        .into_iter()
        .map(wrapped)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
}

/// Move a point of the first (`start`) or last ring of the mesh onto its cut plane: along the
/// tangent for a line piece, about the axis for an arc (proposal 0025 §2).
fn move_to_cut(curve: &Curve, start: bool, p: V3, cuts: &Cuts) -> Result<V3, Error> {
    let plane = if start { &cuts.0 } else { &cuts.1 };
    let Some(n) = plane.1 else { return Ok(p) };
    let piece = if start {
        curve.pieces.first()
    } else {
        curve.pieces.last()
    };
    match piece {
        Some(Piece::Arc(a)) => {
            let ax = unit(cross(a.e1, a.e2));
            let d = nearest_turn(p, a.c, ax, plane)
                .ok_or_else(|| Error::Op("sweep: the cut plane does not meet the member".into()))?;
            let rel = sub(p, a.c);
            let s = dot(rel, ax);
            let perp = sub(rel, scale(ax, s));
            let (sn, cs) = d.sin_cos();
            let turned = add(scale(perp, cs), scale(cross(ax, perp), sn));
            Ok(add(a.c, add(scale(ax, s), turned)))
        }
        Some(Piece::Line { a, b }) => {
            let t = unit(sub(*b, *a));
            Ok(add(p, scale(t, dot(n, sub(plane.0, p)) / dot(n, t))))
        }
        _ => Ok(p),
    }
}

/// The corners of a profile's outer loops (control points: the hull of a curved edge).
fn profile_corners(p: &Profile, out: &mut Vec<V3>) {
    match p {
        Profile::Area { outer, .. } => {
            out.extend(outer.0.iter().flat_map(|c| c.points.iter().copied()));
        }
        Profile::Union { of } => of.iter().for_each(|q| profile_corners(q, out)),
        Profile::Difference { from, .. } => profile_corners(from, out),
    }
}

/// A big prism on the outer side of a cut plane: what the cut takes away.
fn slab(plane: &CutPlane, size: f64) -> Option<Body> {
    let n = plane.1?;
    let helper = if n[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = unit(cross(helper, n));
    let v = cross(n, u);
    let at = |a: f64, b: f64| add(plane.0, add(scale(u, a * size), scale(v, b * size)));
    Some(Body::Extrusion {
        outer: Loop::polygon(&[at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)]),
        holes: Vec::new(),
        direction: scale(n, size),
    })
}

/// The exact solid of a sweep along lines and arcs (proposal 0015 §1): a line piece is the
/// profile extruded along it, an arc piece the profile revolved about the axis through the
/// arc's centre. Where two pieces meet the tangents must agree (a joint with a kink is cut by
/// the bisecting plane, which has no exact form yet), else `None`; so too for a spline, a
/// closed curve, or a profile that straddles the axis of an arc.
///
/// A cut at an end (proposal 0025) continues the end piece past the end, along the arc or the
/// line, as far as its plane needs, and takes away a prism beyond the plane (an exact solid
/// difference, proposal 0017). The path and its length are not changed.
fn exact_sweep(
    curve: &Curve,
    profile: &Profile,
    roll: f64,
    cuts: Option<&Cuts>,
) -> Result<Option<Body>, Error> {
    if curve.closed || curve.pieces.is_empty() {
        return Ok(None);
    }
    // A margin that clears the sampled corners, in metres or radians.
    const MARGIN: f64 = 0.01;
    let (cr, sr) = (roll.to_radians().cos(), roll.to_radians().sin());
    let mut bodies: Vec<Body> = Vec::new();
    // The frame carried along: tangent, u (left) and v (up), at the start of the next piece.
    let mut carried: Option<(V3, V3, V3)> = None;
    let mut corners = Vec::new();
    profile_corners(profile, &mut corners);
    let last = curve.pieces.len() - 1;
    let no_cut: CutPlane = ([0.0; 3], None);
    for (idx, piece) in curve.pieces.iter().enumerate() {
        let (start, t0) = match piece {
            Piece::Line { a, b } => (*a, unit(sub(*b, *a))),
            Piece::Arc(a) => (a.at_angle(0.0), unit(a.e2)),
            Piece::Spline(_) => return Ok(None),
        };
        let (t, u, v) = match carried {
            None => {
                let (u, v) = first_frame(t0);
                (
                    t0,
                    add(scale(u, cr), scale(v, sr)),
                    add(scale(u, -sr), scale(v, cr)),
                )
            }
            Some((t, u, v)) => {
                if dot(t, t0) < 1.0 - 1e-9 {
                    return Ok(None);
                }
                (t, u, v)
            }
        };
        let place = |p: V3| add(start, add(scale(u, p[0]), scale(v, p[1])));
        let cut_start = cuts.map_or(&no_cut, |c| &c.0);
        let cut_end = cuts.map_or(&no_cut, |c| &c.1);
        let (cs, ce) = (
            if idx == 0 { cut_start } else { &no_cut },
            if idx == last { cut_end } else { &no_cut },
        );
        let cut = cs.1.is_some() || ce.1.is_some();
        match piece {
            Piece::Line { a, b } => {
                let seg = sub(*b, *a);
                if !cut {
                    bodies.push(profile.pulled(&place, seg));
                } else {
                    // How far each corner slides along the line to reach each plane.
                    let len = norm(seg);
                    let slide = |plane: &CutPlane, at: f64, p: V3| {
                        plane
                            .1
                            .map(|n| dot(n, sub(plane.0, add(p, scale(t, at)))) / dot(n, t))
                    };
                    let (mut back, mut fwd) = (0.0_f64, 0.0_f64);
                    let mut reach = len;
                    for c in &corners {
                        let p = place(*c);
                        reach = reach.max(norm(sub(p, plane_point(cs, ce))));
                        if let Some(s) = slide(cs, 0.0, p) {
                            back = back.max(-s + MARGIN);
                        }
                        if let Some(e) = slide(ce, len, p) {
                            fwd = fwd.max(e + MARGIN);
                        }
                    }
                    let shifted = |p: V3| sub(place(p), scale(t, back));
                    let from = profile.pulled(&shifted, scale(t, len + back + fwd));
                    let size = 4.0 * (len + reach) + 1.0;
                    bodies.push(Body::Difference {
                        from: Box::new(from),
                        minus: [cs, ce].iter().filter_map(|p| slab(p, size)).collect(),
                    });
                }
                carried = Some((t, u, v));
            }
            Piece::Arc(a) => {
                let axis = unit(cross(a.e1, a.e2));
                let sweep = a.sweep;
                let from = if !cut {
                    match profile.revolved(&place, a.c, axis, sweep.to_degrees(), 0.0) {
                        Some(b) => b,
                        None => return Ok(None),
                    }
                } else {
                    // The turn, from the start of the piece, at which each corner reaches each
                    // plane; the piece is continued back and forward far enough.
                    let (mut back, mut fwd) = (0.0_f64, 0.0_f64);
                    let end_at = |p: V3| {
                        let (s, c) = sweep.sin_cos();
                        let rel = sub(p, a.c);
                        let h = dot(rel, axis);
                        let perp = sub(rel, scale(axis, h));
                        add(
                            a.c,
                            add(
                                scale(axis, h),
                                add(scale(perp, c), scale(cross(axis, perp), s)),
                            ),
                        )
                    };
                    let mut reach = a.r * sweep;
                    for c in &corners {
                        let p = place(*c);
                        reach = reach.max(norm(sub(p, plane_point(cs, ce))));
                        for (plane, from_p, at) in [(cs, p, 0.0), (ce, end_at(p), sweep)] {
                            if plane.1.is_none() {
                                continue;
                            }
                            let turns: Vec<f64> = circle_turns(from_p, a.c, axis, plane)
                                .into_iter()
                                .map(|x| at + wrapped(x))
                                .collect();
                            if turns.is_empty() {
                                return Err(Error::Op(
                                    "sweep: the cut plane does not meet the member".into(),
                                ));
                            }
                            let near = turns
                                .iter()
                                .copied()
                                .min_by(|x, y| (x - at).abs().total_cmp(&(y - at).abs()))
                                .unwrap_or(at);
                            if at == 0.0 {
                                back = back.max(-near + MARGIN);
                            } else {
                                fwd = fwd.max(near - sweep + MARGIN);
                            }
                        }
                    }
                    if sweep + back + fwd > std::f64::consts::TAU - 1e-6 {
                        return Err(Error::Op(
                            "sweep: the end cut needs the arc continued past a full turn".into(),
                        ));
                    }
                    // The plane must not meet a corner's circle again within the member.
                    let (lo, hi) = (-back, sweep + fwd);
                    for c in &corners {
                        let p = place(*c);
                        for (plane, from_p, at) in [(cs, p, 0.0), (ce, end_at(p), sweep)] {
                            let hits = circle_turns(from_p, a.c, axis, plane)
                                .into_iter()
                                .map(|x| at + wrapped(x))
                                .flat_map(|x| {
                                    [x - std::f64::consts::TAU, x, x + std::f64::consts::TAU]
                                })
                                .filter(|x| *x >= lo - 1e-9 && *x <= hi + 1e-9)
                                .count();
                            if hits > 1 {
                                return Err(Error::Op(
                                    "sweep: the cut plane meets the member again further along"
                                        .into(),
                                ));
                            }
                        }
                    }
                    let (sb, cb) = (-back).sin_cos();
                    let turned = |p: V3| {
                        let rel = sub(place(p), a.c);
                        let h = dot(rel, axis);
                        let perp = sub(rel, scale(axis, h));
                        add(
                            a.c,
                            add(
                                scale(axis, h),
                                add(scale(perp, cb), scale(cross(axis, perp), sb)),
                            ),
                        )
                    };
                    let whole = profile.revolved(
                        &turned,
                        a.c,
                        axis,
                        (sweep + back + fwd).to_degrees(),
                        0.0,
                    );
                    let Some(from) = whole else { return Ok(None) };
                    let size = 4.0 * (a.r * (sweep + back + fwd) + reach) + 1.0;
                    Body::Difference {
                        from: Box::new(from),
                        minus: [cs, ce].iter().filter_map(|p| slab(p, size)).collect(),
                    }
                };
                bodies.push(from);
                let (s, c) = sweep.sin_cos();
                carried = Some((
                    rotate(t, axis, s, c),
                    rotate(u, axis, s, c),
                    rotate(v, axis, s, c),
                ));
            }
            Piece::Spline(_) => return Ok(None),
        }
    }
    Ok(Some(if bodies.len() == 1 {
        bodies.remove(0)
    } else {
        Body::Union { of: bodies }
    }))
}

/// A point on one of the planes (the first that has one), for sizing.
fn plane_point(a: &CutPlane, b: &CutPlane) -> V3 {
    if a.1.is_some() { a.0 } else { b.0 }
}

/// One piece of an offset: a line or an arc, in plan.
enum Off {
    Line(V3, V3),
    Arc(Arc),
}

impl Off {
    fn start(&self) -> V3 {
        match self {
            Off::Line(a, _) => *a,
            Off::Arc(a) => a.at_angle(0.0),
        }
    }
    fn end(&self) -> V3 {
        match self {
            Off::Line(_, b) => *b,
            Off::Arc(a) => a.at_angle(a.sweep),
        }
    }
    fn reversed(&self) -> Off {
        match self {
            Off::Line(a, b) => Off::Line(*b, *a),
            Off::Arc(a) => {
                let e = a.at_angle(a.sweep);
                let e1 = unit(sub(e, a.c));
                // Turning the other way: the normal flips, so e2 = n × e1 flips with it.
                let n = cross(a.e1, a.e2);
                let n = [-n[0], -n[1], -n[2]];
                Off::Arc(Arc {
                    c: a.c,
                    e1,
                    e2: cross(n, e1),
                    r: a.r,
                    sweep: a.sweep,
                })
            }
        }
    }
    fn nurbs(&self) -> NurbsCurve {
        match self {
            Off::Line(a, b) => NurbsCurve::line(*a, *b),
            Off::Arc(a) => arc_nurbs(a),
        }
    }
    fn tessellate(&self, sag: f64) -> Vec<V3> {
        match self {
            Off::Line(a, b) => vec![*a, *b],
            Off::Arc(a) => Piece::Arc(a.clone()).tessellate(sag),
        }
    }
}

impl Off {
    /// What the piece lies on, in plan: a line or a circle.
    fn under(&self) -> Under {
        match self {
            Off::Line(a, b) => {
                let d = unit(sub(*b, *a));
                Under::Line([a[0], a[1]], [d[0], d[1]])
            }
            Off::Arc(a) => Under::Circle([a.c[0], a.c[1]], a.r),
        }
    }
    /// The angle of `p` about the centre, from the start, turning the way the arc goes.
    fn turn_of(a: &Arc, p: V3) -> f64 {
        let v = sub(p, a.c);
        dot(v, a.e2).atan2(dot(v, a.e1))
    }
    /// The same piece ending at `p`, a point on it or on its extension.
    fn ending_at(&self, p: V3) -> Result<Off, Error> {
        match self {
            Off::Line(a, b) => {
                let d = unit(sub(*b, *a));
                let q = add(*a, scale(d, dot(sub(p, *a), d)));
                if dot(sub(q, *a), d) < 1e-9 {
                    return Err(Error::Op("band: a corner next to an arc cuts a piece away (the piece is shorter than the mitre)".into()));
                }
                Ok(Off::Line(*a, q))
            }
            Off::Arc(a) => {
                let pi = std::f64::consts::PI;
                let delta =
                    (Self::turn_of(a, p) - a.sweep + pi).rem_euclid(std::f64::consts::TAU) - pi;
                let sweep = a.sweep + delta;
                if sweep < 1e-9 {
                    return Err(Error::Op("band: a corner next to an arc cuts a piece away (the piece is shorter than the mitre)".into()));
                }
                Ok(Off::Arc(Arc { sweep, ..a.clone() }))
            }
        }
    }
    /// The same piece starting at `p`, a point on it or on its extension.
    fn starting_at(&self, p: V3) -> Result<Off, Error> {
        match self {
            Off::Line(a, b) => {
                let d = unit(sub(*b, *a));
                let q = add(*a, scale(d, dot(sub(p, *a), d)));
                if dot(sub(*b, q), d) < 1e-9 {
                    return Err(Error::Op("band: a corner next to an arc cuts a piece away (the piece is shorter than the mitre)".into()));
                }
                Ok(Off::Line(q, *b))
            }
            Off::Arc(a) => {
                let pi = std::f64::consts::PI;
                let delta = (Self::turn_of(a, p) + pi).rem_euclid(std::f64::consts::TAU) - pi;
                let sweep = a.sweep - delta;
                if sweep < 1e-9 {
                    return Err(Error::Op("band: a corner next to an arc cuts a piece away (the piece is shorter than the mitre)".into()));
                }
                let (s, c) = delta.sin_cos();
                Ok(Off::Arc(Arc {
                    c: a.c,
                    e1: add(scale(a.e1, c), scale(a.e2, s)),
                    e2: add(scale(a.e1, -s), scale(a.e2, c)),
                    r: a.r,
                    sweep,
                }))
            }
        }
    }
}

/// Cut offsets `i` and `i + 1` where they cross (the corner between two pieces of a path).
fn mitre(side: &mut [Off], i: usize) -> Result<(), Error> {
    let degenerate = |o: &Off| matches!(o, Off::Arc(a) if a.r < 1e-9);
    if degenerate(&side[i]) || degenerate(&side[i + 1]) {
        return Ok(());
    }
    let end = side[i].end();
    let near = [end[0], end[1]];
    let p = nearest_to(cross_points(&side[i].under(), &side[i + 1].under()), near).ok_or_else(
        || {
            Error::Op(
                "band: a corner next to an arc where the faces of the two pieces do not meet (the path turns back on itself) is not supported".into(),
            )
        },
    )?;
    let p = [p[0], p[1], end[2]];
    let (a, b) = (side[i].ending_at(p)?, side[i + 1].starting_at(p)?);
    side[i] = a;
    side[i + 1] = b;
    Ok(())
}

/// The piece's unit tangent at its start and at its end.
fn end_tangents(p: &Piece) -> (V3, V3) {
    match p {
        Piece::Line { a, b } => {
            let t = unit(sub(*b, *a));
            (t, t)
        }
        Piece::Arc(a) => {
            let (n, f) = (cross(a.e1, a.e2), |th: f64| {
                let (s, c) = th.sin_cos();
                add(scale(a.e1, -s), scale(a.e2, c))
            });
            let _ = n;
            (f(0.0), f(a.sweep))
        }
        Piece::Spline(_) => ([0.0; 3], [0.0; 3]),
    }
}

/// `band(path, left, right)` for a path with arcs (proposal 0013, first slice): the region between
/// the offsets of `left` and `right` metres to the left of the direction of travel (negative:
/// to the right). A line offsets to a line and an arc to an arc about the same centre, so the
/// region is bounded by true lines and arcs. The chain must be smooth (each piece starts in the
/// direction the one before ends), or a closed circle: corners between arcs need mitres of arcs,
/// which come with the joins. An offset that passes the centre of an arc leaves no radius: the
/// region closes on the centre (a pie wedge), as for a tight arc.
pub(crate) fn band(plane: Plane, path: &Value, left: f64, right: f64) -> Result<Value, Error> {
    let curve = read("band: path", path, false)?;
    if !curve.plan {
        return Err(Error::Op(
            "band: the path must be flat: use [x, y] points".into(),
        ));
    }
    if curve.pieces.iter().any(|p| matches!(p, Piece::Spline(_))) {
        return Err(Error::Op(
            "band: splines are not offset yet (proposal 0013, slice 2)".into(),
        ));
    }
    // The offset of every piece by `d` to the left.
    let offset = |d: f64| -> Vec<Off> {
        curve
            .pieces
            .iter()
            .map(|p| match p {
                Piece::Line { a, b } => {
                    let t = unit(sub(*b, *a));
                    let n = [-t[1] * d, t[0] * d, 0.0];
                    Off::Line(add(*a, n), add(*b, n))
                }
                Piece::Arc(a) => {
                    let ccw = cross(a.e1, a.e2)[2] > 0.0;
                    // To the left of a counter-clockwise arc is towards its centre.
                    let r = if ccw { a.r - d } else { a.r + d };
                    Off::Arc(Arc {
                        r: r.max(0.0),
                        ..a.clone()
                    })
                }
                Piece::Spline(_) => unreachable!("splines are refused above"),
            })
            .collect()
    };
    let (mut lo, mut ro) = (offset(left), offset(right));
    // A kink (the end of a piece is not the start of the next in direction): the offsets are cut
    // where they cross, a mitre on the outer side, an overlap taken off on the inner side.
    for (i, w) in curve.pieces.windows(2).enumerate() {
        let ((_, t0), (t1, _)) = (end_tangents(&w[0]), end_tangents(&w[1]));
        if dot(t0, t1) < 1.0 - 1e-9 {
            for side in [&mut lo, &mut ro] {
                mitre(side, i)?;
            }
        }
    }
    let empty = |o: &[Off]| o.iter().any(|p| matches!(p, Off::Arc(a) if a.r < 1e-9));
    let one_piece = curve.pieces.len() == 1;
    // The pieces of the loop, round the region once.
    let mut loops: Vec<Vec<Off>> = Vec::new();
    let mut outer: Vec<Off>;
    if curve.closed {
        // A closed path: two loops, the faces (the one with no radius left is no hole).
        if !(one_piece && matches!(curve.pieces[0], Piece::Arc(_))) {
            return Err(Error::Op(
                "band: closed paths other than a circle are not supported yet".into(),
            ));
        }
        let (a, b) = (&lo[0], &ro[0]);
        let radius = |o: &Off| match o {
            Off::Arc(a) => a.r,
            Off::Line(..) => 0.0,
        };
        let (big, small) = if radius(a) >= radius(b) {
            (a, b)
        } else {
            (b, a)
        };
        outer = vec![match big {
            Off::Arc(a) => Off::Arc(a.clone()),
            Off::Line(p, q) => Off::Line(*p, *q),
        }];
        if radius(small) >= 1e-9 {
            loops.push(vec![match small {
                Off::Arc(a) => Off::Arc(a.clone()).reversed(),
                Off::Line(p, q) => Off::Line(*q, *p),
            }]);
        }
    } else {
        // Left side forwards, a cap, the right side backwards, a cap.
        if (empty(&lo) || empty(&ro)) && !one_piece {
            return Err(Error::Op(
                "band: an offset past the centre of an arc is supported for a path of one arc only"
                    .into(),
            ));
        }
        let mut ring: Vec<Off> = Vec::new();
        // Where the loop is now, and where it began.
        let mut pos: Option<V3> = None;
        let mut origin: Option<V3> = None;
        let mut visit = |ring: &mut Vec<Off>, pos: &mut Option<V3>, piece: Option<Off>, at: V3| {
            if let Some(p) = *pos {
                if dist2(p, at) > 1e-18 {
                    ring.push(Off::Line(p, at));
                }
            }
            origin.get_or_insert(at);
            *pos = Some(at);
            if let Some(piece) = piece {
                *pos = Some(piece.end());
                ring.push(piece);
            }
        };
        for p in &lo {
            match p {
                Off::Arc(a) if a.r < 1e-9 => visit(&mut ring, &mut pos, None, a.c),
                _ => visit(
                    &mut ring,
                    &mut pos,
                    Some(match p {
                        Off::Line(a, b) => Off::Line(*a, *b),
                        Off::Arc(a) => Off::Arc(a.clone()),
                    }),
                    p.start(),
                ),
            }
        }
        for p in ro.iter().rev() {
            match p {
                Off::Arc(a) if a.r < 1e-9 => visit(&mut ring, &mut pos, None, a.c),
                _ => {
                    let q = p.reversed();
                    let at = q.start();
                    visit(&mut ring, &mut pos, Some(q), at);
                }
            }
        }
        if let (Some(p), Some(o)) = (pos, origin) {
            if dist2(p, o) > 1e-18 {
                ring.push(Off::Line(p, o));
            }
        }
        outer = ring;
    }
    // Counter-clockwise outer loop; a hole clockwise.
    let area = |ring: &[Off]| -> f64 {
        ring.iter()
            .map(|p| match p {
                Off::Line(a, b) => (a[0] * b[1] - b[0] * a[1]) / 2.0,
                Off::Arc(a) => Piece::Arc(a.clone()).plan_area_term(),
            })
            .sum()
    };
    let flip = |ring: Vec<Off>| -> Vec<Off> { ring.iter().rev().map(Off::reversed).collect() };
    if area(&outer) < 0.0 {
        outer = flip(outer);
    }
    loops = loops
        .into_iter()
        .map(|l| if area(&l) > 0.0 { flip(l) } else { l })
        .collect();
    // The mesh polygon, from chords no more than the sag from the true edges.
    let to_ring = |ring: &[Off]| -> Vec<[f64; 2]> {
        let mut pts: Vec<[f64; 2]> = Vec::new();
        for p in ring {
            for q in p.tessellate(PLAN_SAG).into_iter().skip(1) {
                pts.push([q[0], q[1]]);
            }
        }
        pts
    };
    let exterior = to_ring(&outer);
    let mut polys = vec![polygon(&exterior)];
    let shape = if loops.is_empty() {
        crate::ops::normalise(&polys)
    } else {
        // Hole loops: remove them from the outer polygon.
        use geo::BooleanOps;
        let holes: Vec<Polygon<f64>> = loops.iter().map(|l| polygon(&to_ring(l))).collect();
        let base = MultiPolygon(std::mem::take(&mut polys));
        base.difference(&MultiPolygon(holes))
    };
    let profile = Profile::Area {
        outer: Loop(outer.iter().map(Off::nurbs).collect()),
        holes: loops
            .iter()
            .map(|l| Loop(l.iter().map(Off::nurbs).collect()))
            .collect(),
    };
    Ok(Geometry::new(Shape::Region { plane, shape })
        .with_exact(Some(Exact::Profile { plane, profile }))
        .into_value())
}

fn dist2(a: V3, b: V3) -> f64 {
    let d = sub(a, b);
    dot(d, d)
}

/// The region of a closed curve as a plain polygon (mesh only), for operations that have no
/// exact form of their own.
#[allow(dead_code)]
pub(crate) fn mesh_region(v: &Value) -> Result<MultiPolygon<f64>, Error> {
    match one_region(Plane::Xy, "region", v)?.shape {
        Shape::Region { shape, .. } => Ok(shape),
        _ => unreachable!("a region is a region"),
    }
}

// ------------------------------------------------------------------ offset and bounds (0016)

/// A loop of exact curves as one closed curve value (lines and arcs only), in the plane's
/// (u, v) coordinates.
fn loop_value(lp: &Loop) -> Result<Value, Error> {
    let pt = |p: V3| Value::List(vec![Value::Number(p[0]), Value::Number(p[1])]);
    let ctx = |items: Vec<(&str, Value)>| {
        Value::Context(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    };
    let mut start = None;
    let mut segs = Vec::new();
    for c in &lp.0 {
        let (a, b) = c.ends();
        start.get_or_insert(a);
        let n = c.points.len();
        match c.degree {
            1 if n == 2 => segs.push(ctx(vec![("line", ctx(vec![("to", pt(b))]))])),
            2 => {
                let mid = c.point_at(0.5 * (c.knots[2] + c.knots[n]));
                if sub(a, b).iter().all(|x| x.abs() < 1e-9) {
                    // A full circle: its centre is half way to the opposite point.
                    let ctr = scale(add(a, mid), 0.5);
                    let r = dist2(a, ctr).sqrt();
                    return Ok(ctx(vec![(
                        "circle",
                        ctx(vec![("centre", pt(ctr)), ("radius", Value::Number(r))]),
                    )]));
                }
                segs.push(ctx(vec![(
                    "arc",
                    ctx(vec![("through", pt(mid)), ("to", pt(b))]),
                )]));
            }
            _ => {
                return Err(Error::Op(
                    "offset: this region has free curves, which are not offset (no exact geometry yet)"
                        .into(),
                ));
            }
        }
    }
    Ok(ctx(vec![
        ("start", pt(start.unwrap_or([0.0; 3]))),
        ("segments", Value::List(segs)),
        ("closed", Value::Bool(true)),
    ]))
}

/// A region's plane, outer loop and holes.
type RegionLoops = (Plane, Loop, Vec<Loop>);

/// The outer loops and holes of each region in a value, or `None` where the value is not
/// regions made from curves.
fn region_loops(v: &Value) -> Result<Option<Vec<RegionLoops>>, Error> {
    if !matches!(v, Value::Foreign(_))
        && !matches!(v, Value::List(l) if l.first().is_some_and(|x| matches!(x, Value::Foreign(_))))
    {
        return Ok(None);
    }
    let mut out = Vec::new();
    for g in flatten(v)? {
        fn areas(p: Profile, plane: Plane, out: &mut Vec<RegionLoops>) -> bool {
            match p {
                Profile::Area { outer, holes } => {
                    out.push((plane, outer, holes));
                    true
                }
                // A union of areas is offset area by area; grown areas that touch become one.
                Profile::Union { of } => of.into_iter().all(|q| areas(q, plane, out)),
                _ => false,
            }
        }
        match g.exact {
            Some(Exact::Profile { plane, profile }) => {
                if !areas(profile, plane, &mut out) {
                    return Err(Error::Op(
                        "offset: only a region made from curves (with holes) is offset".into(),
                    ));
                }
            }
            _ => {
                return Err(Error::Op(
                    "offset: only a region made from curves (with holes) is offset".into(),
                ));
            }
        }
    }
    Ok(Some(out))
}

/// `offset(shape, distance, join)`: curve values give curve values; a region made from
/// curves gives a region (its holes move so that the region grows).
pub(crate) fn offset(
    shape: &Value,
    distance: f64,
    join: opo_feel::offset::Join,
) -> Result<Value, Error> {
    use opo_feel::offset::offset_value;
    let strip = |e: String| Error::Op(format!("offset: {}", e.trim_start_matches("offset: ")));
    let Some(regions) = region_loops(shape)? else {
        return offset_value(shape, distance, join).map_err(strip);
    };
    let mut out = Vec::new();
    for (plane, outer, holes) in regions {
        let grown = offset_value(&loop_value(&outer)?, distance, join).map_err(strip)?;
        let outer_regions = region(plane, &grown)?;
        let mut hole_curves = Vec::new();
        for h in &holes {
            let moved = offset_value(&loop_value(h)?, -distance, join).map_err(strip)?;
            match moved {
                Value::List(l) => hole_curves.extend(l),
                v => hole_curves.push(v),
            }
        }
        let result = if hole_curves.is_empty() {
            outer_regions
        } else {
            let holes_r = region(plane, &Value::List(hole_curves))?;
            crate::ops::apply(opo_model::Op::Difference, plane, &[outer_regions, holes_r])?
        };
        out.extend(flatten(&result)?);
    }
    Ok(if out.len() == 1 {
        out.remove(0).into_value()
    } else {
        list_value(out)
    })
}

/// The regions in `items` grown by `distance` (shrunk where it is negative), corners kept
/// square (mitre joins), arcs kept as arcs. Where two grown regions touch they become one.
/// An error that names the problem where an item is not a region made from curves.
pub fn offset_regions(items: Vec<Geometry>, distance: f64) -> Result<Vec<Geometry>, Error> {
    let joined = list_value(items);
    let grown = offset(&joined, distance, opo_feel::offset::Join::Mitre)?;
    let items = flatten(&grown)?;
    let plane = match items.first().map(|g| &g.shape) {
        Some(Shape::Region { plane, .. }) => *plane,
        _ => return Ok(items),
    };
    // Regions that touch after growing are one region; a union of straight-edged regions
    // is merged, one with arcs stays a union of areas.
    flatten(&crate::ops::apply(
        opo_model::Op::Union,
        plane,
        &[list_value(items)],
    )?)
}

/// `bounds(shape)` of curve values, or of the outer boundaries of regions.
pub(crate) fn bounds(shape: &Value) -> Result<Value, Error> {
    let shape = match region_loops(shape)? {
        None => shape.clone(),
        Some(regions) => Value::List(
            regions
                .iter()
                .map(|(_, outer, _)| loop_value(outer))
                .collect::<Result<_, _>>()?,
        ),
    };
    opo_feel::offset::bounds_value(&shape).map_err(Error::Op)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opo_feel::{Scope, eval_str};

    fn val(src: &str) -> Value {
        eval_str(src, &Scope::new()).unwrap()
    }

    fn region_area(v: &Value) -> f64 {
        flatten(v)
            .unwrap()
            .iter()
            .map(|g| match &g.exact {
                Some(Exact::Profile {
                    profile: Profile::Area { outer, holes },
                    ..
                }) => {
                    outer.vector_area()[2].abs()
                        - holes.iter().map(|h| h.vector_area()[2].abs()).sum::<f64>()
                }
                other => panic!("exact profile: {other:?}"),
            })
            .sum()
    }

    #[test]
    fn a_circle_is_a_region_with_a_true_circle_inside() {
        let r = region(Plane::Xy, &val("{circle: {centre: [0, 0], radius: 3}}")).unwrap();
        assert!((region_area(&r) - 28.274333882308138).abs() < 1e-9);
        // The mesh stays within the sag: its area is a little below the circle's.
        let g = flatten(&r).unwrap();
        let Shape::Region { shape, .. } = &g[0].shape else {
            panic!()
        };
        use geo::Area;
        assert!(shape.unsigned_area() < 28.2743339 && shape.unsigned_area() > 28.26);
    }

    #[test]
    fn a_clockwise_loop_gets_a_counter_clockwise_exact_profile() {
        let r = region(
            Plane::Xy,
            &val("{start: [3, 0], segments: [{arc: {through: [0, -3], to: [-3, 0]}}, {arc: {through: [0, 3], to: [3, 0]}}], closed: true}"),
        )
        .unwrap();
        let g = flatten(&r).unwrap();
        let Some(Exact::Profile {
            profile: Profile::Area { outer, .. },
            ..
        }) = &g[0].exact
        else {
            panic!()
        };
        assert!(outer.vector_area()[2] > 0.0);
    }

    #[test]
    fn open_or_straight_through_curves_are_refused() {
        let e = region(
            Plane::Xy,
            &val("{start: [0, 0], segments: [{line: {to: [1, 0]}}, {line: {to: [1, 1]}}], closed: false}"),
        )
        .unwrap_err();
        assert!(e.to_string().contains("closed"), "{e}");
        let e = region(
            Plane::Xy,
            &val("{start: [0, 0], segments: [{arc: {through: [1, 0], to: [2, 0]}}, {line: {to: [2, 1]}}], closed: true}"),
        )
        .unwrap_err();
        assert!(e.to_string().contains("line between its ends"), "{e}");
    }

    #[test]
    fn region_of_a_list_is_a_list_of_regions() {
        let r = region(
            Plane::Xy,
            &val("[{circle: {centre: [0, 0], radius: 1}}, [[5, 5], [6, 5], [6, 6]]]"),
        )
        .unwrap();
        assert_eq!(flatten(&r).unwrap().len(), 2);
        assert_eq!(
            region(Plane::Xy, &Value::List(vec![])).unwrap(),
            Value::List(vec![])
        );
    }

    fn band_area(v: &Value) -> f64 {
        region_area(v)
    }

    const QUARTER: &str = "{type: \"path\", segments: [{arc: {start: [4, 0], end: [0, 4], center: [0, 0], ccw: true}}]}";

    #[test]
    fn a_wall_on_a_quarter_circle_has_faces_that_are_arcs() {
        // Proposal 0013: R = 4 m, 0.3 m thick, centred on the path: faces at 3.85 and 4.15 m.
        let b = band(Plane::Xy, &val(QUARTER), 0.15, -0.15).unwrap();
        let want = 0.5 * std::f64::consts::FRAC_PI_2 * (4.15f64.powi(2) - 3.85f64.powi(2));
        assert!((band_area(&b) - want).abs() < 1e-12, "{}", band_area(&b));
        assert!((want - 1.884956).abs() < 1e-6);
        // Every face is a line or an arc, never a chain of short lines: two arcs, two ends.
        let g = flatten(&b).unwrap();
        let Some(Exact::Profile {
            profile: Profile::Area { outer, .. },
            ..
        }) = &g[0].exact
        else {
            panic!()
        };
        assert_eq!(outer.0.iter().filter(|c| c.degree == 2).count(), 2);
        assert_eq!(outer.0.iter().filter(|c| c.degree == 1).count(), 2);
        // The three layers of 0.1 m, from the left (inside) to the right: 0.612611, 0.628319, 0.644026.
        let layers = [(0.15, 0.05), (0.05, -0.05), (-0.05, -0.15)];
        let areas = [0.612611, 0.628319, 0.644026];
        for ((l, r), a) in layers.iter().zip(areas) {
            let b = band(Plane::Xy, &val(QUARTER), *l, *r).unwrap();
            assert!((band_area(&b) - a).abs() < 1e-6, "{} vs {a}", band_area(&b));
        }
    }

    #[test]
    fn a_wall_on_a_clockwise_arc_has_its_left_on_the_outside() {
        let cw = "{type: \"path\", segments: [{arc: {start: [0, 4], end: [4, 0], center: [0, 0], ccw: false}}]}";
        let a = band(Plane::Xy, &val(cw), 0.15, -0.15).unwrap();
        let b = band(Plane::Xy, &val(QUARTER), 0.15, -0.15).unwrap();
        assert!((band_area(&a) - band_area(&b)).abs() < 1e-12);
    }

    #[test]
    fn a_line_running_into_an_arc_has_no_gap_at_the_joint() {
        // 3 m straight, then a quarter circle of radius 4 turning left, 0.3 m thick.
        let p = "{type: \"path\", segments: [{line: {start: [0, 0], end: [3, 0]}}, {arc: {start: [3, 0], end: [7, 4], center: [3, 4], ccw: true}}]}";
        let b = band(Plane::Xy, &val(p), 0.15, -0.15).unwrap();
        let want = 0.3 * (3.0 + 2.0 * std::f64::consts::PI);
        assert!(
            (band_area(&b) - want).abs() < 1e-12,
            "{} vs {want}",
            band_area(&b)
        );
    }

    #[test]
    fn a_circular_wall_is_an_annulus() {
        let c = "{type: \"path\", closed: true, segments: [{arc: {start: [4, 0], end: [4, 0], center: [0, 0], ccw: true}}]}";
        let b = band(Plane::Xy, &val(c), 0.15, -0.15).unwrap();
        let want = std::f64::consts::PI * (4.15f64.powi(2) - 3.85f64.powi(2));
        assert!((band_area(&b) - want).abs() < 1e-12);
        assert!((want - 7.539822).abs() < 1e-6);
        // A circle whose inner face has no radius left is a disc.
        let small = "{type: \"path\", closed: true, segments: [{arc: {start: [0.1, 0], end: [0.1, 0], center: [0, 0], ccw: true}}]}";
        let d = band(Plane::Xy, &val(small), 0.15, -0.15).unwrap();
        assert!((band_area(&d) - std::f64::consts::PI * 0.25f64.powi(2)).abs() < 1e-12);
    }

    #[test]
    fn a_tight_arc_closes_on_its_centre() {
        // R = 0.1 m, 0.3 m thick: the inner face has no radius left; the plan is a pie wedge of
        // radius 0.25 m (a quarter of a disc here).
        let t = "{type: \"path\", segments: [{arc: {start: [0.1, 0], end: [0, 0.1], center: [0, 0], ccw: true}}]}";
        let b = band(Plane::Xy, &val(t), 0.15, -0.15).unwrap();
        let want = 0.25 * std::f64::consts::PI * 0.25f64.powi(2);
        assert!((band_area(&b) - want).abs() < 1e-12, "{}", band_area(&b));
        let g = flatten(&b).unwrap();
        let Shape::Region { shape, .. } = &g[0].shape else {
            panic!()
        };
        use geo::Area;
        assert!((shape.unsigned_area() - want).abs() < 1e-4);
    }

    #[test]
    fn a_corner_next_to_an_arc_is_a_mitre() {
        // A line to (4, 0) and then a quarter arc about the origin: the faces meet where they
        // cross, at P on the left (y = 0.15, r = 3.85) and Q on the right (y = -0.15, r = 4.15).
        let kink = "{type: \"path\", segments: [{line: {start: [0, 0], end: [4, 0]}}, {arc: {start: [4, 0], end: [0, 4], center: [0, 0], ccw: true}}]}";
        let b = band(Plane::Xy, &val(kink), 0.15, -0.15).unwrap();
        let p = [(3.85f64 * 3.85 - 0.15 * 0.15).sqrt(), 0.15];
        let q = [(4.15f64 * 4.15 - 0.15 * 0.15).sqrt(), -0.15];
        let pts = [[0.0, 0.15], p, q, [0.0, -0.15]];
        let straight: f64 = (0..4)
            .map(|i| pts[i][0] * pts[(i + 1) % 4][1] - pts[(i + 1) % 4][0] * pts[i][1])
            .sum::<f64>()
            .abs()
            / 2.0;
        // The arc part: the integral of r dr (π/2 - φ) along PQ, by Simpson's rule.
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let f = |t: f64| {
            let (x, y) = (p[0] + t * dx, p[1] + t * dy);
            (x * dx + y * dy) * (std::f64::consts::FRAC_PI_2 - y.atan2(x))
        };
        let n = 2000;
        let h = 1.0 / n as f64;
        let mut arc = f(0.0) + f(1.0);
        for i in 1..n {
            arc += f(h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 };
        }
        let want = straight + arc * h / 3.0;
        assert!(
            (band_area(&b) - want).abs() < 1e-9,
            "{} vs {want}",
            band_area(&b)
        );
    }

    #[test]
    fn a_swept_quarter_circle_beam_has_the_volume_of_area_times_length() {
        // 0.2 × 0.4 m on a quarter circle of radius 4 m, centred on its path: 0.08 · 2π.
        let profile = crate::ops::apply(
            opo_model::Op::Rectangle,
            Plane::Profile,
            &[val("[-0.1, -0.2]"), val("[0.1, 0.2]")],
        )
        .unwrap();
        let path = val(
            "{start: [4, 0, 0], segments: [{arc: {through: [2.8284271247461903, 2.8284271247461903, 0], to: [0, 4, 0]}}]}",
        );
        let s = sweep(&profile, &path, 0.0, &Ends::default()).unwrap();
        let g = flatten(&s).unwrap();
        let v: f64 = g.iter().filter_map(|g| g.solid()).map(Solid::volume).sum();
        let want = 0.08 * std::f64::consts::TAU;
        assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    }

    #[test]
    fn an_arch_in_a_vertical_plane_keeps_its_profile_in_the_plane() {
        // A half circle in the xz plane starting vertical-up at its springing: the profile's
        // v axis stays in the plane of the arch, so its volume is area × length.
        let profile = crate::ops::apply(
            opo_model::Op::Rectangle,
            Plane::Profile,
            &[val("[-0.1, -0.1]"), val("[0.1, 0.1]")],
        )
        .unwrap();
        let path =
            val("{start: [2, 0, 0], segments: [{arc: {through: [0, 0, 2], to: [-2, 0, 0]}}]}");
        let s = sweep(&profile, &path, 0.0, &Ends::default()).unwrap();
        let v: f64 = flatten(&s)
            .unwrap()
            .iter()
            .filter_map(|g| g.solid())
            .map(Solid::volume)
            .sum();
        let want = 0.04 * std::f64::consts::TAU;
        assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    }

    fn beam(path: &str) -> Value {
        let profile = crate::ops::apply(
            opo_model::Op::Rectangle,
            Plane::Profile,
            &[val("[-0.05, -0.05]"), val("[0.05, 0.05]")],
        )
        .unwrap();
        sweep(&profile, &val(path), 0.0, &Ends::default()).unwrap()
    }

    fn exact_volume(v: &Value) -> Option<f64> {
        let mut total = 0.0;
        for g in flatten(v).unwrap() {
            match g.exact {
                Some(Exact::Body { body }) => total += body.volume(),
                _ => return None,
            }
        }
        Some(total)
    }

    #[test]
    fn a_sweep_along_a_quarter_circle_is_one_revolution() {
        let s = beam(
            "{start: [4, 0, 0], segments: [{arc: {through: [2.8284271247461903, 2.8284271247461903, 0], to: [0, 4, 0]}}]}",
        );
        let g = flatten(&s).unwrap();
        assert!(matches!(
            g[0].exact,
            Some(Exact::Body {
                body: Body::Revolution { .. }
            })
        ));
        let want = 0.01 * 4.0 * std::f64::consts::FRAC_PI_2;
        assert!((exact_volume(&s).unwrap() - want).abs() < 1e-12);
    }

    #[test]
    fn a_line_an_arc_and_a_line_need_no_cut_at_tangent_joints() {
        // 1 m line, a tangent quarter arc of radius 2 m, 1 m line: 5.141593 m of path.
        let s = beam(
            "{start: [0, 0, 0], segments: [{line: {to: [1, 0, 0]}}, {arc: {through: [2.414213562373095, 0.5857864376269049, 0], to: [3, 2, 0]}}, {line: {to: [3, 3, 0]}}]}",
        );
        let Some(Exact::Body {
            body: Body::Union { of },
        }) = &flatten(&s).unwrap()[0].exact
        else {
            panic!()
        };
        assert_eq!(of.len(), 3);
        let want = 0.01 * (2.0 + std::f64::consts::PI);
        assert!((exact_volume(&s).unwrap() - want).abs() < 1e-12);
        // The mesh agrees to the sag.
        let mesh = flatten(&s).unwrap()[0].solid().unwrap().volume();
        assert!((mesh - want).abs() < 1e-6);
    }

    #[test]
    fn a_sweep_in_a_vertical_plane_is_exact_too() {
        let s = beam("{start: [2, 0, 0], segments: [{arc: {through: [0, 0, 2], to: [-2, 0, 0]}}]}");
        let want = 0.01 * 2.0 * std::f64::consts::PI;
        assert!((exact_volume(&s).unwrap() - want).abs() < 1e-12);
    }

    #[test]
    fn a_kink_or_a_spline_has_no_exact_sweep_yet() {
        let kink = beam(
            "{start: [0, 0, 0], segments: [{line: {to: [2, 0, 0]}}, {line: {to: [2, 2, 0]}}]}",
        );
        assert!(exact_volume(&kink).is_none());
        let spline = beam(
            "{start: [0, 0, 0], segments: [{spline: {controls: [[1, 1, 0], [2, 1, 0]], to: [3, 0, 0]}}]}",
        );
        assert!(exact_volume(&spline).is_none());
    }

    #[test]
    fn a_profile_across_the_axis_has_no_exact_revolution() {
        // The beam is 2 m wide on an arc of radius 0.5 m: it reaches over the centre.
        let profile = crate::ops::apply(
            opo_model::Op::Rectangle,
            Plane::Profile,
            &[val("[-1, -0.05]"), val("[1, 0.05]")],
        )
        .unwrap();
        let s = sweep(
            &profile,
            &val(
                "{start: [0.5, 0, 0], segments: [{arc: {through: [0, 0.5, 0], to: [-0.5, 0, 0]}}]}",
            ),
            0.0,
            &Ends::default(),
        )
        .unwrap();
        assert!(exact_volume(&s).is_none());
    }

    const QUARTER_ARC: &str = "{start: [4, 0, 0], segments: [{arc: {through: [2.8284271247461903, 2.8284271247461903, 0], to: [0, 4, 0]}}]}";

    /// A 0.2 (radial) by 0.4 (tall) beam on `path`, with the cuts given.
    fn cut_beam(path: &str, start: EndCut, end: EndCut) -> Result<Value, Error> {
        let profile = crate::ops::apply(
            opo_model::Op::Rectangle,
            Plane::Profile,
            &[val("[-0.1, -0.2]"), val("[0.1, 0.2]")],
        )
        .unwrap();
        sweep(&profile, &val(path), 0.0, &Ends { start, end })
    }

    fn mesh_volume(v: &Value) -> f64 {
        flatten(v)
            .unwrap()
            .iter()
            .filter_map(|g| g.solid())
            .map(Solid::volume)
            .sum()
    }

    const QUARTER_VOLUME: f64 = 0.08 * 4.0 * std::f64::consts::FRAC_PI_2;

    #[test]
    fn a_radial_cut_of_an_arc_keeps_the_exact_volume() {
        // Proposal 0025 cases 1 to 3: square, vertical, and a plane through the radial line.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        for end in [
            EndCut::Square,
            EndCut::Vertical,
            EndCut::Plane([-s, 0.0, s]),
        ] {
            let b = cut_beam(QUARTER_ARC, EndCut::Square, end.clone()).unwrap();
            let v = exact_volume(&b).unwrap();
            assert!((v - QUARTER_VOLUME).abs() < 1e-9, "{end:?}: {v}");
            // The mesh follows; its end ring is moved onto the plane, so it is only near the exact solid.
            assert!((mesh_volume(&b) - QUARTER_VOLUME).abs() < 3e-4, "{end:?}");
        }
    }

    #[test]
    fn the_end_ring_of_a_cut_arc_lies_in_the_plane() {
        // Case 3: the top face meets the plane at x = 0.2, the bottom face at x = -0.2.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let b = cut_beam(QUARTER_ARC, EndCut::Square, EndCut::Plane([-s, 0.0, s])).unwrap();
        let g = flatten(&b).unwrap();
        let solid = g[0].solid().unwrap();
        // The last ring: the four corners of the rectangle.
        let ring = &solid.points[solid.points.len() - 4..];
        for p in ring {
            assert!((p[0] - p[2]).abs() < 1e-9, "{p:?} is off the plane x = z");
        }
        let ys: Vec<f64> = ring.iter().map(|p| p[1]).collect();
        assert!(ys.iter().any(|y| (y - 3.894868).abs() < 1e-6));
        assert!(ys.iter().any(|y| (y - 4.095119).abs() < 1e-6));
    }

    #[test]
    fn an_arch_on_a_level_springing_loses_a_sliver() {
        // Case 6: the arch from 30 to 90 degrees, 0.2 by 0.2 m, start cut horizontal (z = 2).
        let profile = crate::ops::apply(
            opo_model::Op::Rectangle,
            Plane::Profile,
            &[val("[-0.1, -0.1]"), val("[0.1, 0.1]")],
        )
        .unwrap();
        let path = "{start: [3.4641016151377544, 0, 2], segments: [{arc: {through: [2.0000000000000004, 0, 3.4641016151377544], to: [0, 0, 4]}}]}";
        let ends = |start| Ends {
            start,
            end: EndCut::Square,
        };
        let plain = sweep(&profile, &val(path), 0.0, &ends(EndCut::Square)).unwrap();
        let cut = sweep(&profile, &val(path), 0.0, &ends(EndCut::Horizontal)).unwrap();
        let (a, b) = (exact_volume(&plain).unwrap(), exact_volume(&cut).unwrap());
        assert!((a - 0.04 * 4.0 * std::f64::consts::FRAC_PI_3).abs() < 1e-9);
        assert!((b - 0.16754839741169).abs() < 1e-9, "{b}");
        assert!((b - a + 3.2107798e-6).abs() < 1e-11, "{}", b - a);
    }

    #[test]
    fn a_horizontal_cut_on_a_vertical_tangent_is_square() {
        // Case 8: the start tangent is vertical; the plane z = 0 is square to it.
        let path = "{start: [4, 0, 0], segments: [{arc: {through: [2.8284271247461903, 0, 2.8284271247461903], to: [0, 0, 4]}}]}";
        let b = cut_beam(path, EndCut::Horizontal, EndCut::Square).unwrap();
        assert!((exact_volume(&b).unwrap() - QUARTER_VOLUME).abs() < 1e-9);
        let err = cut_beam(path, EndCut::Vertical, EndCut::Square).unwrap_err();
        assert!(err.to_string().contains("vertical"), "{err}");
    }

    #[test]
    fn a_cut_along_the_tangent_is_refused() {
        // Case 4: the plane z = 0 holds the tangent at the end.
        let err = cut_beam(QUARTER_ARC, EndCut::Square, EndCut::Horizontal).unwrap_err();
        assert!(err.to_string().contains("horizontal"), "{err}");
        // Case 5: 85 degrees is refused, 80 accepted.
        let at = |deg: f64| EndCut::Plane([-deg.to_radians().cos(), 0.0, deg.to_radians().sin()]);
        let err = cut_beam(QUARTER_ARC, EndCut::Square, at(85.0)).unwrap_err();
        assert!(err.to_string().contains("80 degrees"), "{err}");
        let b = cut_beam(QUARTER_ARC, EndCut::Square, at(80.0)).unwrap();
        assert!((exact_volume(&b).unwrap() - QUARTER_VOLUME).abs() < 1e-9);
    }

    #[test]
    fn a_spline_end_is_refused_with_a_cut() {
        let path = "{start: [0, 0, 0], segments: [{line: {to: [2, 0, 0]}}, {spline: {controls: [[3, 1, 0], [3.5, 1.5, 0]], to: [4, 2, 0]}}]}";
        let err = cut_beam(path, EndCut::Square, EndCut::Plane([-1.0, 0.0, 1.0])).unwrap_err();
        assert!(err.to_string().contains("spline"), "{err}");
        // Without a cut the same path builds as before.
        cut_beam(path, EndCut::Square, EndCut::Square).unwrap();
    }

    #[test]
    fn a_line_into_an_arc_is_cut_at_its_free_ends() {
        // A line running into an arc (the same tangent): the cut at the start slides along the
        // line, the one at the end along the arc; a plane through the section's centre line
        // changes no volume of a symmetric section.
        let path = "{start: [0, 0, 0], segments: [{line: {to: [3, 0, 0]}}, {arc: {through: [4.414213562373095, 0.5857864376269049, 0], to: [5, 2, 0]}}]}";
        let plain = cut_beam(path, EndCut::Square, EndCut::Square).unwrap();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let cut = cut_beam(path, EndCut::Plane([-s, 0.0, -s]), EndCut::Vertical).unwrap();
        let (a, b) = (exact_volume(&plain).unwrap(), exact_volume(&cut).unwrap());
        assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    }

    /// A round section (radius 0.1) on `path`, with the cuts given.
    fn cut_round(path: &str, start: EndCut, end: EndCut) -> Result<Value, Error> {
        let profile = crate::ops::apply(
            opo_model::Op::Circle,
            Plane::Profile,
            &[val("[0, 0]"), val("0.1")],
        )
        .unwrap();
        sweep(&profile, &val(path), 0.0, &Ends { start, end })
    }

    #[test]
    fn a_round_section_takes_an_end_cut_on_an_arc_exactly() {
        // A plane through the radial line changes the volume of a round section by nothing.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let want = std::f64::consts::PI * 0.01 * 4.0 * std::f64::consts::FRAC_PI_2;
        let b = cut_round(QUARTER_ARC, EndCut::Square, EndCut::Plane([-s, 0.0, s])).unwrap();
        let v = exact_volume(&b).unwrap();
        assert!((v - want).abs() < 1e-9, "{v} vs {want}");
        // A plane that is not through the radial line changes it, and the change is exact:
        // the arch of case 6 with a round section, cut level at its springing.
        let path = "{start: [3.4641016151377544, 0, 2], segments: [{arc: {through: [2.0000000000000004, 0, 3.4641016151377544], to: [0, 0, 4]}}]}";
        let plain = cut_round(path, EndCut::Square, EndCut::Square).unwrap();
        let cut = cut_round(path, EndCut::Horizontal, EndCut::Square).unwrap();
        let (a, c) = (exact_volume(&plain).unwrap(), exact_volume(&cut).unwrap());
        assert!((a - std::f64::consts::PI * 0.01 * 4.0 * std::f64::consts::FRAC_PI_3).abs() < 1e-9);
        assert!(c < a && a - c < 1e-5, "{a} vs {c}");
    }

    #[test]
    fn a_round_section_with_a_cut_on_a_straight_end_is_still_refused() {
        let path = "{start: [0, 0, 0], segments: [{line: {to: [3, 0, 0]}}]}";
        let err = cut_round(path, EndCut::Square, EndCut::Plane([1.0, 0.0, 1.0])).unwrap_err();
        assert!(err.to_string().contains("straight"), "{err}");
    }
}
