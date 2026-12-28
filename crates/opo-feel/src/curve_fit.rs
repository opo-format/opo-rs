//! Fitting a curve with lines and arcs within a stated tolerance.
//!
//! A wall path may be made of lines and arcs (proposal 0013). A free curve (a spline, a part of an
//! ellipse) is not one of those, so an application that draws one fits it: each span of the
//! spline is replaced by two arcs that meet it in position and direction at both ends (a biarc),
//! split in halves until every point of the spline is within the tolerance of the arcs. Where two
//! spans meet, the direction is the spline's, so the arcs join tangent and the wall's layers
//! have no corner there. The result says how far from the spline it is at the worst.

use crate::curve::{Arc, Curve, Piece, Spline};

type P = [f64; 3];

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: P) -> f64 {
    dot(a, a).sqrt()
}
/// The z component of the cross product (plan).
fn cross_z(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// A curve of lines and arcs that follows another, and how far it is from it.
#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    /// The fitted curve: lines and arcs only.
    pub curve: Curve,
    /// The largest distance, in metres, from a point of the original curve to the fitted one,
    /// found by sampling 32 points on every span of every spline.
    pub max_deviation: f64,
    /// The number of lines and arcs in the fitted curve.
    pub pieces: usize,
}

/// Fit `curve` with lines and arcs no further than `tolerance` metres from it. Lines and arcs of
/// the curve are kept as they are; each spline is replaced. The curve must lie in a horizontal
/// plane (the arcs are plan arcs). `Err` in words when it does not, when the tolerance is not
/// above 1e-6 m, or when the tolerance cannot be met with 4096 arcs per spline.
pub fn fit_arcs(curve: &Curve, tolerance: f64) -> Result<Fit, String> {
    if tolerance.is_nan() || tolerance <= 1e-6 {
        return Err("the tolerance must be more than 1e-6 m".into());
    }
    let mut pieces = Vec::new();
    let mut worst: f64 = 0.0;
    for piece in &curve.pieces {
        match piece {
            Piece::Spline(s) => {
                let z = s.points().first().map_or(0.0, |p| p[2]);
                if s.points().iter().any(|p| (p[2] - z).abs() > 1e-9) {
                    return Err("only a curve in a horizontal plane can be fitted with arcs".into());
                }
                let mut made = Vec::new();
                for (t0, t1) in s.spans() {
                    span(s, t0, t1, tolerance, 0, &mut made, &mut worst)?;
                    if made.len() > 4096 {
                        return Err(format!(
                            "the curve cannot be fitted within {tolerance} m with 4096 arcs"
                        ));
                    }
                }
                pieces.extend(made);
            }
            other => pieces.push(other.clone()),
        }
    }
    let count = pieces.len();
    Ok(Fit {
        curve: Curve {
            pieces,
            closed: curve.closed,
            plan: curve.plan,
        },
        max_deviation: worst,
        pieces: count,
    })
}

/// Fit a NURBS curve in plan (clamped, as in OPO files: `knots` has `points + degree + 1`
/// values, one `weight` per point) with lines and arcs; see [`fit_arcs`].
pub fn fit_nurbs(
    degree: usize,
    knots: &[f64],
    points: &[[f64; 2]],
    weights: &[f64],
    tolerance: f64,
) -> Result<Fit, String> {
    if degree == 0
        || points.len() <= degree
        || weights.len() != points.len()
        || knots.len() != points.len() + degree + 1
        || weights.iter().any(|w| w.is_nan() || *w <= 0.0)
    {
        return Err("the NURBS curve has the wrong number of knots or weights".into());
    }
    let spline = Spline {
        degree,
        knots: knots.to_vec(),
        hom: points
            .iter()
            .zip(weights)
            .map(|(p, w)| [p[0] * w, p[1] * w, 0.0, *w])
            .collect(),
    };
    fit_arcs(
        &Curve {
            pieces: vec![Piece::Spline(spline)],
            closed: false,
            plan: true,
        },
        tolerance,
    )
}

impl Fit {
    /// The fitted curve as the path a wall takes (`{"type": "path", "segments": [...]}`), each
    /// segment a `line` or an `arc` with `start`, `end` and, for an arc, `center` and `ccw`.
    pub fn to_path_json(&self) -> serde_json::Value {
        use serde_json::json;
        let xy = |p: P| json!([p[0], p[1]]);
        let segments: Vec<_> = self
            .curve
            .pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Line { a, b } => Some(json!({"line": {"start": xy(*a), "end": xy(*b)}})),
                Piece::Arc(a) => Some(json!({"arc": {
                    "start": xy(a.at_angle(0.0)), "end": xy(a.at_angle(a.sweep)),
                    "center": xy(a.c), "ccw": a.normal()[2] >= 0.0}})),
                Piece::Spline(_) => None,
            })
            .collect();
        json!({"type": "path", "segments": segments})
    }
}

/// The unit tangent of the spline at `t`.
fn tangent(s: &Spline, t: f64) -> Option<P> {
    let d = s.derivative(t);
    let n = norm(d);
    (n > 1e-12).then(|| scale(d, 1.0 / n))
}

/// Fit the part of `s` from `t0` to `t1` with a biarc; halve it where the fit is too loose.
fn span(
    s: &Spline,
    t0: f64,
    t1: f64,
    tol: f64,
    depth: usize,
    out: &mut Vec<Piece>,
    worst: &mut f64,
) -> Result<(), String> {
    let (p0, p1) = (s.point(t0), s.point(t1));
    // A span that is a straight line (control points on it) is a line.
    let (t_a, t_b) = (tangent(s, t0), tangent(s, t1));
    let (Some(ta), Some(tb)) = (t_a, t_b) else {
        return Err("the spline has no direction at a point".into());
    };
    let pieces = biarc(p0, ta, p1, tb);
    let dev = (0..=32)
        .map(|i| {
            let p = s.point(t0 + (t1 - t0) * i as f64 / 32.0);
            pieces
                .iter()
                .map(|q| distance(q, p))
                .fold(f64::INFINITY, f64::min)
        })
        .fold(0.0, f64::max);
    if dev <= tol || depth >= 12 {
        if dev > tol {
            return Err(format!(
                "the curve cannot be fitted within {tol} m (the best fit of a short span is {dev} m)"
            ));
        }
        *worst = worst.max(dev);
        out.extend(pieces);
        return Ok(());
    }
    let mid = 0.5 * (t0 + t1);
    span(s, t0, mid, tol, depth + 1, out, worst)?;
    span(s, mid, t1, tol, depth + 1, out, worst)
}

/// The distance from `p` to a line or an arc (in plan).
fn distance(piece: &Piece, p: P) -> f64 {
    match piece {
        Piece::Line { a, b } => {
            let d = sub(*b, *a);
            let l2 = dot(d, d);
            let t = if l2 < 1e-24 {
                0.0
            } else {
                (dot(sub(p, *a), d) / l2).clamp(0.0, 1.0)
            };
            norm(sub(p, add(*a, scale(d, t))))
        }
        Piece::Arc(a) => {
            let v = sub(p, a.c);
            let (x, y) = (dot(v, a.e1), dot(v, a.e2));
            let theta = y.atan2(x).rem_euclid(std::f64::consts::TAU);
            if theta <= a.sweep {
                (norm(v) - a.r).abs()
            } else {
                norm(sub(p, a.at_angle(0.0))).min(norm(sub(p, a.at_angle(a.sweep))))
            }
        }
        Piece::Spline(_) => f64::INFINITY,
    }
}

/// Two arcs from `p0` (direction `t0`) to `p1` (direction `t1`), meeting tangent at a point
/// between: a biarc with equal chords of the two tangent lines (Meek and Walton). A straight run
/// is a line.
fn biarc(p0: P, t0: P, p1: P, t1: P) -> Vec<Piece> {
    let v = sub(p1, p0);
    let c = dot(t0, t1);
    let vt = dot(v, add(t0, t1));
    let vv = dot(v, v);
    if vv < 1e-18 {
        return Vec::new();
    }
    // Straight: the directions agree with the chord.
    let chord = scale(v, 1.0 / vv.sqrt());
    if cross_z(t0, chord).abs() < 1e-9 && cross_z(t1, chord).abs() < 1e-9 && dot(t0, chord) > 0.0 {
        return vec![Piece::Line { a: p0, b: p1 }];
    }
    let d = if (1.0 - c).abs() < 1e-12 {
        // Parallel directions: the chord is not along them, an S bend. d from the limit.
        let vt1 = dot(v, t1);
        if vt1.abs() < 1e-12 {
            return arc_pair_fallback(p0, t0, p1);
        }
        vv / (4.0 * vt1)
    } else {
        let k = 2.0 * (1.0 - c);
        (-vt + (vt * vt + k * vv).sqrt()) / k
    };
    if !(d.is_finite() && d > 0.0) {
        return arc_pair_fallback(p0, t0, p1);
    }
    let a = add(p0, scale(t0, d));
    let b = sub(p1, scale(t1, d));
    let j = scale(add(a, b), 0.5);
    let mut out = Vec::new();
    out.extend(arc_from(p0, t0, j));
    out.extend(arc_from(j, tangent_at_end(p0, t0, j), p1));
    out
}

/// When no biarc is found: the arc from `p0` with direction `t0` to `p1` (one arc).
fn arc_pair_fallback(p0: P, t0: P, p1: P) -> Vec<Piece> {
    arc_from(p0, t0, p1).into_iter().collect()
}

/// The direction at `q` of the arc that leaves `p` in direction `t` and ends at `q`.
fn tangent_at_end(p: P, t: P, q: P) -> P {
    // The chord makes the same angle with the direction at the end as with the start.
    let chord = sub(q, p);
    let l = norm(chord);
    if l < 1e-15 {
        return t;
    }
    let u = scale(chord, 1.0 / l);
    // Reflect t in the chord: t' = 2 (t.u) u - t.
    sub(scale(u, 2.0 * dot(t, u)), t)
}

/// The arc from `p` leaving in direction `t` and ending at `q`; a line when they are aligned.
fn arc_from(p: P, t: P, q: P) -> Option<Piece> {
    let chord = sub(q, p);
    let l = norm(chord);
    if l < 1e-12 {
        return None;
    }
    // The signed offset of q to the left of t decides the side of the centre.
    let side = cross_z(t, chord);
    if side.abs() < 1e-12 * l {
        return Some(Piece::Line { a: p, b: q });
    }
    let left = [-t[1], t[0], 0.0];
    let r = l * l / (2.0 * dot(chord, left)).abs();
    let ccw = side > 0.0;
    let centre = add(p, scale(left, if ccw { r } else { -r }));
    let e1 = scale(sub(p, centre), 1.0 / r);
    let e2 = if ccw {
        [-e1[1], e1[0], 0.0]
    } else {
        [e1[1], -e1[0], 0.0]
    };
    let v = sub(q, centre);
    let mut sweep = dot(v, e2)
        .atan2(dot(v, e1))
        .rem_euclid(std::f64::consts::TAU);
    if sweep < 1e-12 {
        sweep = std::f64::consts::TAU;
    }
    Some(Piece::Arc(Arc {
        c: centre,
        e1,
        e2,
        r,
        sweep,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter of an ellipse (semi-axes 4 and 2) as a rational quadratic.
    fn ellipse_quarter() -> Curve {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let s = Spline {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            hom: vec![
                [4.0, 0.0, 0.0, 1.0],
                [4.0 * w, 2.0 * w, 0.0, w],
                [0.0, 2.0, 0.0, 1.0],
            ],
        };
        Curve {
            pieces: vec![Piece::Spline(s)],
            closed: false,
            plan: true,
        }
    }

    #[test]
    fn an_ellipse_is_fitted_within_the_tolerance_and_joins_tangent() {
        for tol in [0.01, 0.001, 0.0001] {
            let fit = fit_arcs(&ellipse_quarter(), tol).unwrap();
            assert!(fit.max_deviation <= tol, "{} > {tol}", fit.max_deviation);
            // Checked again against the exact ellipse at 2000 points, not the 32 of the fit.
            let worst = (0..=2000)
                .map(|i| {
                    let a = std::f64::consts::FRAC_PI_2 * i as f64 / 2000.0;
                    let p = [4.0 * a.cos(), 2.0 * a.sin(), 0.0];
                    fit.curve
                        .pieces
                        .iter()
                        .map(|q| distance(q, p))
                        .fold(f64::INFINITY, f64::min)
                })
                .fold(0.0, f64::max);
            assert!(worst <= tol * 1.05, "{worst} > {tol}");
            // The ends are those of the ellipse and the arcs are one chain.
            let (a, b) = (fit.curve.start(), fit.curve.pieces.last().unwrap().end());
            assert!(norm(sub(a, [4.0, 0.0, 0.0])) < 1e-9 && norm(sub(b, [0.0, 2.0, 0.0])) < 1e-9);
            for w in fit.curve.pieces.windows(2) {
                assert!(norm(sub(w[0].end(), w[1].start())) < 1e-9);
                // They join tangent: the direction at the end of one is that at the start of
                // the next.
                let leave = |q: &Piece, end: bool| match q {
                    Piece::Line { a, b } => {
                        let d = sub(*b, *a);
                        scale(d, 1.0 / norm(d))
                    }
                    Piece::Arc(a) => {
                        let th = if end { a.sweep } else { 0.0 };
                        let d = add(scale(a.e1, -th.sin()), scale(a.e2, th.cos()));
                        d
                    }
                    Piece::Spline(_) => unreachable!(),
                };
                assert!(
                    norm(sub(leave(&w[0], true), leave(&w[1], false))) < 1e-6,
                    "a corner between two arcs: {:?} {:?} {:?} {:?}",
                    w[0],
                    w[1],
                    leave(&w[0], true),
                    leave(&w[1], false)
                );
            }
        }
        // A tighter tolerance needs more arcs.
        let loose = fit_arcs(&ellipse_quarter(), 0.01).unwrap().pieces;
        let tight = fit_arcs(&ellipse_quarter(), 0.0001).unwrap().pieces;
        assert!(tight > loose);
    }

    #[test]
    fn a_nurbs_curve_gives_a_path_a_wall_can_take() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let fit = fit_nurbs(
            2,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &[[4.0, 0.0], [4.0, 2.0], [0.0, 2.0]],
            &[1.0, w, 1.0],
            0.001,
        )
        .unwrap();
        let path = fit.to_path_json();
        let segments = path["segments"].as_array().unwrap();
        assert_eq!(segments.len(), fit.pieces);
        assert!(
            segments
                .iter()
                .all(|s| s.get("arc").is_some() || s.get("line").is_some())
        );
        assert!(fit_nurbs(2, &[0.0, 1.0], &[[0.0, 0.0]], &[1.0], 0.001).is_err());
    }

    #[test]
    fn a_curve_of_lines_and_arcs_is_kept() {
        let c = Curve {
            pieces: vec![Piece::Line {
                a: [0.0, 0.0, 0.0],
                b: [1.0, 0.0, 0.0],
            }],
            closed: false,
            plan: true,
        };
        let fit = fit_arcs(&c, 0.01).unwrap();
        assert_eq!(fit.curve, c);
        assert_eq!(fit.max_deviation, 0.0);
    }

    #[test]
    fn a_bad_tolerance_and_a_raised_curve_are_refused() {
        assert!(fit_arcs(&ellipse_quarter(), 0.0).is_err());
        let mut c = ellipse_quarter();
        if let Piece::Spline(s) = &mut c.pieces[0] {
            s.hom[1][2] = 1.0;
        }
        assert!(fit_arcs(&c, 0.01).is_err());
    }
}
