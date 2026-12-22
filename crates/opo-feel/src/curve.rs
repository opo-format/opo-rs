//! Curve values (proposal 0012): lines, circular arcs and NURBS splines that join end to end,
//! and the queries made on them (`area`, `perimeter`, `length`, `point_at`, `divide`,
//! `count_by_spacing`).
//!
//! A curve value is one of
//!
//! - a list of points, read as straight lines (the shorthand every older object uses);
//! - a context `{start, segments: [{line: {to}} | {arc: {through, to}} | {spline: {controls,
//!   weights, degree, to}}], closed}`;
//! - a context `{circle: {centre, radius}}`, a full circle in plan, counter-clockwise from
//!   `[centre.x + radius, centre.y]`.
//!
//! Points are `[x, y]` (plan, z = 0) or `[x, y, z]`. Everything here works on the true curve:
//! an arc stays an arc, its length is `r·θ` and its area the circular segment's.

use std::f64::consts::{PI, TAU};

use crate::value::Value;

/// A point in space.
pub type P = [f64; 3];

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
fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn dist(a: P, b: P) -> f64 {
    norm(sub(a, b))
}

/// A circular arc: `point(θ) = c + r (cos θ · e1 + sin θ · e2)` for θ from 0 to `sweep`
/// (radians, 0 < sweep ≤ 2π). `e1` runs from the centre to the start; `e2 = n × e1`.
#[derive(Debug, Clone, PartialEq)]
pub struct Arc {
    /// Centre.
    pub c: P,
    /// Unit vector from the centre to the start point.
    pub e1: P,
    /// Unit vector a quarter turn from `e1` in the direction of travel.
    pub e2: P,
    /// Radius.
    pub r: f64,
    /// Angle turned, radians.
    pub sweep: f64,
}

impl Arc {
    /// The point after turning by `theta` radians.
    pub fn at_angle(&self, theta: f64) -> P {
        let (s, c) = theta.sin_cos();
        add(
            self.c,
            scale(add(scale(self.e1, c), scale(self.e2, s)), self.r),
        )
    }

    /// The normal `e1 × e2` (the arc turns counter-clockwise about it).
    pub fn normal(&self) -> P {
        cross(self.e1, self.e2)
    }

    /// For an arc in a horizontal plane: the angle of the start in plan, and the signed sweep
    /// (positive counter-clockwise seen from +z), both radians.
    pub fn plan_angles(&self) -> (f64, f64) {
        let start = self.e1[1].atan2(self.e1[0]);
        if self.normal()[2] >= 0.0 {
            (start, self.sweep)
        } else {
            (start, -self.sweep)
        }
    }
}

/// A NURBS curve in homogeneous coordinates `(w·x, w·y, w·z, w)`, clamped.
#[derive(Debug, Clone, PartialEq)]
pub struct Spline {
    /// Degree.
    pub degree: usize,
    /// Knots (`points + degree + 1` of them).
    pub knots: Vec<f64>,
    /// Control points as `(w·x, w·y, w·z, w)`.
    pub hom: Vec<[f64; 4]>,
}

impl Spline {
    /// Control points in space.
    pub fn points(&self) -> Vec<P> {
        self.hom
            .iter()
            .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
            .collect()
    }

    /// Weights.
    pub fn weights(&self) -> Vec<f64> {
        self.hom.iter().map(|h| h[3]).collect()
    }

    fn span(&self, t: f64) -> usize {
        let n = self.hom.len();
        let p = self.degree;
        let mut k = p;
        while k + 1 < n && self.knots[k + 1] <= t {
            k += 1;
        }
        k
    }

    fn eval_hom(degree: usize, knots: &[f64], hom: &[[f64; 4]], t: f64) -> [f64; 4] {
        let n = hom.len();
        let p = degree;
        let t = t.clamp(knots[p], knots[n]);
        let mut k = p;
        while k + 1 < n && knots[k + 1] <= t {
            k += 1;
        }
        // The working points: on the stack for the usual degrees, no allocation per evaluation.
        let mut stack = [[0.0; 4]; 8];
        let mut heap: Vec<[f64; 4]>;
        let d: &mut [[f64; 4]] = if p < 8 {
            for j in 0..=p {
                stack[j] = hom[k - p + j];
            }
            &mut stack[..=p]
        } else {
            heap = (0..=p).map(|j| hom[k - p + j]).collect();
            &mut heap
        };
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = k - p + j;
                let den = knots[i + p - r + 1] - knots[i];
                let a = if den.abs() < 1e-15 {
                    0.0
                } else {
                    (t - knots[i]) / den
                };
                let prev = d[j - 1];
                for (x, q) in d[j].iter_mut().zip(prev) {
                    *x = (1.0 - a) * q + a * *x;
                }
            }
        }
        d[p]
    }

    /// The point at parameter `t`.
    pub fn point(&self, t: f64) -> P {
        let h = Self::eval_hom(self.degree, &self.knots, &self.hom, t);
        [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
    }

    /// The derivative at `t`, by the homogeneous derivative curve (quotient rule).
    pub fn derivative(&self, t: f64) -> P {
        let p = self.degree;
        if p == 0 {
            return [0.0; 3];
        }
        let q: Vec<[f64; 4]> = (0..self.hom.len() - 1)
            .map(|i| {
                let den = self.knots[i + p + 1] - self.knots[i + 1];
                let f = if den.abs() < 1e-15 {
                    0.0
                } else {
                    p as f64 / den
                };
                let mut d = [0.0; 4];
                for (k, x) in d.iter_mut().enumerate() {
                    *x = f * (self.hom[i + 1][k] - self.hom[i][k]);
                }
                d
            })
            .collect();
        let dk = &self.knots[1..self.knots.len() - 1];
        let dh = Self::eval_hom(p - 1, dk, &q, t);
        let h = Self::eval_hom(p, &self.knots, &self.hom, t);
        let w = h[3];
        let c = [h[0] / w, h[1] / w, h[2] / w];
        [
            (dh[0] - dh[3] * c[0]) / w,
            (dh[1] - dh[3] * c[1]) / w,
            (dh[2] - dh[3] * c[2]) / w,
        ]
    }

    /// `½ ∫ p × p′ dt` over the curve: summed over a closed loop, the vector area (its length
    /// is the area, its direction the normal of a flat loop turning counter-clockwise).
    pub fn half_cross_integral(&self) -> P {
        // A clamped polyline (degree 1, unit weights) is a line from each control point to the
        // next: `½ ∫ p × p′ dt` over it is `½ p × q`, exactly and with no integration.
        let n = self.hom.len();
        let k = &self.knots;
        if self.degree == 1
            && n >= 2
            && k.len() == n + 2
            && k[0] == k[1]
            && k[n] == k[n + 1]
            && self.hom.iter().all(|h| h[3] == 1.0)
        {
            let mut t = [0.0; 3];
            for w in self.hom.windows(2) {
                let c = cross([w[0][0], w[0][1], w[0][2]], [w[1][0], w[1][1], w[1][2]]);
                for i in 0..3 {
                    t[i] += c[i] / 2.0;
                }
            }
            return t;
        }
        let comp = |k: usize| -> f64 {
            self.spans()
                .into_iter()
                .map(|(lo, hi)| {
                    integrate(lo, hi, 8, &|t| {
                        let (p, d) = (self.point(t), self.derivative(t));
                        cross(p, d)[k] / 2.0
                    })
                })
                .sum()
        };
        [comp(0), comp(1), comp(2)]
    }

    /// Distinct knot values: the spans between them are polynomial (or rational) pieces.
    pub fn spans(&self) -> Vec<(f64, f64)> {
        let (lo, hi) = (self.knots[self.degree], self.knots[self.hom.len()]);
        let mut out = Vec::new();
        let mut prev = lo;
        for &k in &self.knots[self.degree + 1..self.hom.len()] {
            if k > prev + 1e-15 {
                out.push((prev, k));
                prev = k;
            }
        }
        if hi > prev + 1e-15 {
            out.push((prev, hi));
        }
        let _ = self.span(lo);
        out
    }
}

/// Gauss–Legendre nodes and weights on [-1, 1], 10 points.
const GL: [(f64, f64); 5] = [
    (0.148_874_338_981_631_2, 0.295_524_224_714_752_9),
    (0.433_395_394_129_247_2, 0.269_266_719_309_996_35),
    (0.679_409_568_299_024_4, 0.219_086_362_515_982_04),
    (0.865_063_366_688_984_5, 0.149_451_349_150_580_6),
    (0.973_906_528_517_171_7, 0.066_671_344_308_688_14),
];

/// Integrate `f` over [a, b] in `n` panels of 10-point Gauss–Legendre.
fn integrate(a: f64, b: f64, n: usize, f: &impl Fn(f64) -> f64) -> f64 {
    let h = (b - a) / n as f64;
    let mut total = 0.0;
    for i in 0..n {
        let (lo, hi) = (a + h * i as f64, a + h * (i + 1) as f64);
        let (m, r) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
        for (x, w) in GL {
            total += w * r * (f(m + r * x) + f(m - r * x));
        }
    }
    total
}

/// One piece of a curve.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    /// A straight line.
    Line {
        /// Start.
        a: P,
        /// End.
        b: P,
    },
    /// A circular arc.
    Arc(Arc),
    /// A NURBS curve.
    Spline(Spline),
}

impl Piece {
    /// Start point.
    pub fn start(&self) -> P {
        match self {
            Piece::Line { a, .. } => *a,
            Piece::Arc(a) => a.at_angle(0.0),
            Piece::Spline(s) => s.point(s.knots[s.degree]),
        }
    }

    /// End point.
    pub fn end(&self) -> P {
        match self {
            Piece::Line { b, .. } => *b,
            Piece::Arc(a) => a.at_angle(a.sweep),
            Piece::Spline(s) => s.point(s.knots[s.hom.len()]),
        }
    }

    /// Length along the curve.
    pub fn length(&self) -> f64 {
        match self {
            Piece::Line { a, b } => dist(*a, *b),
            Piece::Arc(a) => a.r * a.sweep,
            Piece::Spline(s) => s
                .spans()
                .into_iter()
                .map(|(lo, hi)| integrate(lo, hi, 8, &|t| norm(s.derivative(t))))
                .sum(),
        }
    }

    /// The contribution of this piece to the area of a loop in plan, `½ ∮ (x dy − y dx)`
    /// (positive for a counter-clockwise loop).
    pub fn plan_area_term(&self) -> f64 {
        match self {
            Piece::Line { a, b } => (a[0] * b[1] - b[0] * a[1]) / 2.0,
            Piece::Arc(a) => {
                let nz = a.normal()[2];
                let d = a.sweep;
                let (c, e1, e2) = (a.c, a.e1, a.e2);
                let one_minus_cos = 1.0 - d.cos();
                let sin = d.sin();
                let lin = c[0] * (-e1[1] * one_minus_cos + e2[1] * sin)
                    - c[1] * (-e1[0] * one_minus_cos + e2[0] * sin);
                (a.r * a.r * nz * d + a.r * lin) / 2.0
            }
            Piece::Spline(s) => s
                .spans()
                .into_iter()
                .map(|(lo, hi)| {
                    integrate(lo, hi, 8, &|t| {
                        let (p, d) = (s.point(t), s.derivative(t));
                        (p[0] * d[1] - p[1] * d[0]) / 2.0
                    })
                })
                .sum(),
        }
    }

    /// The point at a distance `s` (0 ≤ s ≤ length) from the start.
    pub fn point_at(&self, s: f64) -> P {
        let len = self.length();
        let s = s.clamp(0.0, len);
        match self {
            Piece::Line { a, b } => {
                if len < 1e-15 {
                    *a
                } else {
                    add(*a, scale(sub(*b, *a), s / len))
                }
            }
            Piece::Arc(a) => a.at_angle(s / a.r),
            Piece::Spline(sp) => {
                // Walk the spans, then bisect on the arc length inside the span.
                let mut left = s;
                for (lo, hi) in sp.spans() {
                    let l = integrate(lo, hi, 8, &|t| norm(sp.derivative(t)));
                    if left <= l + 1e-15 {
                        let (mut a, mut b) = (lo, hi);
                        for _ in 0..80 {
                            let m = (a + b) / 2.0;
                            let lm = integrate(lo, m, 4, &|t| norm(sp.derivative(t)));
                            if lm < left {
                                a = m;
                            } else {
                                b = m;
                            }
                        }
                        return sp.point((a + b) / 2.0);
                    }
                    left -= l;
                }
                self.end()
            }
        }
    }

    /// Points along the piece, from start to end (both included), no further apart from the
    /// true curve than `sag` metres.
    pub fn tessellate(&self, sag: f64) -> Vec<P> {
        match self {
            Piece::Line { a, b } => vec![*a, *b],
            Piece::Arc(a) => {
                let step = if sag >= a.r {
                    PI / 2.0
                } else {
                    2.0 * (1.0 - sag / a.r).acos()
                };
                let n = ((a.sweep / step).ceil() as usize).max(2);
                (0..=n)
                    .map(|i| {
                        if i == n {
                            self.end()
                        } else {
                            a.at_angle(a.sweep * i as f64 / n as f64)
                        }
                    })
                    .collect()
            }
            Piece::Spline(s) => {
                let per = 24 * s.degree.max(1);
                let mut out = vec![self.start()];
                for (lo, hi) in s.spans() {
                    for i in 1..=per {
                        out.push(s.point(lo + (hi - lo) * i as f64 / per as f64));
                    }
                }
                out
            }
        }
    }
}

/// A curve: pieces that join end to end.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    /// The pieces, in order of travel.
    pub pieces: Vec<Piece>,
    /// Whether the last piece ends where the first starts.
    pub closed: bool,
    /// Whether every point was given as `[x, y]`.
    pub plan: bool,
}

/// An error in a curve value, in words.
pub type CurveError = String;

fn point(v: &Value, what: &str) -> Result<(P, bool), CurveError> {
    let l = v
        .as_list()
        .ok_or_else(|| format!("{what} must be a point [x, y] or [x, y, z]"))?;
    let n: Option<Vec<f64>> = l.iter().map(Value::as_number).collect();
    match n.as_deref() {
        Some([x, y]) if x.is_finite() && y.is_finite() => Ok(([*x, *y, 0.0], true)),
        Some([x, y, z]) if [x, y, z].iter().all(|c| c.is_finite()) => Ok(([*x, *y, *z], false)),
        _ => Err(format!("{what} must be a point [x, y] or [x, y, z]")),
    }
}

fn field<'a>(
    c: &'a std::collections::BTreeMap<String, Value>,
    names: &[&str],
) -> Option<&'a Value> {
    names.iter().find_map(|n| c.get(*n))
}

/// The arc through three points.
fn arc_through(a: P, m: P, e: P) -> Result<Arc, CurveError> {
    let (u, v) = (sub(m, a), sub(e, a));
    let w = cross(u, v);
    let w2 = dot(w, w);
    let scale2 = dot(u, u) * dot(v, v);
    if w2 <= 1e-18 * scale2.max(1e-30) || w2 < 1e-24 {
        return Err("an arc's middle point is on the line between its ends".into());
    }
    let centre = add(
        a,
        scale(
            add(scale(cross(v, w), dot(u, u)), scale(cross(w, u), dot(v, v))),
            1.0 / (2.0 * w2),
        ),
    );
    let r = dist(a, centre);
    let e1 = scale(sub(a, centre), 1.0 / r);
    let n = scale(w, 1.0 / w2.sqrt());
    let e2 = cross(n, e1);
    let d = sub(e, centre);
    let mut sweep = dot(d, e2).atan2(dot(d, e1));
    if sweep < 0.0 {
        sweep += TAU;
    }
    if sweep < 1e-12 {
        return Err("an arc's ends are the same point".into());
    }
    Ok(Arc {
        c: centre,
        e1,
        e2,
        r,
        sweep,
    })
}

fn spline_through(
    start: P,
    controls: &[P],
    weights: Option<&[f64]>,
    degree: usize,
    end: P,
) -> Result<Spline, CurveError> {
    let mut pts = vec![start];
    pts.extend_from_slice(controls);
    pts.push(end);
    let n = pts.len();
    if degree < 1 || n < degree + 1 {
        return Err(format!(
            "a spline of degree {degree} needs at least {} control points in all (start, controls, end)",
            degree + 1
        ));
    }
    let mut w = vec![1.0; n];
    if let Some(ws) = weights {
        if ws.len() != controls.len() {
            return Err("a spline needs one weight for each of its controls".into());
        }
        if ws.iter().any(|x| *x <= 0.0 || !x.is_finite()) {
            return Err("spline weights must be above zero".into());
        }
        w[1..n - 1].copy_from_slice(ws);
    }
    let interior = n - degree - 1;
    let mut knots = vec![0.0; degree + 1];
    for i in 1..=interior {
        knots.push(i as f64 / (interior + 1) as f64);
    }
    knots.extend(vec![1.0; degree + 1]);
    let hom = pts
        .iter()
        .zip(&w)
        .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w])
        .collect();
    Ok(Spline { degree, knots, hom })
}

impl Curve {
    /// Read a curve value. `closed` is the default for a value that does not say (a point
    /// list, a context without `closed`).
    pub fn from_value(v: &Value, closed: bool) -> Result<Curve, CurveError> {
        Curve::from_value_rounded(v, closed).map(|(c, _)| c)
    }

    /// Read a curve value, and for a wall path of lines (`type: path`) what its
    /// `corner_radius` did to it (proposal 0026): where the drawn vertices are, and the corners
    /// that were rounded or reduced. `None` for any other value.
    pub fn from_value_rounded(
        v: &Value,
        closed: bool,
    ) -> Result<(Curve, Option<crate::fillet::Rounding>), CurveError> {
        if let Value::Context(c) = v {
            if c.get("type") == Some(&Value::String("path".into())) {
                return Curve::wall_path(c);
            }
        }
        let curve = Curve::read(v, closed)?;
        Ok((curve, None))
    }

    fn read(v: &Value, closed: bool) -> Result<Curve, CurveError> {
        match v {
            Value::List(l) => Curve::from_points(l, closed),
            Value::Context(c) => {
                if let Some(Value::Context(circle)) = c.get("circle") {
                    return Curve::circle(circle);
                }
                let start_v = c
                    .get("start")
                    .ok_or("a curve needs a list of points, or `start` and `segments`")?;
                let (start, mut plan) = point(start_v, "start")?;
                let segs = c
                    .get("segments")
                    .and_then(Value::as_list)
                    .ok_or("a curve needs `segments`")?;
                if segs.is_empty() {
                    return Err("a curve needs at least one segment".into());
                }
                let closed = match c.get("closed") {
                    Some(Value::Bool(b)) => *b,
                    None | Some(Value::Null) => closed,
                    Some(_) => return Err("`closed` must be true or false".into()),
                };
                let mut pieces: Vec<Piece> = Vec::new();
                let mut at = start;
                for (i, seg) in segs.iter().enumerate() {
                    let Value::Context(sc) = seg else {
                        return Err(format!("segment {} must be line, arc or spline", i + 1));
                    };
                    let mut kinds = sc.keys().filter(|k| ["line", "arc", "spline"].contains(&k.as_str()));
                    let (Some(kind), None) = (kinds.next(), kinds.next()) else {
                        return Err(format!(
                            "segment {} must be exactly one of line, arc or spline",
                            i + 1
                        ));
                    };
                    let Some(Value::Context(f)) = sc.get(kind) else {
                        return Err(format!("segment {}: `{kind}` needs its fields", i + 1));
                    };
                    let to_v = f
                        .get("to")
                        .ok_or_else(|| format!("segment {}: `{kind}` needs `to`", i + 1))?;
                    let (to, p) = point(to_v, "to")?;
                    plan &= p;
                    let piece = match kind.as_str() {
                        "line" => Piece::Line { a: at, b: to },
                        "arc" => {
                            let (m, p) = point(
                                f.get("through")
                                    .ok_or_else(|| format!("segment {}: `arc` needs `through`", i + 1))?,
                                "through",
                            )?;
                            plan &= p;
                            Piece::Arc(
                                arc_through(at, m, to).map_err(|e| format!("segment {}: {e}", i + 1))?,
                            )
                        }
                        _ => {
                            let controls: Vec<P> = f
                                .get("controls")
                                .and_then(Value::as_list)
                                .ok_or_else(|| format!("segment {}: `spline` needs `controls`", i + 1))?
                                .iter()
                                .map(|p| point(p, "a control point").map(|(q, _)| q))
                                .collect::<Result<_, _>>()?;
                            let weights: Option<Vec<f64>> = match f.get("weights") {
                                None | Some(Value::Null) => None,
                                Some(Value::List(ws)) => Some(
                                    ws.iter()
                                        .map(|w| w.as_number().ok_or("weights are numbers"))
                                        .collect::<Result<_, _>>()?,
                                ),
                                Some(_) => return Err("`weights` must be a list".into()),
                            };
                            let degree = match f.get("degree") {
                                None | Some(Value::Null) => 3,
                                Some(Value::Number(d)) if *d >= 1.0 && d.fract() == 0.0 => *d as usize,
                                Some(_) => return Err("`degree` must be a whole number from 1".into()),
                            };
                            Piece::Spline(
                                spline_through(at, &controls, weights.as_deref(), degree, to)
                                    .map_err(|e| format!("segment {}: {e}", i + 1))?,
                            )
                        }
                    };
                    if piece.length() < 1e-12 {
                        return Err(format!("segment {} has no length", i + 1));
                    }
                    at = to;
                    pieces.push(piece);
                }
                if closed && dist(at, start) > 1e-9 {
                    pieces.push(Piece::Line { a: at, b: start });
                }
                Ok(Curve {
                    pieces,
                    closed,
                    plan,
                })
            }
            _ => Err("a curve is a list of points, or a context with `start` and `segments`, or a `circle`".into()),
        }
    }

    fn from_points(l: &[Value], closed: bool) -> Result<Curve, CurveError> {
        let mut plan = true;
        let mut pts: Vec<P> = Vec::with_capacity(l.len());
        for (i, p) in l.iter().enumerate() {
            let (q, pl) = point(p, &format!("point {}", i + 1))?;
            plan &= pl;
            pts.push(q);
        }
        if closed && pts.len() > 1 && dist(pts[0], pts[pts.len() - 1]) < 1e-12 {
            pts.pop();
        }
        if pts.len() < 2 {
            return Err("a curve needs at least two points".into());
        }
        let n = pts.len();
        let last = if closed { n } else { n - 1 };
        let pieces = (0..last)
            .map(|i| Piece::Line {
                a: pts[i],
                b: pts[(i + 1) % n],
            })
            .filter(|p| p.length() > 1e-12)
            .collect();
        Ok(Curve {
            pieces,
            closed,
            plan,
        })
    }

    /// A wall path (proposal 0013): `{type: "path", closed, segments}` with `{line: {start, end}}`
    /// and `{arc: {start, end, center, ccw}}` segments. An arc whose start equals its end is a
    /// full circle. Each segment starts where the one before ends (to 1e-6 m).
    fn wall_path(
        c: &std::collections::BTreeMap<String, Value>,
    ) -> Result<(Curve, Option<crate::fillet::Rounding>), CurveError> {
        let segs = c
            .get("segments")
            .and_then(Value::as_list)
            .ok_or("a path needs `segments`")?;
        let closed = matches!(c.get("closed"), Some(Value::Bool(true)));
        let mut pieces: Vec<Piece> = Vec::new();
        for (i, seg) in segs.iter().enumerate() {
            let n = i + 1;
            let Value::Context(sc) = seg else {
                return Err(format!("segment {n} must be a line or an arc"));
            };
            let (kind, f) = match (sc.get("line"), sc.get("arc")) {
                (Some(Value::Context(f)), None) => ("line", f),
                (None, Some(Value::Context(f))) => ("arc", f),
                _ => return Err(format!("segment {n} must be exactly one of line or arc")),
            };
            let pt = |k: &str| -> Result<P, CurveError> {
                let v = f
                    .get(k)
                    .ok_or_else(|| format!("segment {n}: `{kind}` needs `{k}`"))?;
                let (q, plan) = point(v, k)?;
                if !plan {
                    return Err(format!("segment {n}: a wall path is flat: use [x, y]"));
                }
                Ok(q)
            };
            let (a, b) = (pt("start")?, pt("end")?);
            if let Some(prev) = pieces.last() {
                if dist(prev.end(), a) > 1e-6 {
                    return Err(format!("segment {n} does not start where segment {i} ends"));
                }
            }
            let piece = if kind == "line" {
                Piece::Line { a, b }
            } else {
                let centre = pt("center")?;
                let ccw = match f.get("ccw") {
                    Some(Value::Bool(v)) => *v,
                    _ => return Err(format!("segment {n}: `arc` needs `ccw` (true or false)")),
                };
                let (ra, rb) = (dist(a, centre), dist(b, centre));
                if ra < 1e-9 || (ra - rb).abs() > 1e-6 {
                    return Err(format!(
                        "segment {n}: the ends of an arc must be the same distance from its centre"
                    ));
                }
                let e1 = scale(sub(a, centre), 1.0 / ra);
                let nz = if ccw { 1.0 } else { -1.0 };
                let e2 = [-nz * e1[1], nz * e1[0], 0.0];
                let d = sub(b, centre);
                let mut sweep = dot(d, e2).atan2(dot(d, e1));
                if sweep < 0.0 {
                    sweep += TAU;
                }
                if dist(a, b) < 1e-9 {
                    sweep = TAU;
                }
                Piece::Arc(Arc {
                    c: centre,
                    e1,
                    e2,
                    r: ra,
                    sweep,
                })
            };
            if piece.length() < 1e-9 {
                return Err(format!("segment {n} has no length"));
            }
            pieces.push(piece);
        }
        if pieces.is_empty() {
            return Err("a path needs at least one segment".into());
        }
        if closed {
            let (s, e) = (pieces[0].start(), pieces[pieces.len() - 1].end());
            if dist(s, e) > 1e-6 {
                return Err("a closed path must end where it starts".into());
            }
        }
        // Rounded corners (proposal 0026): a path of lines may carry `corner_radius`.
        let radii = match c.get("corner_radius") {
            None | Some(Value::Null) => None,
            Some(Value::Number(r)) => Some(vec![*r]),
            Some(Value::List(l)) => Some(
                l.iter()
                    .map(|r| r.as_number().ok_or("`corner_radius` must be numbers"))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Some(_) => return Err("`corner_radius` must be a number or a list of numbers".into()),
        };
        let all_lines = pieces.iter().all(|p| matches!(p, Piece::Line { .. }));
        if radii.is_some() && !all_lines {
            return Err(
                "`corner_radius` is for a path of lines; draw the arcs of a path with arcs".into(),
            );
        }
        if !all_lines {
            return Ok((
                Curve {
                    pieces,
                    closed,
                    plan: true,
                },
                None,
            ));
        }
        let mut points: Vec<P> = pieces.iter().map(Piece::start).collect();
        if !closed {
            points.push(pieces[pieces.len() - 1].end());
        }
        let corners = if closed {
            points.len()
        } else {
            points.len() - 1
        };
        let radii = match radii {
            None => vec![0.0; corners.saturating_sub(if closed { 0 } else { 1 })],
            Some(r) if r.len() == 1 => {
                vec![r[0]; corners.saturating_sub(if closed { 0 } else { 1 })]
            }
            Some(r) => r,
        };
        let (pieces, rounding) = crate::fillet::round(&points, closed, &radii)?;
        Ok((
            Curve {
                pieces,
                closed,
                plan: true,
            },
            Some(rounding),
        ))
    }

    fn circle(c: &std::collections::BTreeMap<String, Value>) -> Result<Curve, CurveError> {
        let (centre, _) = point(
            field(c, &["centre", "center"]).ok_or("a circle needs `centre`")?,
            "centre",
        )?;
        let r = field(c, &["radius"])
            .and_then(Value::as_number)
            .filter(|r| *r > 0.0 && r.is_finite())
            .ok_or("a circle needs a `radius` above zero")?;
        Ok(Curve {
            pieces: vec![Piece::Arc(Arc {
                c: centre,
                e1: [1.0, 0.0, 0.0],
                e2: [0.0, 1.0, 0.0],
                r,
                sweep: TAU,
            })],
            closed: true,
            plan: true,
        })
    }

    /// Whether every piece is a straight line.
    pub fn straight(&self) -> bool {
        self.pieces.iter().all(|p| matches!(p, Piece::Line { .. }))
    }

    /// Start of the curve.
    pub fn start(&self) -> P {
        self.pieces[0].start()
    }

    /// Total length (for a closed curve, the perimeter).
    pub fn length(&self) -> f64 {
        self.pieces.iter().map(Piece::length).sum()
    }

    /// The area inside a closed curve in plan (absolute value), `None` if the curve is not
    /// flat in plan.
    pub fn area(&self) -> Option<f64> {
        if self.pieces.iter().any(|p| match p {
            Piece::Line { a, b } => (a[2] - b[2]).abs() > 1e-12,
            Piece::Arc(a) => a.normal()[2].abs() < 1.0 - 1e-9,
            Piece::Spline(s) => s.points().iter().any(|q| q[2].abs() > 1e-12),
        }) {
            return None;
        }
        Some(
            self.pieces
                .iter()
                .map(Piece::plan_area_term)
                .sum::<f64>()
                .abs(),
        )
    }

    /// The point at a distance `s` along the curve (clamped to its ends).
    pub fn point_at(&self, s: f64) -> P {
        let mut left = s.max(0.0);
        for piece in &self.pieces {
            let l = piece.length();
            if left <= l + 1e-12 {
                return piece.point_at(left);
            }
            left -= l;
        }
        self.pieces[self.pieces.len() - 1].end()
    }

    /// `n + 1` points at equal lengths along the curve, from start to end.
    pub fn divide(&self, n: usize) -> Vec<P> {
        let total = self.length();
        (0..=n)
            .map(|i| {
                if i == n {
                    self.pieces[self.pieces.len() - 1].end()
                } else {
                    self.point_at(total * i as f64 / n as f64)
                }
            })
            .collect()
    }

    /// The part of the curve between the lengths `from` and `to` from its start (proposal
    /// 0015): lines stay lines, arcs stay arcs about the same centre. `None` unless
    /// `0 ≤ from < to ≤ length`, or where a piece cut is a spline (cut splines are not
    /// defined yet). The result is open.
    pub fn sub(&self, from: f64, to: f64) -> Option<Curve> {
        let total = self.length();
        let eps = 1e-9;
        if !(from.is_finite() && to.is_finite())
            || from < -eps
            || to > total + eps
            || to - from <= 1e-12
        {
            return None;
        }
        let (from, to) = (from.max(0.0), to.min(total));
        let mut pieces = Vec::new();
        let mut at = 0.0;
        for piece in &self.pieces {
            let l = piece.length();
            let (lo, hi) = (from.max(at) - at, to.min(at + l) - at);
            at += l;
            if hi - lo <= 1e-12 {
                continue;
            }
            let whole = lo <= 1e-12 && hi >= l - 1e-12;
            pieces.push(match piece {
                Piece::Line { a, b } => {
                    let d = scale(sub(*b, *a), 1.0 / l);
                    Piece::Line {
                        a: if lo <= 1e-12 {
                            *a
                        } else {
                            add(*a, scale(d, lo))
                        },
                        b: if hi >= l - 1e-12 {
                            *b
                        } else {
                            add(*a, scale(d, hi))
                        },
                    }
                }
                Piece::Arc(a) => {
                    let t0 = lo / a.r;
                    let (s, c) = t0.sin_cos();
                    Piece::Arc(Arc {
                        c: a.c,
                        e1: add(scale(a.e1, c), scale(a.e2, s)),
                        e2: add(scale(a.e1, -s), scale(a.e2, c)),
                        r: a.r,
                        sweep: if whole { a.sweep } else { (hi - lo) / a.r },
                    })
                }
                Piece::Spline(_) if whole => piece.clone(),
                Piece::Spline(_) => return None,
            });
        }
        (!pieces.is_empty()).then_some(Curve {
            pieces,
            closed: false,
            plan: self.plan,
        })
    }

    /// The curve as a curve value: a context `{start, segments}` of lines and arcs. `None`
    /// for a curve with a spline.
    pub fn to_value(&self) -> Option<Value> {
        use std::collections::BTreeMap;
        let pt = |p: P| point_value(p, self.plan);
        let one = |k: &str, f: BTreeMap<String, Value>| {
            Value::Context(BTreeMap::from([(k.to_string(), Value::Context(f))]))
        };
        let mut segments = Vec::new();
        for piece in &self.pieces {
            segments.push(match piece {
                Piece::Line { b, .. } => one("line", BTreeMap::from([("to".to_string(), pt(*b))])),
                Piece::Arc(a) => one(
                    "arc",
                    BTreeMap::from([
                        ("through".to_string(), pt(a.at_angle(a.sweep / 2.0))),
                        ("to".to_string(), pt(a.at_angle(a.sweep))),
                    ]),
                ),
                Piece::Spline(_) => return None,
            });
        }
        Some(Value::Context(BTreeMap::from([
            ("start".to_string(), pt(self.start())),
            ("segments".to_string(), Value::List(segments)),
        ])))
    }

    /// The curve as a chain of points no further than `sag` metres from the true curve (a
    /// closed curve ends at its first point).
    pub fn polyline(&self, sag: f64) -> Vec<P> {
        let mut out: Vec<P> = Vec::new();
        for piece in &self.pieces {
            let pts = piece.tessellate(sag);
            if out.is_empty() {
                out.extend(pts);
            } else {
                out.extend(pts.into_iter().skip(1));
            }
        }
        out
    }

    /// The unit tangent at a distance `s` along the curve.
    pub fn tangent_at(&self, s: f64) -> P {
        let h = 1e-6_f64.max(self.length() * 1e-9);
        let total = self.length();
        let (a, b) = ((s - h).max(0.0), (s + h).min(total));
        let d = sub(self.point_at(b), self.point_at(a));
        let n = norm(d);
        if n < 1e-15 {
            [1.0, 0.0, 0.0]
        } else {
            scale(d, 1.0 / n)
        }
    }
}

fn point_value(p: P, plan: bool) -> Value {
    let mut v = vec![Value::Number(p[0]), Value::Number(p[1])];
    if !plan {
        v.push(Value::Number(p[2]));
    }
    Value::List(v)
}

fn parse(args: &[Value], closed: bool) -> Option<Curve> {
    Curve::from_value(args.first()?, closed).ok()
}

/// The curve functions: `area(loop)`, `perimeter(loop)`, `length(curve)`, `point_at(curve, s)`,
/// `divide(curve, n)`, `sub_curve(curve, from, to)` and `count_by_spacing(curve, max)`. An argument that is no curve, or
/// a loop without an area in plan, gives `null`.
pub(crate) fn call(name: &str, args: &[Value]) -> Value {
    match name {
        "area" => parse(args, true)
            .and_then(|c| c.area())
            .map_or(Value::Null, Value::Number),
        "perimeter" => parse(args, true).map_or(Value::Null, |c| Value::Number(c.length())),
        "length" => parse(args, false).map_or(Value::Null, |c| Value::Number(c.length())),
        "point_at" => match (parse(args, false), args.get(1).and_then(Value::as_number)) {
            (Some(c), Some(s)) if s.is_finite() => point_value(c.point_at(s), c.plan),
            _ => Value::Null,
        },
        "divide" => match (parse(args, false), args.get(1).and_then(Value::as_number)) {
            (Some(c), Some(n)) if n >= 1.0 && n.fract() == 0.0 => Value::List(
                c.divide(n as usize)
                    .into_iter()
                    .map(|p| point_value(p, c.plan))
                    .collect(),
            ),
            _ => Value::Null,
        },
        "sub_curve" => match (
            parse(args, false),
            args.get(1).and_then(Value::as_number),
            args.get(2).and_then(Value::as_number),
        ) {
            (Some(c), Some(a), Some(b)) => c
                .sub(a, b)
                .and_then(|c| c.to_value())
                .unwrap_or(Value::Null),
            _ => Value::Null,
        },
        "count_by_spacing" => match (parse(args, false), args.get(1).and_then(Value::as_number)) {
            (Some(c), Some(max)) if max > 0.0 => {
                Value::Number(((c.length() / max) - 1e-9).ceil().max(1.0))
            }
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_polyline_has_its_vector_area_without_integration() {
        let loop_of = |w: f64| Spline {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            hom: vec![
                [0.0, 0.0, 0.0, 1.0],
                [2.0, 0.0, 0.0, 1.0],
                [2.0, 3.0, 0.0, w],
                [0.0, 3.0, 0.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        };
        let fast = loop_of(1.0).half_cross_integral();
        assert_eq!(fast, [0.0, 0.0, 6.0]);
        // The same loop through the general integration (a weight that is not exactly 1).
        let slow = loop_of(1.0 + 1e-13).half_cross_integral();
        for i in 0..3 {
            assert!((fast[i] - slow[i]).abs() < 1e-9);
        }
    }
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

    const ROUND: &str = "{start: [3, 0], segments: [{arc: {through: [0, 3], to: [-3, 0]}}, {arc: {through: [0, -3], to: [3, 0]}}], closed: true}";

    #[test]
    fn a_circle_has_the_area_and_perimeter_of_a_circle() {
        let a = num("area({circle: {centre: [1, 2], radius: 3}})");
        assert!((a - 28.274333882308138).abs() < 1e-12, "{a}");
        let p = num("perimeter({circle: {centre: [0, 0], radius: 3}})");
        assert!((p - 18.84955592153876).abs() < 1e-12, "{p}");
        // Two half-circle arcs give the same circle, wherever it is.
        let a2 = num(&format!("area({ROUND})"));
        assert!((a2 - 28.274333882308138).abs() < 1e-12, "{a2}");
        let a3 = num(
            "area({start: [13, 5], segments: [{arc: {through: [10, 8], to: [7, 5]}}, {arc: {through: [10, 2], to: [13, 5]}}], closed: true})",
        );
        assert!((a3 - 28.274333882308138).abs() < 1e-12, "{a3}");
    }

    #[test]
    fn a_clockwise_loop_has_the_same_area() {
        let a = num(
            "area({start: [3, 0], segments: [{arc: {through: [0, -3], to: [-3, 0]}}, {arc: {through: [0, 3], to: [3, 0]}}], closed: true})",
        );
        assert!((a - 28.274333882308138).abs() < 1e-12, "{a}");
    }

    #[test]
    fn a_rounded_corner_takes_the_corner_off() {
        // 6 × 4 m, the corner at (6, 0) rounded at radius 1 m: 24 − r² (1 − π/4).
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let src = format!(
            "area({{start: [0, 0], segments: [{{line: {{to: [5, 0]}}}}, {{arc: {{through: [{}, {}], to: [6, 1]}}}}, {{line: {{to: [6, 4]}}}}, {{line: {{to: [0, 4]}}}}], closed: true}})",
            5.0 + s,
            1.0 - s
        );
        let a = num(&src);
        assert!((a - 23.785_398_163_397_45).abs() < 1e-9, "{a}");
    }

    #[test]
    fn point_lists_are_curves_of_lines() {
        assert_eq!(num("area([[0, 0], [6, 0], [6, 4], [0, 4]])"), 24.0);
        assert_eq!(num("perimeter([[0, 0], [6, 0], [6, 4], [0, 4]])"), 20.0);
        assert_eq!(num("length([[0, 0], [3, 4], [3, 10]])"), 11.0);
        // A closing point equal to the first is ignored.
        assert_eq!(
            num("perimeter([[0, 0], [6, 0], [6, 4], [0, 4], [0, 0]])"),
            20.0
        );
    }

    #[test]
    fn a_half_circle_divides_into_equal_bays() {
        let half = "{start: [2, 0], segments: [{arc: {through: [0, 2], to: [-2, 0]}}]}";
        assert!((num(&format!("length({half})")) - std::f64::consts::TAU).abs() < 1e-12);
        assert_eq!(num(&format!("count_by_spacing({half}, 1.2)")), 6.0);
        let pts = ev(&format!("divide({half}, 6)"));
        let l = pts.as_list().unwrap();
        assert_eq!(l.len(), 7);
        // Posts every 30 degrees.
        for (i, p) in l.iter().enumerate() {
            let p = p.as_list().unwrap();
            let t = (30.0 * i as f64).to_radians();
            assert!((p[0].as_number().unwrap() - 2.0 * t.cos()).abs() < 1e-9);
            assert!((p[1].as_number().unwrap() - 2.0 * t.sin()).abs() < 1e-9);
        }
        let mid = ev(&format!("point_at({half}, length({half}) / 2)"));
        let m = mid.as_list().unwrap();
        assert!(m[0].as_number().unwrap().abs() < 1e-9);
        assert!((m[1].as_number().unwrap() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn an_arc_in_3d_keeps_its_plane() {
        // A half circle standing in the xz plane (an arch).
        let arch = "{start: [-2, 0, 0], segments: [{arc: {through: [0, 0, 2], to: [2, 0, 0]}}]}";
        assert!(
            (num(&format!("length({arch})")) - std::f64::consts::TAU / 2.0 * 2.0).abs() < 1e-12
        );
        let p = ev(&format!("point_at({arch}, length({arch}) / 4)"));
        let p = p.as_list().unwrap();
        assert_eq!(p.len(), 3);
        assert!(p[1].as_number().unwrap().abs() < 1e-9);
        assert_eq!(ev(&format!("area({arch})")), Value::Null);
    }

    #[test]
    fn a_spline_of_collinear_controls_is_a_line() {
        let s = "{start: [0, 0], segments: [{spline: {controls: [[1, 0], [2, 0]], degree: 3, to: [3, 0]}}]}";
        assert!((num(&format!("length({s})")) - 3.0).abs() < 1e-9);
        let m = ev(&format!("point_at({s}, 1.5)"));
        assert!((m.as_list().unwrap()[0].as_number().unwrap() - 1.5).abs() < 1e-9);
    }

    #[test]
    fn a_rational_spline_can_be_a_circle_arc() {
        // The quarter circle of radius 1 as a rational quadratic: controls (1,0), (1,1), (0,1)
        // with the middle weight √2 / 2.
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let s = format!(
            "{{start: [1, 0], segments: [{{spline: {{controls: [[1, 1]], weights: [{w}], degree: 2, to: [0, 1]}}}}]}}"
        );
        assert!((num(&format!("length({s})")) - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        // Closed with the chord back to the start: the circular segment, π/4 − 1/2.
        let closed = s.replace("}}]}", "}}], closed: true}");
        assert!(
            (num(&format!("area({closed})")) - (std::f64::consts::FRAC_PI_4 - 0.5)).abs() < 1e-9
        );
    }

    #[test]
    fn a_spline_loop_matches_a_polygon_when_degree_one() {
        let s = "{start: [0, 0], segments: [{spline: {controls: [[4, 0], [4, 3]], degree: 1, to: [0, 3]}}], closed: true}";
        assert!((num(&format!("area({s})")) - 12.0).abs() < 1e-12);
        assert!((num(&format!("perimeter({s})")) - 14.0).abs() < 1e-12);
    }

    #[test]
    fn a_wall_path_of_lines_and_arcs_reads_like_a_curve() {
        // Proposal 0013: a line, then a quarter circle of radius 4 turning left.
        let path = "{type: \"path\", segments: [{line: {start: [0, 0], end: [3, 0]}}, {arc: {start: [3, 0], end: [7, 4], center: [3, 4], ccw: true}}]}";
        let want = 3.0 + 2.0 * std::f64::consts::PI;
        assert!((num(&format!("length({path})")) - want).abs() < 1e-12);
        let e = ev(&format!("point_at({path}, 3 + 2 * 3.141592653589793 / 2)"));
        let e = e.as_list().unwrap();
        let (x, y) = (e[0].as_number().unwrap(), e[1].as_number().unwrap());
        assert!((x - (3.0 + 4.0 * 0.5f64.sqrt())).abs() < 1e-9, "{x}");
        assert!((y - (4.0 - 4.0 * 0.5f64.sqrt())).abs() < 1e-9, "{y}");
        // Clockwise, and the long way round: three quarters of a circle.
        let cw = "{type: \"path\", segments: [{arc: {start: [1, 0], end: [0, 1], center: [0, 0], ccw: false}}]}";
        assert!((num(&format!("length({cw})")) - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        // A full circle, closed.
        let circle = "{type: \"path\", closed: true, segments: [{arc: {start: [2, 0], end: [2, 0], center: [0, 0], ccw: true}}]}";
        assert!((num(&format!("perimeter({circle})")) - 4.0 * std::f64::consts::PI).abs() < 1e-12);
        // Refused: ends at different distances from the centre; a gap between segments.
        assert_eq!(
            ev(
                "length({type: \"path\", segments: [{arc: {start: [1, 0], end: [0, 2], center: [0, 0], ccw: true}}]})"
            ),
            Value::Null
        );
        assert_eq!(
            ev(
                "length({type: \"path\", segments: [{line: {start: [0, 0], end: [1, 0]}}, {line: {start: [2, 0], end: [3, 0]}}]})"
            ),
            Value::Null
        );
    }

    #[test]
    fn bad_curves_give_null() {
        // The middle point is on the chord.
        assert_eq!(
            ev("length({start: [0, 0], segments: [{arc: {through: [1, 0], to: [2, 0]}}]})"),
            Value::Null
        );
        assert_eq!(ev("length(3)"), Value::Null);
        assert_eq!(
            ev("area({circle: {centre: [0, 0], radius: 0}})"),
            Value::Null
        );
        assert_eq!(ev("divide([[0, 0], [1, 0]], 0)"), Value::Null);
        let e = Curve::from_value(
            &Value::from_json(&serde_json::json!({"start": [0, 0], "segments": [{"arc": {"through": [1, 0], "to": [2, 0]}}]})),
            false,
        )
        .unwrap_err();
        assert!(e.contains("line between its ends"), "{e}");
    }
}

#[cfg(test)]
mod sub_curve_tests {
    use crate::{Scope, Value, eval_str};

    fn ev(src: &str) -> Value {
        eval_str(src, &Scope::new()).unwrap()
    }
    fn num(src: &str) -> f64 {
        ev(src).as_number().unwrap()
    }
    const QUARTER: &str = "{start: [3, 0], segments: [{arc: {through: [2.1213203435596424, 2.1213203435596424], to: [0, 3]}}]}";

    #[test]
    fn a_piece_of_an_arc_is_an_arc_about_the_same_centre() {
        let src = format!("sub_curve({QUARTER}, 0, 0.2945243112740431)");
        assert!((num(&format!("length({src})")) - 0.2945243112740431).abs() < 1e-12);
        let p = ev(&format!("point_at({src}, 0.2945243112740431)"));
        let p = p.as_list().unwrap();
        // 5.625 degrees about the origin, radius 3.
        let t = 5.625_f64.to_radians();
        assert!((p[0].as_number().unwrap() - 3.0 * t.cos()).abs() < 1e-12);
        assert!((p[1].as_number().unwrap() - 3.0 * t.sin()).abs() < 1e-12);
        // Seen from its start, a later piece is the same arc turned.
        let l = 3.0 * std::f64::consts::FRAC_PI_2 / 16.0;
        let q = ev(&format!(
            "point_at(sub_curve({QUARTER}, {}, {}), 0)",
            3.0 * l,
            4.0 * l
        ));
        let q = q.as_list().unwrap();
        let t = (3.0 * 5.625_f64).to_radians();
        assert!((q[0].as_number().unwrap() - 3.0 * t.cos()).abs() < 1e-12);
        assert!((q[1].as_number().unwrap() - 3.0 * t.sin()).abs() < 1e-12);
    }

    #[test]
    fn a_piece_across_a_corner_keeps_both_pieces() {
        let src = "sub_curve([[0, 0], [3, 0], [3, 4]], 2, 5)";
        assert!((num(&format!("length({src})")) - 3.0).abs() < 1e-12);
        let c = ev("sub_curve([[0, 0], [3, 0], [3, 4]], 2, 5)");
        let Value::Context(c) = c else { panic!() };
        assert_eq!(c["segments"].as_list().unwrap().len(), 2);
    }

    #[test]
    fn a_3d_curve_stays_3d_and_bad_ranges_are_null() {
        let p = ev("point_at(sub_curve([[0, 0, 0], [0, 0, 4]], 1, 3), 0)");
        assert_eq!(p.as_list().unwrap().len(), 3);
        assert!((p.as_list().unwrap()[2].as_number().unwrap() - 1.0).abs() < 1e-12);
        for bad in [
            "sub_curve([[0, 0], [1, 0]], 0.5, 0.5)",
            "sub_curve([[0, 0], [1, 0]], 0.7, 0.5)",
            "sub_curve([[0, 0], [1, 0]], 0, 2)",
            "sub_curve([[0, 0], [1, 0]], -1, 0.5)",
            "sub_curve(5, 0, 1)",
        ] {
            assert_eq!(ev(bad), Value::Null, "{bad}");
        }
    }
}
