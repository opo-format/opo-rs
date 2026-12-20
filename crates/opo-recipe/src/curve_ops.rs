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
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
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
pub(crate) fn sweep(profile: &Value, path: &Value, roll: f64) -> Result<Value, Error> {
    let curve = read("sweep: path", path, false)?;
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
        let body = exact_profile.and_then(|p| exact_sweep(&curve, &p, roll));
        out.push(
            Geometry::new(Shape::Solid(Solid::new(points, faces)))
                .with_exact(body.map(|body| Exact::Body { body })),
        );
    }
    Ok(list_value(out))
}

/// The exact solid of a sweep along lines and arcs (proposal 0015 §1): a line piece is the
/// profile extruded along it, an arc piece the profile revolved about the axis through the
/// arc's centre. Where two pieces meet the tangents must agree (a joint with a kink is cut by
/// the bisecting plane, which has no exact form yet), else `None`; so too for a spline, a
/// closed curve, or a profile that straddles the axis of an arc.
fn exact_sweep(curve: &Curve, profile: &Profile, roll: f64) -> Option<Body> {
    if curve.closed || curve.pieces.is_empty() {
        return None;
    }
    let (cr, sr) = (roll.to_radians().cos(), roll.to_radians().sin());
    let mut bodies: Vec<Body> = Vec::new();
    // The frame carried along: tangent, u (left) and v (up), at the start of the next piece.
    let mut carried: Option<(V3, V3, V3)> = None;
    for piece in &curve.pieces {
        let (start, t0) = match piece {
            Piece::Line { a, b } => (*a, unit(sub(*b, *a))),
            Piece::Arc(a) => (a.at_angle(0.0), unit(a.e2)),
            Piece::Spline(_) => return None,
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
                    return None;
                }
                (t, u, v)
            }
        };
        let place = |p: V3| add(start, add(scale(u, p[0]), scale(v, p[1])));
        match piece {
            Piece::Line { a, b } => {
                bodies.push(profile.pulled(&place, sub(*b, *a)));
                carried = Some((t, u, v));
            }
            Piece::Arc(a) => {
                let axis = unit(cross(a.e1, a.e2));
                bodies.push(profile.revolved(&place, a.c, axis, a.sweep.to_degrees(), 0.0)?);
                let (s, c) = a.sweep.sin_cos();
                carried = Some((
                    rotate(t, axis, s, c),
                    rotate(u, axis, s, c),
                    rotate(v, axis, s, c),
                ));
            }
            Piece::Spline(_) => return None,
        }
    }
    Some(if bodies.len() == 1 {
        bodies.remove(0)
    } else {
        Body::Union { of: bodies }
    })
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
        match g.exact {
            Some(Exact::Profile {
                plane,
                profile: Profile::Area { outer, holes },
            }) => out.push((plane, outer, holes)),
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
        let s = sweep(&profile, &path, 0.0).unwrap();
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
        let s = sweep(&profile, &path, 0.0).unwrap();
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
        sweep(&profile, &val(path), 0.0).unwrap()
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
        )
        .unwrap();
        assert!(exact_volume(&s).is_none());
    }
}
