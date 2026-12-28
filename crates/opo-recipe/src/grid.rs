//! `grid`: a two-way layout on a surface (proposal 0001 §2 and §5, spec 0.2).
//!
//! The grid makes no geometry. It returns `{nodes, segments, cells, unused_overrides, supports, unused_supports}` for
//! later steps to place members on with `for_each` and `instance`.

mod sub;
use std::collections::BTreeMap;
use sub::Sub;

use opo_feel::{EPSILON, Value};

use crate::Error;
use crate::holes;
use crate::poly::{self, P2};

type V3 = [f64; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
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
    let n = norm(a);
    if n < EPSILON { a } else { mul(a, 1.0 / n) }
}

/// One straight run of the surface: u along `dir` from `origin`, v along `up`.
#[derive(Debug, Clone)]
struct Run {
    origin: V3,
    dir: V3,
    up: V3,
    length: f64,
    normal: V3,
    /// Set on a run along an arc: u is then the arc length (proposal 0069).
    arc: Option<ArcRun>,
}

/// An arc in plan: `(cx, cy) + radius (cos a, sin a)` with `a = a0 + sign s / radius`.
#[derive(Debug, Clone, Copy)]
struct ArcRun {
    cx: f64,
    cy: f64,
    radius: f64,
    a0: f64,
    sign: f64,
}

impl Run {
    fn at(&self, s: f64, t: f64) -> V3 {
        match &self.arc {
            None => add(self.origin, add(mul(self.dir, s), mul(self.up, t))),
            Some(a) => {
                let ang = a.a0 + a.sign * s / a.radius;
                [
                    a.cx + a.radius * ang.cos(),
                    a.cy + a.radius * ang.sin(),
                    self.origin[2] + self.up[2] * t,
                ]
            }
        }
    }

    /// The point at `(s, t)` on the flat pane that spans the bay `s0..s1`: on an arc run the
    /// pane is the chord between its two posts, and `s` (developed length) is laid on it in
    /// proportion (proposal 0069 §5); on a straight run it is `at(s, t)`.
    fn at_pane(&self, s0: f64, s1: f64, s: f64, t: f64) -> V3 {
        if self.arc.is_none() || (s1 - s0).abs() < 1e-12 {
            return self.at(s, t);
        }
        let (a, b) = (self.at(s0, t), self.at(s1, t));
        add(a, mul(sub(b, a), (s - s0) / (s1 - s0)))
    }

    /// The direction of u at `s` (the tangent on an arc).
    fn dir_at(&self, s: f64) -> V3 {
        match &self.arc {
            None => self.dir,
            Some(a) => {
                let ang = a.a0 + a.sign * s / a.radius;
                [-a.sign * ang.sin(), a.sign * ang.cos(), 0.0]
            }
        }
    }

    /// The front normal at `s` (from the tangent on an arc).
    fn normal_at(&self, s: f64) -> V3 {
        if self.arc.is_none() {
            return self.normal;
        }
        unit(cross(self.dir_at(s), self.up))
    }

    /// The arc between `s0` and `s1`: centre, radius, the plan angle of the start and the signed
    /// sweep, in degrees.
    fn arc_between(&self, s0: f64, s1: f64) -> Option<([f64; 2], f64, f64, f64)> {
        let a = self.arc.as_ref()?;
        Some((
            [a.cx, a.cy],
            a.radius,
            (a.a0 + a.sign * s0 / a.radius).to_degrees(),
            a.sign * (s1 - s0) / a.radius * 180.0 / std::f64::consts::PI,
        ))
    }

    /// The front normal of the chord from `s0` to `s1` (the run's normal on a straight run).
    fn chord_normal(&self, s0: f64, s1: f64) -> V3 {
        if self.arc.is_none() {
            return self.normal;
        }
        let (a, b) = (self.at(s0, 0.0), self.at(s1, 0.0));
        unit([b[1] - a[1], -(b[0] - a[0]), 0.0])
    }
}

/// A grid line along u (vertical members stand on it).
#[derive(Debug, Clone)]
struct ULine {
    cls: String,
    /// Run and position on it; a corner line is the end of the earlier run.
    run: usize,
    s: f64,
    normal: V3,
}

/// A grid line along v (a height).
#[derive(Debug, Clone)]
struct VLine {
    cls: String,
    t: f64,
}

/// A column (a bay along u).
#[derive(Debug, Clone)]
struct Column {
    run: usize,
    s0: f64,
    s1: f64,
    cls: String,
}

/// A row (a bay along v).
#[derive(Debug, Clone)]
struct Row {
    t0: f64,
    t1: f64,
    cls: String,
}

/// A member position between two nodes.
#[derive(Debug, Clone)]
pub struct Segment {
    /// `"h{j}.{column}"` or `"v{i}.{row}"`.
    pub id: String,
    /// `"u"` (horizontal on a wall: transoms) or `"v"` (vertical: mullions).
    pub direction: &'static str,
    /// Grid line index (j for u segments, i for v segments).
    pub line: usize,
    /// Column (u segments) or row (v segments).
    pub bay: usize,
    /// Class of its grid line.
    pub line_cls: String,
    /// Member class.
    pub cls: String,
    start: V3,
    end: V3,
    normal: V3,
    trim_start: f64,
    trim_end: f64,
    /// Normal of the plane that cuts each end, pointing out of the member (proposal 0014 §3).
    start_cut_normal: V3,
    end_cut_normal: V3,
    /// Ends in the plane of the surface (u, v), on a polygon surface.
    uv: Option<[P2; 2]>,
    /// The polygon edge and piece of a boundary segment that is on no grid line.
    edge: Option<(usize, usize)>,
    /// Cells on either side (ids, after merges).
    cells: Vec<String>,
    removed: bool,
    /// The cell this segment is an inner line of (a sub-grid, proposal 0031).
    parent: Option<String>,
    component: Value,
    values: Value,
}

/// A cell between grid lines; merged cells cover several.
#[derive(Debug, Clone)]
pub struct Cell {
    /// `"c{column}.{row}"` (lower-left of a merged cell).
    pub id: String,
    /// Column of its lower-left corner.
    pub column: usize,
    /// Row of its lower-left corner.
    pub row: usize,
    /// Columns and rows covered.
    columns: usize,
    rows: usize,
    /// Cell class.
    pub cls: String,
    /// Class of its column.
    pub column_cls: String,
    /// Class of its row.
    pub row_cls: String,
    component: Value,
    /// Set by an edit `{cell, component: null}` (proposal 0028): no component is placed here.
    empty: bool,
    /// The cell this is a part of (a sub-grid, proposal 0031).
    parent: Option<String>,
    /// Ids of the sub-cells of a cell that has a sub-grid; empty for any other cell.
    parts: Vec<String>,
    /// Run and extent of a sub-cell: `(run, s0, s1, t0, t1)`.
    sub_box: Option<(usize, f64, f64, f64, f64)>,
    values: Value,
    merged_into: Option<usize>,
    panel: Option<(Vec<V3>, Vec<f64>)>,
    /// Area inside the opening of the holes, in m² (proposal 0029).
    open_area: f64,
    /// The cell without the opening, when holes touch it (proposal 0029).
    pieces: Option<Vec<holes::Piece>>,
    /// Corners in the plane of the surface (u, v), on a polygon surface.
    shape: Option<Vec<P2>>,
    /// Ids of the segments along each edge of `shape`.
    edge_segs: Vec<Vec<String>>,
}

/// A grid before it becomes a FEEL value.
#[derive(Debug, Clone)]
pub struct Grid {
    /// Panes on an arc are curved (proposal 0069 §3), not flat.
    curved: bool,
    runs: Vec<Run>,
    ulines: Vec<ULine>,
    vlines: Vec<VLine>,
    columns: Vec<Column>,
    rows: Vec<Row>,
    /// Member positions.
    pub segments: Vec<Segment>,
    /// Cells (merged ones are kept with `merged_into` set and left out of the result).
    pub cells: Vec<Cell>,
    unused: Vec<Value>,
    /// Grids inside one cell (proposal 0031), in the order of their cells.
    subs: Vec<Sub>,
    poly: Option<Poly>,
    /// Supports behind the panels (proposal 0030), after `apply_supports` and the edits.
    supports: Vec<Support>,
    /// Rules of `supports` that are invalid.
    unused_supports: Vec<Value>,
    /// Supports left out because they would stand in the frame of the next run at a corner
    /// (proposal 0030 §3, `corner_clearance`).
    support_clashes: Vec<Value>,
    /// A height becomes this many metres of slope on the surface.
    level_scale: f64,
    /// A hole's v becomes this many metres on the surface: the same as `level_scale` on a
    /// baseline surface, 1 on a face, where v is the distance up the slope (proposal 0032).
    hole_scale: f64,
    /// Edits of cells, in the order they were applied (proposal 0029 §3).
    cell_edits: Vec<(String, Value)>,
    /// The holes that were read, and the opening of each run (proposal 0029).
    holes: Vec<Hole>,
    unused_holes: Vec<Value>,
    open: Vec<Open>,
    /// Division lines that crowd a frame moved in (proposal 0065): axis, position, space left.
    clashes: Vec<(String, f64, f64)>,
}

/// A valid hole (proposal 0029 §1), in the plane of one run.
#[derive(Debug, Clone)]
struct Hole {
    id: Value,
    /// Area inside the surface.
    area: f64,
    /// Ids of the cells it opens.
    cells: Vec<String>,
}

/// The opening of one run: every hole as drawn (what members see), and every hole cut to the
/// surface (what cells see).
#[derive(Debug, Clone)]
struct Open {
    raw: geo::MultiPolygon<f64>,
    clipped: geo::MultiPolygon<f64>,
}

/// An upright or level member behind the surface that follows no grid line (proposal 0030).
#[derive(Debug, Clone)]
struct Support {
    id: String,
    rule: usize,
    direction: &'static str,
    index: usize,
    run: usize,
    at: f64,
    start: V3,
    end: V3,
    normal: V3,
    offset_across: f64,
    turn: f64,
    depth_axis: V3,
    cls: String,
    component: Value,
    values: Value,
}

/// The outline of a surface that is not a rectangle (proposal 0014), in the plane of the
/// surface.
#[derive(Debug, Clone)]
struct Poly {
    /// Corners, counter-clockwise from the front, with the lower left of the bounding box at
    /// (0, 0).
    pts: Vec<P2>,
    /// Nodes that are not line crossings: `nc{k}` (a corner) and `ne{k}.{i}` (where a grid
    /// line meets an edge).
    extra: Vec<(String, P2)>,
}

/// What `surface_of` makes of a surface input.
struct Surface {
    runs: Vec<Run>,
    /// Extent in v (the slope length of a leaning surface).
    height: f64,
    /// A polygon that is not the bounding rectangle.
    poly: Option<Vec<P2>>,
    /// A level (a height) becomes this many metres on the surface.
    level_scale: f64,
    /// A hole's v becomes this many metres on the surface.
    hole_scale: f64,
}

fn op(msg: impl Into<String>) -> Error {
    Error::Op(format!("grid: {}", msg.into()))
}

fn num(v: &Value) -> Option<f64> {
    v.as_number()
}

fn point(v: &Value) -> Option<Vec<f64>> {
    match v {
        Value::List(l) => l.iter().map(num).collect(),
        _ => None,
    }
}

fn field<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    match v {
        Value::Context(c) => c.get(k).filter(|x| !matches!(x, Value::Null)),
        _ => None,
    }
}

fn text(v: &Value, k: &str) -> Option<String> {
    match field(v, k) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn v3(p: V3) -> Value {
    Value::List(p.iter().map(|x| Value::Number(*x)).collect())
}

fn ctx(pairs: Vec<(&str, Value)>) -> Value {
    Value::Context(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn s(x: &str) -> Value {
    Value::String(x.to_string())
}

/// The frame, extent and outline of a surface input (proposal 0014 §1).
fn surface_of(surface: &Value) -> Result<Surface, Error> {
    if let Some(face) = field(surface, "face") {
        return face_surface(face);
    }
    let baseline =
        field(surface, "baseline").ok_or_else(|| op("surface needs baseline or face"))?;
    let base = field(surface, "base").and_then(num).unwrap_or(0.0);
    let top = field(surface, "top")
        .and_then(num)
        .ok_or_else(|| op("surface needs top"))?;
    let lean = field(surface, "lean").and_then(num).unwrap_or(0.0);
    if top <= base + EPSILON {
        return Err(op("top must be above base"));
    }
    if lean <= -80.0 || lean >= 80.0 {
        return Err(op("lean must be between -80 and 80 degrees"));
    }
    if let Value::Context(_) = baseline {
        return curve_surface(baseline, base, top, lean);
    }
    let Value::List(pts) = baseline else {
        return Err(op("baseline must be a list of points or a curve"));
    };
    let p: Vec<[f64; 2]> = pts
        .iter()
        .map(|q| match point(q).as_deref() {
            Some([x, y, ..]) => Ok([*x, *y]),
            _ => Err(op("baseline points are [x, y]")),
        })
        .collect::<Result<_, _>>()?;
    if p.len() < 2 {
        return Err(op("baseline needs at least two points"));
    }
    if lean != 0.0 && p.len() > 2 {
        return Err(op(
            "lean needs a baseline of one straight segment (build leaning corners from faces)",
        ));
    }
    let (sin, cos) = lean.to_radians().sin_cos();
    let mut runs = Vec::new();
    for w in p.windows(2) {
        let d = [w[1][0] - w[0][0], w[1][1] - w[0][1], 0.0];
        let len = norm(d);
        if len < EPSILON {
            return Err(op("baseline has a zero-length segment"));
        }
        let dir = unit(d);
        let front = [dir[1], -dir[0], 0.0];
        // Leaning tilts the surface about its base line, towards the front when positive.
        let up = add(mul([0.0, 0.0, 1.0], cos), mul(front, sin));
        runs.push(Run {
            origin: [w[0][0], w[0][1], base],
            dir,
            up,
            length: len,
            normal: unit(cross(dir, up)),
            arc: None,
        });
    }
    Ok(Surface {
        runs,
        height: (top - base) / cos,
        poly: None,
        level_scale: 1.0 / cos,
        hole_scale: 1.0 / cos,
    })
}

/// A surface over a baseline given as a curve of lines and arcs (proposal 0069).
fn curve_surface(baseline: &Value, base: f64, top: f64, lean: f64) -> Result<Surface, Error> {
    use opo_feel::curve::{Curve, Piece};
    if lean != 0.0 {
        return Err(op("lean needs a baseline of one straight segment"));
    }
    let curve = Curve::from_value(baseline, false).map_err(op)?;
    if curve.closed {
        return Err(op(
            "a curved baseline must be open (a closed one is not supported yet)",
        ));
    }
    let up = [0.0, 0.0, 1.0];
    let mut runs: Vec<Run> = Vec::new();
    for (k, piece) in curve.pieces.iter().enumerate() {
        match piece {
            Piece::Line { a, b } => {
                let d = [b[0] - a[0], b[1] - a[1], 0.0];
                let len = norm(d);
                if len < EPSILON {
                    return Err(op("baseline has a zero-length segment"));
                }
                let dir = unit(d);
                runs.push(Run {
                    origin: [a[0], a[1], base],
                    dir,
                    up,
                    length: len,
                    normal: unit(cross(dir, up)),
                    arc: None,
                });
            }
            Piece::Arc(a) => {
                let (a0, sweep) = a.plan_angles();
                if a.sweep > std::f64::consts::PI + 1e-9 {
                    return Err(op(format!(
                        "piece {} of the baseline is an arc of more than 180 degrees; give it as two arcs",
                        k + 1
                    )));
                }
                let sign = if sweep >= 0.0 { 1.0 } else { -1.0 };
                let arc = ArcRun {
                    cx: a.c[0],
                    cy: a.c[1],
                    radius: a.r,
                    a0,
                    sign,
                };
                let mut run = Run {
                    origin: [a.at_angle(0.0)[0], a.at_angle(0.0)[1], base],
                    dir: [0.0; 3],
                    up,
                    length: a.r * a.sweep,
                    normal: [0.0; 3],
                    arc: Some(arc),
                };
                run.dir = run.dir_at(0.0);
                run.normal = unit(cross(run.dir, up));
                runs.push(run);
            }
            Piece::Spline(_) => {
                return Err(op(format!(
                    "piece {} of the baseline is a spline; only lines and arcs are supported",
                    k + 1
                )));
            }
        }
    }
    if runs.is_empty() {
        return Err(op("baseline needs at least one piece"));
    }
    Ok(Surface {
        runs,
        height: top - base,
        poly: None,
        level_scale: 1.0,
        hole_scale: 1.0,
    })
}

/// A flat closed polygon in 3D: counter-clockwise from the front, planar, convex.
fn face_surface(face: &Value) -> Result<Surface, Error> {
    let Value::List(pts) = face else {
        return Err(op("face must be a list of points"));
    };
    let p: Vec<V3> = pts
        .iter()
        .map(|q| match point(q).as_deref() {
            Some([x, y, z]) => Ok([*x, *y, *z]),
            _ => Err(op("face points are [x, y, z]")),
        })
        .collect::<Result<_, _>>()?;
    if p.len() < 3 {
        return Err(op("a face has at least three corners"));
    }
    // The normal from the corners (right-hand rule), by Newell's method.
    let mut n = [0.0; 3];
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        n = add(n, cross(a, b));
    }
    if norm(n) < 1e-9 {
        return Err(op("the face has no area"));
    }
    let n = unit(n);
    if p.iter().any(|q| dot(sub(*q, p[0]), n).abs() > 1e-6) {
        return Err(op("the face is not flat (planar within 1e-6 m)"));
    }
    // u is horizontal in the plane and v is the steepest way up; a horizontal face takes u
    // along its first edge.
    let u = if n[2].abs() > 1.0 - 1e-9 {
        unit(sub(p[1], p[0]))
    } else {
        unit(cross([0.0, 0.0, 1.0], n))
    };
    let v = cross(n, u);
    let flat: Vec<P2> = p
        .iter()
        .map(|q| [dot(sub(*q, p[0]), u), dot(sub(*q, p[0]), v)])
        .collect();
    let (u0, v0) = flat
        .iter()
        .fold((f64::MAX, f64::MAX), |m, q| (m.0.min(q[0]), m.1.min(q[1])));
    let (u1, v1) = flat
        .iter()
        .fold((f64::MIN, f64::MIN), |m, q| (m.0.max(q[0]), m.1.max(q[1])));
    let flat: Vec<P2> = flat.iter().map(|q| [q[0] - u0, q[1] - v0]).collect();
    let (w, h) = (u1 - u0, v1 - v0);
    // Convex, and turning once round (this refuses a face that crosses itself).
    let mut turn = 0.0;
    for i in 0..flat.len() {
        let (a, b, c) = (
            flat[i],
            flat[(i + 1) % flat.len()],
            flat[(i + 2) % flat.len()],
        );
        let (e0, e1) = (poly::sub(b, a), poly::sub(c, b));
        let x = poly::cross(e0, e1);
        if x < -1e-9 * poly::len(e0) * poly::len(e1) {
            return Err(op("the face must be convex (and must not cross itself)"));
        }
        turn += x.atan2(e0[0] * e1[0] + e0[1] * e1[1]);
    }
    if (turn - std::f64::consts::TAU).abs() > 1e-6 {
        return Err(op("the face must be convex (and must not cross itself)"));
    }
    let flat = poly::tidy(flat);
    let rectangle = flat.len() == 4
        && flat.iter().all(|q| {
            (q[0].abs() < 1e-9 || (q[0] - w).abs() < 1e-9)
                && (q[1].abs() < 1e-9 || (q[1] - h).abs() < 1e-9)
        });
    Ok(Surface {
        runs: vec![Run {
            origin: add(p[0], add(mul(u, u0), mul(v, v0))),
            dir: u,
            up: v,
            length: w,
            normal: n,
            arc: None,
        }],
        height: h,
        poly: (!rectangle).then_some(flat),
        level_scale: if v[2] > 1e-9 { 1.0 / v[2] } else { 1.0 },
        hole_scale: 1.0,
    })
}

/// The layout arguments with each break point of `within` and each section length multiplied
/// by `k` (levels are heights; on a leaning face the layout runs along the face).
fn scale_within(args: &Value, k: f64) -> Value {
    match args {
        Value::Context(c) if k != 1.0 => {
            let mut c = c.clone();
            if let Some(Value::List(l)) = c.get("within").cloned() {
                let scaled = l
                    .iter()
                    .map(|x| x.as_number().map_or(x.clone(), |n| Value::Number(n * k)))
                    .collect();
                c.insert("within".into(), Value::List(scaled));
            }
            if let Some(Value::List(l)) = c.get("sections").cloned() {
                let scaled = l
                    .iter()
                    .map(|x| match x {
                        Value::Context(m) => {
                            let mut m = m.clone();
                            if let Some(n) = m.get("length").and_then(Value::as_number) {
                                m.insert("length".into(), Value::Number(n * k));
                            }
                            Value::Context(m)
                        }
                        other => other.clone(),
                    })
                    .collect();
                c.insert("sections".into(), Value::List(scaled));
            }
            Value::Context(c)
        }
        other => other.clone(),
    }
}

/// `(at, cls)` of each line and `(start, end, cls)` of each bay of a layout result.
#[allow(clippy::type_complexity)]
fn read_layout(v: &Value) -> Result<(Vec<(f64, String)>, Vec<(f64, f64, String)>), Error> {
    let list = |k: &str| match field(v, k) {
        Some(Value::List(l)) => Ok(l.clone()),
        _ => Err(op("the layout is invalid (no division fits)")),
    };
    let lines = list("lines")?
        .iter()
        .map(|l| {
            (
                field(l, "at").and_then(num).unwrap_or(0.0),
                text(l, "cls").unwrap_or_default(),
            )
        })
        .collect();
    let bays = list("bays")?
        .iter()
        .map(|b| {
            (
                field(b, "start").and_then(num).unwrap_or(0.0),
                field(b, "end").and_then(num).unwrap_or(0.0),
                text(b, "cls").unwrap_or_else(|| "main".into()),
            )
        })
        .collect();
    Ok((lines, bays))
}

/// The lines that holes drive (see [`Grid::build_with`]): for each hole, the positions of its
/// sides along its run and of its top and bottom.
struct HoleLines {
    snap: f64,
    /// Per hole: run, start and end along the run, bottom and top.
    holes: Vec<(usize, f64, f64, f64, f64)>,
    offset_u: f64,
    offset_v: f64,
    /// Whether a division line inside a hole's width stays (it stands on a head rail); when not,
    /// it is left out so that the pane over the hole is one piece.
    keep_inside: bool,
}

impl HoleLines {
    fn read(h: &Value, runs: &[Run], hole_scale: f64) -> Option<HoleLines> {
        let Some(Value::List(list)) = field(h, "holes") else {
            return None;
        };
        let offset_u = field(h, "offset_u").and_then(num).unwrap_or(0.0).max(0.0);
        let offset_v = field(h, "offset_v").and_then(num).unwrap_or(0.0).max(0.0);
        let snap = field(h, "snap").and_then(num).unwrap_or(0.1).max(1e-6);
        let keep_inside = !matches!(field(h, "keep_inside"), Some(Value::Bool(false)));
        let mut starts = Vec::new();
        let mut at = 0.0;
        for r in runs {
            starts.push(at);
            at += r.length;
        }
        let mut holes = Vec::new();
        for e in list {
            let Some(Value::List(points)) = field(e, "outline") else {
                continue;
            };
            let pts: Vec<Vec<f64>> = points
                .iter()
                .filter_map(point)
                .filter(|q| q.len() == 2)
                .collect();
            if pts.len() < 3 {
                continue;
            }
            let lo = pts.iter().map(|q| q[0]).fold(f64::MAX, f64::min);
            let hi = pts.iter().map(|q| q[0]).fold(f64::MIN, f64::max);
            let t0 = pts
                .iter()
                .map(|q| q[1] * hole_scale)
                .fold(f64::MAX, f64::min);
            let t1 = pts
                .iter()
                .map(|q| q[1] * hole_scale)
                .fold(f64::MIN, f64::max);
            // The hole must lie in one straight run (otherwise it is not used, as before).
            let run = (0..runs.len()).find(|&r| {
                lo >= starts[r] - holes::TOL && hi <= starts[r] + runs[r].length + holes::TOL
            });
            if let Some(r) = run {
                holes.push((r, lo - starts[r], hi - starts[r], t0, t1));
            }
        }
        Some(HoleLines {
            snap,
            holes,
            offset_u,
            offset_v,
            keep_inside,
        })
    }

    /// Positions along run `r` of the division lines to leave out: those strictly inside the
    /// width of a hole, when there is no head rail for them to stand on.
    fn dropped(&self, r: usize) -> Vec<(f64, f64)> {
        if self.keep_inside {
            return Vec::new();
        }
        self.holes
            .iter()
            .filter(|h| h.0 == r)
            .map(|h| (h.1, h.2))
            .collect()
    }

    /// Positions along run `r` of the lines of its holes' sides.
    fn u_lines(&self, r: usize, length: f64) -> Vec<f64> {
        let mut out = Vec::new();
        for &(run, a, b, _, _) in &self.holes {
            if run == r {
                for x in [a - self.offset_u, b + self.offset_u] {
                    if x > 0.0 && x < length {
                        out.push(x);
                    }
                }
            }
        }
        out
    }

    /// Heights of the lines over the tops (and under the bottoms, off the floor) of the holes.
    fn v_lines(&self, height: f64) -> Vec<f64> {
        let mut out = Vec::new();
        for &(_, _, _, t0, t1) in &self.holes {
            // Without a head rail (nothing carries mullions over the hole), a hole that stands
            // on the floor needs no line over its head: the column's pane is cut by the hole and
            // only the pane over the door ends there, the others run on.
            let head = self.keep_inside || t0 > self.snap;
            for (x, on) in [
                (t1 + self.offset_v, head),
                (t0 - self.offset_v, t0 > self.snap),
            ] {
                if on && x > 0.0 && x < height {
                    out.push(x);
                }
            }
        }
        out
    }
}

/// Remove the division lines strictly inside `(a, b)` from a layout, joining the bays on both
/// sides of each. Border and corner lines (the first and last) stay.
fn remove_lines_inside(
    lines: &mut Vec<(f64, String)>,
    bays: &mut Vec<(f64, f64, String)>,
    a: f64,
    b: f64,
) {
    let mut k = 1;
    while k + 1 < lines.len() {
        let x = lines[k].0;
        if x > a + 1e-9 && x < b - 1e-9 && lines[k].1 != "corner" && lines[k].1 != "border" {
            lines.remove(k);
            if let Some(i) = bays.iter().position(|q| (q.1 - x).abs() < 1e-9) {
                if i + 1 < bays.len() {
                    let next = bays.remove(i + 1);
                    bays[i].1 = next.1;
                }
            }
        } else {
            k += 1;
        }
    }
}

/// Add a line at `at` to a layout (`lines` in order with the bays between them), splitting the
/// bay it falls in. A division line within `snap` of it moves onto it instead, so the two are
/// one line; a border or corner line within `snap` leaves it out (no sliver).
fn insert_line(
    lines: &mut Vec<(f64, String)>,
    bays: &mut Vec<(f64, f64, String)>,
    at: f64,
    snap: f64,
    cls: &str,
) {
    let last = lines.len().saturating_sub(1);
    if let Some(k) = (0..lines.len()).find(|&k| (lines[k].0 - at).abs() < snap) {
        if k == 0 || k == last || lines[k].1 == "border" || lines[k].1 == "corner" {
            return;
        }
        let old = lines[k].0;
        lines[k].0 = at;
        for b in bays.iter_mut() {
            if (b.1 - old).abs() < 1e-9 {
                b.1 = at;
            }
            if (b.0 - old).abs() < 1e-9 {
                b.0 = at;
            }
        }
        return;
    }
    let Some(i) = bays.iter().position(|b| b.0 < at && at < b.1) else {
        return;
    };
    let (s0, s1, c) = bays[i].clone();
    bays[i] = (s0, at, c.clone());
    bays.insert(i + 1, (at, s1, c));
    let pos = lines.iter().position(|l| l.0 > at).unwrap_or(lines.len());
    lines.insert(pos, (at, cls.to_string()));
}

/// How far the border lines move in (proposal 0065): at the base, at the top, and at the start
/// and end of the surface, in metres, and the width of a member (for the clash check).
#[derive(Debug, Clone, Copy, Default)]
struct Inset {
    base: f64,
    top: f64,
    start: f64,
    end: f64,
    member: f64,
}

impl Inset {
    fn read(v: &Value) -> Result<Option<Inset>, Error> {
        let get = |k: &str| -> Result<f64, Error> {
            match field(v, k) {
                None => Ok(0.0),
                Some(x) => match x.as_number() {
                    Some(n) if n >= 0.0 && n.is_finite() => Ok(n),
                    _ => Err(op(format!("inset.{k} must be a number, not negative"))),
                },
            }
        };
        let i = Inset {
            base: get("base")?,
            top: get("top")?,
            start: get("start")?,
            end: get("end")?,
            member: get("member")?,
        };
        Ok((i.base + i.top + i.start + i.end > 0.0).then_some(i))
    }
}

/// The convex polygon `pts` (counter-clockwise) moved in square to each edge: a vertical edge
/// by `start` (on the left) or `end`, a level one by `base` (below) or `top` (above), a
/// sloping one by `top` when the wall lies below it and by `base` when above it. None when
/// nothing is left.
fn inset_polygon(pts: &[P2], i: &Inset) -> Option<Vec<P2>> {
    let n = pts.len();
    let mut lines = Vec::new();
    for k in 0..n {
        let (a, b) = (pts[k], pts[(k + 1) % n]);
        let d = poly::sub(b, a);
        let l = poly::len(d);
        let inward = [-d[1] / l, d[0] / l];
        let dist = if d[1].abs() < 1e-9 * l {
            if inward[1] > 0.0 { i.base } else { i.top }
        } else if d[0].abs() < 1e-9 * l {
            if inward[0] > 0.0 { i.start } else { i.end }
        } else if inward[1] > 0.0 {
            i.base
        } else {
            i.top
        };
        lines.push(([a[0] + inward[0] * dist, a[1] + inward[1] * dist], d));
    }
    let mut out = Vec::new();
    for k in 0..n {
        let (p, d) = lines[(k + n - 1) % n];
        let (q, e) = lines[k];
        let den = poly::cross(d, e);
        if den.abs() < 1e-12 {
            out.push(q);
            continue;
        }
        let t = poly::cross(poly::sub(q, p), e) / den;
        out.push([p[0] + d[0] * t, p[1] + d[1] * t]);
    }
    // Still turning the same way, with every edge pointing the way it did.
    let area: f64 = (0..n)
        .map(|k| poly::cross(out[k], out[(k + 1) % n]))
        .sum::<f64>()
        / 2.0;
    let same_way = (0..n).all(|k| {
        let (e0, e1) = (
            poly::sub(pts[(k + 1) % n], pts[k]),
            poly::sub(out[(k + 1) % n], out[k]),
        );
        e0[0] * e1[0] + e0[1] * e1[1] > 0.0
    });
    (area > 1e-9 && same_way).then_some(out)
}

/// Move the first and last line of a layout in by `a` and `b` (a bay's ends follow), leaving the
/// division lines where they are. A division line that falls inside the moved border is left out;
/// each line within one member width of the frame, or left out, is reported in `clashes` as
/// `(axis, position, space)` with `from` the position of the border and `sign` its direction.
fn move_borders(
    lines: &mut Vec<(f64, String)>,
    bays: &mut Vec<(f64, f64, String)>,
    (a, b): (f64, f64),
    clashes: &mut Vec<(String, f64, f64)>,
    axis: &str,
    member: f64,
) {
    let end = lines.last().map_or(0.0, |l| l.0);
    let near = |x: f64| -> Option<f64> {
        // Distance from the outline of the nearer moved border, less the frame (twice the
        // inset) and half the member's own width.
        let ds = (a > 0.0).then_some(x - 2.0 * a - member / 2.0);
        let de = (b > 0.0).then_some(end - x - 2.0 * b - member / 2.0);
        match (ds, de) {
            (Some(p), Some(q)) => Some(p.min(q)),
            (p, q) => p.or(q),
        }
    };
    let mut k = 1;
    while k + 1 < lines.len() {
        let x = lines[k].0;
        let gone = x <= a + 1e-3 || x >= end - b - 1e-3;
        if lines[k].1 != "corner" && lines[k].1 != "border" {
            if let Some(space) = near(x) {
                if gone || space < member {
                    clashes.push((axis.to_string(), x, space));
                }
            }
            if gone {
                lines.remove(k);
                if let Some(i) = bays.iter().position(|q| (q.1 - x).abs() < 1e-9) {
                    if i + 1 < bays.len() {
                        let next = bays.remove(i + 1);
                        bays[i].1 = next.1;
                    }
                }
                continue;
            }
        }
        k += 1;
    }
    if let (Some(f), Some(bay)) = (lines.first_mut(), bays.first_mut()) {
        f.0 += a;
        bay.0 += a;
    }
    if let (Some(l), Some(bay)) = (lines.last_mut(), bays.last_mut()) {
        l.0 -= b;
        bay.1 -= b;
    }
}

/// The normal of the mitre plane between two members that meet at a corner and are `w1` and
/// `w2` wide, in the plane of the surface. `o` runs on from the end of the first member past the
/// corner, `e` along the second member away from it. The plane runs through the corner of the
/// two centre lines and through the outer corner of the two members; for equal widths it is the
/// bisector.
fn mitre_normal(o: P2, e: P2, w1: f64, w2: f64) -> P2 {
    let bisector = poly::unit([o[0] + e[0], o[1] + e[1]]);
    // The outer side of each member is the one the other member does not lie on: the normal of
    // the first member that points away from `e`, and the normal of the second that points away
    // from `-o` (back along the first).
    let side = |d: P2, away: P2| {
        let n = [-d[1], d[0]];
        if n[0] * away[0] + n[1] * away[1] > 0.0 {
            [-n[0], -n[1]]
        } else {
            n
        }
    };
    let n1 = side(o, e);
    let n2 = side(e, [-o[0], -o[1]]);
    let det = n1[0] * n2[1] - n1[1] * n2[0];
    if det.abs() < 1e-9 || (w1 - w2).abs() < 1e-12 {
        return bisector;
    }
    // x . n1 = w1 / 2 and x . n2 = w2 / 2.
    let (a, b) = (w1 / 2.0, w2 / 2.0);
    let x = [(a * n2[1] - b * n1[1]) / det, (n1[0] * b - n2[0] * a) / det];
    let len = poly::len(x);
    if len < 1e-12 {
        return bisector;
    }
    // The plane contains x, so its normal is square to it, turned the way `o` points.
    let mut n = poly::unit([-x[1], x[0]]);
    if n[0] * o[0] + n[1] * o[1] < 0.0 {
        n = [-n[0], -n[1]];
    }
    n
}

impl Grid {
    /// Lay out `u` along each run of `surface` and `v` up it (both are `layout` argument
    /// contexts), with the default member and cell classes.
    #[allow(dead_code)]
    pub fn build(surface: &Value, u: &Value, v: &Value) -> Result<Grid, Error> {
        Grid::build_with(surface, u, v, None, None)
    }

    /// Like [`Grid::build`], with grid lines driven by holes (proposal 0059): `hole_lines` is
    /// `{holes, offset_u, offset_v, snap}`. A line stands at each side of a hole, `offset_u`
    /// outside it (a mullion's half width, so the member's inner face is at the edge), and a
    /// line along u above it, `offset_v` over its top (and under its bottom when that is not on
    /// the floor), so every pane around the hole is a rectangle. A line of the layout within
    /// `snap` of a new one is moved onto it (they become one, with no sliver of glass between).
    /// Corner and border lines never move; a new line that would fall within `snap` of one
    /// is not added.
    pub fn build_with(
        surface: &Value,
        u: &Value,
        v: &Value,
        hole_lines: Option<&Value>,
        inset: Option<&Value>,
    ) -> Result<Grid, Error> {
        Grid::build_arcs(surface, u, v, hole_lines, inset, false, 0.0)
    }

    /// Like [`Grid::build_with`]; with `curved` the cells and the level members on an arc are
    /// arcs and the posts stand square to the tangent (proposal 0069). `smooth_angle`
    /// (degrees): a join at which at least one side is an arc is smooth, and takes an ordinary
    /// post turned to the middle of the angle, when the two panes that meet there differ in
    /// direction by no more than it. 0 leaves only joins whose tangents agree (within 0.1
    /// degrees) smooth.
    pub fn build_arcs(
        surface: &Value,
        u: &Value,
        v: &Value,
        hole_lines: Option<&Value>,
        inset: Option<&Value>,
        curved: bool,
        smooth_angle: f64,
    ) -> Result<Grid, Error> {
        let Surface {
            runs,
            height,
            mut poly,
            level_scale,
            hole_scale,
        } = surface_of(surface)?;
        // Border lines moved in (proposal 0065): per side, on a polygon the polygon moves in.
        let mut inset = match inset {
            Some(v) => Inset::read(v)?,
            None => None,
        };
        let width: f64 = runs.iter().map(|r| r.length).sum();
        if let Some(i) = inset {
            if let Some(pts) = &poly {
                let moved = inset_polygon(pts, &i).ok_or_else(|| {
                    op("the inset leaves no wall: it is larger than the surface allows")
                })?;
                let x0 = moved.iter().map(|q| q[0]).fold(f64::MAX, f64::min);
                let x1 = moved.iter().map(|q| q[0]).fold(f64::MIN, f64::max);
                let y0 = moved.iter().map(|q| q[1]).fold(f64::MAX, f64::min);
                let y1 = moved.iter().map(|q| q[1]).fold(f64::MIN, f64::max);
                inset = Some(Inset {
                    start: x0,
                    end: width - x1,
                    base: y0,
                    top: height - y1,
                    ..i
                });
                poly = Some(moved);
            } else if i.start + i.end >= width - 1e-6 || i.base + i.top >= height - 1e-6 {
                return Err(op(
                    "the inset leaves no wall: it is larger than the surface",
                ));
            }
        }
        let mut clashes: Vec<(String, f64, f64)> = Vec::new();
        let mut ulines: Vec<ULine> = Vec::new();
        let mut columns = Vec::new();
        let last = runs.len() - 1;
        let hl = hole_lines.and_then(|h| HoleLines::read(h, &runs, hole_scale));
        for (r, run) in runs.iter().enumerate() {
            let (mut lines, mut bays) = read_layout(&opo_feel::layout(run.length, u))?;
            // Holes are not placed on an arc run in this version (proposal 0069 §5).
            if let Some(h) = hl.as_ref().filter(|_| run.arc.is_none()) {
                for (a, b) in h.dropped(r) {
                    remove_lines_inside(&mut lines, &mut bays, a, b);
                }
                for at in h.u_lines(r, run.length) {
                    insert_line(&mut lines, &mut bays, at, h.snap, "division");
                }
            }
            if let Some(i) = &inset {
                let ends = (
                    if r == 0 { i.start } else { 0.0 },
                    if r == last { i.end } else { 0.0 },
                );
                move_borders(&mut lines, &mut bays, ends, &mut clashes, "u", i.member);
            }
            for (k, (at, cls)) in lines.iter().enumerate() {
                if k == 0 && r > 0 {
                    continue; // the corner line, already added as the end of the last run
                }
                let end_of_run = k == lines.len() - 1;
                let smooth = end_of_run && r < last && {
                    // Where the tangent does not change (a line running into an arc, or two
                    // arcs) there is no corner and no corner post (proposal 0069). A slight
                    // bend at a join with an arc is smooth too, when the two panes that meet
                    // there differ in direction by no more than `smooth_angle`.
                    let t1 = run.dir_at(run.length);
                    let t2 = runs[r + 1].dir_at(0.0);
                    let one_arc = run.arc.is_some() || runs[r + 1].arc.is_some();
                    let tangent =
                        dot(t1, t2) > 0.0 && norm(cross(t1, t2)) < (0.1f64).to_radians().sin();
                    let panes = if one_arc && smooth_angle > 0.0 {
                        let before = bays
                            .last()
                            .map_or(run.normal, |b| run.chord_normal(b.0, b.1));
                        let nx = &runs[r + 1];
                        let first = if nx.arc.is_some() {
                            let n0 = read_layout(&opo_feel::layout(nx.length, u))
                                .map(|(l, _)| l.get(1).map_or(nx.length, |x| x.0))?;
                            nx.chord_normal(0.0, n0)
                        } else {
                            nx.normal
                        };
                        dot(before, first).clamp(-1.0, 1.0).acos().to_degrees()
                            <= smooth_angle + 1e-9
                    } else {
                        false
                    };
                    one_arc && (tangent || panes)
                };
                let cls = if (k == 0 && r == 0) || (end_of_run && r == last) {
                    "border".to_string()
                } else if smooth {
                    "division".to_string()
                } else if end_of_run {
                    "corner".to_string()
                } else {
                    cls.clone()
                };
                let normal = if end_of_run && r < last {
                    // The bisector of the last chord of this run and the first of the next
                    // (the normals themselves on a straight run).
                    let before = if curved {
                        run.normal_at(run.length)
                    } else {
                        bays.last()
                            .map_or(run.normal, |b| run.chord_normal(b.0, b.1))
                    };
                    let nx = &runs[r + 1];
                    let first = if curved {
                        nx.normal_at(0.0)
                    } else if nx.arc.is_some() {
                        let (n0, _) = read_layout(&opo_feel::layout(nx.length, u))
                            .map(|(l, _)| (l.get(1).map_or(nx.length, |x| x.0), ()))?;
                        nx.chord_normal(0.0, n0)
                    } else {
                        nx.normal
                    };
                    unit(add(before, first))
                } else if curved && run.arc.is_some() {
                    run.normal_at(*at)
                } else if let Some(b) = bays
                    .iter()
                    .find(|b| (b.1 - at).abs() < 1e-9)
                    .zip(bays.iter().find(|b| (b.0 - at).abs() < 1e-9))
                {
                    if run.arc.is_some() {
                        unit(add(
                            run.chord_normal(b.0.0, b.0.1),
                            run.chord_normal(b.1.0, b.1.1),
                        ))
                    } else {
                        run.normal
                    }
                } else if run.arc.is_some() {
                    let e = bays
                        .iter()
                        .find(|b| (b.0 - at).abs() < 1e-9 || (b.1 - at).abs() < 1e-9);
                    e.map_or(run.normal, |b| run.chord_normal(b.0, b.1))
                } else {
                    run.normal
                };
                ulines.push(ULine {
                    cls,
                    run: r,
                    s: *at,
                    normal,
                });
            }
            for (s0, s1, cls) in bays {
                columns.push(Column {
                    run: r,
                    s0,
                    s1,
                    cls,
                });
            }
        }
        let (mut vl, mut vb) =
            read_layout(&opo_feel::layout(height, &scale_within(v, level_scale)))?;
        if let Some(h) = &hl {
            for at in h.v_lines(height) {
                insert_line(&mut vl, &mut vb, at, h.snap, "division");
            }
        }
        if let Some(i) = &inset {
            move_borders(
                &mut vl,
                &mut vb,
                (i.base, i.top),
                &mut clashes,
                "v",
                i.member,
            );
        }
        let vlines: Vec<VLine> = vl.into_iter().map(|(t, cls)| VLine { cls, t }).collect();
        let rows: Vec<Row> = vb
            .into_iter()
            .map(|(t0, t1, cls)| Row { t0, t1, cls })
            .collect();
        let mut g = Grid {
            curved,
            runs,
            ulines,
            vlines,
            columns,
            rows,
            segments: Vec::new(),
            cells: Vec::new(),
            unused: Vec::new(),
            subs: Vec::new(),
            poly: None,
            supports: Vec::new(),
            unused_supports: Vec::new(),
            support_clashes: Vec::new(),
            level_scale,
            hole_scale,
            cell_edits: Vec::new(),
            holes: Vec::new(),
            unused_holes: Vec::new(),
            open: Vec::new(),
            clashes,
        };
        match poly {
            Some(pts) => g.topology_poly(pts)?,
            None => g.topology(),
        }
        g.set_default_cuts();
        Ok(g)
    }

    /// Sentences for the lines that crowd a frame moved inside the outline (proposal 0065), for
    /// the warnings of the evaluation: each names the line by its axis and position.
    pub fn inset_warnings(&self) -> Vec<String> {
        self.clashes
            .iter()
            .map(|(axis, at, space)| {
                let line = if axis == "u" {
                    format!("the line across at {at:.3} m along the wall")
                } else {
                    format!("the line at {at:.3} m up the wall")
                };
                if *space < 0.0 {
                    format!(
                        "grid: {line} falls on the frame moved inside the outline, which overlaps it by {:.3} m; move the line or put the frame back on the outline",
                        -space
                    )
                } else {
                    format!(
                        "grid: {line} leaves only {space:.3} m beside the frame moved inside the outline, less than one member width; move the line or put the frame back on the outline"
                    )
                }
            })
            .collect()
    }

    fn node(&self, i: usize, j: usize) -> V3 {
        let l = &self.ulines[i];
        self.runs[l.run].at(l.s, self.vlines[j].t)
    }

    fn topology(&mut self) {
        let (nc, nr) = (self.columns.len(), self.rows.len());
        for (j, vl) in self.vlines.iter().enumerate() {
            for c in 0..nc {
                let cls = if vl.cls == "border" {
                    "boundary"
                } else {
                    "transom"
                };
                let mut cells = Vec::new();
                if j > 0 {
                    cells.push(format!("c{c}.{}", j - 1));
                }
                if j < nr {
                    cells.push(format!("c{c}.{j}"));
                }
                self.segments.push(Segment {
                    id: format!("h{j}.{c}"),
                    direction: "u",
                    line: j,
                    bay: c,
                    line_cls: vl.cls.clone(),
                    cls: cls.into(),
                    start: [0.0; 3],
                    end: [0.0; 3],
                    normal: {
                        let (col, run) = (&self.columns[c], &self.runs[self.columns[c].run]);
                        if self.curved {
                            run.normal_at((col.s0 + col.s1) / 2.0)
                        } else {
                            run.chord_normal(col.s0, col.s1)
                        }
                    },
                    trim_start: 0.0,
                    trim_end: 0.0,
                    start_cut_normal: [0.0; 3],
                    end_cut_normal: [0.0; 3],
                    uv: None,
                    edge: None,
                    cells,
                    removed: false,
                    parent: None,
                    component: Value::Null,
                    values: Value::Null,
                });
            }
        }
        for (i, ul) in self.ulines.iter().enumerate() {
            for r in 0..nr {
                let cls = match ul.cls.as_str() {
                    "border" => "boundary",
                    "corner" => "corner",
                    _ => "mullion",
                };
                let mut cells = Vec::new();
                if i > 0 {
                    cells.push(format!("c{}.{r}", i - 1));
                }
                if i < nc {
                    cells.push(format!("c{i}.{r}"));
                }
                self.segments.push(Segment {
                    id: format!("v{i}.{r}"),
                    direction: "v",
                    line: i,
                    bay: r,
                    line_cls: ul.cls.clone(),
                    cls: cls.into(),
                    start: [0.0; 3],
                    end: [0.0; 3],
                    normal: ul.normal,
                    trim_start: 0.0,
                    trim_end: 0.0,
                    start_cut_normal: [0.0; 3],
                    end_cut_normal: [0.0; 3],
                    uv: None,
                    edge: None,
                    cells,
                    removed: false,
                    parent: None,
                    component: Value::Null,
                    values: Value::Null,
                });
            }
        }
        let pts: Vec<(V3, V3)> = self
            .segments
            .iter()
            .map(|sg| match sg.direction {
                "u" => (self.node(sg.bay, sg.line), self.node(sg.bay + 1, sg.line)),
                _ => (self.node(sg.line, sg.bay), self.node(sg.line, sg.bay + 1)),
            })
            .collect();
        for (sg, (a, b)) in self.segments.iter_mut().zip(pts) {
            sg.start = a;
            sg.end = b;
        }
        for r in 0..nr {
            for c in 0..nc {
                let (cc, rc) = (self.columns[c].cls.clone(), self.rows[r].cls.clone());
                self.cells.push(Cell {
                    id: format!("c{c}.{r}"),
                    column: c,
                    row: r,
                    columns: 1,
                    rows: 1,
                    cls: if rc != "main" { rc.clone() } else { cc.clone() },
                    column_cls: cc,
                    row_cls: rc,
                    component: Value::Null,
                    empty: false,
                    parent: None,
                    parts: Vec::new(),
                    sub_box: None,
                    values: Value::Null,
                    merged_into: None,
                    panel: None,
                    open_area: 0.0,
                    pieces: None,
                    shape: None,
                    edge_segs: Vec::new(),
                });
            }
        }
    }

    /// A segment as the FEEL value later steps read.
    pub fn segment_value(&self, sg: &Segment) -> Value {
        // Only an inner segment of a sub-grid has a `parent` (proposal 0031).
        let parent = sg.parent.as_deref().map(|p| ("parent", s(p)));
        // A level member over one bay of an arc, when the panes are curved (proposal 0069).
        let arc =
            (self.curved && sg.direction == "u" && sg.parent.is_none() && self.poly.is_none())
                .then(|| {
                    let col = self.columns.get(sg.bay)?;
                    self.runs[col.run]
                        .arc_between(col.s0, col.s1)
                        .map(|a| (a, col.s1 - col.s0))
                })
                .flatten();
        let mut fields = vec![
            ("id", s(&sg.id)),
            ("direction", s(sg.direction)),
            ("line_cls", s(&sg.line_cls)),
            ("cls", s(&sg.cls)),
            ("start", v3(sg.start)),
            ("end", v3(sg.end)),
            ("path", Value::List(vec![v3(sg.start), v3(sg.end)])),
            (
                "length",
                Value::Number(arc.map_or_else(|| norm(sub(sg.end, sg.start)), |(_, l)| l)),
            ),
            ("normal", v3(sg.normal)),
            ("trim_start", Value::Number(sg.trim_start)),
            ("trim_end", Value::Number(sg.trim_end)),
            ("start_cut_normal", v3(sg.start_cut_normal)),
            ("end_cut_normal", v3(sg.end_cut_normal)),
            (
                "cells",
                Value::List(sg.cells.iter().map(|c| s(c)).collect()),
            ),
            ("component", sg.component.clone()),
            ("values", sg.values.clone()),
            ("runs", self.runs_value(sg)),
        ];
        if self.curved {
            // Only a grid built with curved panes (proposal 0069) has these fields.
            fields.extend(vec![
                ("curved", Value::Bool(arc.is_some())),
                (
                    "arc",
                    match arc {
                        Some(((c, r, a0, sw), _)) => ctx(vec![
                            (
                                "centre",
                                Value::List(vec![Value::Number(c[0]), Value::Number(c[1])]),
                            ),
                            ("radius", Value::Number(r)),
                            ("start_angle", Value::Number(a0)),
                            ("sweep", Value::Number(sw)),
                        ]),
                        None => Value::Null,
                    },
                ),
            ]);
        }
        let mut v = ctx(fields);
        if let (Some(p), Value::Context(m)) = (parent, &mut v) {
            m.insert(p.0.into(), p.1);
        }
        v
    }

    fn cell_box(&self, c: &Cell) -> (usize, f64, f64, f64, f64) {
        if let Some(b) = c.sub_box {
            return b;
        }
        let (a, b) = (
            &self.columns[c.column],
            &self.columns[c.column + c.columns - 1],
        );
        (
            a.run,
            a.s0,
            b.s1,
            self.rows[c.row].t0,
            self.rows[c.row + c.rows - 1].t1,
        )
    }

    /// A cell as the FEEL value later steps read.
    pub fn cell_value(&self, c: &Cell) -> Value {
        let (r, s0, s1, t0, t1) = self.cell_box(c);
        let run = &self.runs[r];
        let (outline, width, height, origin): (Vec<V3>, f64, f64, V3) = match &c.shape {
            Some(sh) => {
                let (lo, hi) = sh.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |m, q| {
                    (
                        [m.0[0].min(q[0]), m.0[1].min(q[1])],
                        [m.1[0].max(q[0]), m.1[1].max(q[1])],
                    )
                });
                (
                    sh.iter().map(|q| run.at(q[0], q[1])).collect(),
                    hi[0] - lo[0],
                    hi[1] - lo[1],
                    run.at(lo[0], lo[1]),
                )
            }
            None => {
                let o = vec![
                    run.at(s0, t0),
                    run.at(s1, t0),
                    run.at(s1, t1),
                    run.at(s0, t1),
                ];
                (o.clone(), s1 - s0, t1 - t0, o[0])
            }
        };
        // On an arc run a flat cell spans the chord between its two posts (proposal 0069).
        let on_arc = run.arc.is_some() && c.shape.is_none();
        let chord = if on_arc {
            norm(sub(outline[1], outline[0]))
        } else {
            0.0
        };
        // A pane cut by a hole is cut flat, over the chord: a curved sheet has no openings.
        let curved = on_arc && self.curved && c.open_area <= 0.0;
        let (width, x_axis, cell_normal) = if curved {
            let mid = (s0 + s1) / 2.0;
            (s1 - s0, run.dir_at(mid), run.normal_at(mid))
        } else if on_arc {
            (
                chord,
                unit(sub(outline[1], outline[0])),
                run.chord_normal(s0, s1),
            )
        } else {
            (width, run.dir, run.normal)
        };
        let sagitta = match (&run.arc, on_arc) {
            (Some(a), true) => {
                let half = (s1 - s0) / a.radius / 2.0;
                a.radius * (1.0 - half.cos())
            }
            _ => 0.0,
        };
        let bay_angle = match (&run.arc, on_arc) {
            (Some(a), true) => ((s1 - s0) / a.radius).to_degrees(),
            _ => 0.0,
        };
        let area = match &c.shape {
            Some(sh) => poly::area(sh),
            None => width * height,
        };
        let (panel, insets) = c
            .panel
            .clone()
            .unwrap_or((outline.clone(), vec![0.0; outline.len()]));
        let ids = self.cell_segments(c);
        let mut fields = vec![
            ("id", s(&c.id)),
            ("column", Value::Number(c.column as f64)),
            ("row", Value::Number(c.row as f64)),
            ("cls", s(&c.cls)),
            ("column_cls", s(&c.column_cls)),
            ("row_cls", s(&c.row_cls)),
            ("corners", Value::Number(outline.len() as f64)),
            (
                "outline",
                Value::List(outline.iter().map(|p| v3(*p)).collect()),
            ),
            (
                "panel_outline",
                Value::List(panel.iter().map(|p| v3(*p)).collect()),
            ),
            (
                "insets",
                Value::List(insets.iter().map(|x| Value::Number(*x)).collect()),
            ),
            ("width", Value::Number(width)),
            ("height", Value::Number(height)),
            ("area", Value::Number(area)),
            ("origin", v3(origin)),
            ("x_axis", v3(x_axis)),
            ("y_axis", v3(run.up)),
            ("normal", v3(cell_normal)),
            ("chord", Value::Number(chord)),
            ("sagitta", Value::Number(sagitta)),
            ("bay_angle", Value::Number(bay_angle)),
            ("arc_length", Value::Number(s1 - s0)),
            ("segments", Value::List(ids.iter().map(|i| s(i)).collect())),
            ("component", c.component.clone()),
            ("empty", Value::Bool(c.empty)),
            ("open_area", Value::Number(c.open_area)),
            (
                "pieces",
                self.pieces_value(c, &outline, &(panel.clone(), insets.clone())),
            ),
            ("subdivided", Value::Bool(!c.parts.is_empty())),
            ("parts", Value::List(c.parts.iter().map(|p| s(p)).collect())),
            ("parent", c.parent.as_deref().map_or(Value::Null, s)),
            ("values", c.values.clone()),
        ];
        if self.curved {
            // Only a grid built with curved panes (proposal 0069) has these fields.
            fields.extend(vec![
                ("curved", Value::Bool(curved)),
                (
                    "arc",
                    match (curved, run.arc_between(s0, s1)) {
                        (true, Some((c, r, a0, sw))) => ctx(vec![
                            (
                                "centre",
                                Value::List(vec![Value::Number(c[0]), Value::Number(c[1])]),
                            ),
                            ("radius", Value::Number(r)),
                            ("start_angle", Value::Number(a0)),
                            ("sweep", Value::Number(sw)),
                        ]),
                        _ => Value::Null,
                    },
                ),
            ]);
        }
        ctx(fields)
    }

    /// Ids of the segments round a cell: bottom, right, top, left.
    fn cell_segments(&self, c: &Cell) -> Vec<String> {
        if c.shape.is_some() || c.parent.is_some() {
            return c.edge_segs.iter().flatten().cloned().collect();
        }
        self.cell_sides(c).into_iter().flatten().collect()
    }

    fn cell_sides(&self, c: &Cell) -> [Vec<String>; 4] {
        let cols = c.column..c.column + c.columns;
        let rows = c.row..c.row + c.rows;
        [
            cols.clone().map(|k| format!("h{}.{k}", c.row)).collect(),
            rows.clone()
                .map(|k| format!("v{}.{k}", c.column + c.columns))
                .collect(),
            cols.map(|k| format!("h{}.{k}", c.row + c.rows)).collect(),
            rows.map(|k| format!("v{}.{k}", c.column)).collect(),
        ]
    }

    fn seg_index(&self, id: &str) -> Option<usize> {
        self.segments
            .iter()
            .position(|sg| sg.id == id && !sg.removed)
    }

    fn cell_index(&self, id: &str) -> Option<usize> {
        self.cells
            .iter()
            .position(|c| c.id == id && c.merged_into.is_none())
    }

    /// Lay out the support rules (proposal 0030 §1 and §2). An invalid rule is kept in
    /// `unused_supports` and places nothing.
    pub fn apply_supports(&mut self, rules: &Value) {
        let Value::List(rules) = rules else {
            return;
        };
        for (r, rule) in rules.iter().enumerate() {
            match self.rule_supports(r, rule) {
                Some((made, clashes)) => {
                    self.supports.extend(made);
                    self.support_clashes.extend(clashes);
                }
                None => self.unused_supports.push(rule.clone()),
            }
        }
    }

    fn rule_supports(&self, r: usize, rule: &Value) -> Option<(Vec<Support>, Vec<Value>)> {
        let direction: &'static str = match text(rule, "direction")?.as_str() {
            "upright" => "upright",
            "level" => "level",
            _ => return None,
        };
        let number = |k: &str, default: f64| match field(rule, k) {
            None => Some(default),
            Some(Value::Number(n)) => Some(*n),
            Some(_) => None,
        };
        let turn = number("turn", 0.0)?;
        let along = number("offset_along", 0.0)?;
        let across = number("offset_across", 0.0)?;
        // A level member stops this far short of each end of its run (not used by upright members).
        let inset = number("inset", 0.0)?;
        // At a corner a member keeps this far behind the plane of the next run (0 = off).
        let clear = number("corner_clearance", 0.0)?;
        if clear < 0.0 {
            return None;
        }
        // `ends`: false, true (both), or "start" / "end" (only the line at that end).
        let (ends_start, ends_end) = match field(rule, "ends") {
            None => (false, false),
            Some(Value::Bool(b)) => (*b, *b),
            Some(Value::String(t)) if t == "start" => (true, false),
            Some(Value::String(t)) if t == "end" => (false, true),
            Some(Value::String(t)) if t == "both" => (true, true),
            Some(_) => return None,
        };
        let cls = match field(rule, "cls") {
            None => "support".to_string(),
            Some(Value::String(c)) => c.clone(),
            Some(_) => return None,
        };
        let layout = field(rule, "layout")?;
        let lines_of = |length: f64, args: &Value| -> Option<Vec<f64>> {
            let (lines, _) = read_layout(&opo_feel::layout(length, args)).ok()?;
            Some(
                lines
                    .into_iter()
                    .filter(|(at, c)| {
                        c != "border"
                            || (ends_start && *at <= EPSILON)
                            || (ends_end && *at >= length - EPSILON)
                    })
                    .map(|(at, _)| at + along)
                    .collect(),
            )
        };
        // The members: (run, position along its layout, start, end).
        let mut at_run: Vec<(usize, f64, V3, V3)> = Vec::new();
        let mut clashes: Vec<Value> = Vec::new();
        let height = self.vlines.last().map_or(0.0, |l| l.t);
        let clash = |run: usize, at: f64, end: &str| {
            ctx(vec![
                ("rule", Value::Number(r as f64)),
                ("run", Value::Number(run as f64)),
                ("at", Value::Number(at)),
                ("end", s(end)),
            ])
        };
        match direction {
            "upright" => {
                for (k, run) in self.runs.iter().enumerate() {
                    let mut ps: Vec<f64> = lines_of(run.length, layout)?
                        .into_iter()
                        .filter(|p| *p >= -EPSILON && *p <= run.length + EPSILON)
                        .collect();
                    ps.sort_by(f64::total_cmp);
                    let (lo, hi) = self.corner_limits(k, across, clear);
                    // Members that would stand in the frame of the next run: the first one
                    // moves to the limit when that is free, the others are left out.
                    let mut kept: Vec<f64> = Vec::new();
                    let mut moved = false;
                    for (i, &p) in ps.iter().enumerate() {
                        let near = lo.is_some_and(|l| p < l - EPSILON);
                        let far = hi.is_some_and(|h| p > h + EPSILON);
                        if !near && !far {
                            kept.push(p);
                            continue;
                        }
                        let first_near =
                            near && !ps[..i].iter().any(|q| lo.is_some_and(|l| *q < l - EPSILON));
                        let last_far = far
                            && !ps[i + 1..]
                                .iter()
                                .any(|q| hi.is_some_and(|h| *q > h + EPSILON));
                        let target = if first_near {
                            lo
                        } else if last_far {
                            hi
                        } else {
                            None
                        };
                        let free = target.is_some_and(|t| {
                            t >= lo.unwrap_or(-1.0) - EPSILON
                                && t <= hi.unwrap_or(run.length + 1.0) + EPSILON
                                && t >= -EPSILON
                                && t <= run.length + EPSILON
                                && !ps.iter().any(|q| {
                                    (*q - t).abs() < EPSILON
                                        || (near && *q > p + EPSILON && *q < t)
                                        || (far && *q < p - EPSILON && *q > t)
                                })
                        });
                        let end = if near { "start" } else { "end" };
                        match (free, target) {
                            (true, Some(t)) if !moved || !near => kept.push(t),
                            _ => clashes.push(clash(k, p, end)),
                        }
                        moved |= free && near;
                    }
                    kept.sort_by(f64::total_cmp);
                    kept.dedup_by(|a, b| (*a - *b).abs() < EPSILON);
                    for p in kept {
                        at_run.push((k, p, run.at(p, 0.0), run.at(p, height)));
                    }
                }
            }
            _ => {
                let scaled = scale_within(layout, self.level_scale);
                let heights = lines_of(height, &scaled)?;
                for (k, run) in self.runs.iter().enumerate() {
                    // A level member along an arc is not placed in this version.
                    if run.length <= 2.0 * inset + EPSILON || run.arc.is_some() {
                        continue;
                    }
                    let (lo, hi) = self.corner_limits(k, across, clear);
                    let from = inset.max(lo.unwrap_or(0.0));
                    let to = (run.length - inset).min(hi.unwrap_or(run.length));
                    for &t in &heights {
                        if t < -EPSILON || t > height + EPSILON {
                            continue;
                        }
                        if to - from <= EPSILON {
                            clashes.push(clash(k, t, if lo.is_some() { "start" } else { "end" }));
                            continue;
                        }
                        at_run.push((k, t, run.at(from, t), run.at(to, t)));
                    }
                }
            }
        }
        let mut made = Vec::new();
        for (index, (k, p, a, b)) in at_run.into_iter().enumerate() {
            let normal = self.runs[k].normal;
            let back = mul(normal, -across);
            let (a, b) = (add(a, back), add(b, back));
            let axis = unit(sub(b, a));
            let (sin, cos) = turn.to_radians().sin_cos();
            let depth = add(
                add(mul(normal, cos), mul(cross(axis, normal), sin)),
                mul(axis, dot(axis, normal) * (1.0 - cos)),
            );
            made.push(Support {
                id: format!("s{r}.{index}"),
                rule: r,
                direction,
                index,
                run: k,
                at: p,
                start: a,
                end: b,
                normal,
                offset_across: across,
                turn,
                depth_axis: depth,
                cls: cls.clone(),
                component: Value::Null,
                values: Value::Null,
            });
        }
        Some((made, clashes))
    }

    /// Where a member of run `k` at `across` behind the run's plane must stop at its two
    /// corners so that its centre line keeps `clear` behind the plane of the next run
    /// (`corner_clearance`): the smallest and the largest position along the run, `None` where
    /// nothing is in the way. A corner of a straight run with another straight run only; a
    /// join with an arc is not covered. Only the side where the member is behind the other
    /// run's plane (the inside of the bend) counts, so the outside of a corner never moves.
    fn corner_limits(&self, k: usize, across: f64, clear: f64) -> (Option<f64>, Option<f64>) {
        let run = &self.runs[k];
        if clear <= 0.0 || run.arc.is_some() {
            return (None, None);
        }
        let back = mul(run.normal, -across);
        let limit = |other: &Run, corner: V3, sign: f64, from_end: bool| -> Option<f64> {
            if other.arc.is_some() {
                return None;
            }
            // How fast the distance behind the other plane grows moving away from the corner.
            let slope = dot(mul(other.normal, -1.0), mul(run.dir, sign));
            if slope <= 1e-9 {
                return None;
            }
            let at_corner = dot(mul(other.normal, -1.0), back);
            let reach = (clear - at_corner) / slope;
            let _ = corner;
            (reach > EPSILON).then_some(if from_end { run.length - reach } else { reach })
        };
        let lo = if k > 0 {
            limit(&self.runs[k - 1], run.origin, 1.0, false)
        } else {
            None
        };
        let hi = if k + 1 < self.runs.len() {
            limit(&self.runs[k + 1], run.at(run.length, 0.0), -1.0, true)
        } else {
            None
        };
        (lo, hi)
    }

    /// The parts of a support that are not open (proposal 0030 §3, resolved by the
    /// maintainer): the member is read against the holes on its line in the surface, whatever
    /// its `offset_across`. Each run is `{start, end, path, length, from, to, trim_start,
    /// trim_end}`; the ends a hole made have trim 0, as the support's own ends do. `from` and
    /// `to` are in the units of the hole outlines: the height for an upright member, the
    /// distance along the baseline for a level one.
    fn support_runs_value(&self, sp: &Support) -> Value {
        let run = &self.runs[sp.run];
        let height = self.vlines.last().map_or(0.0, |l| l.t);
        let (a, b): (P2, P2) = if sp.direction == "upright" {
            ([sp.at, 0.0], [sp.at, height])
        } else {
            ([0.0, sp.at], [run.length, sp.at])
        };
        let parts = match self.open.get(sp.run) {
            Some(o) => holes::runs_outside(&o.raw, a, b),
            None => vec![(0.0, 1.0)],
        };
        let before: f64 = self.runs[..sp.run].iter().map(|r| r.length).sum();
        let along = |t: f64| -> f64 {
            if sp.direction == "upright" {
                (a[1] + (b[1] - a[1]) * t) / self.level_scale
            } else {
                before + a[0] + (b[0] - a[0]) * t
            }
        };
        let at = |t: f64| add(sp.start, mul(sub(sp.end, sp.start), t));
        Value::List(
            parts
                .iter()
                .map(|&(f, t)| {
                    let start = if f <= 0.0 { sp.start } else { at(f) };
                    let end = if t >= 1.0 { sp.end } else { at(t) };
                    ctx(vec![
                        ("start", v3(start)),
                        ("end", v3(end)),
                        ("path", Value::List(vec![v3(start), v3(end)])),
                        ("length", Value::Number(norm(sub(end, start)))),
                        ("from", Value::Number(along(f))),
                        ("to", Value::Number(along(t))),
                        ("trim_start", Value::Number(0.0)),
                        ("trim_end", Value::Number(0.0)),
                    ])
                })
                .collect(),
        )
    }

    /// A support as the FEEL value later steps read.
    fn support_value(&self, sp: &Support) -> Value {
        ctx(vec![
            ("id", s(&sp.id)),
            ("rule", Value::Number(sp.rule as f64)),
            ("direction", s(sp.direction)),
            ("index", Value::Number(sp.index as f64)),
            ("run", Value::Number(sp.run as f64)),
            ("at", Value::Number(sp.at)),
            ("path", Value::List(vec![v3(sp.start), v3(sp.end)])),
            ("normal", v3(sp.normal)),
            ("offset_across", Value::Number(sp.offset_across)),
            ("turn", Value::Number(sp.turn)),
            ("depth_axis", v3(sp.depth_axis)),
            ("length", Value::Number(norm(sub(sp.end, sp.start)))),
            ("cls", s(&sp.cls)),
            ("trim_start", Value::Number(0.0)),
            ("trim_end", Value::Number(0.0)),
            ("runs", self.support_runs_value(sp)),
            ("component", sp.component.clone()),
            ("values", sp.values.clone()),
        ])
    }

    /// Apply instance overrides (proposal 0001 §5). Edits whose id is not in the grid, or that
    /// are invalid, are kept in `unused_overrides`.
    pub fn apply_overrides(&mut self, overrides: &Value) {
        let Value::List(edits) = overrides else {
            return;
        };
        // A `remove` that merges cells is applied before the other edits, so a cell edit is read
        // against the merged cells (proposal 0028 §3); the others follow in list order.
        let mut unused = vec![false; edits.len()];
        for (k, e) in edits.iter().enumerate() {
            if let Some(id) = text(e, "remove") {
                unused[k] = !self.remove(&id);
            }
        }
        for (k, e) in edits.iter().enumerate() {
            if text(e, "remove").is_some() {
                continue;
            }
            // `component: null` is written as a key whose value is null.
            let null_component =
                matches!(e, Value::Context(c) if matches!(c.get("component"), Some(Value::Null)));
            let ok = if let Some(id) = text(e, "segment") {
                match self.seg_index(&id) {
                    // Only a cell can be empty, and `remove` is the way to drop a member.
                    Some(_) if null_component => false,
                    Some(i) => {
                        let sg = &mut self.segments[i];
                        if let Some(c) = text(e, "cls") {
                            sg.cls = c;
                        }
                        if let Some(c) = field(e, "component") {
                            sg.component = c.clone();
                        }
                        if let Some(v) = field(e, "values") {
                            sg.values = v.clone();
                        }
                        true
                    }
                    None => match self.sub_segment_index(&id) {
                        // An inner segment of a sub-grid (proposal 0031).
                        Some(_) if null_component => false,
                        Some((si, i)) => {
                            let sg = &mut self.subs[si].segments[i];
                            if let Some(c) = text(e, "cls") {
                                sg.cls = c;
                            }
                            if let Some(c) = field(e, "component") {
                                sg.component = c.clone();
                            }
                            if let Some(v) = field(e, "values") {
                                sg.values = v.clone();
                            }
                            self.subs[si].edits.push(k);
                            true
                        }
                        None => false,
                    },
                }
            } else if let Some(id) = text(e, "support") {
                // `component: null` removes the support (proposal 0030 §4); it takes no values.
                match self.supports.iter().position(|x| x.id == id) {
                    Some(_) if null_component && field(e, "values").is_some() => false,
                    Some(i) if null_component => {
                        self.supports.remove(i);
                        true
                    }
                    Some(i) => {
                        let sp = &mut self.supports[i];
                        if let Some(x) = field(e, "component") {
                            sp.component = x.clone();
                        }
                        if let Some(v) = field(e, "values") {
                            sp.values = v.clone();
                        }
                        true
                    }
                    None => false,
                }
            } else if let Some(id) = text(e, "cell") {
                if field(e, "grid").is_some() {
                    // A grid inside the cell (proposal 0031 §1); the edit is read in list order.
                    let cls = text(e, "cls");
                    let ok = self.grid_edit(&id, e, &mut unused);
                    if let (true, Some(x), Some(i)) = (ok, cls, self.cell_index(&id)) {
                        self.cells[i].cls = x;
                    }
                    ok
                } else {
                    match self.cell_index(&id) {
                        // Nothing to give values to.
                        Some(_) if null_component && field(e, "values").is_some() => false,
                        Some(i) => {
                            // A component or an empty cell takes the sub-grid away: the last
                            // edit wins (proposal 0031 §1).
                            if field(e, "component").is_some() {
                                self.drop_sub(i, &mut unused);
                            }
                            let c = &mut self.cells[i];
                            if let Some(x) = text(e, "cls") {
                                c.cls = x;
                            }
                            if null_component {
                                c.empty = true;
                                c.component = Value::Null;
                            } else if let Some(x) = field(e, "component") {
                                c.empty = false;
                                c.component = x.clone();
                            }
                            if let Some(v) = field(e, "values") {
                                c.values = v.clone();
                            }
                            self.cell_edits.push((id.clone(), e.clone()));
                            true
                        }
                        None => match self.sub_cell_index(&id) {
                            // A cell of a sub-grid.
                            Some(_) if null_component && field(e, "values").is_some() => false,
                            Some((si, i)) => {
                                let c = &mut self.subs[si].cells[i];
                                if let Some(x) = text(e, "cls") {
                                    c.cls = x;
                                }
                                if null_component {
                                    c.empty = true;
                                    c.component = Value::Null;
                                } else if let Some(x) = field(e, "component") {
                                    c.empty = false;
                                    c.component = x.clone();
                                }
                                if let Some(v) = field(e, "values") {
                                    c.values = v.clone();
                                }
                                self.subs[si].edits.push(k);
                                self.cell_edits.push((id.clone(), e.clone()));
                                true
                            }
                            None => false,
                        },
                    }
                }
            } else {
                false
            };
            unused[k] = !ok;
        }
        for (k, e) in edits.iter().enumerate() {
            if unused[k] {
                self.unused.push(e.clone());
            }
        }
    }

    /// Read the holes of the instance (proposal 0029): cut each to the surface, find the cells
    /// each one opens and cut those cells into pieces. A hole that is not valid is kept in
    /// `unused_holes` and changes nothing. Call after `apply_overrides`.
    pub fn apply_holes(&mut self, input: &Value) -> Result<(), Error> {
        let Value::List(list) = input else {
            return Ok(());
        };
        for e in list {
            if let Some(at) = self.arc_hole(e) {
                return Err(op(format!(
                    "the hole {} lies on an arc of the baseline (run {}) and is not wholly inside one bay (proposal 0069): a hole on an arc must stay between two posts; move it or make it narrower",
                    text(e, "id").unwrap_or_else(|| "without an id".into()),
                    at + 1
                )));
            }
        }
        let nruns = self.runs.len();
        let mut raws: Vec<Vec<geo::MultiPolygon<f64>>> = vec![Vec::new(); nruns];
        let mut clips: Vec<Vec<geo::MultiPolygon<f64>>> = vec![Vec::new(); nruns];
        let mut found: Vec<(Hole, usize, geo::MultiPolygon<f64>)> = Vec::new();
        for e in list {
            match self.read_hole(e) {
                Some((raw, clipped, run, id)) => {
                    raws[run].push(geo::MultiPolygon(vec![raw]));
                    clips[run].push(clipped.clone());
                    found.push((
                        Hole {
                            id,
                            area: holes::area_of(&clipped),
                            cells: Vec::new(),
                        },
                        run,
                        clipped,
                    ));
                }
                None => self.unused_holes.push(e.clone()),
            }
        }
        if found.is_empty() {
            return Ok(());
        }
        self.open = (0..nruns)
            .map(|r| Open {
                raw: holes::union_all(&raws[r]),
                clipped: holes::union_all(&clips[r]),
            })
            .collect();
        // Each cell, cut by the opening of its run: the main cells, then the sub-cells of the
        // grids inside cells (proposal 0031), which are cells like any other.
        let mut locs: Vec<(Option<usize>, usize)> =
            (0..self.cells.len()).map(|k| (None, k)).collect();
        for (si, sub) in self.subs.iter().enumerate() {
            locs.extend((0..sub.cells.len()).map(|k| (Some(si), k)));
        }
        for (si, k) in locs {
            let cell = match si {
                None => &self.cells[k],
                Some(si) => &self.subs[si].cells[k],
            };
            if cell.merged_into.is_some() {
                continue;
            }
            let (r, s0, s1, t0, t1) = self.cell_box(cell);
            if self.open[r].clipped.0.is_empty() {
                continue;
            }
            // A cell of a polygon surface is the grid rectangle cut to the polygon.
            let shape = cell.shape.as_ref().map(|sh| holes::polygon(sh));
            let (open_area, pieces) = match &shape {
                Some(sh) => holes::cut_shape(sh, &self.open[r].clipped),
                None => holes::cut_cell((s0, s1, t0, t1), &self.open[r].clipped),
            };
            let id = cell.id.clone();
            for (h, run, clipped) in &mut found {
                let over = match &shape {
                    Some(sh) => holes::overlap_shape(sh, clipped),
                    None => holes::overlap((s0, s1, t0, t1), clipped),
                };
                if *run == r && over > 1e-9 {
                    h.cells.push(id.clone());
                }
            }
            let c = match si {
                None => &mut self.cells[k],
                Some(si) => &mut self.subs[si].cells[k],
            };
            // On an arc the pane is the chord: developed areas shrink by chord / arc.
            let squeeze = match &self.runs[r].arc {
                Some(_) if s1 > s0 => {
                    let run = &self.runs[r];
                    norm(sub(run.at(s1, t0), run.at(s0, t0))) / (s1 - s0)
                }
                _ => 1.0,
            };
            c.open_area = open_area * squeeze;
            if pieces.is_empty() {
                // Wholly open: the opening wins over any edit of the cell (proposal 0029 §3).
                c.empty = true;
                c.component = Value::Null;
                c.values = Value::Null;
                let edits = std::mem::take(&mut self.cell_edits);
                for (cell, e) in edits {
                    if cell == id {
                        self.unused.push(e);
                    } else {
                        self.cell_edits.push((cell, e));
                    }
                }
            }
            c.pieces = Some(pieces);
        }
        self.holes = found.into_iter().map(|f| f.0).collect();
        Ok(())
    }

    /// One hole of the input: its outline in the plane of its run, the same cut to the surface,
    /// its run and its id; `None` if it is not valid.
    /// The run, if it is an arc, that the outline of a hole touches.
    fn arc_hole(&self, e: &Value) -> Option<usize> {
        let Some(Value::List(points)) = field(e, "outline") else {
            return None;
        };
        let us: Vec<f64> = points
            .iter()
            .filter_map(|p| point(p).and_then(|q| q.first().copied()))
            .collect();
        let lo = us.iter().copied().fold(f64::MAX, f64::min);
        let hi = us.iter().copied().fold(f64::MIN, f64::max);
        let mut at = 0.0;
        for (r, run) in self.runs.iter().enumerate() {
            if run.arc.is_some()
                && hi.min(at + run.length) - lo.max(at) > holes::TOL
                && !self.in_one_bay(r, lo - at, hi - at)
            {
                return Some(r);
            }
            at += run.length;
        }
        None
    }

    /// Whether `lo..hi` (developed length from the start of run `r`) lies in one bay of it:
    /// the pane of a flat bay is one piece of glass, so a hole inside it is cut as in a
    /// straight run (proposal 0069 §5, second stage).
    fn in_one_bay(&self, r: usize, lo: f64, hi: f64) -> bool {
        self.columns
            .iter()
            .any(|c| c.run == r && lo >= c.s0 - holes::TOL && hi <= c.s1 + holes::TOL)
    }

    fn read_hole(
        &self,
        e: &Value,
    ) -> Option<(geo::Polygon<f64>, geo::MultiPolygon<f64>, usize, Value)> {
        let Some(Value::List(points)) = field(e, "outline") else {
            return None;
        };
        let mut pts: Vec<P2> = Vec::new();
        for p in points {
            let q = point(p)?;
            if q.len() != 2 {
                return None;
            }
            pts.push([q[0], q[1] * self.hole_scale]);
        }
        if !holes::is_simple(&pts) {
            return None;
        }
        // The run: the hole must lie in one straight run of the baseline.
        let mut offset = Vec::new();
        let mut at = 0.0;
        for r in &self.runs {
            offset.push(at);
            at += r.length;
        }
        let (lo, hi) = pts
            .iter()
            .fold((f64::MAX, f64::MIN), |m, q| (m.0.min(q[0]), m.1.max(q[0])));
        let touched: Vec<usize> = (0..self.runs.len())
            .filter(|&r| {
                hi.min(offset[r] + self.runs[r].length) - lo.max(offset[r]) > holes::TOL
                    || (r == 0 && hi.min(self.runs[r].length) - lo > holes::TOL)
            })
            .collect();
        let [run] = touched.as_slice() else {
            return None;
        };
        if self.runs[*run].arc.is_some()
            && !self.in_one_bay(*run, lo - offset[*run], hi - offset[*run])
        {
            return None;
        }
        let local: Vec<P2> = pts.iter().map(|q| [q[0] - offset[*run], q[1]]).collect();
        let height = self.vlines.last()?.t;
        let raw = holes::polygon(&local);
        let clipped = match &self.poly {
            Some(p) => holes::clip_to_polygon(&raw, &p.pts),
            None => holes::clip_to_surface(&raw, self.runs[*run].length, height),
        };
        if holes::area_of(&clipped) < 1e-9 {
            return None;
        }
        let id = field(e, "id").cloned().unwrap_or(Value::Null);
        Some((raw, clipped, *run, id))
    }

    /// The line of a segment in the plane of its run: the run and the two ends.
    fn segment_line(&self, sg: &Segment) -> Option<(usize, P2, P2)> {
        if self.poly.is_some() {
            // A polygon surface is one run; every segment has its ends in the plane.
            return sg.uv.map(|[a, b]| (0, a, b));
        }
        if let Some(pid) = &sg.parent {
            // An inner line of a sub-grid: its ends in the plane of the run of its cell.
            let cell = self.cells.iter().find(|c| &c.id == pid)?;
            let r = self.cell_box(cell).0;
            let run = &self.runs[r];
            let at = |q: V3| -> P2 {
                let d = sub(q, run.origin);
                [
                    dot(d, run.dir) / dot(run.dir, run.dir),
                    dot(d, run.up) / dot(run.up, run.up),
                ]
            };
            return Some((r, at(sg.start), at(sg.end)));
        }
        if sg.direction == "u" {
            let (c, t) = (&self.columns[sg.bay], self.vlines[sg.line].t);
            Some((c.run, [c.s0, t], [c.s1, t]))
        } else {
            let (l, rw) = (&self.ulines[sg.line], &self.rows[sg.bay]);
            Some((l.run, [l.s, rw.t0], [l.s, rw.t1]))
        }
    }

    /// The parts of a segment that are not open, as `(from, to)` fractions of it. A segment the
    /// holes do not touch is one whole run.
    fn segment_runs(&self, sg: &Segment) -> Vec<(f64, f64)> {
        if let Some((r, a, b)) = self.segment_line(sg) {
            if let Some(o) = self.open.get(r) {
                return holes::runs_outside(&o.raw, a, b);
            }
        }
        vec![(0.0, 1.0)]
    }

    /// The runs of a segment as FEEL values: where each starts and ends, its path, its length
    /// and the trims and end cuts (square where it was cut by a hole).
    fn runs_value(&self, sg: &Segment) -> Value {
        let parts = self.segment_runs(sg);
        let (a, b) = (sg.start, sg.end);
        let at = |t: f64| add(a, mul(sub(b, a), t));
        let whole = norm(sub(b, a));
        let along = |t: f64| -> f64 {
            // Where on the line the point is: the distance along the baseline for a member that
            // runs along it, the height for an upright one.
            match self.segment_line(sg) {
                Some((r, p, q)) => {
                    let x = [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
                    if sg.direction == "u" {
                        self.runs[..r].iter().map(|r| r.length).sum::<f64>() + x[0]
                    } else if sg.direction == "e" {
                        // A member on a sloping edge: the distance from its start.
                        poly::len(poly::sub(x, p))
                    } else {
                        x[1] / self.hole_scale
                    }
                }
                None => t * whole,
            }
        };
        Value::List(
            parts
                .iter()
                .map(|&(f, t)| {
                    let start = if f <= 0.0 { sg.start } else { at(f) };
                    let end = if t >= 1.0 { sg.end } else { at(t) };
                    let d = unit(sub(sg.end, sg.start));
                    let cut = f > 0.0 || t < 1.0;
                    let mut fields = vec![
                        ("start", v3(start)),
                        ("end", v3(end)),
                        ("path", Value::List(vec![v3(start), v3(end)])),
                        ("length", Value::Number(norm(sub(end, start)))),
                        ("from", Value::Number(along(f))),
                        ("to", Value::Number(along(t))),
                        (
                            "trim_start",
                            Value::Number(if f <= 0.0 { sg.trim_start } else { 0.0 }),
                        ),
                        (
                            "trim_end",
                            Value::Number(if t >= 1.0 { sg.trim_end } else { 0.0 }),
                        ),
                        (
                            "start_cut_normal",
                            v3(if f <= 0.0 {
                                sg.start_cut_normal
                            } else {
                                [0.0 - d[0], 0.0 - d[1], 0.0 - d[2]]
                            }),
                        ),
                        (
                            "end_cut_normal",
                            v3(if t >= 1.0 { sg.end_cut_normal } else { d }),
                        ),
                    ];
                    // A level member cut by a hole is a straight piece over the chord, not an
                    // arc (a curved member over a whole bay only).
                    if cut && self.curved {
                        fields.push(("curved", Value::Bool(false)));
                        fields.push(("arc", Value::Null));
                    }
                    ctx(fields)
                })
                .collect(),
        )
    }

    /// The pieces of a cell as FEEL values (proposal 0029 §2). A cell the holes do not touch
    /// has one piece, its own outline; a piece is inset by the face widths of the members on
    /// the sides of the cell, and not along the edge of a hole.
    fn pieces_value(&self, c: &Cell, outline: &[V3], panel: &(Vec<V3>, Vec<f64>)) -> Value {
        let (r, s0, s1, t0, t1) = self.cell_box(c);
        let run = &self.runs[r];
        let Some(pieces) = &c.pieces else {
            return Value::List(vec![ctx(vec![
                (
                    "outline",
                    Value::List(outline.iter().map(|p| v3(*p)).collect()),
                ),
                ("voids", Value::List(Vec::new())),
                (
                    "area",
                    Value::Number(
                        c.shape
                            .as_ref()
                            .map_or((s1 - s0) * (t1 - t0), |sh| poly::area(sh)),
                    ),
                ),
                (
                    "panel_outline",
                    Value::List(panel.0.iter().map(|p| v3(*p)).collect()),
                ),
                (
                    "insets",
                    Value::List(panel.1.iter().map(|x| Value::Number(*x)).collect()),
                ),
            ])]);
        };
        let ins: [f64; 4] = match panel.1.as_slice() {
            [a, b, c, d] => [*a, *b, *c, *d],
            _ => [0.0; 4],
        };
        let near = |a: f64, b: f64| (a - b).abs() < holes::TOL;
        Value::List(
            pieces
                .iter()
                .map(|p| {
                    let n = p.outline.len();
                    // Each edge that runs along a side of the cell takes that side's inset.
                    let per_edge: Vec<f64> = (0..n)
                        .map(|i| {
                            let (a, b) = (p.outline[i], p.outline[(i + 1) % n]);
                            if let Some(sh) = &c.shape {
                                // A cell of a polygon surface: the edge of the cell it runs
                                // along (proposal 0032).
                                let m = sh.len();
                                return (0..m)
                                    .find(|&k| {
                                        let (x, y) = (sh[k], sh[(k + 1) % m]);
                                        poly::distance_to_segment(a, x, y) < holes::TOL
                                            && poly::distance_to_segment(b, x, y) < holes::TOL
                                    })
                                    .and_then(|k| panel.1.get(k).copied())
                                    .unwrap_or(0.0);
                            }
                            if near(a[1], t0) && near(b[1], t0) {
                                ins[0]
                            } else if near(a[0], s1) && near(b[0], s1) {
                                ins[1]
                            } else if near(a[1], t1) && near(b[1], t1) {
                                ins[2]
                            } else if near(a[0], s0) && near(b[0], s0) {
                                ins[3]
                            } else {
                                0.0
                            }
                        })
                        .collect();
                    let inner = poly::inset(&p.outline, &per_edge).unwrap_or(p.outline.clone());
                    // On an arc the pane is the chord: developed lengths shrink by chord / arc.
                    let squeeze = match &run.arc {
                        Some(_) if s1 > s0 => norm(sub(run.at(s1, t0), run.at(s0, t0))) / (s1 - s0),
                        _ => 1.0,
                    };
                    let area = squeeze
                        * (poly::area(&p.outline)
                            + p.voids.iter().map(|v| poly::area(v)).sum::<f64>());
                    let to3 = |q: &Vec<P2>| {
                        Value::List(
                            q.iter()
                                .map(|x| v3(run.at_pane(s0, s1, x[0], x[1])))
                                .collect(),
                        )
                    };
                    ctx(vec![
                        ("outline", to3(&p.outline)),
                        ("voids", Value::List(p.voids.iter().map(&to3).collect())),
                        ("area", Value::Number(area)),
                        ("panel_outline", to3(&inner)),
                        (
                            "insets",
                            Value::List(per_edge.iter().map(|x| Value::Number(*x)).collect()),
                        ),
                    ])
                })
                .collect(),
        )
    }

    /// What the holes did, as FEEL values: the report `holes` (proposal 0029 §4).
    fn holes_value(&self) -> Value {
        Value::List(
            self.holes
                .iter()
                .map(|h| {
                    ctx(vec![
                        ("id", h.id.clone()),
                        ("area", Value::Number(h.area)),
                        ("cells", Value::List(h.cells.iter().map(|c| s(c)).collect())),
                    ])
                })
                .collect(),
        )
    }

    /// Remove an inner segment and merge the cells on either side, if they form a rectangle.
    fn remove(&mut self, id: &str) -> bool {
        if self.poly.is_some() {
            return false; // cells of a polygon surface are not merged in this version
        }
        let Some(k) = self.seg_index(id) else {
            return false;
        };
        if matches!(self.segments[k].line_cls.as_str(), "border" | "corner") {
            return false;
        }
        let names = self.segments[k].cells.clone();
        let [a, b] = names.as_slice() else {
            return false;
        };
        let (Some(ia), Some(ib)) = (self.cell_index(a), self.cell_index(b)) else {
            return false;
        };
        let (ca, cb) = (self.cells[ia].clone(), self.cells[ib].clone());
        let horizontal = self.segments[k].direction == "u"; // merges a column of cells
        let fits = if horizontal {
            ca.column == cb.column && ca.columns == cb.columns
        } else {
            ca.row == cb.row && ca.rows == cb.rows
        };
        if !fits {
            return false;
        }
        let (lo, hi) = if (ca.column, ca.row) <= (cb.column, cb.row) {
            (ia, ib)
        } else {
            (ib, ia)
        };
        let other = self.cells[hi].clone();
        let keep = &mut self.cells[lo];
        if horizontal {
            keep.rows += other.rows;
        } else {
            keep.columns += other.columns;
        }
        let keep_id = keep.id.clone();
        self.cells[hi].merged_into = Some(lo);
        self.segments[k].removed = true;
        for sg in &mut self.segments {
            for c in &mut sg.cells {
                if *c == other.id {
                    *c = keep_id.clone();
                }
            }
        }
        true
    }

    /// Trim of one end of a segment at a grid node, from the face widths of the members that
    /// meet there: a continuous member runs on past a border line by half the width of the
    /// border member it meets (a negative trim), so the frame's outer corners are square; any
    /// other member stops short of the continuous member through the node by half its width.
    fn node_trim(
        &self,
        sg: &Segment,
        node: usize,
        continuous: &str,
        width_of: &dyn Fn(&str) -> Option<f64>,
    ) -> f64 {
        if sg.direction == continuous {
            let (border, ids) = if sg.direction == "v" {
                (
                    self.vlines[node].cls == "border",
                    [
                        format!("h{node}.{}", sg.line),
                        format!("h{node}.{}", sg.line.wrapping_sub(1)),
                    ],
                )
            } else {
                (
                    self.ulines[node].cls == "border",
                    [
                        format!("v{node}.{}", sg.line),
                        format!("v{node}.{}", sg.line.wrapping_sub(1)),
                    ],
                )
            };
            if border {
                -ids.iter().find_map(|i| width_of(i)).unwrap_or(0.0) / 2.0
            } else {
                0.0
            }
        } else {
            let ids = if sg.direction == "u" {
                [
                    format!("v{node}.{}", sg.line),
                    format!("v{node}.{}", sg.line.wrapping_sub(1)),
                ]
            } else {
                [
                    format!("h{node}.{}", sg.line),
                    format!("h{node}.{}", sg.line.wrapping_sub(1)),
                ]
            };
            ids.iter().find_map(|i| width_of(i)).unwrap_or(0.0) / 2.0
        }
    }

    /// Trims and panel outlines from the members' face widths (`widths`: class → width).
    pub fn finish(&mut self, join: &str, widths: &BTreeMap<String, f64>) -> Result<(), Error> {
        let continuous = match join {
            "u_continuous" => "v",
            "v_continuous" => "u",
            other => return Err(op(format!("unknown join '{other}'"))),
        };
        let w = |sg: &Segment| widths.get(&sg.cls).copied().unwrap_or(0.0);
        let by_id: BTreeMap<String, f64> = self
            .segments
            .iter()
            .filter(|sg| !sg.removed)
            .map(|sg| (sg.id.clone(), w(sg)))
            .collect();
        let width_of = |id: &str| by_id.get(id).copied();
        if self.poly.is_some() {
            return self.finish_poly(continuous, widths, &by_id);
        }
        let mut trims = Vec::new();
        for sg in &self.segments {
            trims.push((
                self.node_trim(sg, sg.bay, continuous, &width_of),
                self.node_trim(sg, sg.bay + 1, continuous, &width_of),
            ));
        }
        for (sg, (a, b)) in self.segments.iter_mut().zip(trims) {
            sg.trim_start = a;
            sg.trim_end = b;
        }
        let mut panels = Vec::new();
        for c in &self.cells {
            if c.merged_into.is_some() {
                panels.push(None);
                continue;
            }
            let sides = self.cell_sides(c);
            let inset = |ids: &Vec<String>| {
                ids.iter()
                    .filter_map(|i| width_of(i))
                    .fold(0.0_f64, f64::max)
                    / 2.0
            };
            let ins = [
                inset(&sides[0]),
                inset(&sides[1]),
                inset(&sides[2]),
                inset(&sides[3]),
            ];
            let (r, s0, s1, t0, t1) = self.cell_box(c);
            let run = &self.runs[r];
            let (a0, a1, b0, b1) = (s0 + ins[3], s1 - ins[1], t0 + ins[0], t1 - ins[2]);
            panels.push(Some((
                vec![
                    run.at(a0, b0),
                    run.at(a1, b0),
                    run.at(a1, b1),
                    run.at(a0, b1),
                ],
                ins.to_vec(),
            )));
        }
        for (c, p) in self.cells.iter_mut().zip(panels) {
            c.panel = p;
        }
        let mut by_id = by_id;
        self.finish_subs(continuous, widths, &mut by_id);
        Ok(())
    }

    /// `finish` on a polygon surface (proposal 0014 §3 and §4).
    fn finish_poly(
        &mut self,
        continuous: &str,
        widths: &BTreeMap<String, f64>,
        by_id: &BTreeMap<String, f64>,
    ) -> Result<(), Error> {
        let width_of = |id: &str| by_id.get(id).copied();
        let run = self.runs[0].clone();
        let pts = self
            .poly
            .as_ref()
            .map(|p| p.pts.clone())
            .unwrap_or_default();
        let n = pts.len();
        let edge = |k: usize| (pts[k], pts[(k + 1) % n]);
        let axis_edge = |k: usize| {
            let (a, b) = edge(k);
            (a[0] - b[0]).abs() < 1e-9 || (a[1] - b[1]).abs() < 1e-9
        };
        // The outward normal of each edge, in the plane of the surface.
        let outward = |k: usize| {
            let (a, b) = edge(k);
            let d = poly::unit(poly::sub(b, a));
            [d[1], -d[0]]
        };
        let to3 = |d: P2| add(mul(run.dir, d[0]), mul(run.up, d[1]));
        let on = |x: P2, k: usize| {
            let (a, b) = edge(k);
            poly::distance_to_segment(x, a, b) < 1e-7
        };
        // The width of the boundary member of a sloping edge at a point.
        let boundary_width = |x: P2| {
            self.segments
                .iter()
                .filter(|sg| sg.edge.is_some() && !sg.removed)
                .find(|sg| {
                    sg.uv
                        .is_some_and(|[a, b]| poly::distance_to_segment(x, a, b) < 1e-7)
                })
                .and_then(|sg| width_of(&sg.id))
                .or_else(|| widths.get("boundary").copied())
                .unwrap_or(0.0)
        };
        let mut results = Vec::new();
        for sg in &self.segments {
            let Some([a, b]) = sg.uv else {
                results.push(((0.0, 0.0), (sg.start_cut_normal, sg.end_cut_normal)));
                continue;
            };
            let d = poly::unit(poly::sub(b, a));
            let member_edge = (0..n).find(|&k| on(a, k) && on(b, k));
            let mut trims = [0.0; 2];
            let mut cuts = [sg.start_cut_normal, sg.end_cut_normal];
            for end in 0..2 {
                let (p, o) = if end == 0 {
                    (a, [-d[0], -d[1]])
                } else {
                    (b, d)
                };
                let node = if end == 0 { sg.bay } else { sg.bay + 1 };
                let sloping: Vec<usize> = (0..n).filter(|&k| !axis_edge(k) && on(p, k)).collect();
                let legacy = |this: &Grid| match sg.edge {
                    Some(_) => 0.0,
                    None => this.node_trim(sg, node, continuous, &width_of),
                };
                if sloping.is_empty() {
                    trims[end] = legacy(self);
                    cuts[end] = to3(o);
                } else if member_edge.is_some() {
                    // A boundary member at a corner of the outline is mitred with its
                    // neighbour (square at a right angle).
                    let corner = pts.iter().position(|q| poly::len(poly::sub(*q, p)) < 1e-7);
                    let other = corner.and_then(|c| {
                        [pts[(c + n - 1) % n], pts[(c + 1) % n]]
                            .into_iter()
                            .map(|q| poly::unit(poly::sub(q, p)))
                            .find(|e| e[0] * -o[0] + e[1] * -o[1] < 0.999_999)
                    });
                    match other {
                        Some(e) if (o[0] * e[0] + o[1] * e[1]).abs() > 1e-9 => {
                            trims[end] = 0.0;
                            // The mitre runs through the outer and the inner corner of the two
                            // members: the bisector when they are as wide as each other, and
                            // tilted when they are not (a head over a narrower jamb).
                            let w1 = width_of(&sg.id).unwrap_or_else(|| boundary_width(p));
                            let w2 = self
                                .segments
                                .iter()
                                .filter(|s2| !s2.removed && s2.id != sg.id)
                                .find(|s2| {
                                    s2.uv.is_some_and(|[a2, b2]| {
                                        let far = if poly::len(poly::sub(a2, p)) < 1e-7 {
                                            b2
                                        } else if poly::len(poly::sub(b2, p)) < 1e-7 {
                                            a2
                                        } else {
                                            return false;
                                        };
                                        let u2 = poly::unit(poly::sub(far, p));
                                        u2[0] * e[0] + u2[1] * e[1] > 0.999_999
                                    })
                                })
                                .and_then(|s2| width_of(&s2.id))
                                .unwrap_or(w1);
                            let tilted = mitre_normal(o, e, w1, w2);
                            cuts[end] = to3(tilted);
                        }
                        _ => {
                            trims[end] = legacy(self);
                            cuts[end] = to3(o);
                        }
                    }
                } else {
                    // A member that runs into a sloping edge stops at the inside face of the
                    // boundary member, and is cut in the plane square to the edge.
                    if sloping.len() > 1 {
                        // A ridge: two sloping edges meet at the node, and the boundary members
                        // are mitred there, so no one plane is their inside face. The member is
                        // cut square, as far back that both of its corners clear both faces.
                        let half = width_of(&sg.id).unwrap_or(0.0) / 2.0;
                        let across = [-o[1], o[0]];
                        let mut t: f64 = 0.0;
                        for &k in &sloping {
                            let n = outward(k);
                            let along = o[0] * n[0] + o[1] * n[1];
                            if along <= 1e-3 {
                                continue;
                            }
                            let side = across[0] * n[0] + across[1] * n[1];
                            t = t.max((boundary_width(p) / 2.0 + half * side.abs()) / along);
                        }
                        trims[end] = t;
                        cuts[end] = to3(o);
                        continue;
                    }
                    let sum = sloping.iter().fold([0.0, 0.0], |m, &k| {
                        [m[0] + outward(k)[0], m[1] + outward(k)[1]]
                    });
                    let nrm = poly::unit(sum);
                    let cos = o[0] * nrm[0] + o[1] * nrm[1];
                    trims[end] = if cos > 1e-3 {
                        boundary_width(p) / 2.0 / cos
                    } else {
                        0.0
                    };
                    cuts[end] = to3(nrm);
                }
            }
            results.push(((trims[0], trims[1]), (cuts[0], cuts[1])));
        }
        for (sg, ((a, b), (ca, cb))) in self.segments.iter_mut().zip(results) {
            sg.trim_start = a;
            sg.trim_end = b;
            sg.start_cut_normal = ca;
            sg.end_cut_normal = cb;
        }
        let mut panels = Vec::new();
        for c in &self.cells {
            let Some(shape) = &c.shape else {
                panels.push(None);
                continue;
            };
            let ins: Vec<f64> = c
                .edge_segs
                .iter()
                .map(|ids| {
                    ids.iter()
                        .filter_map(|i| width_of(i))
                        .fold(0.0_f64, f64::max)
                        / 2.0
                })
                .collect();
            let outline = poly::inset(shape, &ins)
                .map(|o| o.iter().map(|q| run.at(q[0], q[1])).collect())
                .unwrap_or_default();
            panels.push(Some((outline, ins)));
        }
        for (c, p) in self.cells.iter_mut().zip(panels) {
            c.panel = p;
        }
        Ok(())
    }

    /// Square cuts at both ends of every segment (the starting point of `finish`).
    fn set_default_cuts(&mut self) {
        for sg in &mut self.segments {
            let d = unit(sub(sg.end, sg.start));
            sg.start_cut_normal = [0.0 - d[0], 0.0 - d[1], 0.0 - d[2]];
            sg.end_cut_normal = d;
        }
    }

    /// Cells and segments of a grid on a polygon: every grid rectangle is cut to the polygon
    /// and every grid line to its inside (proposal 0014 §2).
    fn topology_poly(&mut self, pts: Vec<P2>) -> Result<(), Error> {
        let run = self.runs[0].clone();
        let (nc, nr) = (self.columns.len(), self.rows.len());
        let n = pts.len();
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let seg = |id: String,
                   direction: &'static str,
                   line: usize,
                   bay: usize,
                   line_cls: &str,
                   cls: &str,
                   a: P2,
                   b: P2,
                   edge: Option<(usize, usize)>| Segment {
            id,
            direction,
            line,
            bay,
            line_cls: line_cls.into(),
            cls: cls.into(),
            start: run.at(a[0], a[1]),
            end: run.at(b[0], b[1]),
            normal: run.normal,
            trim_start: 0.0,
            trim_end: 0.0,
            start_cut_normal: [0.0; 3],
            end_cut_normal: [0.0; 3],
            uv: Some([a, b]),
            edge,
            cells: Vec::new(),
            removed: false,
            parent: None,
            component: Value::Null,
            values: Value::Null,
        };
        for r in 0..nr {
            for c in 0..nc {
                let (col, row) = (&self.columns[c], &self.rows[r]);
                let shape = poly::clip_to_rect(&pts, col.s0, col.s1, row.t0, row.t1);
                if shape.is_empty() {
                    continue;
                }
                let (cc, rc) = (col.cls.clone(), row.cls.clone());
                self.cells.push(Cell {
                    id: format!("c{c}.{r}"),
                    column: c,
                    row: r,
                    columns: 1,
                    rows: 1,
                    cls: if rc != "main" { rc.clone() } else { cc.clone() },
                    column_cls: cc,
                    row_cls: rc,
                    component: Value::Null,
                    empty: false,
                    parent: None,
                    parts: Vec::new(),
                    sub_box: None,
                    values: Value::Null,
                    merged_into: None,
                    panel: None,
                    open_area: 0.0,
                    pieces: None,
                    shape: Some(shape),
                    edge_segs: Vec::new(),
                });
            }
        }
        let piece = |a: P2, b: P2| {
            poly::clip_segment(a, b, &pts).and_then(|(t0, t1)| {
                let p = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                (poly::len(poly::sub(p(t1), p(t0))) > 1e-9).then(|| (p(t0), p(t1)))
            })
        };
        let mut segments = Vec::new();
        for (j, vl) in self.vlines.iter().enumerate() {
            for (c, col) in self.columns.iter().enumerate() {
                if let Some((a, b)) = piece([col.s0, vl.t], [col.s1, vl.t]) {
                    let cls = if vl.cls == "border" {
                        "boundary"
                    } else {
                        "transom"
                    };
                    segments.push(seg(
                        format!("h{j}.{c}"),
                        "u",
                        j,
                        c,
                        &vl.cls,
                        cls,
                        a,
                        b,
                        None,
                    ));
                }
            }
        }
        for (i, ul) in self.ulines.iter().enumerate() {
            for (r, row) in self.rows.iter().enumerate() {
                if let Some((a, b)) = piece([ul.s, row.t0], [ul.s, row.t1]) {
                    let cls = match ul.cls.as_str() {
                        "border" => "boundary",
                        "corner" => "corner",
                        _ => "mullion",
                    };
                    segments.push(seg(
                        format!("v{i}.{r}"),
                        "v",
                        i,
                        r,
                        &ul.cls,
                        cls,
                        a,
                        b,
                        None,
                    ));
                }
            }
        }
        // Edges on no grid line are boundary segments of their own, split where grid lines
        // meet them; corners and meeting points that are not line crossings are nodes.
        let (w, h) = (
            self.ulines.last().map_or(0.0, |l| l.s),
            self.vlines.last().map_or(0.0, |l| l.t),
        );
        let (x0, y0) = (
            self.ulines.first().map_or(0.0, |l| l.s),
            self.vlines.first().map_or(0.0, |l| l.t),
        );
        let mut extra = Vec::new();
        let crossing = |q: P2| {
            self.ulines.iter().any(|u| near(u.s, q[0]))
                && self.vlines.iter().any(|v| near(v.t, q[1]))
        };
        for k in 0..n {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            if !crossing(a) {
                extra.push((format!("nc{k}"), a));
            }
            let on_line = (near(a[1], b[1]) && (near(a[1], y0) || near(a[1], h)))
                || (near(a[0], b[0]) && (near(a[0], x0) || near(a[0], w)));
            if on_line {
                continue;
            }
            let mut ts: Vec<f64> = Vec::new();
            let d = poly::sub(b, a);
            if d[0].abs() > 1e-9 {
                ts.extend(self.ulines.iter().map(|u| (u.s - a[0]) / d[0]));
            }
            if d[1].abs() > 1e-9 {
                ts.extend(self.vlines.iter().map(|v| (v.t - a[1]) / d[1]));
            }
            ts.retain(|t| *t > 1e-9 && *t < 1.0 - 1e-9);
            ts.sort_by(f64::total_cmp);
            ts.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
            let at = |t: f64| [a[0] + d[0] * t, a[1] + d[1] * t];
            let mut marks = vec![0.0];
            marks.extend(ts);
            marks.push(1.0);
            for m in 0..marks.len() - 1 {
                let (p, q) = (at(marks[m]), at(marks[m + 1]));
                segments.push(seg(
                    format!("e{k}.{m}"),
                    "e",
                    k,
                    m,
                    "border",
                    "boundary",
                    p,
                    q,
                    Some((k, m)),
                ));
                if m > 0 && !crossing(p) {
                    extra.push((format!("ne{k}.{m}"), p));
                }
            }
        }
        self.segments = segments;
        self.poly = Some(Poly { pts, extra });
        // Which segments run along each edge of each cell, and so which cells each bounds.
        let mut edge_segs = Vec::new();
        for c in &self.cells {
            let shape = c.shape.clone().unwrap_or_default();
            let m = shape.len();
            let mut per_edge = Vec::new();
            for k in 0..m {
                let (a, b) = (shape[k], shape[(k + 1) % m]);
                let mut on: Vec<(f64, String)> = self
                    .segments
                    .iter()
                    .filter_map(|sg| {
                        let [p, q] = sg.uv?;
                        let ab = poly::sub(b, a);
                        let l = poly::len(ab);
                        let t = |x: P2| {
                            (poly::sub(x, a)[0] * ab[0] + poly::sub(x, a)[1] * ab[1]) / (l * l)
                        };
                        let (tp, tq) = (t(p), t(q));
                        let overlap = tp.max(tq).min(1.0) - tp.min(tq).max(0.0);
                        (poly::distance_to_segment(p, a, b) < 1e-7
                            && poly::distance_to_segment(q, a, b) < 1e-7
                            && overlap * l > 1e-9)
                            .then(|| ((tp + tq) / 2.0, sg.id.clone()))
                    })
                    .collect();
                on.sort_by(|x, y| x.0.total_cmp(&y.0));
                per_edge.push(on.into_iter().map(|x| x.1).collect::<Vec<_>>());
            }
            edge_segs.push(per_edge);
        }
        for (c, per_edge) in self.cells.iter_mut().zip(edge_segs) {
            for ids in &per_edge {
                for id in ids {
                    if let Some(sg) = self.segments.iter_mut().find(|sg| &sg.id == id) {
                        if !sg.cells.contains(&c.id) {
                            sg.cells.push(c.id.clone());
                        }
                    }
                }
            }
            c.edge_segs = per_edge;
        }
        Ok(())
    }

    /// The outline of the whole surface when it is one polygon or one rectangle.
    fn outline_2d(&self) -> Option<Vec<P2>> {
        if let Some(p) = &self.poly {
            return Some(p.pts.clone());
        }
        if self.runs.len() != 1 {
            return None;
        }
        let (w, h) = (self.ulines.last()?.s, self.vlines.last()?.t);
        let (x0, y0) = (self.ulines.first()?.s, self.vlines.first()?.t);
        Some(vec![[x0, y0], [w, y0], [w, h], [x0, h]])
    }

    /// The grid as a FEEL value.
    pub fn value(&self) -> Value {
        let mut nodes = Vec::new();
        for j in 0..self.vlines.len() {
            for i in 0..self.ulines.len() {
                let q = self.node(i, j);
                if let Some(p) = &self.poly {
                    let at = [self.ulines[i].s, self.vlines[j].t];
                    if poly::clip_segment(at, at, &p.pts).is_none() {
                        continue;
                    }
                }
                nodes.push(ctx(vec![
                    ("id", s(&format!("n{i}.{j}"))),
                    ("point", v3(q)),
                    ("u_index", Value::Number(i as f64)),
                    ("v_index", Value::Number(j as f64)),
                ]));
            }
        }
        if let Some(p) = &self.poly {
            for (id, q) in &p.extra {
                nodes.push(ctx(vec![
                    ("id", s(id)),
                    ("point", v3(self.runs[0].at(q[0], q[1]))),
                    ("u_index", Value::Null),
                    ("v_index", Value::Null),
                ]));
            }
        }
        // The inner segments and the sub-cells of a grid inside a cell come after the main ones,
        // so the position of a main cell or segment does not depend on a sub-grid (0031).
        let segments = self
            .segments
            .iter()
            .filter(|sg| !sg.removed)
            .chain(self.subs.iter().flat_map(|sub| sub.segments.iter()))
            .map(|sg| self.segment_value(sg))
            .collect();
        let cells = self
            .cells
            .iter()
            .filter(|c| c.merged_into.is_none())
            .chain(self.subs.iter().flat_map(|sub| sub.cells.iter()))
            .map(|c| self.cell_value(c))
            .collect();
        // The edges of the outline, with the segments along each.
        let mut edges = Vec::new();
        if let Some(pts) = self.outline_2d() {
            let n = pts.len();
            for k in 0..n {
                let (a, b) = (pts[k], pts[(k + 1) % n]);
                let ab = poly::sub(b, a);
                let l = poly::len(ab);
                let mut on: Vec<(f64, &str)> = Vec::new();
                for sg in self.segments.iter().filter(|sg| !sg.removed) {
                    let (p, q) = match sg.uv {
                        Some([p, q]) => (p, q),
                        None => {
                            let r = &self.runs[0];
                            let inv =
                                |x: V3| [dot(sub(x, r.origin), r.dir), dot(sub(x, r.origin), r.up)];
                            (inv(sg.start), inv(sg.end))
                        }
                    };
                    let t =
                        |x: P2| (poly::sub(x, a)[0] * ab[0] + poly::sub(x, a)[1] * ab[1]) / (l * l);
                    let (tp, tq) = (t(p), t(q));
                    if poly::distance_to_segment(p, a, b) < 1e-7
                        && poly::distance_to_segment(q, a, b) < 1e-7
                        && (tp.max(tq).min(1.0) - tp.min(tq).max(0.0)) * l > 1e-9
                    {
                        on.push(((tp + tq) / 2.0, &sg.id));
                    }
                }
                on.sort_by(|x, y| x.0.total_cmp(&y.0));
                let r = &self.runs[0];
                edges.push(ctx(vec![
                    ("index", Value::Number(k as f64)),
                    ("start", v3(r.at(a[0], a[1]))),
                    ("end", v3(r.at(b[0], b[1]))),
                    ("length", Value::Number(l)),
                    ("segments", Value::List(on.iter().map(|x| s(x.1)).collect())),
                ]));
            }
        }
        // The grid lines, with their length inside the surface.
        let length_of = |direction: &str, line: usize| -> f64 {
            self.segments
                .iter()
                .filter(|sg| sg.direction == direction && sg.line == line)
                .map(|sg| norm(sub(sg.end, sg.start)))
                .sum()
        };
        let mut lines = Vec::new();
        for (i, ul) in self.ulines.iter().enumerate() {
            lines.push(ctx(vec![
                ("direction", s("v")),
                ("index", Value::Number(i as f64)),
                ("at", Value::Number(ul.s)),
                ("cls", s(&ul.cls)),
                ("length", Value::Number(length_of("v", i))),
            ]));
        }
        for (j, vl) in self.vlines.iter().enumerate() {
            lines.push(ctx(vec![
                ("direction", s("u")),
                ("index", Value::Number(j as f64)),
                ("at", Value::Number(vl.t)),
                ("cls", s(&vl.cls)),
                ("length", Value::Number(length_of("u", j))),
            ]));
        }
        ctx(vec![
            ("nodes", Value::List(nodes)),
            ("segments", Value::List(segments)),
            ("cells", Value::List(cells)),
            ("edges", Value::List(edges)),
            ("lines", Value::List(lines)),
            ("unused_overrides", Value::List(self.unused.clone())),
            ("holes", self.holes_value()),
            ("unused_holes", Value::List(self.unused_holes.clone())),
            (
                "supports",
                Value::List(
                    self.supports
                        .iter()
                        .map(|x| self.support_value(x))
                        .collect(),
                ),
            ),
            ("unused_supports", Value::List(self.unused_supports.clone())),
            ("support_clashes", Value::List(self.support_clashes.clone())),
            (
                "inset_clashes",
                Value::List(
                    self.clashes
                        .iter()
                        .map(|(axis, at, space)| {
                            ctx(vec![
                                ("axis", s(axis)),
                                ("at", Value::Number(*at)),
                                ("space", Value::Number(*space)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opo_feel::{Scope, eval_str};

    fn val(s: &str) -> Value {
        eval_str(s, &Scope::new()).unwrap()
    }

    fn grid(surface: &str, u: &str, v: &str) -> Grid {
        let mut g = Grid::build(&val(surface), &val(u), &val(v)).unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        g
    }

    fn ids(v: &Value, list: &str) -> Vec<String> {
        match field(v, list) {
            Some(Value::List(l)) => l.iter().map(|x| text(x, "id").unwrap()).collect(),
            _ => panic!(),
        }
    }

    const WALL: &str = "{baseline: [[0, 0], [3, 0]], base: 0, top: 2}";
    const U3: &str = r#"{pattern: [{size: 3}], distribution: "count"}"#;

    fn built(surface: &str, inset: &str) -> Result<Value, Error> {
        let u = val(r#"{pattern: [{size: 6}], distribution: "count"}"#);
        let v = val(r#"{pattern: [{size: 3}], distribution: "count"}"#);
        let mut g = Grid::build_with(&val(surface), &u, &v, None, Some(&val(inset)))?;
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        Ok(g.value())
    }

    fn node_points(v: &Value) -> Vec<[f64; 3]> {
        match field(v, "nodes") {
            Some(Value::List(l)) => l
                .iter()
                .map(|n| {
                    let p = point(field(n, "point").unwrap()).unwrap();
                    [p[0], p[1], p[2]]
                })
                .collect(),
            _ => panic!(),
        }
    }

    #[test]
    fn border_lines_move_in_and_the_lines_between_stay() {
        let v = built(
            "{baseline: [[0, 0], [6, 0]], base: 0, top: 3}",
            "{base: 0.025, top: 0.03, start: 0.04, end: 0.05}",
        )
        .unwrap();
        let p = node_points(&v);
        let min = |k: usize| p.iter().map(|q| q[k]).fold(f64::MAX, f64::min);
        let max = |k: usize| p.iter().map(|q| q[k]).fold(f64::MIN, f64::max);
        assert!((min(0) - 0.04).abs() < 1e-9 && (max(0) - 5.95).abs() < 1e-9);
        assert!((min(2) - 0.025).abs() < 1e-9 && (max(2) - 2.97).abs() < 1e-9);
        assert!(
            p.iter().any(|q| (q[0] - 3.0).abs() < 1e-9),
            "lines between stay"
        );
        assert!(field(&v, "inset_clashes").is_some());
    }

    #[test]
    fn a_gable_top_moves_in_square_to_its_slope() {
        let face = "{face: [[0, 0, 0], [6, 0, 0], [6, 0, 3], [3, 0, 4], [0, 0, 3]]}";
        let v = built(face, "{top: 0.05}").unwrap();
        let p = node_points(&v);
        let top = p.iter().map(|q| q[2]).fold(f64::MIN, f64::max);
        // The ridge goes down by 0.05 / cos(slope): the slope is 1:3, so the peak lies lower by
        // 0.05 * sqrt(10) / 3 below the original 4 (the bottom stays on the line).
        assert!(top < 4.0 - 0.05, "the ridge moved down: {top}");
        let bottom = p.iter().map(|q| q[2]).fold(f64::MAX, f64::min);
        assert!(bottom.abs() < 1e-9);
    }

    #[test]
    fn a_line_crowded_by_the_frame_is_reported_and_one_inside_it_is_left_out() {
        // A frame of 0.96 m (inset 0.48) leaves 15 mm between it and the member of the line at
        // 1 m, less than the member's own width.
        let v = built(
            "{baseline: [[0, 0], [6, 0]], base: 0, top: 3}",
            "{start: 0.48, member: 0.05}",
        )
        .unwrap();
        match field(&v, "inset_clashes") {
            Some(Value::List(l)) => assert_eq!(l.len(), 1, "{l:?}"),
            _ => panic!(),
        }
    }

    #[test]
    fn an_inset_that_leaves_no_wall_is_refused() {
        let e = built(
            "{baseline: [[0, 0], [6, 0]], base: 0, top: 3}",
            "{base: 1.5, top: 1.5}",
        )
        .unwrap_err();
        assert!(e.to_string().contains("no wall"), "{e}");
        let e = built(
            "{baseline: [[0, 0], [6, 0]], base: 0, top: 3}",
            "{base: -0.1}",
        )
        .unwrap_err();
        assert!(e.to_string().contains("not negative"), "{e}");
    }

    #[test]
    fn a_mitre_between_members_of_unequal_width_runs_through_the_outer_corner() {
        // A member running up (o) meets one running to the right (e), 0.05 and 0.03 wide.
        let n = mitre_normal([0.0, 1.0], [1.0, 0.0], 0.05, 0.03);
        // The outer corner is on the left of the first and above the second: the plane runs
        // through it and through the corner of the centre lines.
        let outer = [-0.025, 0.015];
        assert!((n[0] * outer[0] + n[1] * outer[1]).abs() < 1e-12, "{n:?}");
        assert!(n[1] > 0.0, "points the way the first member runs on: {n:?}");
        // Equal widths: the bisector.
        let b = mitre_normal([0.0, 1.0], [1.0, 0.0], 0.04, 0.04);
        let h = std::f64::consts::FRAC_1_SQRT_2;
        assert!((b[0] - h).abs() < 1e-9 && (b[1] - h).abs() < 1e-9, "{b:?}");
    }

    /// A quarter circle of radius 6 m (proposal 0069): the grid runs along the arc length.
    const QUARTER: &str = "{baseline: {start: [6, 0], segments: [{arc: {through: [4.242640687119285, 4.242640687119285], to: [0, 6]}}]}, base: 0, top: 3}";

    #[test]
    fn a_curtain_wall_on_an_arc_has_bays_along_the_arc_and_flat_cells() {
        let u = r#"{pattern: [{size: 1.2, flexible: true}], distribution: "best_division"}"#;
        let v = r#"{pattern: [{size: 3}], distribution: "count"}"#;
        let g = grid(QUARTER, u, v);
        let value = g.value();
        let cells = match field(&value, "cells") {
            Some(Value::List(l)) => l.clone(),
            _ => panic!(),
        };
        let arc = 6.0 * std::f64::consts::FRAC_PI_2;
        assert_eq!(cells.len(), 24, "8 bays of about 1.2 m, 3 rows");
        let bay = arc / 8.0;
        let theta = bay / 6.0;
        for c in &cells {
            let chord = num(field(c, "chord").unwrap()).unwrap();
            let sag = num(field(c, "sagitta").unwrap()).unwrap();
            assert!(
                (chord - 2.0 * 6.0 * (theta / 2.0).sin()).abs() < 1e-9,
                "{chord}"
            );
            assert!(
                (sag - 6.0 * (1.0 - (theta / 2.0).cos())).abs() < 1e-9,
                "{sag}"
            );
            assert!(
                (num(field(c, "bay_angle").unwrap()).unwrap() - theta.to_degrees()).abs() < 1e-9
            );
            assert!((num(field(c, "width").unwrap()).unwrap() - chord).abs() < 1e-9);
        }
        // The posts stand radially: the normal of the first post is along (cos a, sin a).
        let segs = match field(&value, "segments") {
            Some(Value::List(l)) => l.clone(),
            _ => panic!(),
        };
        let post = segs
            .iter()
            .find(|x| text(x, "id").as_deref() == Some("v1.0"))
            .unwrap();
        let n = point(field(post, "normal").unwrap()).unwrap();
        let a = theta;
        assert!(
            (n[0] - a.cos()).abs() < 1e-9 && (n[1] - a.sin()).abs() < 1e-9,
            "{n:?}"
        );
    }

    /// A line of 3 m and a left-turning arc of radius 6 m over 45 degrees whose tangent at the
    /// start differs from the line by `delta` degrees.
    fn line_then_arc(delta: f64) -> String {
        let d = delta.to_radians();
        let c = [3.0 - 6.0 * d.sin(), 6.0 * d.cos()];
        let at = |deg: f64| {
            let a = (delta - 90.0 + deg).to_radians();
            format!("[{}, {}]", c[0] + 6.0 * a.cos(), c[1] + 6.0 * a.sin())
        };
        format!(
            "{{baseline: {{start: [0, 0], segments: [{{line: {{to: [3, 0]}}}}, {{arc: {{through: {}, to: {}}}}}]}}, base: 0, top: 3}}",
            at(22.5),
            at(45.0)
        )
    }

    /// The class of the line where the straight run meets the arc (`smooth_angle` in degrees).
    fn join_class(delta: f64, smooth_angle: f64) -> String {
        let u = val(r#"{pattern: [{size: 1.2, flexible: true}], distribution: "best_division"}"#);
        let v = val(r#"{pattern: [{size: 3}], distribution: "count"}"#);
        let g = Grid::build_arcs(
            &val(&line_then_arc(delta)),
            &u,
            &v,
            None,
            None,
            false,
            smooth_angle,
        )
        .unwrap();
        let mut g = g;
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        let value = g.value();
        let segs = match field(&value, "segments") {
            Some(Value::List(l)) => l.clone(),
            _ => panic!(),
        };
        let post = segs
            .iter()
            .find(|x| text(x, "id").as_deref() == Some("v3.0"))
            .unwrap();
        text(post, "cls").unwrap()
    }

    #[test]
    fn a_slight_bend_at_a_join_with_an_arc_takes_an_ordinary_post_within_the_limit() {
        // The last pane of the line points along x; the first pane of the arc is turned by
        // delta plus half of its bay (4 bays over 45 degrees of 6 m: 5.9 degrees).
        assert_eq!(
            join_class(0.0, 0.0),
            "mullion",
            "tangent: smooth by default"
        );
        assert_eq!(
            join_class(3.0, 0.0),
            "corner",
            "off tangent, no limit given"
        );
        assert_eq!(
            join_class(3.0, 15.0),
            "mullion",
            "8.9 degrees between the panes"
        );
        assert_eq!(
            join_class(8.0, 15.0),
            "mullion",
            "13.9 degrees, just under the limit"
        );
        assert_eq!(
            join_class(10.0, 15.0),
            "corner",
            "15.9 degrees, just over the limit"
        );
    }

    #[test]
    fn curved_panes_on_an_arc_are_arcs_with_the_exact_area() {
        let u = r#"{pattern: [{size: 1.2, flexible: true}], distribution: "best_division"}"#;
        let v = r#"{pattern: [{size: 3}], distribution: "count"}"#;
        let mut g =
            Grid::build_arcs(&val(QUARTER), &val(u), &val(v), None, None, true, 0.0).unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        let value = g.value();
        let cells = match field(&value, "cells") {
            Some(Value::List(l)) => l.clone(),
            _ => panic!(),
        };
        let bay = 6.0 * std::f64::consts::FRAC_PI_2 / 8.0;
        for c in &cells {
            assert_eq!(field(c, "curved"), Some(&Value::Bool(true)));
            let arc = field(c, "arc").unwrap();
            assert!((num(field(arc, "radius").unwrap()).unwrap() - 6.0).abs() < 1e-9);
            assert!(
                (num(field(arc, "sweep").unwrap()).unwrap() - 11.25).abs() < 1e-9,
                "{arc:?}"
            );
            let area = num(field(c, "area").unwrap()).unwrap();
            let height = num(field(c, "height").unwrap()).unwrap();
            assert!((area - bay * height).abs() < 1e-9, "{area}");
        }
        // A level member over a bay is the arc of that bay.
        let segs = match field(&value, "segments") {
            Some(Value::List(l)) => l.clone(),
            _ => panic!(),
        };
        let h = segs
            .iter()
            .find(|x| text(x, "id").as_deref() == Some("h1.2"))
            .unwrap();
        assert_eq!(field(h, "curved"), Some(&Value::Bool(true)));
        assert!((num(field(h, "length").unwrap()).unwrap() - bay).abs() < 1e-9);
        let a0 = num(field(field(h, "arc").unwrap(), "start_angle").unwrap()).unwrap();
        assert!((a0 - 22.5).abs() < 1e-9, "{a0}");
    }

    #[test]
    fn a_hole_on_an_arc_run_that_crosses_a_post_is_an_error_that_names_it() {
        let u = r#"{pattern: [{size: 1.2, flexible: true}], distribution: "best_division"}"#;
        let v = r#"{pattern: [{size: 3}], distribution: "count"}"#;
        let mut g = Grid::build(&val(QUARTER), &val(u), &val(v)).unwrap();
        // Bays are 1.1781 m long: 2 to 3 crosses the post at 2.356.
        let e = g
            .apply_holes(&val(
                "[{id: \"door\", outline: [[2, 0], [3, 0], [3, 2.1], [2, 2.1]]}]",
            ))
            .unwrap_err();
        assert!(
            e.to_string().contains("door") && e.to_string().contains("arc"),
            "{e}"
        );
    }

    #[test]
    fn a_bay_with_a_door_is_flat_when_the_other_panes_are_curved() {
        // A curved sheet has no openings: the bay a hole cuts is cut flat over its chord, as are
        // the level members over the hole's sides; the other bays stay arcs.
        let u = r#"{pattern: [{size: 1.2, flexible: true}], distribution: "best_division"}"#;
        let v = r#"{pattern: [{size: 3}], distribution: "count"}"#;
        let mut g =
            Grid::build_arcs(&val(QUARTER), &val(u), &val(v), None, None, true, 0.0).unwrap();
        g.apply_holes(&val(
            "[{id: \"door\", outline: [[2.6, 0], [3.2, 0], [3.2, 2.1], [2.6, 2.1]]}]",
        ))
        .unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        assert!(g.unused_holes.is_empty());
        let value = g.value();
        let Some(Value::List(cells)) = field(&value, "cells") else {
            panic!()
        };
        let cut: Vec<&Value> = cells
            .iter()
            .filter(|c| num(field(c, "open_area").unwrap()).unwrap() > 0.0)
            .collect();
        assert_eq!(cut.len(), 3);
        for c in &cut {
            assert_eq!(field(c, "curved"), Some(&Value::Bool(false)));
            assert!(matches!(field(c, "arc"), None | Some(Value::Null)));
        }
        let curved = cells
            .iter()
            .filter(|c| field(c, "curved") == Some(&Value::Bool(true)))
            .count();
        assert_eq!(curved, cells.len() - 3);
        // A level member over the door's bay is cut by it: its pieces are straight.
        let Some(Value::List(segs)) = field(&value, "segments") else {
            panic!()
        };
        let mut straight = 0;
        for sg in segs {
            let Some(Value::List(runs)) = field(sg, "runs") else {
                continue;
            };
            if runs.len() > 1 {
                for r in runs {
                    assert_eq!(field(r, "curved"), Some(&Value::Bool(false)));
                    straight += 1;
                }
            }
        }
        assert!(straight > 0, "no level member was cut by the door");
    }

    #[test]
    fn a_hole_wholly_inside_one_bay_of_an_arc_cuts_the_flat_pane() {
        let u = r#"{pattern: [{size: 1.2, flexible: true}], distribution: "best_division"}"#;
        let v = r#"{pattern: [{size: 3}], distribution: "count"}"#;
        let mut g = Grid::build(&val(QUARTER), &val(u), &val(v)).unwrap();
        g.apply_holes(&val(
            "[{id: \"door\", outline: [[2.6, 0], [3.2, 0], [3.2, 2.1], [2.6, 2.1]]}]",
        ))
        .unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        assert!(g.unused_holes.is_empty());
        let cut: Vec<&Cell> = g.cells.iter().filter(|c| c.open_area > 0.0).collect();
        // One bay, three rows (1 m each): the hole opens the two lower ones and 0.1 m of the top.
        assert_eq!(cut.len(), 3);
        let c = cut[0];
        let (r, s0, s1, t0, _) = g.cell_box(c);
        let run = &g.runs[r];
        let squeeze = norm(sub(run.at(s1, t0), run.at(s0, t0))) / (s1 - s0);
        let total: f64 = cut.iter().map(|c| c.open_area).sum();
        assert!((total - 0.6 * 2.1 * squeeze).abs() < 1e-9, "{total}");
        // Every corner of the piece lies in the plane of the pane (on the chord, in plan).
        let (a, b) = (run.at(s0, 0.0), run.at(s1, 0.0));
        let v = g.cell_value(c);
        let Some(Value::List(pieces)) = field(&v, "pieces") else {
            panic!("pieces")
        };
        let mut seen = 0;
        for p in pieces {
            let Some(Value::List(out)) = field(p, "outline") else {
                panic!("outline")
            };
            for q in out {
                let q = point(q).unwrap();
                let d = [q[0] - a[0], q[1] - a[1]];
                let e = [b[0] - a[0], b[1] - a[1]];
                let cross = (d[0] * e[1] - d[1] * e[0]) / (e[0].hypot(e[1]));
                assert!(cross.abs() < 1e-9, "{q:?} is off the chord by {cross}");
                seen += 1;
            }
        }
        assert!(seen >= 4);
        // The posts of the bay stand where they stood: the hole drives no line on an arc.
        assert_eq!(g.columns.len(), 8);
    }

    #[test]
    fn a_line_inside_a_hole_is_left_out_without_a_head_rail() {
        let surface = val("{baseline: [[0, 0], [6, 0]], base: 0, top: 3}");
        let u = val(r#"{pattern: [{size: 6}], distribution: "count"}"#);
        let v = val(r#"{pattern: [{size: 3}], distribution: "count"}"#);
        let cells = |keep: &str| {
            let h = val(&format!(
                "{{holes: [{{id: \"d\", outline: [[2.5, 0], [3.5, 0], [3.5, 2.1], [2.5, 2.1]]}}], \
                 offset_u: 0, offset_v: 0, snap: 0.1, keep_inside: {keep}}}"
            ));
            let mut g = Grid::build_with(&surface, &u, &v, Some(&h), None).unwrap();
            g.finish("u_continuous", &BTreeMap::new()).unwrap();
            ids(&g.value(), "cells").len()
        };
        // Lines at 3 (inside the hole) is dropped: one column fewer above and beside the door.
        assert!(cells("false") < cells("true"));
    }

    #[test]
    fn hole_lines_put_posts_at_jambs_and_a_rail_at_the_head() {
        let surface = val("{baseline: [[0, 0], [6, 0]], base: 0, top: 3}");
        let u = val(r#"{pattern: [{size: 6}], distribution: "count"}"#);
        let v = val(r#"{pattern: [{size: 3}], distribution: "count"}"#);
        let h = val(
            "{holes: [{id: \"d\", outline: [[2.05, 0], [2.95, 0], [2.95, 2.1], [2.05, 2.1]]}], \
             offset_u: 0.025, offset_v: 0.025, snap: 0.1}",
        );
        let mut g = Grid::build_with(&surface, &u, &v, Some(&h), None).unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        let v = g.value();
        let cells = ids(&v, "cells");
        // Every cell is bounded by lines at the jambs: the posts sit beside the door.
        assert!(cells.len() > 6, "jamb and head lines add cells: {cells:?}");
    }

    #[test]
    fn straight_wall_counts_and_ids() {
        let g = grid(
            WALL,
            r#"{pattern: [{size: 3}], distribution: "count"}"#,
            r#"{pattern: [{size: 2}], distribution: "count"}"#,
        );
        let v = g.value();
        assert_eq!(ids(&v, "nodes").len(), 4 * 3);
        assert_eq!(
            ids(&v, "cells"),
            ["c0.0", "c1.0", "c2.0", "c0.1", "c1.1", "c2.1"]
        );
        let segs = ids(&v, "segments");
        assert_eq!(segs.len(), 3 * 3 + 4 * 2, "9 transoms and 8 mullions");
        assert!(segs.contains(&"h1.2".to_string()) && segs.contains(&"v3.1".to_string()));
        let classes: Vec<String> = g.segments.iter().map(|s| s.cls.clone()).collect();
        assert_eq!(
            classes.iter().filter(|c| *c == "boundary").count(),
            3 + 3 + 2 + 2
        );
        assert_eq!(classes.iter().filter(|c| *c == "mullion").count(), 4);
        assert_eq!(classes.iter().filter(|c| *c == "transom").count(), 3);
        // The front is the right of the baseline: -y for a baseline along +x.
        assert_eq!(
            field(&v, "cells").map(|_| g.runs[0].normal),
            Some([0.0, -1.0, 0.0])
        );
    }

    #[test]
    fn corner_lines_and_restart_per_run() {
        let g = grid(
            "{baseline: [[0, 0], [2.5, 0], [2.5, 1.5]], base: 0, top: 1}",
            r#"{pattern: [{size: 1}]}"#,
            r#"{pattern: [{size: 1}], distribution: "count"}"#,
        );
        let cls: Vec<&str> = g.ulines.iter().map(|l| l.cls.as_str()).collect();
        assert_eq!(
            cls,
            [
                "border", "division", "division", "corner", "division", "border"
            ]
        );
        assert_eq!(g.columns.len(), 3 + 2);
        assert_eq!(g.segments.iter().filter(|s| s.cls == "corner").count(), 1);
    }

    #[test]
    fn spandrel_rows_make_spandrel_cells() {
        let g = grid(
            WALL,
            U3,
            r#"{pattern: [{size: 0.5, cls: "spandrel"}, {size: 1.5, flexible: true}], distribution: "best_division"}"#,
        );
        let cls: Vec<&str> = g.cells.iter().map(|c| c.cls.as_str()).collect();
        assert_eq!(
            cls,
            ["spandrel", "spandrel", "spandrel", "main", "main", "main"]
        );
    }

    #[test]
    fn join_trims_and_panel_insets() {
        let mut g = Grid::build(
            &val(WALL),
            &val(U3),
            &val(r#"{pattern: [{size: 1}], distribution: "count"}"#),
        )
        .unwrap();
        let widths: BTreeMap<String, f64> = [
            ("mullion".into(), 0.06),
            ("boundary".into(), 0.08),
            ("transom".into(), 0.05),
        ]
        .into();
        g.finish("u_continuous", &widths).unwrap();
        let h = g.segments.iter().find(|s| s.id == "h0.1").unwrap();
        assert!((h.trim_start - 0.03).abs() < 1e-12 && (h.trim_end - 0.03).abs() < 1e-12);
        let first = g.segments.iter().find(|s| s.id == "h0.0").unwrap();
        assert!(
            (first.trim_start - 0.04).abs() < 1e-12,
            "boundary mullion at the start"
        );
        let v = g.segments.iter().find(|s| s.id == "v1.0").unwrap();
        assert!(
            (v.trim_start + 0.04).abs() < 1e-12 && (v.trim_end + 0.04).abs() < 1e-12,
            "a one-row mullion runs past the top and bottom border by half the boundary width"
        );
        let c = g.cells.iter().find(|c| c.id == "c1.0").unwrap();
        assert_eq!(c.panel.clone().unwrap().1, [0.04, 0.03, 0.04, 0.03]);
        g.finish("v_continuous", &widths).unwrap();
        let v = g.segments.iter().find(|s| s.id == "v1.0").unwrap();
        assert!((v.trim_start - 0.04).abs() < 1e-12);
    }

    #[test]
    fn overrides_merge_cells_and_keep_orphans() {
        let mut g = Grid::build(
            &val(WALL),
            &val(U3),
            &val(r#"{pattern: [{size: 2}], distribution: "count"}"#),
        )
        .unwrap();
        g.apply_overrides(&val(
            r#"[{remove: "h1.2"}, {cell: "c0.0", cls: "door", component: "opo:library/door"}, {remove: "h0.0"}, {segment: "v9.9", cls: "x"}]"#,
        ));
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        let v = g.value();
        assert_eq!(ids(&v, "cells"), ["c0.0", "c1.0", "c2.0", "c0.1", "c1.1"]);
        let merged = g.cells.iter().find(|c| c.id == "c2.0").unwrap();
        assert_eq!(merged.rows, 2);
        assert_eq!(g.cells[0].cls, "door");
        match field(&v, "unused_overrides") {
            Some(Value::List(l)) => assert_eq!(l.len(), 2, "a border segment and a missing id"),
            _ => panic!(),
        }
        let side = g.segments.iter().find(|s| s.id == "v3.1").unwrap();
        assert_eq!(side.cells, ["c2.0"]);
    }

    #[test]
    fn sloped_face() {
        let g = grid(
            "{face: [[0, 0, 0], [2, 0, 0], [2, 1, 1], [0, 1, 1]]}",
            r#"{pattern: [{size: 2}], distribution: "count"}"#,
            r#"{pattern: [{size: 1}], distribution: "count"}"#,
        );
        assert_eq!(g.cells.len(), 2);
        let n = g.runs[0].normal;
        let h = 2f64.sqrt() / 2.0;
        assert!((n[0]).abs() < 1e-12 && (n[1] + h).abs() < 1e-12 && (n[2] - h).abs() < 1e-12);
    }

    // ---- Proposal 0014: grids on a polygon and on a leaning surface ----

    /// The gable of the proposal: 6 m wide, 3 m at the sides, 4.5 m at the middle; x along the
    /// wall, y up.
    const GABLE: &str = "{face: [[0, 0, 0], [6, 0, 0], [6, 0, 3], [3, 0, 4.5], [0, 0, 3]]}";
    const COLS: &str = r#"{pattern: [{size: 1.5}], distribution: "fixed"}"#;
    const ONE_BAY: &str = r#"{pattern: [{size: 1}], distribution: "count"}"#;

    fn nums(v: &Value, list: &str, k: &str) -> Vec<f64> {
        match field(v, list) {
            Some(Value::List(l)) => l.iter().filter_map(|x| field(x, k).and_then(num)).collect(),
            _ => panic!(),
        }
    }

    fn close(a: &[f64], b: &[f64]) {
        assert_eq!(a.len(), b.len(), "{a:?} {b:?}");
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 1e-6, "{a:?} != {b:?}");
        }
    }

    #[test]
    fn gable_cells_lines_and_edges() {
        let g = grid(GABLE, COLS, ONE_BAY);
        let v = g.value();
        assert_eq!(ids(&v, "cells"), ["c0.0", "c1.0", "c2.0", "c3.0"]);
        assert_eq!(nums(&v, "cells", "corners"), [4.0; 4]);
        let area: f64 = nums(&v, "cells", "area").iter().sum();
        assert!((area - 22.5).abs() < 1e-9);
        let mullions: Vec<f64> = match field(&v, "lines") {
            Some(Value::List(l)) => l
                .iter()
                .filter(|x| text(x, "direction").as_deref() == Some("v"))
                .filter_map(|x| field(x, "length").and_then(num))
                .collect(),
            _ => panic!(),
        };
        close(&mullions, &[3.0, 3.75, 4.5, 3.75, 3.0]);
        let edges = nums(&v, "edges", "length");
        close(&edges, &[6.0, 3.0, 3.354102, 3.354102, 3.0]);
        // The sloping edges are split where the mullions meet them.
        assert_eq!(
            ids(&v, "segments")
                .into_iter()
                .filter(|i| i.starts_with('e'))
                .collect::<Vec<_>>(),
            ["e2.0", "e2.1", "e3.0", "e3.1"]
        );
        let nodes = ids(&v, "nodes");
        assert!(nodes.contains(&"nc2".to_string()) && nodes.contains(&"nc4".to_string()));
        assert!(nodes.contains(&"ne2.1".to_string()), "{nodes:?}");
        assert!(
            !nodes.contains(&"n0.1".to_string()),
            "(0, 4.5) is outside the face"
        );
    }

    #[test]
    fn gable_with_a_transom_has_triangles_above_it() {
        let g = grid(
            GABLE,
            COLS,
            r#"{pattern: [{size: 1}], distribution: "count", within: [3]}"#,
        );
        let v = g.value();
        assert_eq!(
            ids(&v, "cells"),
            [
                "c0.0", "c1.0", "c2.0", "c3.0", "c0.1", "c1.1", "c2.1", "c3.1"
            ]
        );
        assert_eq!(
            nums(&v, "cells", "corners"),
            [4.0, 4.0, 4.0, 4.0, 3.0, 4.0, 4.0, 3.0]
        );
        let areas = nums(&v, "cells", "area");
        assert!((areas[4] - 0.5625).abs() < 1e-9 && (areas[7] - 0.5625).abs() < 1e-9);
        assert!((areas.iter().sum::<f64>() - 22.5).abs() < 1e-9);
    }

    #[test]
    fn a_grid_line_through_a_corner_gives_no_sliver_cell() {
        let g = grid(
            "{face: [[0, 0, 0], [2, 0, 0], [0, 0, 2]]}",
            r#"{pattern: [{size: 1}], distribution: "fixed"}"#,
            r#"{pattern: [{size: 1}], distribution: "fixed"}"#,
        );
        let v = g.value();
        assert_eq!(ids(&v, "cells"), ["c0.0", "c1.0", "c0.1"]);
        assert_eq!(nums(&v, "cells", "corners"), [4.0, 3.0, 3.0]);
        assert!((nums(&v, "cells", "area").iter().sum::<f64>() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn a_mullion_ends_at_the_inside_face_of_a_sloping_boundary_member() {
        let mut g = Grid::build(&val(GABLE), &val(COLS), &val(ONE_BAY)).unwrap();
        let widths: BTreeMap<String, f64> =
            [("boundary".into(), 0.05), ("mullion".into(), 0.05)].into();
        g.finish("u_continuous", &widths).unwrap();
        let m = g.segments.iter().find(|s| s.id == "v1.0").unwrap();
        assert!((m.trim_end - 0.025 / 26.565051177f64.to_radians().cos()).abs() < 1e-6);
        assert!((m.trim_end - 0.027951).abs() < 1e-6);
        // Square to the edge in the plane of the surface: up and outwards (towards -x).
        let n = m.end_cut_normal;
        assert!(
            (n[0] + 0.447214).abs() < 1e-6 && n[1].abs() < 1e-12 && (n[2] - 0.894427).abs() < 1e-6
        );
        // At the apex the two boundary members are cut by the plane x = 3.
        let left = g.segments.iter().find(|s| s.id == "e3.0").unwrap();
        let right = g.segments.iter().find(|s| s.id == "e2.1").unwrap();
        close(&left.start_cut_normal, &[1.0, 0.0, 0.0]);
        close(&right.end_cut_normal, &[-1.0, 0.0, 0.0]);
        assert_eq!(
            (left.trim_start, right.trim_end),
            (0.0, 0.0),
            "a mitre passes through the corner"
        );
    }

    #[test]
    fn a_mullion_at_the_ridge_stops_below_the_inside_faces_of_both_sloping_members() {
        let cols = r#"{pattern: [{size: 1.5}], distribution: "fixed"}"#;
        let mut g = Grid::build(&val(GABLE), &val(cols), &val(ONE_BAY)).unwrap();
        let widths: BTreeMap<String, f64> =
            [("boundary".into(), 0.05), ("mullion".into(), 0.05)].into();
        g.finish("u_continuous", &widths).unwrap();
        let m = g
            .segments
            .iter()
            .find(|s| {
                s.direction == "v"
                    && s.uv.is_some_and(|[a, b]| {
                        (a[0] - 3.0).abs() < 1e-9 && (b[0] - 3.0).abs() < 1e-9
                    })
            })
            .expect("the mullion under the ridge");
        // Both of its top corners clear both faces: half a boundary member, plus the half
        // width of the post times the slope, over the cosine of the slope.
        let (c, s) = (
            26.565051177f64.to_radians().cos(),
            26.565051177f64.to_radians().sin(),
        );
        let want = (0.025 + 0.025 * s) / c;
        assert!((m.trim_end - want).abs() < 1e-6, "{}", m.trim_end);
        // Cut square: the end plane is horizontal.
        close(&m.end_cut_normal, &[0.0, 0.0, 1.0]);
    }

    #[test]
    fn panels_of_any_corner_count_are_inset_edge_by_edge() {
        let mut g = Grid::build(
            &val(GABLE),
            &val(COLS),
            &val(r#"{pattern: [{size: 1}], distribution: "count", within: [3]}"#),
        )
        .unwrap();
        let widths: BTreeMap<String, f64> = [
            ("boundary".into(), 0.1),
            ("mullion".into(), 0.05),
            ("transom".into(), 0.04),
        ]
        .into();
        g.finish("u_continuous", &widths).unwrap();
        let c = g.cells.iter().find(|c| c.id == "c0.1").unwrap();
        let (outline, ins) = c.panel.clone().unwrap();
        assert_eq!(outline.len(), 3);
        assert_eq!(ins.len(), 3);
        // Bottom edge: the transom (0.04); right: the mullion (0.05); the sloping edge: 0.1.
        assert!(
            (ins[0] - 0.02).abs() < 1e-12
                && (ins[1] - 0.025).abs() < 1e-12
                && (ins[2] - 0.05).abs() < 1e-12,
            "{ins:?}"
        );
    }

    #[test]
    fn a_leaning_surface_is_the_face_of_its_four_corners() {
        let lean = grid(
            "{baseline: [[0, 0], [6, 0]], base: 0, top: 3, lean: 10}",
            COLS,
            r#"{pattern: [{size: 1}], distribution: "count", within: [1.5]}"#,
        );
        let v = lean.value();
        let lines = match field(&v, "lines") {
            Some(Value::List(l)) => l.clone(),
            _ => panic!(),
        };
        let first = &lines[0];
        assert!((field(first, "length").and_then(num).unwrap() - 3.046280).abs() < 1e-6);
        assert!((nums(&v, "cells", "area").iter().sum::<f64>() - 18.277679).abs() < 1e-6);
        // Levels stay where the floors are: a transom at 1.5 m height is 1.523140 m up the slope.
        let transoms: Vec<f64> = lines
            .iter()
            .filter(|l| text(l, "direction").as_deref() == Some("u"))
            .filter_map(|l| field(l, "at").and_then(num))
            .collect();
        close(&transoms, &[0.0, 1.523140, 3.046280]);
        // The top edge stands out by 0.528981 m (towards the front, -y for this baseline).
        let top = lean.runs[0].at(0.0, 3.046280);
        assert!((top[1] + 0.528981).abs() < 1e-6 && (top[2] - 3.0).abs() < 1e-6);
        // The same surface as a face gives the same ids and numbers.
        let face = grid(
            "{face: [[0, 0, 0], [6, 0, 0], [6, -0.528981, 3], [0, -0.528981, 3]]}",
            COLS,
            r#"{pattern: [{size: 1}], distribution: "count", within: [1.5]}"#,
        );
        let f = face.value();
        assert_eq!(ids(&f, "cells"), ids(&v, "cells"));
        close(&nums(&f, "cells", "area"), &nums(&v, "cells", "area"));
        // Leaning back is negative.
        let back = grid(
            "{baseline: [[0, 0], [6, 0]], base: 0, top: 3, lean: -10}",
            COLS,
            ONE_BAY,
        );
        assert!((back.runs[0].at(0.0, 3.046280)[1] - 0.528981).abs() < 1e-6);
    }

    #[test]
    fn faces_that_cannot_be_laid_out_are_refused() {
        let build = |surface: &str| Grid::build(&val(surface), &val(U3), &val(U3));
        assert!(
            build("{face: [[0, 0, 0], [2, 0, 0], [2, 1, 1], [0, 2, 0]]}").is_err(),
            "not flat"
        );
        assert!(
            build("{face: [[0, 0, 0], [2, 0, 2], [2, 0, 0], [0, 0, 2]]}").is_err(),
            "crosses itself"
        );
        assert!(
            build("{face: [[0, 0, 0], [4, 0, 0], [4, 0, 4], [2, 0, 1], [0, 0, 4]]}").is_err(),
            "not convex"
        );
        assert!(build("{baseline: [[0, 0], [3, 0]], base: 0, top: 3, lean: 80}").is_err());
        assert!(build("{baseline: [[0, 0], [3, 0], [3, 3]], base: 0, top: 3, lean: 5}").is_err());
        assert!(build("{face: [[0, 0, 0], [2, 0, 0]]}").is_err());
    }

    #[test]
    fn a_trapezoid_roof_light_is_laid_out_on_its_own_frame() {
        // A horizontal face: u follows the first edge.
        let g = grid(
            "{face: [[0, 0, 5], [4, 0, 5], [3, 2, 5], [1, 2, 5]]}",
            r#"{pattern: [{size: 1}], distribution: "fixed"}"#,
            r#"{pattern: [{size: 1}], distribution: "fixed"}"#,
        );
        let v = g.value();
        assert_eq!(nums(&v, "cells", "corners").len(), 8);
        assert!((nums(&v, "cells", "area").iter().sum::<f64>() - 6.0).abs() < 1e-9);
        assert_eq!(g.runs[0].normal, [0.0, 0.0, 1.0]);
    }

    fn holed(surface: &str, holes: &str) -> (Grid, Value) {
        let mut g = Grid::build(
            &val(surface),
            &val(r#"{pattern: [{size: 1.5, flexible: true}], distribution: "best_division"}"#),
            &val(r#"{pattern: [{size: 0.9, cls: "spandrel"}, {size: 2.4, flexible: true, cls: "vision"}], distribution: "best_division"}"#),
        )
        .unwrap();
        g.apply_holes(&val(holes)).unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        let v = g.value();
        (g, v)
    }

    fn list<'a>(v: &'a Value, k: &str) -> &'a Vec<Value> {
        match field(v, k) {
            Some(Value::List(l)) => l,
            _ => panic!("{k}"),
        }
    }

    fn num_of(v: &Value, k: &str) -> f64 {
        field(v, k).and_then(|x| x.as_number()).unwrap()
    }

    const BIG: &str = "{baseline: [[0, 0], [6, 0]], base: 0, top: 3.3}";

    #[test]
    fn a_door_off_the_grid_cuts_cells_and_members() {
        let (_, v) = holed(
            BIG,
            "[{outline: [[1.37, 0], [2.27, 0], [2.27, 2.1], [1.37, 2.1]]}]",
        );
        let open: Vec<f64> = list(&v, "cells")
            .iter()
            .map(|c| num_of(c, "open_area"))
            .collect();
        let want = [0.117, 0.693, 0.0, 0.0, 0.156, 0.924, 0.0, 0.0];
        assert!(
            open.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9),
            "{open:?}"
        );
        let runs = |id: &str| -> Vec<(f64, f64)> {
            let sg = list(&v, "segments")
                .iter()
                .find(|s| text(s, "id").as_deref() == Some(id))
                .unwrap();
            list(sg, "runs")
                .iter()
                .map(|r| (num_of(r, "from"), num_of(r, "to")))
                .collect()
        };
        assert_eq!(runs("v1.0"), vec![]);
        assert_eq!(
            runs("h0.0"),
            vec![(0.0, 1.5)],
            "along the bottom edge: kept"
        );
        let h = runs("h1.0");
        assert!((h[0].1 - 1.37).abs() < 1e-9 && h.len() == 1);
        assert_eq!(list(&v, "holes").len(), 1);
        assert!((num_of(&list(&v, "holes")[0], "area") - 1.89).abs() < 1e-9);
    }

    #[test]
    fn a_hole_that_is_a_cell_empties_it_and_drops_a_late_edit() {
        let mut g = Grid::build(
            &val(BIG),
            &val(r#"{pattern: [{size: 1.5, flexible: true}], distribution: "best_division"}"#),
            &val(r#"{pattern: [{size: 0.9, cls: "spandrel"}, {size: 2.4, flexible: true, cls: "vision"}], distribution: "best_division"}"#),
        )
        .unwrap();
        g.apply_overrides(&val(r#"[{cell: "c1.1", component: "door"}]"#));
        g.apply_holes(&val(
            "[{outline: [[1.5, 0.9], [3, 0.9], [3, 3.3], [1.5, 3.3]]}]",
        ))
        .unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        let v = g.value();
        let c = &list(&v, "cells")[5];
        assert_eq!(field(c, "empty"), Some(&Value::Bool(true)));
        assert!(list(c, "pieces").is_empty());
        assert_eq!(list(&v, "unused_overrides").len(), 1);
        assert!(
            list(&v, "segments")
                .iter()
                .all(|s| list(s, "runs").len() == 1)
        );
    }

    #[test]
    fn holes_that_are_not_valid_are_returned() {
        let (_, v) = holed(
            BIG,
            "[{outline: [[1, 1], [2, 2], [2, 1], [1, 2]]}, {outline: [[7, 0], [8, 0], [8, 1]]}, \
              {outline: [[0, 0], [1, 1]]}, {outline: [[0, 0], [1, 0], [2, 0]]}, \
              {outline: [[5, 2], [7, 2], [7, 3], [5, 3]]}]",
        );
        assert_eq!(list(&v, "unused_holes").len(), 4);
        let h = list(&v, "holes");
        assert_eq!(h.len(), 1);
        assert!(
            (num_of(&h[0], "area") - 1.0).abs() < 1e-9,
            "cut at the end of the wall"
        );
    }

    #[test]
    fn a_hole_may_not_cross_a_corner_line() {
        let (_, v) = holed(
            "{baseline: [[0, 0], [3, 0], [3, 3]], base: 0, top: 3.3}",
            "[{outline: [[2.5, 1], [3.5, 1], [3.5, 2], [2.5, 2]]}, {outline: [[1, 1], [2, 1], [2, 2], [1, 2]]}, {outline: [[3.5, 1], [4.5, 1], [4.5, 2], [3.5, 2]]}]",
        );
        assert_eq!(list(&v, "unused_holes").len(), 1);
        assert_eq!(list(&v, "holes").len(), 2);
        // The second run starts at u = 3: a hole at u 3.5 to 4.5 is in it.
        let cells = list(&list(&v, "holes")[1], "cells");
        assert!(cells.iter().all(|c| text(c, "").is_none()) || !cells.is_empty());
        assert!(!cells.is_empty());
    }

    #[test]
    fn a_cell_without_holes_has_one_piece_and_whole_runs() {
        let (_, v) = holed(BIG, "[]");
        for c in list(&v, "cells") {
            assert_eq!(list(c, "pieces").len(), 1);
            assert_eq!(num_of(c, "open_area"), 0.0);
        }
        assert!(
            list(&v, "segments")
                .iter()
                .all(|s| list(s, "runs").len() == 1)
        );
    }

    #[test]
    fn a_hole_inside_one_cell_gives_a_piece_with_a_void() {
        // Proposal 0029 conformance case 5.
        let (_, v) = holed(BIG, "[{outline: [[0.3, 1.2], [1.2, 1.2], [0.3, 3.0]]}]");
        let c = &list(&v, "cells")[4];
        assert_eq!(text(c, "id").as_deref(), Some("c0.1"));
        assert!((num_of(c, "open_area") - 0.81).abs() < 1e-9);
        assert_eq!(field(c, "empty"), Some(&Value::Bool(false)));
        let p = list(c, "pieces");
        assert_eq!(p.len(), 1);
        assert_eq!(list(&p[0], "outline").len(), 4);
        assert_eq!(list(&p[0], "voids").len(), 1);
        assert!((num_of(&p[0], "area") - 2.79).abs() < 1e-9);
    }

    #[test]
    fn a_polygon_surface_reads_holes_and_returns_those_outside() {
        // Proposal 0032: a hole in the polygon is used; one above the roof edge is not.
        let (_, v) = holed(
            "{face: [[0, 0, 0], [6, 0, 0], [6, 0, 2], [3, 0, 3.3], [0, 0, 2]]}",
            "[{outline: [[1, 0], [2, 0], [2, 1]]}, {outline: [[0, 3], [1, 3], [1, 3.2]]}]",
        );
        assert_eq!(list(&v, "unused_holes").len(), 1);
        assert_eq!(list(&v, "holes").len(), 1);
    }

    /// A gable of 6 m with columns of 1.5 m and a transom at 3 m.
    fn gable_holed(holes: &str) -> Value {
        let mut g = Grid::build(
            &val(GABLE),
            &val(r#"{pattern: [{size: 1.5}], distribution: "fixed"}"#),
            &val(r#"{pattern: [{size: 1}], distribution: "count", within: [3]}"#),
        )
        .unwrap();
        g.apply_holes(&val(holes)).unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        g.value()
    }

    fn runs_of(v: &Value, id: &str) -> Vec<(f64, f64)> {
        let s = list(v, "segments")
            .iter()
            .find(|s| text(s, "id").as_deref() == Some(id))
            .unwrap();
        list(s, "runs")
            .iter()
            .map(|r| (num_of(r, "from"), num_of(r, "to")))
            .collect()
    }

    #[test]
    fn a_door_in_a_gable_cuts_the_cells_and_the_mullion() {
        // Proposal 0032: 0.13 x 2.1 in c0.0 and 0.77 x 2.1 in c1.0.
        let v = gable_holed("[{outline: [[1.37, 0], [2.27, 0], [2.27, 2.1], [1.37, 2.1]]}]");
        let cells = list(&v, "cells");
        assert!((num_of(&cells[0], "open_area") - 0.273).abs() < 1e-9);
        assert!((num_of(&cells[1], "open_area") - 1.617).abs() < 1e-9);
        let area = |c: &Value| num_of(&list(c, "pieces")[0], "area");
        assert!((area(&cells[0]) - 4.227).abs() < 1e-9);
        assert!((area(&cells[1]) - 2.883).abs() < 1e-9);
        assert_eq!(list(&v, "unused_holes").len(), 0);
        let r = runs_of(&v, "v1.0");
        assert_eq!(r.len(), 1);
        assert!((r[0].0 - 2.1).abs() < 1e-9 && (r[0].1 - 3.0).abs() < 1e-9);
    }

    #[test]
    fn a_hole_over_a_sloping_edge_is_cut_to_the_polygon() {
        let v = gable_holed("[{outline: [[0.3, 2.5], [1.2, 2.5], [1.2, 4], [0.3, 4]]}]");
        let h = &list(&v, "holes")[0];
        assert!((num_of(h, "area") - 0.7875).abs() < 1e-9);
        let c = &list(&v, "cells")[4];
        let areas: Vec<f64> = list(c, "pieces")
            .iter()
            .map(|p| num_of(p, "area"))
            .collect();
        assert_eq!(areas.len(), 2);
        assert!((areas[0] - 0.0225).abs() < 1e-9 && (areas[1] - 0.2025).abs() < 1e-9);
        // The member on the sloping edge is cut where the hole as drawn covers it.
        let r = runs_of(&v, "e3.1");
        let k = 1.25_f64.sqrt();
        assert_eq!(r.len(), 2);
        assert!((r[0].1 - 0.3 * k).abs() < 1e-9 && (r[1].0 - 1.2 * k).abs() < 1e-9);
    }

    #[test]
    fn a_hole_outside_the_polygon_is_not_used() {
        let v = gable_holed(
            "[{outline: [[7, 2], [8, 2], [8, 3], [7, 3]]}, {outline: [[0.3, 3.9], [0.9, 3.9], [0.9, 4.4], [0.3, 4.4]]}]",
        );
        assert_eq!(list(&v, "unused_holes").len(), 2);
        assert!(list(&v, "holes").is_empty());
    }

    #[test]
    fn holes_on_a_leaning_face_are_in_slope_distance() {
        let mut g = Grid::build(
            &val("{face: [[0, 0, 0], [4, 0, 0], [4, 2, 2], [0, 2, 2]]}"),
            &val(r#"{pattern: [{size: 2}], distribution: "fixed"}"#),
            &val(r#"{pattern: [{size: 1}], distribution: "count"}"#),
        )
        .unwrap();
        g.apply_holes(&val("[{outline: [[1, 0], [2, 0], [2, 1], [1, 1]]}]"))
            .unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        let v = g.value();
        assert!((num_of(&list(&v, "holes")[0], "area") - 1.0).abs() < 1e-9);
    }

    /// A bend of `deg` degrees (left is positive) after a run of 6 m, then a run of `len` m,
    /// with upright supports 0.3 m behind, on both ends, every 1.5 m, and a clearance of 0.2 m.
    fn corner_supports(deg: f64, len: f64, rule: &str) -> Value {
        let (sin, cos) = deg.to_radians().sin_cos();
        let surface = format!(
            "{{baseline: [[0, 0], [6, 0], [{}, {}]], base: 0, top: 2}}",
            6.0 + len * cos,
            len * sin
        );
        let u = val(r#"{pattern: [{size: 6}], distribution: "count"}"#);
        let v = val(r#"{pattern: [{size: 2}], distribution: "count"}"#);
        let mut g = Grid::build(&val(&surface), &u, &v).unwrap();
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        g.apply_supports(&val(&format!("[{{{rule}}}]")));
        g.value()
    }

    const UP: &str = r#"direction: "upright", layout: {pattern: [{size: 1.5}], distribution: "max_spacing"}, ends: true, offset_across: 0.3, corner_clearance: 0.2"#;

    fn support_at(v: &Value, run: usize) -> Vec<f64> {
        match field(v, "supports") {
            Some(Value::List(l)) => l
                .iter()
                .filter(|x| field(x, "run").and_then(num) == Some(run as f64))
                .map(|x| field(x, "at").and_then(num).unwrap())
                .collect(),
            _ => panic!(),
        }
    }

    #[test]
    fn an_end_support_at_a_corner_keeps_clear_of_the_next_run_at_any_angle() {
        // reach = (clearance - across * cos(bend)) / sin(bend) on the inside of the bend.
        for (deg, reach) in [(60.0, 0.0577350269), (90.0, 0.2), (120.0, 0.4041451884)] {
            let v = corner_supports(deg, 3.0, UP);
            let on_first = support_at(&v, 0);
            assert!(
                (on_first.last().unwrap() - (6.0 - reach)).abs() < 1e-6,
                "{deg}: {on_first:?}"
            );
            let on_second = support_at(&v, 1);
            // The second run starts at the same corner: its first support moves the same way
            // (the same distance at a right angle, by its own plane at other angles).
            assert!(on_second[0] > 0.0, "{deg}: {on_second:?}");
            assert!(on_first[..on_first.len() - 1] == [0.0, 1.5, 3.0, 4.5]);
        }
    }

    #[test]
    fn nothing_moves_on_the_outside_of_a_corner_or_without_a_clearance() {
        let v = corner_supports(-90.0, 3.0, UP);
        assert_eq!(support_at(&v, 0), vec![0.0, 1.5, 3.0, 4.5, 6.0]);
        assert_eq!(support_at(&v, 1), vec![0.0, 1.5, 3.0]);
        let off = UP.replace(", corner_clearance: 0.2", "");
        let v = corner_supports(90.0, 3.0, &off);
        assert_eq!(support_at(&v, 0), vec![0.0, 1.5, 3.0, 4.5, 6.0]);
    }

    #[test]
    fn a_support_that_cannot_move_is_left_out_and_reported() {
        // A run of 0.1 m: both its end supports would have to move past each other.
        let v = corner_supports(90.0, 0.1, UP);
        let clashes = match field(&v, "support_clashes") {
            Some(Value::List(l)) => l.clone(),
            _ => panic!(),
        };
        assert!(!clashes.is_empty());
        assert!(support_at(&v, 1).is_empty(), "{:?}", support_at(&v, 1));
        assert_eq!(support_at(&v, 0).len(), 5, "the other run is not touched");
    }

    #[test]
    fn a_level_support_stops_short_of_the_next_run_at_a_corner() {
        let rule = r#"direction: "level", layout: {pattern: [{size: 1}], distribution: "max_spacing"}, offset_across: 0.3, corner_clearance: 0.2"#;
        let v = corner_supports(90.0, 3.0, rule);
        let Some(Value::List(l)) = field(&v, "supports") else {
            panic!()
        };
        let first = l
            .iter()
            .find(|x| field(x, "run").and_then(num) == Some(0.0))
            .unwrap();
        let path = field(first, "path").unwrap();
        let end = point(&match path {
            Value::List(p) => p[1].clone(),
            _ => panic!(),
        })
        .unwrap();
        assert!((end[0] - 5.8).abs() < 1e-9, "{end:?}");
        let second = l
            .iter()
            .find(|x| field(x, "run").and_then(num) == Some(1.0))
            .unwrap();
        let path = field(second, "path").unwrap();
        let start = point(&match path {
            Value::List(p) => p[0].clone(),
            _ => panic!(),
        })
        .unwrap();
        assert!((start[1] - 0.2).abs() < 1e-9, "{start:?}");
    }

    /// A box of `w` by `d` metres (depth along `axis`) round the point `c`, as four corners.
    fn plan_box(c: [f64; 2], axis: [f64; 2], w: f64, d: f64) -> [[f64; 2]; 4] {
        let side = [-axis[1], axis[0]];
        let at = |a: f64, b: f64| {
            [
                c[0] + axis[0] * a * d / 2.0 + side[0] * b * w / 2.0,
                c[1] + axis[1] * a * d / 2.0 + side[1] * b * w / 2.0,
            ]
        };
        [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)]
    }

    fn boxes_apart(a: &[[f64; 2]; 4], b: &[[f64; 2]; 4]) -> bool {
        // Separating axis test on the edge normals of both boxes.
        [a, b].iter().any(|bx| {
            (0..2).any(|k| {
                let e = [bx[k + 1][0] - bx[k][0], bx[k + 1][1] - bx[k][1]];
                let n = [-e[1], e[0]];
                let range = |q: &[[f64; 2]; 4]| {
                    q.iter()
                        .map(|p| p[0] * n[0] + p[1] * n[1])
                        .fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)))
                };
                let (ra, rb) = (range(a), range(b));
                ra.1 < rb.0 - 1e-9 || rb.1 < ra.0 - 1e-9
            })
        })
    }

    #[test]
    fn moved_supports_of_both_runs_at_a_corner_do_not_meet_when_the_clearance_covers_their_size() {
        // Supports 0.05 wide and 0.15 deep, their front face 0.3 behind their run (the box
        // stands behind that line); the clearance is that distance plus twice the reach of the
        // box from its front-face line, as a caller should give it.
        let (w, d, a) = (0.05f64, 0.15f64, 0.3f64);
        let c = a + 2.0 * d.hypot(w / 2.0);
        let rule = format!(
            r#"direction: "upright", layout: {{pattern: [{{size: 1.5}}], distribution: "max_spacing"}}, ends: true, offset_across: {a}, corner_clearance: {c}"#
        );
        for deg in [60.0, 90.0, 120.0] {
            let v = corner_supports(deg, 3.0, &rule);
            let Some(Value::List(l)) = field(&v, "supports") else {
                panic!()
            };
            let boxed = |run: f64, last: bool| {
                let mut it = l
                    .iter()
                    .filter(|x| field(x, "run").and_then(num) == Some(run));
                let x = if last { it.next_back() } else { it.next() }.unwrap();
                let path = field(x, "path").unwrap();
                let p0 = match path {
                    Value::List(p) => point(&p[0]).unwrap(),
                    _ => panic!(),
                };
                let axis = point(field(x, "depth_axis").unwrap()).unwrap();
                plan_box(
                    [p0[0] - axis[0] * d / 2.0, p0[1] - axis[1] * d / 2.0],
                    [axis[0], axis[1]],
                    w,
                    d,
                )
            };
            assert!(boxes_apart(&boxed(0.0, true), &boxed(1.0, false)), "{deg}");
        }
    }

    #[test]
    fn the_cells_of_a_grid_of_its_own_on_an_arc_are_curved_panes_too() {
        let u = r#"{pattern: [{size: 1.2, flexible: true}], distribution: "best_division"}"#;
        let v = r#"{pattern: [{size: 3}], distribution: "count"}"#;
        let mut g =
            Grid::build_arcs(&val(QUARTER), &val(u), &val(v), None, None, true, 0.0).unwrap();
        g.apply_overrides(&val(
            r#"[{cell: "c1.0", grid: {u: {pattern: [{size: 0.5}], distribution: "max_spacing"}, v: {pattern: [{size: 3}], distribution: "count"}}}]"#,
        ));
        g.finish("u_continuous", &BTreeMap::new()).unwrap();
        let value = g.value();
        assert_eq!(
            field(&value, "unused_overrides"),
            Some(&Value::List(vec![]))
        );
        let Some(Value::List(cells)) = field(&value, "cells") else {
            panic!()
        };
        let inner: Vec<_> = cells
            .iter()
            .filter(|c| field(c, "parent") != Some(&Value::Null))
            .collect();
        assert!(inner.len() > 1);
        for c in inner {
            assert_eq!(field(c, "curved"), Some(&Value::Bool(true)));
            assert!(field(c, "arc").is_some_and(|a| *a != Value::Null));
        }
    }
}
