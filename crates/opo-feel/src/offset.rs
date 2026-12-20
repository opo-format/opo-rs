//! `bounds` and `offset` of curves (proposal 0016): the box around the true outline, and the
//! outline moved a fixed distance square to itself. Lines stay lines and arcs stay arcs.
//!
//! Splines have a `bounds` (the roots of the derivative) but no `offset`: the offset of a
//! NURBS curve is not a NURBS curve (decision 0029).

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use crate::curve::{Arc, Curve, P, Piece};
use crate::value::Value;

const EPS: f64 = 1e-9;

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: P, s: f64) -> P {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: P) -> P {
    let n = norm(a);
    if n < 1e-300 { a } else { scale(a, 1.0 / n) }
}
fn cross2(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

// ---------------------------------------------------------------------------------------
// bounds

/// The box around the true curves: `(min, max)`, or `None` for no curve at all.
pub fn bounds(curves: &[Curve]) -> Option<(P, P)> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut any = false;
    let mut take = |p: P| {
        any = true;
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    };
    for c in curves {
        for piece in &c.pieces {
            take(piece.start());
            take(piece.end());
            match piece {
                Piece::Line { .. } => {}
                Piece::Arc(a) => {
                    for k in 0..3 {
                        if a.e1[k].abs() < 1e-15 && a.e2[k].abs() < 1e-15 {
                            continue;
                        }
                        let th0 = a.e2[k].atan2(a.e1[k]);
                        for th in [th0, th0 + PI] {
                            let t = th.rem_euclid(TAU);
                            if t <= a.sweep {
                                take(a.at_angle(t));
                            }
                        }
                    }
                }
                Piece::Spline(s) => {
                    for (t0, t1) in s.spans() {
                        const N: usize = 64;
                        for k in 0..3 {
                            let f = |t: f64| s.derivative(t)[k];
                            let mut prev_t = t0;
                            let mut prev = f(t0);
                            for i in 1..=N {
                                let t = t0 + (t1 - t0) * i as f64 / N as f64;
                                let v = f(t);
                                if prev == 0.0 {
                                    take(s.point(prev_t));
                                } else if prev * v < 0.0 {
                                    let (mut a, mut b, mut fa) = (prev_t, t, prev);
                                    for _ in 0..80 {
                                        let m = 0.5 * (a + b);
                                        let fm = f(m);
                                        if fa * fm <= 0.0 {
                                            b = m;
                                        } else {
                                            a = m;
                                            fa = fm;
                                        }
                                    }
                                    take(s.point(0.5 * (a + b)));
                                }
                                prev_t = t;
                                prev = v;
                            }
                        }
                    }
                }
            }
        }
    }
    any.then_some((lo, hi))
}

fn point_value(p: P, plan: bool) -> Value {
    let mut v = vec![Value::Number(p[0]), Value::Number(p[1])];
    if !plan {
        v.push(Value::Number(p[2]));
    }
    Value::List(v)
}

/// Whether a value is one curve (a point list or a context) and not a list of curves.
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

/// Read a shape (a curve, or a list of them, nested to any depth) into curves. A point list is
/// a closed outline, as for `area`.
fn read_shape(v: &Value, out: &mut Vec<Curve>) -> Result<(), String> {
    if is_one_curve(v) {
        out.push(Curve::from_value(v, matches!(v, Value::List(_)))?);
        Ok(())
    } else if let Value::List(items) = v {
        items.iter().try_for_each(|i| read_shape(i, out))
    } else {
        Err("a shape is a curve or a list of curves".into())
    }
}

/// `bounds(shape)`: `{min, max, size, centre}` of the true curves (proposal 0016 §1).
pub fn bounds_value(shape: &Value) -> Result<Value, String> {
    let mut curves = Vec::new();
    read_shape(shape, &mut curves)?;
    let (lo, hi) = bounds(&curves).ok_or("bounds: there is no curve in the shape")?;
    let plan = curves.iter().all(|c| c.plan);
    let mid = scale(add(lo, hi), 0.5);
    let mut m = BTreeMap::new();
    m.insert("min".to_string(), point_value(lo, plan));
    m.insert("max".to_string(), point_value(hi, plan));
    m.insert("size".to_string(), point_value(sub(hi, lo), plan));
    m.insert("centre".to_string(), point_value(mid, plan));
    Ok(Value::Context(m))
}

// ---------------------------------------------------------------------------------------
// offset

/// How the open side of a corner is closed (proposal 0016 §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// The offset pieces are extended to their intersection.
    Mitre,
    /// An arc of radius `|distance|` about the corner.
    Round,
}

enum Under {
    Line(P, P),
    Circle(P, f64),
}

fn under(p: &Piece) -> Under {
    match p {
        Piece::Line { a, b } => Under::Line(*a, unit(sub(*b, *a))),
        Piece::Arc(a) => Under::Circle(a.c, a.r),
        Piece::Spline(_) => unreachable!("splines are refused before"),
    }
}

fn intersections(a: &Under, b: &Under) -> Vec<P> {
    match (a, b) {
        (Under::Line(p1, d1), Under::Line(p2, d2)) => {
            let den = cross2(*d1, *d2);
            if den.abs() < 1e-12 {
                return vec![];
            }
            let t = cross2(sub(*p2, *p1), *d2) / den;
            vec![add(*p1, scale(*d1, t))]
        }
        (Under::Line(p, d), Under::Circle(c, r)) | (Under::Circle(c, r), Under::Line(p, d)) => {
            let f = sub(*p, *c);
            let bb = dot(f, *d);
            let disc = bb * bb - (dot(f, f) - r * r);
            if disc < -1e-12 {
                return vec![];
            }
            let s = disc.max(0.0).sqrt();
            vec![add(*p, scale(*d, -bb - s)), add(*p, scale(*d, -bb + s))]
        }
        (Under::Circle(c1, r1), Under::Circle(c2, r2)) => {
            let dv = sub(*c2, *c1);
            let dd = norm(dv);
            if dd < 1e-12 || dd > r1 + r2 + EPS || dd < (r1 - r2).abs() - EPS {
                return vec![];
            }
            let a = (r1 * r1 - r2 * r2 + dd * dd) / (2.0 * dd);
            let h = (r1 * r1 - a * a).max(0.0).sqrt();
            let u = scale(dv, 1.0 / dd);
            let base = add(*c1, scale(u, a));
            let perp = [-u[1], u[0], 0.0];
            vec![add(base, scale(perp, h)), add(base, scale(perp, -h))]
        }
    }
}

fn tangent_end(p: &Piece) -> P {
    match p {
        Piece::Line { a, b } => unit(sub(*b, *a)),
        Piece::Arc(a) => {
            let (s, c) = a.sweep.sin_cos();
            add(scale(a.e1, -s), scale(a.e2, c))
        }
        Piece::Spline(_) => unreachable!(),
    }
}
fn tangent_start(p: &Piece) -> P {
    match p {
        Piece::Line { a, b } => unit(sub(*b, *a)),
        Piece::Arc(a) => a.e2,
        Piece::Spline(_) => unreachable!(),
    }
}

fn turn_of(a: &Arc, p: P) -> f64 {
    let v = sub(p, a.c);
    dot(v, a.e2).atan2(dot(v, a.e1))
}

/// The piece ending at `p` (a point on it or its extension); `None` if nothing is left of it.
fn ending_at(piece: &Piece, p: P) -> Option<Piece> {
    match piece {
        Piece::Line { a, b } => {
            let d = unit(sub(*b, *a));
            let q = add(*a, scale(d, dot(sub(p, *a), d)));
            (dot(sub(q, *a), d) > EPS).then_some(Piece::Line { a: *a, b: q })
        }
        Piece::Arc(a) => {
            let delta = (turn_of(a, p) - a.sweep + PI).rem_euclid(TAU) - PI;
            let sweep = a.sweep + delta;
            (sweep > EPS).then(|| Piece::Arc(Arc { sweep, ..a.clone() }))
        }
        Piece::Spline(_) => unreachable!(),
    }
}

/// The piece starting at `p` (a point on it or its extension); `None` if nothing is left of it.
fn starting_at(piece: &Piece, p: P) -> Option<Piece> {
    match piece {
        Piece::Line { a, b } => {
            let d = unit(sub(*b, *a));
            let q = add(*a, scale(d, dot(sub(p, *a), d)));
            (dot(sub(*b, q), d) > EPS).then_some(Piece::Line { a: q, b: *b })
        }
        Piece::Arc(a) => {
            let delta = (turn_of(a, p) + PI).rem_euclid(TAU) - PI;
            let sweep = a.sweep - delta;
            if sweep <= EPS {
                return None;
            }
            let (s, c) = delta.sin_cos();
            Some(Piece::Arc(Arc {
                c: a.c,
                e1: add(scale(a.e1, c), scale(a.e2, s)),
                e2: add(scale(a.e1, -s), scale(a.e2, c)),
                r: a.r,
                sweep,
            }))
        }
        Piece::Spline(_) => unreachable!(),
    }
}

/// A piece moved `dl` to the left of its direction of travel; `None` if an arc has no radius
/// left.
fn offset_piece(p: &Piece, dl: f64) -> Option<Piece> {
    match p {
        Piece::Line { a, b } => {
            let t = unit(sub(*b, *a));
            let n = [-t[1] * dl, t[0] * dl, 0.0];
            Some(Piece::Line {
                a: add(*a, n),
                b: add(*b, n),
            })
        }
        Piece::Arc(a) => {
            // To the left of a counter-clockwise arc is towards its centre.
            let ccw = a.normal()[2] > 0.0;
            let r = if ccw { a.r - dl } else { a.r + dl };
            (r > EPS).then(|| Piece::Arc(Arc { r, ..a.clone() }))
        }
        Piece::Spline(_) => unreachable!(),
    }
}

enum Fail {
    /// The piece at this position has no length left: take it out and join its neighbours.
    Remove(usize),
    /// The two pieces never meet.
    NoMeet,
}

/// Join the offset pieces at their corners. `vertex[i]` is the corner of the original outline
/// between piece `i` and the next, where the two were adjacent there.
fn build(
    offs: &[Piece],
    vertex: &[Option<P>],
    closed: bool,
    dist: f64,
    dl: f64,
    join: Join,
) -> Result<Vec<Piece>, Fail> {
    let m = offs.len();
    let mut cur: Vec<Piece> = offs.to_vec();
    let mut fill: Vec<Option<Piece>> = vec![None; m];
    let corners = if closed { m } else { m.saturating_sub(1) };
    for i in 0..corners {
        let j = (i + 1) % m;
        if i == j {
            continue; // one closed piece: a circle
        }
        let (e, s) = (cur[i].end(), cur[j].start());
        if norm(sub(e, s)) < EPS {
            continue;
        }
        let turn = cross2(tangent_end(&cur[i]), tangent_start(&cur[j]));
        if turn.abs() < 1e-9 {
            return Err(Fail::NoMeet);
        }
        let outer = turn * dl < 0.0;
        if let (true, Join::Round, Some(v)) = (outer, join, vertex[i]) {
            let nz = if turn > 0.0 { 1.0 } else { -1.0 };
            let e1 = unit(sub(e, v));
            let e2 = [-nz * e1[1], nz * e1[0], 0.0];
            let w = sub(s, v);
            let sweep = dot(w, e2).atan2(dot(w, e1)).rem_euclid(TAU);
            fill[i] = Some(Piece::Arc(Arc {
                c: v,
                e1,
                e2,
                r: dist,
                sweep,
            }));
            continue;
        }
        let p = intersections(&under(&cur[i]), &under(&cur[j]))
            .into_iter()
            .min_by(|a, b| norm(sub(*a, e)).total_cmp(&norm(sub(*b, e))))
            .ok_or(Fail::NoMeet)?;
        let p = [p[0], p[1], e[2]];
        cur[i] = ending_at(&cur[i], p).ok_or(Fail::Remove(i))?;
        cur[j] = starting_at(&cur[j], p).ok_or(Fail::Remove(j))?;
    }
    let mut out = Vec::new();
    for (piece, f) in cur.into_iter().zip(fill) {
        out.push(piece);
        out.extend(f);
    }
    Ok(out)
}

fn segments_cross(a: (P, P), b: (P, P)) -> bool {
    let (d1, d2) = (sub(a.1, a.0), sub(b.1, b.0));
    let den = cross2(d1, d2);
    if den.abs() < 1e-18 {
        return false;
    }
    let t = cross2(sub(b.0, a.0), d2) / den;
    let u = cross2(sub(b.0, a.0), d1) / den;
    let tol = 1e-9;
    t > tol && t < 1.0 - tol && u > tol && u < 1.0 - tol
}

/// Whether a closed result crosses itself (checked on a chain of 1e-4 m from the curve).
fn crosses_itself(pieces: &[Piece]) -> bool {
    let c = Curve {
        pieces: pieces.to_vec(),
        closed: true,
        plan: true,
    };
    let pts = c.polyline(1e-4);
    let n = pts.len().saturating_sub(1);
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            if segments_cross((pts[i], pts[i + 1]), (pts[j], pts[j + 1])) {
                return true;
            }
        }
    }
    false
}

/// The offset of a curve by `distance`, square to itself (proposal 0016 §2). A closed curve
/// grows for a positive distance and shrinks for a negative one; an open curve moves to the
/// left of its direction of travel for a positive one. The result is empty where nothing is
/// left (the shape collapsed).
pub fn offset(curve: &Curve, distance: f64, join: Join) -> Result<Vec<Curve>, String> {
    if !curve.plan {
        return Err("offset: the curve must be flat: use [x, y] points".into());
    }
    if curve.pieces.iter().any(|p| matches!(p, Piece::Spline(_))) {
        return Err("offset: splines are not offset (no exact geometry yet)".into());
    }
    if !distance.is_finite() {
        return Err("offset: the distance must be a number".into());
    }
    if distance.abs() < EPS {
        return Ok(vec![curve.clone()]);
    }
    let closed = curve.closed;
    let area: f64 = curve.pieces.iter().map(Piece::plan_area_term).sum();
    let orient = if area >= 0.0 { 1.0 } else { -1.0 };
    // To the left of a counter-clockwise loop is inside; growth is to the right.
    let dl = if closed { -orient * distance } else { distance };
    let n = curve.pieces.len();
    let mut keep: Vec<usize> = (0..n)
        .filter(|&i| offset_piece(&curve.pieces[i], dl).is_some())
        .collect();
    let empty = |()| Ok(Vec::new());
    loop {
        if keep.is_empty() || (closed && keep.len() == 1 && n > 1) {
            return empty(());
        }
        let offs: Vec<Piece> = keep
            .iter()
            .map(|&i| offset_piece(&curve.pieces[i], dl).expect("kept"))
            .collect();
        let vertex: Vec<Option<P>> = (0..keep.len())
            .map(|k| {
                let (i, next) = (keep[k], keep[(k + 1) % keep.len()]);
                ((i + 1) % n == next).then(|| curve.pieces[i].end())
            })
            .collect();
        match build(&offs, &vertex, closed, distance.abs(), dl, join) {
            Ok(pieces) => {
                if closed {
                    let a: f64 = pieces.iter().map(Piece::plan_area_term).sum();
                    if a * orient <= 1e-12 {
                        return empty(());
                    }
                    let m = pieces.len();
                    for k in 0..m {
                        if norm(sub(pieces[k].end(), pieces[(k + 1) % m].start())) > 1e-7 {
                            return Err("offset: the outline turns inside out here, which is not supported yet".into());
                        }
                    }
                    if crosses_itself(&pieces) {
                        return Err(
                            "offset: the outline turns inside out here, which is not supported yet"
                                .into(),
                        );
                    }
                }
                return Ok(vec![Curve {
                    pieces,
                    closed,
                    plan: true,
                }]);
            }
            Err(Fail::Remove(k)) => {
                keep.remove(k);
            }
            Err(Fail::NoMeet) => {
                return if closed {
                    empty(())
                } else {
                    Err("offset: two pieces of the curve do not meet after the offset".into())
                };
            }
        }
    }
}

fn mid_point(a: &Arc) -> P {
    a.at_angle(a.sweep / 2.0)
}

/// A curve as a curve value (`{start, segments, closed}`, or `{circle}` for a full circle).
pub fn curve_value(c: &Curve) -> Value {
    if let [Piece::Arc(a)] = c.pieces.as_slice() {
        if c.closed && (a.sweep - TAU).abs() < 1e-9 {
            let mut circle = BTreeMap::new();
            circle.insert("centre".to_string(), point_value(a.c, true));
            circle.insert("radius".to_string(), Value::Number(a.r));
            let mut m = BTreeMap::new();
            m.insert("circle".to_string(), Value::Context(circle));
            return Value::Context(m);
        }
    }
    let segs = c
        .pieces
        .iter()
        .map(|p| {
            let mut f = BTreeMap::new();
            let kind = match p {
                Piece::Arc(a) => {
                    f.insert("through".to_string(), point_value(mid_point(a), c.plan));
                    "arc"
                }
                _ => "line",
            };
            f.insert("to".to_string(), point_value(p.end(), c.plan));
            let mut s = BTreeMap::new();
            s.insert(kind.to_string(), Value::Context(f));
            Value::Context(s)
        })
        .collect();
    let mut m = BTreeMap::new();
    m.insert("start".to_string(), point_value(c.start(), c.plan));
    m.insert("segments".to_string(), Value::List(segs));
    m.insert("closed".to_string(), Value::Bool(c.closed));
    Value::Context(m)
}

/// `offset(shape, distance[, join])` on curve values: a curve gives a curve (or `[]` where
/// nothing is left), a list of curves a list.
pub fn offset_value(shape: &Value, distance: f64, join: Join) -> Result<Value, String> {
    let one = is_one_curve(shape);
    let mut curves = Vec::new();
    read_shape(shape, &mut curves)?;
    let mut out = Vec::new();
    for c in &curves {
        out.extend(offset(c, distance, join)?);
    }
    let values: Vec<Value> = out.iter().map(curve_value).collect();
    Ok(match (one, values.len()) {
        (true, 1) => values.into_iter().next().expect("one"),
        _ => Value::List(values),
    })
}

/// Read the optional `join` argument.
pub fn join_of(v: Option<&Value>) -> Result<Join, String> {
    match v {
        None | Some(Value::Null) => Ok(Join::Mitre),
        Some(Value::String(s)) if s == "mitre" => Ok(Join::Mitre),
        Some(Value::String(s)) if s == "round" => Ok(Join::Round),
        Some(_) => Err("offset: join is \"mitre\" or \"round\"".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Scope, eval_str};

    fn ev(src: &str) -> Value {
        eval_str(src, &Scope::new()).unwrap()
    }
    fn num(src: &str) -> f64 {
        ev(src)
            .as_number()
            .unwrap_or_else(|| panic!("{src}: not a number"))
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} != {b}");
    }

    /// 1.2 m wide, straight sides up to 1.0 m, a half circle of radius 0.6 m on top.
    const ARCH: &str = "{start: [0, 0], segments: [{line: {to: [1.2, 0]}}, {line: {to: [1.2, 1.0]}}, {arc: {through: [0.6, 1.6], to: [0, 1.0]}}], closed: true}";
    const CIRCLE: &str = "{circle: {centre: [0.5, 0.5], radius: 0.5}}";
    const RECT: &str = "[[0, 0], [1, 0], [1, 2], [0, 2]]";

    #[test]
    fn bounds_follow_the_curve_not_its_points() {
        close(num(&format!("bounds({CIRCLE}).size[1]")), 1.0);
        close(num(&format!("bounds({CIRCLE}).min[1]")), 0.0);
        close(num(&format!("bounds({ARCH}).size[1]")), 1.2);
        close(num(&format!("bounds({ARCH}).size[2]")), 1.6);
        close(num(&format!("bounds({ARCH}).centre[2]")), 0.8);
        // Pointed arch: two arcs of radius 1 m centred on the opposite springing point.
        let h = 3f64.sqrt() / 2.0;
        // Right arc: centre (0, 1), radius 1, from (1, 1) up to the apex (0.5, 1 + h).
        let p = format!(
            "{{start: [0, 0], segments: [{{line: {{to: [1, 0]}}}}, {{line: {{to: [1, 1]}}}}, {{arc: {{through: [{}, {}], to: [0.5, {}]}}}}, {{arc: {{through: [{}, {}], to: [0, 1]}}}}], closed: true}}",
            (15f64).to_radians().cos(),
            1.0 + (15f64).to_radians().sin(),
            1.0 + h,
            1.0 - (15f64).to_radians().cos(),
            1.0 + (15f64).to_radians().sin(),
        );
        close(num(&format!("bounds({p}).size[2]")), 1.0 + h);
        // Quarter circle of radius 1 m from 90° to 180°.
        let q = "{start: [0, 1], segments: [{arc: {through: [-0.7071067811865476, 0.7071067811865476], to: [-1, 0]}}]}";
        close(num(&format!("bounds({q}).min[1]")), -1.0);
        close(num(&format!("bounds({q}).max[1]")), 0.0);
        close(num(&format!("bounds({q}).max[2]")), 1.0);
        close(num(&format!("bounds({q}).min[2]")), 0.0);
        // A list of shapes: the box of all of it.
        close(
            num(&format!(
                "bounds([{CIRCLE}, [[3, 3], [4, 3], [4, 4]]]).max[1]"
            )),
            4.0,
        );
        assert_eq!(ev("bounds([])"), Value::Null);
    }

    #[test]
    fn the_box_of_a_spline_is_not_the_box_of_its_controls() {
        // Cubic Bézier bulging to y = 0.75 · 4/3 · ... : controls at y = 1 give a peak at 0.75.
        let s = "{start: [0, 0], segments: [{spline: {controls: [[1, 1], [2, 1]], degree: 3, to: [3, 0]}}]}";
        close(num(&format!("bounds({s}).max[2]")), 0.75);
        close(num(&format!("bounds({s}).max[1]")), 3.0);
    }

    #[test]
    fn bounds_of_an_arc_in_3d() {
        let a = "{start: [-2, 0, 0], segments: [{arc: {through: [0, 0, 2], to: [2, 0, 0]}}]}";
        close(num(&format!("bounds({a}).max[3]")), 2.0);
        close(num(&format!("bounds({a}).size[2]")), 0.0);
    }

    #[test]
    fn offset_of_a_circle() {
        let r = format!("offset({CIRCLE}, -0.07)");
        close(num(&format!("{r}.circle.radius")), 0.43);
        close(num(&format!("area({r})")), 0.580880);
        close(num(&format!("area(offset({CIRCLE}, 0.1))")), PI * 0.36);
    }

    #[test]
    fn offset_of_the_round_arch_keeps_the_frame_the_same_width() {
        let inner = format!("offset({ARCH}, -0.07)");
        close(num(&format!("area({inner})")), 1.427037);
        close(num(&format!("area({ARCH})")), 1.765487);
        close(num(&format!("perimeter({ARCH})")), 5.084956);
        let segs = ev(&format!("{inner}.segments"));
        let segs = segs.as_list().unwrap();
        assert_eq!(segs.len(), 4, "sill, two sides and one arc");
        close(num(&format!("bounds({inner}).size[1]")), 1.06);
        close(num(&format!("bounds({inner}).size[2]")), 1.6 - 0.14);
        // Outwards: the arc grows to radius 0.67.
        close(num(&format!("bounds(offset({ARCH}, 0.07)).size[1]")), 1.34);
    }

    #[test]
    fn offset_of_a_rectangle() {
        close(num(&format!("area(offset({RECT}, -0.3))")), 0.56);
        close(num(&format!("area(offset({RECT}, 0.1))")), 2.64);
        close(num(&format!("area(offset({RECT}, 0.1, \"mitre\"))")), 2.64);
        close(
            num(&format!("area(offset({RECT}, 0.1, \"round\"))")),
            2.0 + 6.0 * 0.1 + PI * 0.01,
        );
        // A clockwise rectangle grows and shrinks the same way.
        close(
            num("area(offset([[0, 0], [0, 2], [1, 2], [1, 0]], -0.3))"),
            0.56,
        );
    }

    #[test]
    fn a_shape_with_nothing_left_is_empty() {
        assert_eq!(ev(&format!("offset({RECT}, -0.5)")), Value::List(vec![]));
        assert_eq!(ev(&format!("offset({RECT}, -0.6)")), Value::List(vec![]));
        assert_eq!(
            ev("offset({circle: {centre: [0, 0], radius: 0.5}}, -0.5)"),
            Value::List(vec![])
        );
        assert_eq!(ev(&format!("offset({ARCH}, -0.7)")), Value::List(vec![]));
    }

    #[test]
    fn an_open_arc_moves_to_the_left_of_travel() {
        let arc = "{start: [3, 0], segments: [{arc: {through: [0, 3], to: [-3, 0]}}]}";
        let o = ev(&format!("offset({arc}, 0.5)"));
        close(num(&format!("length({arc})")), 3.0 * PI);
        let o_len = {
            let Value::Context(_) = &o else {
                panic!("{o:?}")
            };
            let mut s = Scope::new();
            s.set("o", o.clone());
            eval_str("length(o)", &s).unwrap().as_number().unwrap()
        };
        close(o_len, 2.5 * PI);
        let mut s = Scope::new();
        s.set("o", o);
        let top = eval_str("point_at(o, length(o) / 2)", &s).unwrap();
        let t = top.as_list().unwrap();
        close(t[1].as_number().unwrap(), 2.5);
        // To the right it grows.
        close(num(&format!("length(offset({arc}, -0.5))")), 3.5 * PI);
    }

    #[test]
    fn bad_offsets_are_null() {
        let s = "{start: [0, 0], segments: [{spline: {controls: [[1, 1], [2, 1]], degree: 3, to: [3, 0]}}], closed: true}";
        assert_eq!(ev(&format!("offset({s}, 0.1)")), Value::Null);
        assert_eq!(ev(&format!("offset({RECT}, 0.1, \"bevel\")")), Value::Null);
        assert_eq!(ev("offset(3, 0.1)"), Value::Null);
    }
}
