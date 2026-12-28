//! Openings in a wall along an arc (proposal 0013 §4).
//!
//! A door, window or opening is straight. In a curved wall its width is a *chord*: two points
//! on the path, one each side of the position, at equal path lengths from it, whose straight
//! distance is the opening's width. The hosted object's frame sits at the middle of the chord
//! with x along it; its void has parallel sides and is extended along y until it passes right
//! through the wall. This module finds the chord ([`chord`]), moves the host's offsets onto the
//! chord plane ([`on_chord_plane`]), extends a void ([`extend_along_y`]) and cuts openings out
//! of the layers of a wall along one arc with true arcs and lines ([`arc_layer`]).

use std::f64::consts::TAU;

use opo_feel::curve::{Curve, Piece};
use serde_json::{Map, Value as Json};

use crate::Error;
use crate::exact::{Body, Loop, NurbsCurve, Profile};

/// An opening's chord in a curved wall, in plan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chord {
    /// Position on the path (length from its start) the opening was placed at.
    pub at: f64,
    /// The straight width of the opening.
    pub width: f64,
    /// The chord's end nearer the start of the path.
    pub start: [f64; 2],
    /// The chord's end nearer the end of the path.
    pub end: [f64; 2],
    /// The middle of the chord: the origin of the hosted object's frame.
    pub middle: [f64; 2],
    /// Unit vector along the chord, from `start` to `end`: the object's x axis (y is to its
    /// left).
    pub direction: [f64; 2],
    /// How far the path is from the chord plane at the middle of the chord, to the left of
    /// the chord positive (the sagitta, with a sign).
    pub sagitta: f64,
}

fn d2(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// How far along `curve` either side of `at` the ends of an opening `width` wide lie (the `u`
/// of [`chord`]): the opening spans the path from `at − u` to `at + u`. Refused where the ends
/// would lie off the path, or `width` is more than the arc allows.
pub fn half_span(curve: &Curve, at: f64, width: f64) -> Result<f64, Error> {
    if width.is_nan() || width <= 0.0 {
        return Err(Error::Op("an opening needs a width above zero".into()));
    }
    let total = curve.length();
    if at < 0.0 || at > total + 1e-9 {
        return Err(Error::Op(format!(
            "an opening at {at} m is off its wall, which is {total} m long"
        )));
    }
    let umax = at.min(total - at).max(0.0);
    let f = |u: f64| d2(curve.point_at(at - u), curve.point_at(at + u));
    let refused = || {
        Error::Op(format!(
            "an opening {width} m wide at {at} m does not fit on its wall: its ends would lie off the path, or it is wider than the chord of the arc allows"
        ))
    };
    // The first u (scanning outwards) where the chord reaches the width, then bisection.
    const STEPS: usize = 2000;
    let mut hi = None;
    for i in 1..=STEPS {
        let u = umax * i as f64 / STEPS as f64;
        if f(u) >= width {
            hi = Some(u);
            break;
        }
    }
    let mut hi = hi.ok_or_else(refused)?;
    let mut lo = hi - umax / STEPS as f64;
    for _ in 0..80 {
        let m = (lo + hi) / 2.0;
        if f(m) >= width {
            hi = m;
        } else {
            lo = m;
        }
    }
    let u = (lo + hi) / 2.0;
    Ok(u)
}

/// The chord of an opening `width` wide placed at distance `at` along `curve` (proposal 0013
/// §4): the points at `at − u` and `at + u` whose straight distance is `width`. Refused where
/// the ends would lie off the path, or `width` is more than the arc allows.
pub fn chord(curve: &Curve, at: f64, width: f64) -> Result<Chord, Error> {
    let u = half_span(curve, at, width)?;
    let (a, b) = (curve.point_at(at - u), curve.point_at(at + u));
    let len = d2(a, b);
    let dir = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let p = curve.point_at(at);
    let sagitta = (p[0] - mid[0]) * -dir[1] + (p[1] - mid[1]) * dir[0];
    Ok(Chord {
        at,
        width,
        start: [a[0], a[1]],
        end: [b[0], b[1]],
        middle: mid,
        direction: dir,
        sagitta,
    })
}

/// The radius of the wall's location line at distance `at` along `curve`, with a sign
/// (proposal 0073): positive when the line bends towards the object's front (the left of the
/// direction of travel, so the centre of the arc is on the front side), negative when it bends
/// away. `None` where the wall is straight there, or on a piece that is not a circular arc.
pub fn radius_at(curve: &Curve, at: f64) -> Option<f64> {
    let mut start = 0.0;
    let last = curve.pieces.len().checked_sub(1)?;
    for (i, piece) in curve.pieces.iter().enumerate() {
        let len = piece.length();
        if at <= start + len || i == last {
            return match piece {
                Piece::Arc(a) => {
                    // `e2` is a quarter turn from `e1` in the direction of travel: the turn is
                    // to the left (centre on the left) when e1 x e2 points up.
                    let turn = a.e1[0] * a.e2[1] - a.e1[1] * a.e2[0];
                    Some(if turn >= 0.0 { a.r } else { -a.r })
                }
                _ => None,
            };
        }
        start += len;
    }
    None
}

/// The host's values with the curvature of the wall at distance `at` (proposal 0073):
/// `radius` of the location line, `face_front_radius` and `face_back_radius` of the finished
/// faces, all with the sign of [`radius_at`], and `null` where the wall is straight. `curve`
/// is the wall's curve, `None` for a wall of straight legs only.
pub fn with_curvature(
    host: &Map<String, Json>,
    curve: Option<&Curve>,
    at: f64,
) -> Map<String, Json> {
    let mut out = host.clone();
    let radius = curve.and_then(|c| radius_at(c, at));
    let g = |k: &str| host.get(k).and_then(Json::as_f64).unwrap_or(0.0);
    let value = |r: Option<f64>| r.map_or(Json::Null, Json::from);
    out.insert("radius".into(), value(radius));
    out.insert(
        "face_front_radius".into(),
        value(radius.map(|r| r - g("face_front"))),
    );
    out.insert(
        "face_back_radius".into(),
        value(radius.map(|r| r + g("face_back"))),
    );
    out
}

/// The host's values with every offset measured from the chord plane at the middle of the
/// chord instead of from the path (proposal 0013 §4, point 5): `face_front`, `core_front`,
/// `y_max` and `y_min` move by the signed sagitta, `face_back` and `core_back` the other way.
/// `thickness` and the layers are unchanged.
pub fn on_chord_plane(host: &Map<String, Json>, chord: &Chord) -> Map<String, Json> {
    let mut out = host.clone();
    let s = chord.sagitta;
    for (key, sign) in [
        ("face_front", 1.0),
        ("core_front", 1.0),
        ("y_max", 1.0),
        ("y_min", 1.0),
        ("face_back", -1.0),
        ("core_back", -1.0),
    ] {
        if let Some(v) = host.get(key).and_then(Json::as_f64) {
            out.insert(key.into(), Json::from(v + sign * s));
        }
    }
    out
}

/// A void made longer along y by `ext` at both ends, so it passes right through the wall
/// (proposal 0013 §4, point 4). An extrusion along y has its profile moved back and is pulled
/// further; bodies extruded another way are left as they are.
pub fn extend_along_y(body: &Body, ext: f64) -> Body {
    match body {
        Body::Extrusion {
            outer,
            holes,
            direction,
        } if direction[0].abs() < 1e-12 && direction[2].abs() < 1e-12 && direction[1] != 0.0 => {
            let sign = direction[1].signum();
            let shift = |p: [f64; 3]| [p[0], p[1] - sign * ext, p[2]];
            Body::Extrusion {
                outer: outer.mapped(&shift),
                holes: holes.iter().map(|h| h.mapped(&shift)).collect(),
                direction: [0.0, direction[1] + 2.0 * sign * ext, 0.0],
            }
        }
        Body::Union { of } => Body::Union {
            of: of.iter().map(|b| extend_along_y(b, ext)).collect(),
        },
        Body::Difference { from, minus } => Body::Difference {
            from: Box::new(extend_along_y(from, ext)),
            minus: minus.iter().map(|b| extend_along_y(b, ext)).collect(),
        },
        other => other.clone(),
    }
}

/// Where a point lies on a curve: the length along it of the nearest point, and the signed
/// distance to the path, positive to its left (proposal 0013 §3).
pub fn locate(curve: &Curve, p: [f64; 2]) -> (f64, f64) {
    let total = curve.length();
    let dist2 = |s: f64| {
        let q = curve.point_at(s);
        (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)
    };
    const N: usize = 4000;
    let mut best = (0.0, f64::INFINITY);
    for i in 0..=N {
        let s = total * i as f64 / N as f64;
        let d = dist2(s);
        if d < best.1 {
            best = (s, d);
        }
    }
    // Golden-section refinement around the best sample.
    let step = total / N as f64;
    let (mut a, mut b) = ((best.0 - step).max(0.0), (best.0 + step).min(total));
    let g = (5f64.sqrt() - 1.0) / 2.0;
    for _ in 0..80 {
        let (c, d) = (b - g * (b - a), a + g * (b - a));
        if dist2(c) < dist2(d) {
            b = d;
        } else {
            a = c;
        }
    }
    let s = (a + b) / 2.0;
    let q = curve.point_at(s);
    let t = curve.tangent_at(s);
    let signed = (p[0] - q[0]) * -t[1] + (p[1] - q[1]) * t[0];
    (s, signed)
}

/// A boundary of a piece of a layer: the start or end of the arc (a radial line), or the
/// parallel side of an opening (a line square to the chord).
#[derive(Clone, Copy)]
enum Edge {
    Start,
    End,
    /// The line at distance `x` along the chord direction from the chord's middle.
    Cut {
        chord: Chord,
        x: f64,
    },
}

/// The region of a wall layer between the offsets `left` and `right` (to the left of the
/// direction of travel; as for `band`) of a path of one arc, with the openings cut out (each
/// given as a chord and the range `[x0, x1]` its void covers along the chord, measured from
/// the middle). Bounded by true arcs and lines. The openings must lie on the arc and not
/// overlap, and the layer must reach the openings' lines (a layer whose inner radius has
/// collapsed on the centre of a tight arc cannot hold one).
pub fn arc_layer(
    curve: &Curve,
    left: f64,
    right: f64,
    openings: &[(Chord, f64, f64)],
) -> Result<Profile, Error> {
    let [Piece::Arc(arc)] = curve.pieces.as_slice() else {
        return Err(Error::Op(
            "openings are supported in a wall along one arc so far (a chain of lines and arcs, a circle: a later slice of proposal 0013)".into(),
        ));
    };
    let ccw = arc.normal()[2] > 0.0;
    let sgn = if ccw { 1.0 } else { -1.0 };
    let radius = |d: f64| (if ccw { arc.r - d } else { arc.r + d }).max(0.0);
    let (ra, rb) = (radius(left), radius(right));
    let (r1, r2) = (ra.min(rb), ra.max(rb));
    if r2 < 1e-9 {
        return Ok(Profile::Union { of: Vec::new() });
    }
    let (alpha, sweep) = arc.plan_angles();
    let span = sweep.abs();
    let c = [arc.c[0], arc.c[1]];
    // Angle about the centre of the point at angle `theta`, as a turn from the start along
    // the arc's direction, in [0, 2π).
    let turn = |theta: f64| (sgn * (theta - alpha)).rem_euclid(TAU);
    let mut order: Vec<(Edge, Edge)> = Vec::new();
    let mut sorted: Vec<&(Chord, f64, f64)> = openings.iter().collect();
    sorted.sort_by(|a, b| a.0.at.total_cmp(&b.0.at));
    let mut from = Edge::Start;
    for (ch, x0, x1) in sorted {
        order.push((from, Edge::Cut { chord: *ch, x: *x0 }));
        from = Edge::Cut { chord: *ch, x: *x1 };
    }
    order.push((from, Edge::End));
    // The turn (from the start) and the point of an edge on the circle of radius `r`.
    let on = |e: Edge, r: f64| -> Result<(f64, [f64; 2]), Error> {
        match e {
            Edge::Start => Ok((0.0, [c[0] + r * alpha.cos(), c[1] + r * alpha.sin()])),
            Edge::End => {
                let th = alpha + sweep;
                Ok((span, [c[0] + r * th.cos(), c[1] + r * th.sin()]))
            }
            Edge::Cut { chord, x } => {
                let d = chord.direction;
                let phi = d[1].atan2(d[0]);
                let off = (c[0] - chord.middle[0]) * d[0] + (c[1] - chord.middle[1]) * d[1];
                let k = (x - off) / r;
                if r < 1e-9 || k.abs() > 1.0 {
                    return Err(Error::Op(
                        "an opening reaches past a layer of a tight arc (the layer has no radius there)".into(),
                    ));
                }
                let w = k.acos();
                // Of the two points on the line, the one on the opening's side of the arc.
                let at = curve.point_at(chord.at);
                let th_at = (at[1] - c[1]).atan2(at[0] - c[0]);
                let pick = [phi + w, phi - w]
                    .into_iter()
                    .min_by(|a, b| {
                        let da = (a - th_at + std::f64::consts::PI).rem_euclid(TAU)
                            - std::f64::consts::PI;
                        let db = (b - th_at + std::f64::consts::PI).rem_euclid(TAU)
                            - std::f64::consts::PI;
                        da.abs().total_cmp(&db.abs())
                    })
                    .expect("two angles");
                let t = turn(pick);
                if t > span + 1e-9 {
                    return Err(Error::Op(
                        "an opening reaches past the end of its wall's arc".into(),
                    ));
                }
                Ok((t.min(span), [c[0] + r * pick.cos(), c[1] + r * pick.sin()]))
            }
        }
    };
    let mut pieces = Vec::new();
    let mut last_end = -1.0;
    for (s, e) in order {
        let (s1, ps1) = on(s, r1)?;
        let (s2, ps2) = on(s, r2)?;
        let (e1, pe1) = on(e, r1)?;
        let (e2, pe2) = on(e, r2)?;
        if e2 - s2 < -1e-9 || e1 - s1 < -1e-9 {
            return Err(Error::Op("two openings overlap".into()));
        }
        if e2 - s2 <= 1e-12 && e1 - s1 <= 1e-12 {
            continue;
        }
        if s2.min(s1) < last_end - 1e-9 {
            return Err(Error::Op("two openings overlap".into()));
        }
        last_end = e2.max(e1);
        let arc_at = |r: f64, from: f64, to: f64| {
            NurbsCurve::arc(c, r, alpha + sgn * from, sgn * (to - from), 0.0)
        };
        let z = |p: [f64; 2]| [p[0], p[1], 0.0];
        let mut curves = Vec::new();
        if r1 > 1e-9 {
            curves.push(arc_at(r1, s1, e1));
        }
        curves.push(NurbsCurve::line(z(pe1), z(pe2)));
        curves.push(arc_at(r2, e2, s2));
        curves.push(NurbsCurve::line(z(ps2), z(ps1)));
        curves.retain(|k| k.knots.last().copied().unwrap_or(0.0) > 1e-12);
        let mut lp = Loop(curves);
        if lp.vector_area()[2] < 0.0 {
            lp = lp.reversed();
        }
        pieces.push(Profile::Area {
            outer: lp,
            holes: Vec::new(),
        });
    }
    Ok(match pieces.len() {
        1 => pieces.pop().expect("one"),
        _ => Profile::Union { of: pieces },
    })
}

/// The strip an opening takes out of a wall along an arc in plan: between the chord's two
/// parallel sides (`x0` to `x1` from its middle), `reach` metres (and the sagitta) each side of
/// the chord line across the wall, so it goes right through.
pub fn opening_strip(chord: &Chord, x0: f64, x1: f64, reach: f64) -> geo::MultiPolygon<f64> {
    let (d, n) = (chord.direction, [-chord.direction[1], chord.direction[0]]);
    let at = |x: f64, y: f64| geo::Coord {
        x: chord.middle[0] + d[0] * x + n[0] * y,
        y: chord.middle[1] + d[1] * x + n[1] * y,
    };
    let r = reach + chord.sagitta.abs();
    geo::MultiPolygon(vec![geo::Polygon::new(
        geo::LineString::new(vec![
            at(x0, -r),
            at(x1, -r),
            at(x1, r),
            at(x0, r),
            at(x0, -r),
        ]),
        Vec::new(),
    )])
}

/// A trim board (a casing, a sill board) of an opening in a wall along an arc, scribed to the
/// wall like a joiner does (proposal 0013 §4): its flat face stays flat, its back is carried on
/// towards the wall where the wall's face curves away from the chord plane, and the board is
/// cut by the wall's face where that stands in it. `board` is in world coordinates; the wall
/// is the ring between the radii `r1` and `r2` about `centre`. `None` if the board is not
/// beside the wall, or the wall would cut more than 80 % of it (it would nearly vanish: the
/// caller keeps it flat).
pub fn scribe(
    board: &Body,
    chord: &Chord,
    centre: [f64; 2],
    (r1, r2): (f64, f64),
    (z0, z1): (f64, f64),
) -> Option<Body> {
    let (d, n) = (chord.direction, [-chord.direction[1], chord.direction[0]]);
    // The board in the chord's frame (x along the chord, y across), for its true extent.
    let local = board.transformed(&[
        [
            d[0],
            d[1],
            0.0,
            -(chord.middle[0] * d[0] + chord.middle[1] * d[1]),
        ],
        [
            n[0],
            n[1],
            0.0,
            -(chord.middle[0] * n[0] + chord.middle[1] * n[1]),
        ],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    let (lo, hi) = bounds(&local)?;
    let (yl, yh) = (lo[1], hi[1]);
    let xmax = lo[0].abs().max(hi[0].abs());
    let t = yh - yl;
    if t < 1e-6 || r1 < 1e-6 {
        return None;
    }
    // The back faces the wall's middle line (at the sagitta from the chord).
    let toward = if (yl + yh) / 2.0 > chord.sagitta {
        -1.0
    } else {
        1.0
    };
    let front = if toward < 0.0 { yh } else { yl };
    // Where the wall's face stands against the board (a convex face rises towards it, to its
    // highest point between the board's ends; a concave one rises at the ends): the board's
    // front must stand clear of it by the board's thickness, or the board sinks into the wall
    // there and the ring cuts it away (a head of arched casing on the face that bulges).
    let out = -toward;
    let lift = {
        let c = (
            (centre[0] - chord.middle[0]) * d[0] + (centre[1] - chord.middle[1]) * d[1],
            (centre[0] - chord.middle[0]) * n[0] + (centre[1] - chord.middle[1]) * n[1],
        );
        let (xm, ym) = ((lo[0] + hi[0]) / 2.0, (yl + yh) / 2.0);
        let rb = if (xm - c.0).hypot(ym - c.1) > (r1 + r2) / 2.0 {
            r2
        } else {
            r1
        };
        let side = if ym >= c.1 { 1.0 } else { -1.0 };
        let highest = (0..=32)
            .map(|i| {
                let x = lo[0] + (hi[0] - lo[0]) * f64::from(i) / 32.0;
                let face = c.1 + side * (rb * rb - (x - c.0) * (x - c.0)).max(0.0).sqrt();
                out * face
            })
            .fold(f64::NEG_INFINITY, f64::max);
        (highest + t - out * front).max(0.0)
    };
    let shifted = board.transformed(&[
        [1.0, 0.0, 0.0, out * lift * n[0]],
        [0.0, 1.0, 0.0, out * lift * n[1]],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    let front = front + out * lift;
    // How far the wall's face falls away from the chord plane at the board's far end.
    let ext = (xmax * xmax / (2.0 * r1.min(r2))).min(0.4 * (r2 - r1)) + 0.01;
    let k = (t + ext + lift) / t;
    // y' = front + k (y - front), in world coordinates.
    let g = k - 1.0;
    let off = rel_dot(chord, n) + front;
    let m = [
        [1.0 + g * n[0] * n[0], g * n[0] * n[1], 0.0, -g * n[0] * off],
        [g * n[1] * n[0], 1.0 + g * n[1] * n[1], 0.0, -g * n[1] * off],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let stretched = shifted.transformed(&m);
    let ring = Body::Revolution {
        outer: Loop::polygon(&[
            [centre[0] + r1, centre[1], z0],
            [centre[0] + r2, centre[1], z0],
            [centre[0] + r2, centre[1], z1],
            [centre[0] + r1, centre[1], z1],
        ]),
        holes: Vec::new(),
        center: [centre[0], centre[1], 0.0],
        axis: [0.0, 0.0, 1.0],
        angle: 360.0,
        rise: 0.0,
    };
    // A board that is itself a difference (an arched or round head cut from a swept board) is
    // cut by the ring without measuring it: the volume of a difference with a curved cutter
    // took minutes on the pavilion (opo-rs#384), so the guard below (a casing that lies wholly
    // inside the wall is left alone) is not applied to it (opo-rs#385, #417).
    let is_difference = matches!(stretched, Body::Difference { .. });
    let result = Body::Difference {
        from: Box::new(stretched),
        minus: vec![ring],
    };
    if is_difference {
        return Some(result);
    }
    (result.volume() > 0.2 * board.volume()).then_some(result)
}

/// The plan polygon of a straight-edged board standing on the plan (an extrusion along z), its
/// bottom and its height.
fn plan_board(body: &Body) -> Option<(geo::Polygon<f64>, f64, f64)> {
    let Body::Extrusion {
        outer,
        holes,
        direction,
    } = body
    else {
        return None;
    };
    if !holes.is_empty() || direction[0].abs() > 1e-9 || direction[1].abs() > 1e-9 {
        return None;
    }
    let mut ring = Vec::new();
    let z = outer.0.first()?.points.first()?[2];
    for c in &outer.0 {
        if c.degree != 1 || c.points.iter().any(|p| (p[2] - z).abs() > 1e-9) {
            return None;
        }
        ring.push(geo::Coord {
            x: c.points[0][0],
            y: c.points[0][1],
        });
    }
    (ring.len() >= 3).then(|| {
        (
            geo::Polygon::new(geo::LineString::new(ring), Vec::new()),
            z,
            direction[2],
        )
    })
}

/// A sill board of an opening in a wall along an arc, scribed to the wall where it lies outside
/// the notches the opening cuts for it (proposal 0013 §4). The part inside a notch stays whole
/// (the wall is not there); the rest, which stands in the wall where its face curves towards
/// the board, is cut by the wall's ring. Together they are one board: a union of two solids
/// with the same material, which the IFC writes as one part. `None` if the board is not a
/// straight-edged board on the plan, or no notch holds it, or nothing is cut.
pub fn scribe_to_notches(
    board: &Body,
    voids: &Body,
    centre: [f64; 2],
    (r1, r2): (f64, f64),
) -> Option<Body> {
    use crate::joins::difference_exact;
    let (poly, z, dz) = plan_board(board)?;
    let (lo, hi) = (z.min(z + dz), z.max(z + dz));
    let mut notches = Vec::new();
    fn flat<'a>(b: &'a Body, out: &mut Vec<&'a Body>) {
        match b {
            Body::Union { of } => of.iter().for_each(|x| flat(x, out)),
            other => out.push(other),
        }
    }
    let mut members = Vec::new();
    flat(voids, &mut members);
    for m in members {
        if let Some((q, qz, qdz)) = plan_board(m) {
            let (a, b) = (qz.min(qz + qdz), qz.max(qz + qdz));
            if a < hi - 1e-6 && b > lo + 1e-6 {
                notches.push(q);
            }
        }
    }
    if notches.is_empty() {
        return None;
    }
    let mine = geo::MultiPolygon(vec![poly]);
    let cut = geo::MultiPolygon(notches);
    let outside = difference_exact(&mine, &cut);
    let inside = difference_exact(&mine, &outside);
    let keep = |m: &geo::MultiPolygon<f64>| -> geo::MultiPolygon<f64> {
        use geo::Area;
        geo::MultiPolygon(
            m.0.iter()
                .filter(|p| p.unsigned_area() > 1e-8)
                .cloned()
                .collect(),
        )
    };
    let (inside, outside) = (keep(&inside), keep(&outside));
    if outside.0.is_empty() {
        return None;
    }
    let at = |p: [f64; 3]| [p[0], p[1], z + p[2]];
    let solid = |m: &geo::MultiPolygon<f64>| Profile::polygons(m).pulled(&at, [0.0, 0.0, dz]);
    let ring = Body::Revolution {
        outer: Loop::polygon(&[
            [centre[0] + r1, centre[1], lo - 0.01],
            [centre[0] + r2, centre[1], lo - 0.01],
            [centre[0] + r2, centre[1], hi + 0.01],
            [centre[0] + r1, centre[1], hi + 0.01],
        ]),
        holes: Vec::new(),
        center: [centre[0], centre[1], 0.0],
        axis: [0.0, 0.0, 1.0],
        angle: 360.0,
        rise: 0.0,
    };
    let mut of = Vec::new();
    if !inside.0.is_empty() {
        of.push(solid(&inside));
    }
    of.push(Body::Difference {
        from: Box::new(solid(&outside)),
        minus: vec![ring],
    });
    let result = Body::Union { of };
    // The cut may take little; it must not take all of the part outside.
    (result.volume() > 0.0).then_some(result)
}

/// The dot product of the chord's middle with a unit vector `n`.
fn rel_dot(chord: &Chord, n: [f64; 2]) -> f64 {
    chord.middle[0] * n[0] + chord.middle[1] * n[1]
}

/// A layer of a wall whose path is a chain of lines and arcs (proposal 0026), with openings
/// cut out: the layer's exact profile less one strip for each opening, the strip between the
/// chord's two parallel sides, `reach` metres each side of the chord's middle across the wall,
/// so it goes right through.
pub fn strip_layer(layer: Profile, openings: &[(Chord, f64, f64)], reach: f64) -> Profile {
    let strips: Vec<Profile> = openings
        .iter()
        .map(|(ch, x0, x1)| {
            let (d, n) = (ch.direction, [-ch.direction[1], ch.direction[0]]);
            let at = |x: f64, y: f64| geo::Coord {
                x: ch.middle[0] + d[0] * x + n[0] * y,
                y: ch.middle[1] + d[1] * x + n[1] * y,
            };
            let r = reach + ch.sagitta.abs();
            Profile::polygons(&geo::MultiPolygon(vec![geo::Polygon::new(
                geo::LineString::new(vec![
                    at(*x0, -r),
                    at(*x1, -r),
                    at(*x1, r),
                    at(*x0, r),
                    at(*x0, -r),
                ]),
                Vec::new(),
            )]))
        })
        .collect();
    Profile::Difference {
        from: Box::new(layer),
        minus: strips,
    }
}

/// A layer of a joined wall along arcs (given as the polygons of its joined shape, arcs
/// tessellated finely) with openings cut out: each opening is the strip between the chord's
/// two parallel sides, `reach` metres each side of the chord's middle across the wall, so it
/// goes right through. The faces are polygons (sag 10 µm) rather than true arcs, because the
/// wall's joins have already trimmed them.
pub fn polygon_layer(
    layer: &geo::MultiPolygon<f64>,
    openings: &[(Chord, f64, f64)],
    reach: f64,
) -> Profile {
    use geo::BooleanOps;
    let mut shape = layer.clone();
    for (ch, x0, x1) in openings {
        let (d, n) = (ch.direction, [-ch.direction[1], ch.direction[0]]);
        let at = |x: f64, y: f64| geo::Coord {
            x: ch.middle[0] + d[0] * x + n[0] * y,
            y: ch.middle[1] + d[1] * x + n[1] * y,
        };
        let r = reach + ch.sagitta.abs();
        let strip = geo::Polygon::new(
            geo::LineString::new(vec![
                at(*x0, -r),
                at(*x1, -r),
                at(*x1, r),
                at(*x0, r),
                at(*x0, -r),
            ]),
            Vec::new(),
        );
        shape = shape.difference(&geo::MultiPolygon(vec![strip]));
    }
    if shape.0.is_empty() {
        Profile::Union { of: Vec::new() }
    } else {
        Profile::polygons(&shape)
    }
}

/// The box round a body's control points: its lowest and highest corners. The control points
/// of a NURBS curve lie outside it only for a curved profile, which an opening rarely has.
pub fn bounds(body: &Body) -> Option<([f64; 3], [f64; 3])> {
    fn walk(b: &Body, lo: &mut [f64; 3], hi: &mut [f64; 3], any: &mut bool) {
        match b {
            Body::Extrusion {
                outer,
                holes,
                direction,
            } => {
                for l in std::iter::once(outer).chain(holes) {
                    for c in &l.0 {
                        for p in &c.points {
                            for q in [
                                *p,
                                [
                                    p[0] + direction[0],
                                    p[1] + direction[1],
                                    p[2] + direction[2],
                                ],
                            ] {
                                *any = true;
                                for k in 0..3 {
                                    lo[k] = lo[k].min(q[k]);
                                    hi[k] = hi[k].max(q[k]);
                                }
                            }
                        }
                    }
                }
            }
            Body::Revolution {
                outer,
                holes,
                center,
                axis,
                angle,
                rise,
            } => {
                // The control points turned in steps of at most 15 degrees.
                let steps = ((angle.abs() / 15.0).ceil() as usize).max(1);
                for l in std::iter::once(outer).chain(holes) {
                    for p in l.0.iter().flat_map(|c| &c.points) {
                        for s in 0..=steps {
                            let f = s as f64 / steps as f64;
                            let (sn, cs) = (angle * f).to_radians().sin_cos();
                            let d = [p[0] - center[0], p[1] - center[1], p[2] - center[2]];
                            let k = axis;
                            let kd = k[0] * d[0] + k[1] * d[1] + k[2] * d[2];
                            let kx = [
                                k[1] * d[2] - k[2] * d[1],
                                k[2] * d[0] - k[0] * d[2],
                                k[0] * d[1] - k[1] * d[0],
                            ];
                            *any = true;
                            for i in 0..3 {
                                let q = center[i]
                                    + d[i] * cs
                                    + kx[i] * sn
                                    + k[i] * kd * (1.0 - cs)
                                    + k[i] * rise * f;
                                lo[i] = lo[i].min(q);
                                hi[i] = hi[i].max(q);
                            }
                        }
                    }
                }
            }
            // The control points of a face bound it.
            Body::Face { outer, holes } => {
                for p in std::iter::once(outer)
                    .chain(holes)
                    .flat_map(|l| l.0.iter().flat_map(|c| &c.points))
                {
                    *any = true;
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
            }
            // The corners of a loft body bound it (its faces are ruled between them).
            Body::Loft { sections } => {
                for q in sections.iter().flatten() {
                    *any = true;
                    for k in 0..3 {
                        lo[k] = lo[k].min(q[k]);
                        hi[k] = hi[k].max(q[k]);
                    }
                }
            }
            // The arcs of a spiral step, sampled every degree, bound it.
            Body::SpiralStep {
                center,
                inner,
                outer,
                start,
                angle,
                top,
                bottom,
            } => {
                let n = angle.abs().ceil().max(1.0) as usize;
                for i in 0..=n {
                    let a = (start + angle * i as f64 / n as f64).to_radians();
                    for r in [inner, outer] {
                        for z in [*top, bottom[0].min(bottom[1])] {
                            let q = [center[0] + r * a.cos(), center[1] + r * a.sin(), z];
                            *any = true;
                            for k in 0..3 {
                                lo[k] = lo[k].min(q[k]);
                                hi[k] = hi[k].max(q[k]);
                            }
                        }
                    }
                }
            }
            // The corners of a polyhedron bound it.
            Body::Polyhedron { faces } => {
                for q in faces.iter().flatten() {
                    *any = true;
                    for k in 0..3 {
                        lo[k] = lo[k].min(q[k]);
                        hi[k] = hi[k].max(q[k]);
                    }
                }
            }
            Body::FlatSolid { faces } => {
                for q in faces.iter().flat_map(|f| f.outer.iter()) {
                    *any = true;
                    for k in 0..3 {
                        lo[k] = lo[k].min(q[k]);
                        hi[k] = hi[k].max(q[k]);
                    }
                }
            }
            Body::Union { of } => of.iter().for_each(|x| walk(x, lo, hi, any)),
            Body::Difference { from, .. } => walk(from, lo, hi, any),
        }
    }
    let (mut lo, mut hi, mut any) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], false);
    walk(body, &mut lo, &mut hi, &mut any);
    any.then_some((lo, hi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opo_feel::{Scope, eval_str};

    #[test]
    fn the_host_gives_a_signed_radius_and_null_on_a_straight_wall() {
        // `quarter(r, true)` turns left (ccw): the centre is on the front side.
        let host: Map<String, Json> = serde_json::from_value(
            serde_json::json!({"face_front": 0.1, "face_back": 0.15, "thickness": 0.25}),
        )
        .unwrap();
        let left = with_curvature(&host, Some(&quarter(5.0, true)), 3.0);
        assert_eq!(left["radius"], serde_json::json!(5.0));
        assert_eq!(left["face_front_radius"], serde_json::json!(4.9));
        assert_eq!(left["face_back_radius"], serde_json::json!(5.15));
        // The same wall the other way round: the centre is behind, every value is negative.
        let right = with_curvature(&host, Some(&quarter(5.0, false)), 3.0);
        assert_eq!(right["radius"], serde_json::json!(-5.0));
        assert_eq!(right["face_front_radius"], serde_json::json!(-5.1));
        assert_eq!(right["face_back_radius"], serde_json::json!(-4.85));
        // A straight wall: null.
        let straight = with_curvature(&host, None, 1.0);
        for k in ["radius", "face_front_radius", "face_back_radius"] {
            assert!(straight[k].is_null(), "{k}");
        }
    }

    #[test]
    fn the_opening_strip_has_the_chords_parallel_sides() {
        use geo::Area;
        let c = chord(&quarter(5.0, true), 3.0, 1.0).unwrap();
        let strip = opening_strip(&c, -0.5, 0.5, 0.3);
        // 1 m wide, and 2 × (0.3 m + sagitta) long across the wall.
        let area = strip.unsigned_area();
        assert!(
            (area - 2.0 * (0.3 + c.sagitta.abs())).abs() < 1e-9,
            "{area}"
        );
    }

    #[test]
    fn a_casing_is_scribed_to_the_curve_of_the_wall_quickly() {
        use crate::exact::Loop;
        // A wall of radius 5 m (centre line), 0.23 m thick, ccw; an opening 1.8 m wide.
        let c = chord(&quarter(5.0, true), 3.9, 1.8).unwrap();
        let (d, n) = (c.direction, [-c.direction[1], c.direction[0]]);
        // A board 0.07 m wide and 0.02 m thick standing at the jamb on the outside (the
        // wall's face is 0.115 m beyond the centre line, which is `sagitta` off the chord).
        let at = |x: f64, y: f64, z: f64| {
            [
                c.middle[0] + d[0] * x + n[0] * y,
                c.middle[1] + d[1] * x + n[1] * y,
                z,
            ]
        };
        let y0 = c.sagitta - 0.115;
        let board = Body::Extrusion {
            outer: Loop::polygon(&[
                at(0.9, y0 - 0.02, 0.0),
                at(0.97, y0 - 0.02, 0.0),
                at(0.97, y0, 0.0),
                at(0.9, y0, 0.0),
            ]),
            holes: Vec::new(),
            direction: [0.0, 0.0, 2.1],
        };
        let t = std::time::Instant::now();
        let out = scribe(&board, &c, [0.0, 0.0], (4.885, 5.115), (-0.1, 2.3)).unwrap();
        let v = out.volume();
        assert!(t.elapsed().as_secs_f64() < 3.0, "{:?}", t.elapsed());
        // The board keeps its flat face and reaches the wall: it is longer than it was in y.
        assert!(v > board.volume(), "{v} {}", board.volume());
        // It fills the gap to the wall (about 8 cm at the jamb), but is cut by the wall.
        assert!(v < 7.0 * board.volume(), "{v}");
    }

    #[test]
    fn a_board_across_the_highest_point_of_a_convex_face_is_not_cut_away() {
        use crate::exact::Loop;
        // A casing head 1 m long and 0.02 m thick across the middle of the opening, on each face
        // of the wall: the face that bulges towards the board rises 0.03 m above the chord
        // plane in the middle, so the flat board would sink into the wall there and be cut away.
        let c = chord(&quarter(5.0, true), 3.9, 1.8).unwrap();
        let (d, n) = (c.direction, [-c.direction[1], c.direction[0]]);
        let at = |x: f64, y: f64, z: f64| {
            [
                c.middle[0] + d[0] * x + n[0] * y,
                c.middle[1] + d[1] * x + n[1] * y,
                z,
            ]
        };
        for y0 in [c.sagitta - 0.115, c.sagitta + 0.115] {
            let (ya, yb) = if y0 < c.sagitta {
                (y0 - 0.02, y0)
            } else {
                (y0, y0 + 0.02)
            };
            let board = Body::Extrusion {
                outer: Loop::polygon(&[
                    at(-0.5, ya, 0.0),
                    at(0.5, ya, 0.0),
                    at(0.5, yb, 0.0),
                    at(-0.5, yb, 0.0),
                ]),
                holes: Vec::new(),
                direction: [0.0, 0.0, 0.07],
            };
            let out = scribe(&board, &c, [0.0, 0.0], (4.885, 5.115), (-0.1, 2.3))
                .expect("the board is scribed, not given up");
            let v = out.volume();
            // Nothing like all of it is cut away (the middle was, before): the board stands
            // clear of the face by at least its own thickness over the whole of its length.
            assert!(v > 0.9 * board.volume(), "{v} {}", board.volume());
        }
    }

    #[test]
    fn a_board_that_is_a_difference_is_scribed_at_once() {
        use crate::exact::Loop;
        // An arched casing is a board with a curved cutter taken from it. Its volume cannot be
        // measured exactly (opo-rs#384): asking took minutes on the pavilion, so it is cut by
        // the ring without measuring.
        let c = chord(&quarter(5.0, true), 3.9, 1.8).unwrap();
        let (d, n) = (c.direction, [-c.direction[1], c.direction[0]]);
        let at = |x: f64, y: f64, z: f64| {
            [
                c.middle[0] + d[0] * x + n[0] * y,
                c.middle[1] + d[1] * x + n[1] * y,
                z,
            ]
        };
        let y0 = c.sagitta - 0.115;
        let from = Body::Extrusion {
            outer: Loop::polygon(&[
                at(0.9, y0 - 0.02, 0.0),
                at(1.2, y0 - 0.02, 0.0),
                at(1.2, y0, 0.0),
                at(0.9, y0, 0.0),
            ]),
            holes: Vec::new(),
            direction: [0.0, 0.0, 2.1],
        };
        let cutter = Body::Revolution {
            outer: Loop::polygon(&[[0.1, 0.0, 0.5], [0.3, 0.0, 0.5], [0.3, 0.0, 0.9]]),
            holes: Vec::new(),
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            angle: 360.0,
            rise: 0.0,
        };
        let board = Body::Difference {
            from: Box::new(from),
            minus: vec![cutter],
        };
        let t = std::time::Instant::now();
        // It is cut by the ring (a second cutter), not left as it was.
        let Some(Body::Difference { minus, .. }) =
            scribe(&board, &c, [0.0, 0.0], (4.885, 5.115), (-0.1, 2.3))
        else {
            panic!("an arched casing is not scribed to the wall");
        };
        assert!(!minus.is_empty());
        assert!(t.elapsed().as_secs_f64() < 1.0, "{:?}", t.elapsed());
    }

    #[test]
    fn a_sill_is_cut_by_the_wall_only_outside_its_notch() {
        use crate::exact::Loop;
        let slab = |x0: f64, x1: f64, y0: f64, y1: f64| Body::Extrusion {
            outer: Loop::polygon(&[[x0, y0, 0.0], [x1, y0, 0.0], [x1, y1, 0.0], [x0, y1, 0.0]]),
            holes: Vec::new(),
            direction: [0.0, 0.0, 0.03],
        };
        // A sill 1 m long and 0.3 m deep; the notch holds its first 0.25 m of depth.
        let board = slab(0.0, 1.0, 0.0, 0.3);
        let notch = Body::Union {
            of: vec![slab(0.0, 1.0, 0.0, 0.25)],
        };
        // The wall's face (inner radius 4.73 about (0.5, 5)) passes 0.03 m from the notch edge
        // at the middle and 0.0035 m below the board's front edge, and the wall lies outside
        // that circle, so it stands in the nose strip.
        let out = scribe_to_notches(&board, &notch, [0.5, 5.0], (4.73, 5.2)).unwrap();
        let (whole, inside) = (board.volume(), 1.0 * 0.25 * 0.03);
        let v = out.volume();
        assert!(v < whole - 1e-6, "{v} {whole}");
        assert!(v > inside + 1e-6, "{v} {inside}");
        // The part inside the notch is whole.
        let Body::Union { of } = &out else { panic!() };
        assert!((of[0].volume() - inside).abs() < 1e-9);
    }

    fn quarter(r: f64, ccw: bool) -> Curve {
        let (start, end) = if ccw {
            ("[R, 0]", "[0, R]")
        } else {
            ("[0, R]", "[R, 0]")
        };
        let src = format!(
            "{{type: \"path\", segments: [{{arc: {{start: {start}, end: {end}, center: [0, 0], ccw: {ccw}}}}}]}}"
        )
        .replace('R', &r.to_string());
        Curve::from_value(&eval_str(&src, &Scope::new()).unwrap(), false).unwrap()
    }

    fn area(p: &Profile) -> f64 {
        p.area()
    }

    #[test]
    fn a_one_metre_opening_halfway_removes_the_strip_between_its_parallel_sides() {
        // Proposal 0013 §4: plan area removed 0.300788 m² (a straight wall: 0.3 m²).
        for ccw in [true, false] {
            let curve = quarter(4.0, ccw);
            let half = curve.length() / 2.0;
            let ch = chord(&curve, half, 1.0).unwrap();
            let whole = arc_layer(&curve, 0.15, -0.15, &[]).unwrap();
            let cut = arc_layer(&curve, 0.15, -0.15, &[(ch, -0.5, 0.5)]).unwrap();
            assert!((area(&whole) - 1.884956).abs() < 1e-6, "{}", area(&whole));
            assert!(
                (area(&whole) - area(&cut) - 0.300788).abs() < 1e-6,
                "ccw {ccw}: {}",
                area(&whole) - area(&cut)
            );
            // Two pieces, one each side of the opening, bounded by arcs and the two lines.
            let Profile::Union { of } = &cut else {
                panic!("two pieces")
            };
            assert_eq!(of.len(), 2);
            // The outer face is still a true arc of the same circle.
            let Profile::Area { outer, .. } = &of[0] else {
                panic!("an area")
            };
            assert_eq!(outer.0.iter().filter(|c| c.degree == 2).count(), 2);
        }
    }

    #[test]
    fn two_openings_and_one_at_the_end_of_the_arc() {
        let curve = quarter(4.0, true);
        let l = curve.length();
        let a = chord(&curve, 1.0, 0.8).unwrap();
        let b = chord(&curve, l - 1.0, 0.8).unwrap();
        let whole = area(&arc_layer(&curve, 0.15, -0.15, &[]).unwrap());
        let one = area(&arc_layer(&curve, 0.15, -0.15, &[(a, -0.4, 0.4)]).unwrap());
        let two = area(&arc_layer(&curve, 0.15, -0.15, &[(a, -0.4, 0.4), (b, -0.4, 0.4)]).unwrap());
        assert!(
            (whole - one - (whole - two) / 2.0).abs() < 1e-6,
            "{whole} {one} {two}"
        );
        // Order of the list does not matter.
        let swapped =
            area(&arc_layer(&curve, 0.15, -0.15, &[(b, -0.4, 0.4), (a, -0.4, 0.4)]).unwrap());
        assert!((two - swapped).abs() < 1e-12);
        // Two openings that overlap are refused.
        let c = chord(&curve, 1.3, 0.8).unwrap();
        assert!(arc_layer(&curve, 0.15, -0.15, &[(a, -0.4, 0.4), (c, -0.4, 0.4)]).is_err());
    }

    #[test]
    fn chords_on_straight_and_curved_paths() {
        let curve = quarter(2.0, true);
        let ch = chord(&curve, curve.length() / 2.0, 0.9).unwrap();
        assert!((ch.middle[0].hypot(ch.middle[1]) - 1.948717).abs() < 1e-6);
        assert!(
            ch.sagitta < 0.0,
            "the path bulges to the right of the chord"
        );
        let cw = quarter(2.0, false);
        let ch = chord(&cw, cw.length() / 2.0, 0.9).unwrap();
        assert!(ch.sagitta > 0.0, "a clockwise arc bulges to the left");
        assert!(chord(&curve, 1.0, 0.0).is_err());
        assert!(chord(&curve, 99.0, 0.5).is_err());
    }

    #[test]
    fn a_void_is_extended_along_y_only() {
        // A profile in the x-z plane at y = -0.1, pulled 0.2 along y (a door's void).
        let (lo, hi) = ([-0.5, -0.1, 0.0], [0.5, -0.1, 2.0]);
        let b = Body::Extrusion {
            outer: Loop::polygon(&[lo, [hi[0], lo[1], lo[2]], hi, [lo[0], lo[1], hi[2]]]),
            holes: Vec::new(),
            direction: [0.0, 0.2, 0.0],
        };
        let e = extend_along_y(&b, 0.05);
        let (lo, hi) = bounds(&e).unwrap();
        assert!(
            (lo[1] + 0.15).abs() < 1e-12 && (hi[1] - 0.15).abs() < 1e-12,
            "{lo:?} {hi:?}"
        );
        assert!((lo[0] + 0.5).abs() < 1e-12 && (hi[2] - 2.0).abs() < 1e-12);
    }
}
