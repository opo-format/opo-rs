//! SVG drawings of OPO objects.
//!
//! - [`plan_svg`] draws a 2D representation (e.g. `plan.medium`) at a drawing scale: regions
//!   hatched from the object's own `opo::materials` and `opo::hatches` (decision 0011), lines
//!   styled by their semantic class (decision 0006).
//! - [`model_svg`] draws the solids of a 3D representation (e.g. `model.medium`) in an
//!   axonometric view, shaded and coloured by material.
//!
//! Output is deterministic SVG 1.1 text, so drawings can be compared and diffed. Lengths in the
//! SVG are model metres; line widths and hatch spacing are given on paper (millimetres and
//! paper metres) and multiplied by the scale.

mod sheet;
pub use sheet::{PlanSheet, SheetLayer, SheetLines, SheetText, plan_sheet_svg};

use std::fmt::Write as _;

use opo_feel::Value;
use opo_model::{
    HatchKind, LineClass, Representation, RepresentationItem, ScaleMode, TypeDefinition,
};
use opo_recipe::{Evaluation, Geometry, Shape, resolve_material};

/// An error drawing an object.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The representation does not exist.
    NoRepresentation(String),
    /// The recipe output could not be read.
    Recipe(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoRepresentation(r) => write!(f, "no representation {r}"),
            Error::Recipe(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

/// Format a coordinate with at most 6 decimals (micrometres), without trailing zeros.
fn n(x: f64) -> String {
    let s = format!("{:.6}", x + 0.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_owned() }
}

/// Line style on paper: width in mm, dash pattern in mm, colour.
struct Pen {
    width: f64,
    dash: &'static [f64],
    colour: &'static str,
}

/// Colour of every dashed line (opening symbols, hidden and overhead lines): light grey.
const DASHED: &str = "#a6a6a6";

fn pen(class: Option<LineClass>, role: Option<&str>) -> Pen {
    if role == Some("opening") {
        // Opening symbols (sash triangles, swing lines) are drawn dashed.
        return Pen {
            width: 0.18,
            dash: &[2.0, 1.0],
            colour: DASHED,
        };
    }
    if role == Some("jamb") {
        // The sides of an opening seen over a hatch: dashed, and dark enough to read there.
        return Pen {
            width: 0.25,
            dash: &[2.0, 1.0],
            colour: "#000000",
        };
    }
    if role == Some("clearance") {
        return Pen {
            width: 0.13,
            dash: &[0.5, 1.0],
            colour: "#777777",
        };
    }
    let mut p = match class.unwrap_or(LineClass::Projected) {
        LineClass::Cut => Pen {
            width: 0.35,
            dash: &[],
            colour: "#000000",
        },
        LineClass::Projected => Pen {
            width: 0.18,
            dash: &[],
            colour: "#000000",
        },
        LineClass::Overhead => Pen {
            width: 0.18,
            dash: &[3.0, 1.5],
            colour: DASHED,
        },
        LineClass::Hidden => Pen {
            width: 0.18,
            dash: &[1.5, 1.5],
            colour: DASHED,
        },
        LineClass::Annotation => Pen {
            width: 0.13,
            dash: &[],
            colour: "#555555",
        },
        // `LineClass` is `#[non_exhaustive]`: a class this crate does not know is drawn as
        // a projected line, the default.
        _ => Pen {
            width: 0.18,
            dash: &[],
            colour: "#000000",
        },
    };
    if role == Some("outline") {
        p.width *= 1.8;
    }
    p
}

/// A dashed polyline split at its corners (turns over 30°), each piece with the dash pattern
/// stretched so it starts and ends with a dash: dashed lines meet at their corners.
fn dashed_polyline(points: &[[f64; 2]], p: &Pen, scale: f64, body: &mut String) {
    let k = scale / 1000.0;
    let mut pieces: Vec<Vec<[f64; 2]>> = vec![vec![]];
    for (i, q) in points.iter().enumerate() {
        pieces.last_mut().expect("one").push(*q);
        if i > 0 && i + 1 < points.len() {
            let (a, b, c) = (points[i - 1], *q, points[i + 1]);
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
            let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
            if lu > 1e-12
                && lv > 1e-12
                && (u[0] * v[0] + u[1] * v[1]) / (lu * lv) < 30f64.to_radians().cos()
            {
                pieces.push(vec![*q]);
            }
        }
    }
    let solid = Pen {
        width: p.width,
        dash: &[],
        colour: p.colour,
    };
    for piece in pieces.iter().filter(|x| x.len() > 1) {
        let len: f64 = piece
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
            .sum();
        let pat: Vec<f64> = p.dash.iter().map(|x| x * k).collect();
        let period: f64 = pat.iter().sum();
        let first = pat[0];
        let closed = pieces.len() == 1
            && piece.len() > 2
            && (piece[0][0] - piece[piece.len() - 1][0])
                .hypot(piece[0][1] - piece[piece.len() - 1][1])
                < 1e-9;
        let f = if closed {
            // A closed outline (a circle) is a whole number of periods, so its first dash and its
            // last do not run together (opo-rs#512).
            let reps = (len / period).round().max(1.0);
            len / (reps * period)
        } else {
            // Whole periods plus a closing dash fill the piece exactly.
            let reps = ((len - first) / period).round().max(0.0);
            if reps < 1.0 {
                1.0
            } else {
                len / (reps * period + first)
            }
        };
        let d: Vec<String> = pat.iter().map(|x| n(x * f)).collect();
        let pts: Vec<String> = piece
            .iter()
            .map(|q| format!("{},{}", n(q[0]), n(-q[1])))
            .collect();
        writeln!(
            body,
            "<polyline points=\"{}\" {} stroke-dasharray=\"{}\"/>",
            pts.join(" "),
            stroke(&solid, scale),
            d.join(" ")
        )
        .unwrap();
    }
}

fn stroke(p: &Pen, scale: f64) -> String {
    let k = scale / 1000.0;
    let mut s = format!(
        "fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\"",
        p.colour,
        n(p.width * k)
    );
    if !p.dash.is_empty() {
        let d: Vec<String> = p.dash.iter().map(|x| n(x * k)).collect();
        write!(s, " stroke-dasharray=\"{}\"", d.join(" ")).unwrap();
    }
    s
}

/// A bounding box that grows.
#[derive(Clone, Copy)]
struct Bounds {
    min: [f64; 2],
    max: [f64; 2],
}

impl Bounds {
    fn new() -> Self {
        Bounds {
            min: [f64::INFINITY; 2],
            max: [f64::NEG_INFINITY; 2],
        }
    }
    fn add(&mut self, p: [f64; 2]) {
        for ((lo, hi), x) in self.min.iter_mut().zip(self.max.iter_mut()).zip(p) {
            *lo = lo.min(x);
            *hi = hi.max(x);
        }
    }
    fn empty(&self) -> bool {
        self.min[0] > self.max[0]
    }
    fn diagonal(&self) -> f64 {
        ((self.max[0] - self.min[0]).powi(2) + (self.max[1] - self.min[1]).powi(2)).sqrt()
    }
}

fn representation<'a>(def: &'a TypeDefinition, id: &str) -> Result<&'a Representation, Error> {
    def.representation(id)
        .ok_or_else(|| Error::NoRepresentation(id.into()))
}

fn items_of(rep: &Representation) -> impl Iterator<Item = &RepresentationItem> {
    static TABLE: std::sync::LazyLock<opo_model::LodTable> =
        std::sync::LazyLock::new(opo_model::LodTable::default);
    // Layer solids (`role: layer_solid`, decision 0031) are for hatching and quantities, not drawn.
    opo_recipe::derive::drawn_items(rep, &TABLE)
        .filter(|i| i.role.as_deref() != Some("layer_solid"))
}

/// The material key an expression (an item's `material` or `hatch`) gives for a geometry.
fn material_key(
    expr: &str,
    item: &RepresentationItem,
    ev: &Evaluation,
    g: &Geometry,
) -> Option<String> {
    let probe = item.clone().with_material(expr);
    match resolve_material(&probe, &ev.env, g).ok().flatten()? {
        Value::String(s) => Some(s),
        _ => None,
    }
}

/// The display colour of one geometry of a representation item: the item's material, or the
/// material a nested object gave it, looked up in the object's materials; grey when unknown.
pub fn solid_colour(
    def: &TypeDefinition,
    item: &RepresentationItem,
    ev: &Evaluation,
    g: &Geometry,
) -> String {
    let key = match item.material.as_deref() {
        Some(m) => material_key(m, item, ev, g),
        None => match &g.material {
            Some(Value::String(s)) => Some(s.clone()),
            _ => None,
        },
    };
    key.and_then(|m| {
        def.materials
            .iter()
            .flatten()
            .find(|(k, _)| *k == m)
            .and_then(|(_, mat)| mat.colour.clone())
    })
    .unwrap_or_else(|| "#bbbbbb".into())
}

fn svg_document(b: Bounds, body: &str, flip: bool) -> String {
    let (b, empty) = if b.empty() {
        (
            Bounds {
                min: [0.0, 0.0],
                max: [1.0, 1.0],
            },
            true,
        )
    } else {
        (b, false)
    };
    let m = (b.diagonal() * 0.05).max(0.01);
    let (x, w, h) = (
        b.min[0] - m,
        b.max[0] - b.min[0] + 2.0 * m,
        b.max[1] - b.min[1] + 2.0 * m,
    );
    let y = if flip { -(b.max[1] + m) } else { b.min[1] - m };
    let mut s = String::new();
    writeln!(s, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>").unwrap();
    writeln!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" viewBox=\"{} {} {} {}\" width=\"{}mm\" height=\"{}mm\">",
        n(x),
        n(y),
        n(w),
        n(h),
        n(w * 1000.0 / 50.0),
        n(h * 1000.0 / 50.0)
    )
    .unwrap();
    if !empty {
        s.push_str(body);
    }
    s.push_str("</svg>\n");
    s
}

// ------------------------------------------------------------------ plans

/// The SVG dash array of a hatch family: + dash, − gap, 0 dot.
fn dash_array(dashes: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut want_dash = true;
    for &x in dashes {
        if x >= 0.0 {
            if !want_dash {
                out.push(0.0);
            }
            out.push(x);
            want_dash = false;
        } else {
            if want_dash {
                out.push(0.0);
            }
            out.push(-x);
            want_dash = true;
        }
    }
    if out.len() % 2 == 1 {
        out.push(0.0);
    }
    out
}

/// The outline of a closed ring as an SVG path. Runs of points on one circle, as the edges of an
/// arc wall are written by the engine, are written as arcs (`A`) about the same centre with the
/// same start and end, not as thousands of short lines.
fn ring_path(points: impl Iterator<Item = [f64; 2]>, flip: f64) -> String {
    let mut pts: Vec<[f64; 2]> = points.map(|p| [p[0], p[1] * flip]).collect();
    // The ring's closing point repeats its first.
    if pts.len() > 1 && pts[0] == pts[pts.len() - 1] {
        pts.pop();
    }
    let mut d = String::new();
    let Some(first) = pts.first() else {
        return "Z".into();
    };
    write!(d, "M{} {} ", n(first[0]), n(first[1])).unwrap();
    let (mut i, m) = (0, pts.len());
    while i + 1 < m {
        match arc_run(&pts, i) {
            Some((end, r, sweep)) => {
                let q = pts[end];
                write!(
                    d,
                    "A{} {} 0 0 {} {} {} ",
                    n(r),
                    n(r),
                    sweep,
                    n(q[0]),
                    n(q[1])
                )
                .unwrap();
                i = end;
            }
            None => {
                i += 1;
                write!(d, "L{} {} ", n(pts[i][0]), n(pts[i][1])).unwrap();
            }
        }
    }
    d.push('Z');
    d
}

/// The longest run of points from `from` that lie on one circle, finely enough to be an arc drawn
/// as a polyline (a step of a few degrees at most), as far as one SVG arc of under 170 degrees
/// goes: the index of its last point, the radius and the sweep flag (as the points turn on the
/// page, y down). `None` where there are fewer than five points on it.
fn arc_run(pts: &[[f64; 2]], from: usize) -> Option<(usize, f64, u8)> {
    const MIN_POINTS: usize = 5;
    const TOLERANCE: f64 = 2e-5;
    let at = |k: usize| pts[k];
    if from + MIN_POINTS > pts.len() {
        return None;
    }
    // The circle through the first, a middle and the fifth point.
    let (a, b, c) = (
        at(from),
        at(from + MIN_POINTS / 2),
        at(from + MIN_POINTS - 1),
    );
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if d.abs() < 1e-12 {
        return None;
    }
    let sq = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
    let cx = (sq(a) * (b[1] - c[1]) + sq(b) * (c[1] - a[1]) + sq(c) * (a[1] - b[1])) / d;
    let cy = (sq(a) * (c[0] - b[0]) + sq(b) * (a[0] - c[0]) + sq(c) * (b[0] - a[0])) / d;
    let r = (a[0] - cx).hypot(a[1] - cy);
    // Points on a straight line, give or take rounding, lie on a circle of enormous radius: they
    // stay a line.
    if !r.is_finite() || !(1e-6..=1e3).contains(&r) {
        return None;
    }
    let angle = |p: [f64; 2]| (p[1] - cy).atan2(p[0] - cx);
    let turn = |from_p: [f64; 2], to_p: [f64; 2]| {
        let mut t = angle(to_p) - angle(from_p);
        while t > std::f64::consts::PI {
            t -= 2.0 * std::f64::consts::PI;
        }
        while t < -std::f64::consts::PI {
            t += 2.0 * std::f64::consts::PI;
        }
        t
    };
    let sign = turn(a, at(from + 1)).signum();
    let mut total = 0.0;
    let mut end = from;
    for k in from..pts.len() - 1 {
        let (p, q) = (at(k), at(k + 1));
        let step = turn(p, q);
        let on = ((q[0] - cx).hypot(q[1] - cy) - r).abs() < TOLERANCE
            && (p[0] - cx).hypot(p[1] - cy) > 0.0;
        // The same way round, in steps of a few degrees, and not past 170 degrees in all.
        if !on
            || step.signum() != sign
            || step.abs() > 0.2
            || (total + step).abs() > 170f64.to_radians()
        {
            break;
        }
        total += step;
        end = k + 1;
    }
    (end >= from + MIN_POINTS - 1).then_some((end, r, u8::from(sign > 0.0)))
}

/// Draw a 2D representation as an SVG plan at a scale (e.g. 50 for 1:50).
pub fn plan_svg(
    def: &TypeDefinition,
    ev: &Evaluation,
    representation_id: &str,
    scale: f64,
) -> Result<String, Error> {
    let rep = representation(def, representation_id)?;
    let (mut defs, mut body, mut bounds) = (String::new(), String::new(), Bounds::new());
    if let Some(d) = &rep.derive {
        derived_plan(
            def,
            ev,
            d,
            rep.lod == opo_model::Lod::Low,
            scale,
            &mut defs,
            &mut body,
            &mut bounds,
        )?;
    }
    let (d2, b2, bb) = draw_2d(def, ev, rep, scale, false)?;
    defs.push_str(&d2);
    body.push_str(&b2);
    if bb.min[0] <= bb.max[0] {
        bounds.add(bb.min);
        bounds.add(bb.max);
    }
    let mut all = String::new();
    if !defs.is_empty() {
        writeln!(all, "<defs>\n{defs}</defs>").unwrap();
    }
    all.push_str(&body);
    Ok(svg_document(bounds, &all, true))
}

/// What a host with one hosted object is drawn from, for [`hosted_plan_svg`] and
/// [`hosted_view_svg`]. [`HostedInput::new`] takes the required parts; the layer step
/// (default `layer_solids`) and the position along the host (default 0) are set with
/// `with_*`, so a new part does not break callers.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct HostedInput<'a> {
    /// The host's definition.
    pub host_def: &'a TypeDefinition,
    /// The host's evaluation.
    pub host_ev: &'a Evaluation,
    /// The recipe step that gives the host's layer solids.
    pub layer_step: &'a str,
    /// The hosted object's definition.
    pub hosted_def: &'a TypeDefinition,
    /// The hosted object's evaluation (run with the host's values as `host`).
    pub hosted_ev: &'a Evaluation,
    /// The hosted object's representation (a plan or a model, by the view).
    pub representation: &'a str,
    /// Position of the hosted object along the host, in metres.
    pub x: f64,
}

impl<'a> HostedInput<'a> {
    /// A host with a hosted object, drawn from `representation` of the hosted object.
    pub fn new(
        host_def: &'a TypeDefinition,
        host_ev: &'a Evaluation,
        hosted_def: &'a TypeDefinition,
        hosted_ev: &'a Evaluation,
        representation: &'a str,
    ) -> Self {
        HostedInput {
            host_def,
            host_ev,
            layer_step: "layer_solids",
            hosted_def,
            hosted_ev,
            representation,
            x: 0.0,
        }
    }

    /// Set the recipe step that gives the host's layer solids.
    pub fn with_layer_step(mut self, layer_step: &'a str) -> Self {
        self.layer_step = layer_step;
        self
    }

    /// Set the position of the hosted object along the host, in metres.
    pub fn with_x(mut self, x: f64) -> Self {
        self.x = x;
        self
    }
}

/// How an SVG view is drawn, for [`hosted_plan_svg`], [`hosted_view_svg`], [`elevation_svg`]
/// and [`section_svg`]. [`SvgOptions::new`] takes the scale; the rest has a default and is set
/// with `with_*`. A view ignores the options that do not concern it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SvgOptions {
    /// The scale (the paper line widths follow it).
    pub scale: f64,
    /// The side the camera of a model or elevation view looks from (default `Front`).
    pub side: Side,
    /// The id of a 2D elevation representation drawn over an elevation (default none).
    pub overlay: Option<String>,
    /// The axis of a section: `'x'` (the plane x = `at`) or `'y'` (default `'x'`).
    pub axis: char,
    /// Where a section is cut along its axis, in metres (default 0).
    pub at: f64,
}

impl SvgOptions {
    /// Options at `scale`, with the defaults for everything else.
    pub fn new(scale: f64) -> Self {
        SvgOptions {
            scale,
            side: Side::Front,
            overlay: None,
            axis: 'x',
            at: 0.0,
        }
    }

    /// Set the side the camera looks from.
    pub fn with_side(mut self, side: Side) -> Self {
        self.side = side;
        self
    }

    /// Set the 2D elevation representation drawn over an elevation.
    pub fn with_overlay(mut self, overlay: impl Into<String>) -> Self {
        self.overlay = Some(overlay.into());
        self
    }

    /// Set the plane of a section: `axis` is `'x'` or `'y'`, `at` is in metres.
    pub fn with_section(mut self, axis: char, at: f64) -> Self {
        self.axis = axis;
        self.at = at;
        self
    }
}

/// A host's plan with one hosted object in it (proposal 0004): the host's layers cut at the
/// view's cut height with the object's void cut out, and the object's own plan placed at `x`
/// along the host on its seat. At low detail the host is one region filled solid (if its core
/// is mass construction); at medium and high its layers are hatched. Openings cut the host
/// square (decision 0028).
pub fn hosted_plan_svg(input: &HostedInput<'_>, options: &SvgOptions) -> Result<String, Error> {
    let HostedInput {
        host_def,
        host_ev,
        layer_step,
        hosted_def,
        hosted_ev,
        representation: hosted_representation,
        x,
    } = *input;
    let scale = options.scale;
    use opo_model::Lod;
    let rep = representation(hosted_def, hosted_representation)?;
    let lod = rep.lod;
    let host =
        opo_recipe::host::provides(host_def, host_ev).map_err(|e| Error::Recipe(e.to_string()))?;
    let seat = opo_recipe::host::seat_y(hosted_def, hosted_ev, &host);
    let regions = opo_recipe::host::cut_host_plan(
        host_def,
        host_ev,
        layer_step,
        hosted_def,
        hosted_ev,
        x,
        lod == Lod::Low,
    )
    .map_err(|e| Error::Recipe(e.to_string()))?;
    let (mut defs, mut body, mut bounds) = (String::new(), String::new(), Bounds::new());
    let p = pen(Some(LineClass::Cut), None);
    let mut clip = 5000usize;
    for r in &regions {
        let (hatch, mass) = material_look(host_def, r.material.as_deref());
        let poche = lod == Lod::Low;
        region_fill(
            &r.shape,
            &mut body,
            if poche && mass { POCHE } else { "#ffffff" },
        );
        region_svg(
            &r.shape,
            if poche { None } else { hatch.as_ref() },
            &p,
            scale,
            &mut defs,
            &mut body,
            &mut clip,
            &mut bounds,
        );
    }
    // The hosted object's own plan, moved onto its seat.
    let (mut d2, mut b2, mut bb) = (String::new(), String::new(), Bounds::new());
    if let Some(d) = &rep.derive {
        derived_plan(
            hosted_def,
            hosted_ev,
            d,
            lod == Lod::Low,
            scale,
            &mut d2,
            &mut b2,
            &mut bb,
        )?;
    }
    let (d3, b3, b3b) = draw_2d(hosted_def, hosted_ev, rep, scale, false)?;
    d2.push_str(&d3);
    b2.push_str(&b3);
    for q in [b3b.min, b3b.max] {
        if b3b.min[0] <= b3b.max[0] {
            bb.add(q);
        }
    }
    if bb.min[0] <= bb.max[0] {
        bounds.add([bb.min[0] + x, bb.min[1] + seat]);
        bounds.add([bb.max[0] + x, bb.max[1] + seat]);
    }
    defs.push_str(&d2);
    writeln!(
        body,
        "<g transform=\"translate({} {})\">\n{b2}</g>",
        n(x),
        n(-seat)
    )
    .unwrap();
    let mut all = String::new();
    if !defs.is_empty() {
        writeln!(all, "<defs>\n{defs}</defs>").unwrap();
    }
    all.push_str(&body);
    Ok(svg_document(bounds, &all, true))
}

/// A plan of several walls joined (decision 0026): their plan shapes trimmed by
/// [`opo_recipe::joins::join`]. At low detail all walls are one region, filled solid where
/// the core is mass construction; at medium and high, layers of the same material are merged
/// across walls and hatched (never two layers of one wall), so a core runs into a core without a
/// line, and the walls'
/// outline is drawn over them. Materials and hatches come from each wall's definition.
pub fn walls_plan_svg(
    walls: &[(&TypeDefinition, &Evaluation)],
    lod: opo_model::Lod,
    scale: f64,
) -> Result<String, Error> {
    scene_plan_svg(walls, &[], lod, scale)
}

/// A hosted object placed in a wall of a scene (see [`scene_plan_svg`]).
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct PlacedObject<'a> {
    /// The object's definition.
    pub def: &'a TypeDefinition,
    /// Its evaluation, run with the wall's values as `host` (see
    /// [`opo_recipe::host::hosted_context`]).
    pub ev: &'a Evaluation,
    /// Index of its wall in the scene's walls.
    pub wall: usize,
    /// Distance of its insertion point along the wall's path.
    pub at: f64,
    /// A second wall that meets the first at a corner (proposal 0072): the object stands at
    /// the corner and cuts that wall with its `void2`.
    pub wall2: Option<usize>,
}

/// A stair (or any object with a `plan_above`) placed on a floor for [`floor_plan_above_svg`].
#[derive(Debug, Clone, Copy)]
pub struct FloorObject<'a> {
    /// The object's definition.
    pub def: &'a TypeDefinition,
    /// Its evaluation.
    pub ev: &'a Evaluation,
    /// Where its origin stands on the floor, in metres.
    pub at: [f64; 2],
    /// How far it is turned about its origin, in degrees (counter-clockwise).
    pub angle: f64,
}

/// The plan of one floor seen from above, with the objects that arrive at it (proposal 0057).
/// `slabs` are the slabs of the floor (their definitions and evaluations); the top of each slab
/// is at `floor_z`, measured from the base of the objects, which stand at height 0. Each
/// object's `plan_above.<lod>` is drawn on its place: its lines seen from above are solid, its
/// lines that lie under a slab (outside the slab's holes) are in the `hidden` class, and the
/// edges of the slabs, with the edges of their holes, are drawn as the floor's own lines. An
/// object that has no `plan_above` at this level of detail is an error that names it.
pub fn floor_plan_above_svg(
    slabs: &[(&TypeDefinition, &Evaluation)],
    objects: &[FloorObject<'_>],
    floor_z: f64,
    lod: opo_model::Lod,
    scale: f64,
) -> Result<String, Error> {
    let suffix = match lod {
        opo_model::Lod::Low => "low",
        opo_model::Lod::Medium => "medium",
        _ => "high",
    };
    let table = opo_model::LodTable::default();
    let rec = |e: opo_recipe::Error| Error::Recipe(e.to_string());
    // The slabs, with their top at `floor_z`.
    let mut slab_solids: Vec<opo_recipe::Solid> = Vec::new();
    for (def, ev) in slabs {
        // A slab's own plan may be authored (edges only): its solids come from its model.
        let id = format!("plan.{suffix}");
        let rep = representation(def, &id)?;
        let d = match &rep.derive {
            Some(d) => d.clone(),
            None => {
                opo_model::Derive::new(format!("model.{suffix}"), opo_model::DeriveMethod::Project)
            }
        };
        let solids = opo_recipe::derive::source_solids(
            def,
            ev,
            &d,
            Some(opo_model::DrawingView::Plan),
            &table,
        )
        .map_err(rec)?;
        let top = solids
            .iter()
            .flat_map(|(s, _)| s.points.iter().map(|p| p[2]))
            .fold(f64::NEG_INFINITY, f64::max);
        for (s, _) in solids {
            slab_solids.push(opo_recipe::host::translated(&s, [0.0, 0.0, floor_z - top]));
        }
    }
    let (mut defs, mut body, mut bounds) = (String::new(), String::new(), Bounds::new());
    let hidden = pen(Some(LineClass::Hidden), None);
    let solid = pen(Some(LineClass::Projected), None);
    // The slabs' own edges: their outlines and the edges of their holes.
    if !slab_solids.is_empty() {
        let refs: Vec<&opo_recipe::Solid> = slab_solids.iter().collect();
        let p = pen(Some(LineClass::Projected), None);
        let mut path = String::new();
        for [a, b] in opo_recipe::derive::visible_edges_below(&refs, 1.0e6) {
            bounds.add(a);
            bounds.add(b);
            write!(path, "M{} {}L{} {}", n(a[0]), n(-a[1]), n(b[0]), n(-b[1])).unwrap();
        }
        if !path.is_empty() {
            writeln!(body, "<path d=\"{path}\" {}/>", stroke(&p, scale)).unwrap();
        }
    }
    let occluders: Vec<&opo_recipe::Solid> = slab_solids.iter().collect();
    for o in objects {
        let id = format!("plan_above.{suffix}");
        let rep = o.def.representation(&id).ok_or_else(|| {
            Error::Recipe(format!(
                "the object has no representation {id} (the plan of the floor it arrives at)"
            ))
        })?;
        let (sin, cos) = o.angle.to_radians().sin_cos();
        let place = |p: [f64; 3]| {
            [
                o.at[0] + p[0] * cos - p[1] * sin,
                o.at[1] + p[0] * sin + p[1] * cos,
                p[2],
            ]
        };
        // Its edges from above, split into seen and under a slab.
        if let Some(d) = &rep.derive {
            let solids = opo_recipe::derive::source_solids(
                o.def,
                o.ev,
                d,
                Some(opo_model::DrawingView::Plan),
                &table,
            )
            .map_err(rec)?;
            // What the object shows of itself from above (what it hides of its own underside
            // stays hidden), placed; the slabs are always above it, so its height is not needed.
            let refs: Vec<&opo_recipe::Solid> = solids.iter().map(|(s, _)| s).collect();
            let edges: Vec<[[f64; 3]; 2]> = opo_recipe::derive::visible_edges_below(&refs, 1.0e6)
                .into_iter()
                .map(|[a, b]| [place([a[0], a[1], -1.0e6]), place([b[0], b[1], -1.0e6])])
                .collect();
            let (seen, covered) = opo_recipe::derive::split_edges_by_cover(&edges, &occluders);
            let mut path = String::new();
            for [a, b] in &seen {
                bounds.add(*a);
                bounds.add(*b);
                write!(path, "M{} {}L{} {}", n(a[0]), n(-a[1]), n(b[0]), n(-b[1])).unwrap();
            }
            if !path.is_empty() {
                writeln!(body, "<path d=\"{path}\" {}/>", stroke(&solid, scale)).unwrap();
            }
            for [a, b] in &covered {
                bounds.add(*a);
                bounds.add(*b);
                dashed_polyline(&[*a, *b], &hidden, scale, &mut body);
            }
        }
        // Its arrow, numbers and labels, on its place.
        let (d2, b2, bb) = draw_2d(o.def, o.ev, rep, scale, false)?;
        defs.push_str(&d2);
        writeln!(
            body,
            "<g transform=\"translate({} {}) rotate({})\">{b2}</g>",
            n(o.at[0]),
            n(-o.at[1]),
            n(-o.angle)
        )
        .unwrap();
        if bb.min[0] <= bb.max[0] {
            for c in [
                [bb.min[0], bb.min[1]],
                [bb.min[0], bb.max[1]],
                [bb.max[0], bb.min[1]],
                [bb.max[0], bb.max[1]],
            ] {
                let q = place([c[0], -c[1], 0.0]);
                bounds.add([q[0], q[1]]);
            }
        }
    }
    let mut all = String::new();
    if !defs.is_empty() {
        writeln!(all, "<defs>\n{defs}</defs>").unwrap();
    }
    all.push_str(&body);
    Ok(svg_document(bounds, &all, true))
}

impl<'a> PlacedObject<'a> {
    /// An object placed in the wall at index `wall`, `at` metres along its path.
    pub fn new(
        def: &'a TypeDefinition,
        ev: &'a Evaluation,
        wall: usize,
        at: f64,
    ) -> PlacedObject<'a> {
        PlacedObject {
            def,
            ev,
            wall,
            at,
            wall2: None,
        }
    }

    /// The same object hosted in a second wall that meets the first at a corner (proposal
    /// 0072).
    #[must_use]
    pub fn with_second_wall(mut self, wall2: usize) -> PlacedObject<'a> {
        self.wall2 = Some(wall2);
        self
    }
}

/// A plan of a scene: walls joined (decision 0026, proposal 0006) with hosted objects placed
/// in them (proposal 0004). Each object's void is cut square out of the walls (decision
/// 0028), and its own plan at this level of detail (`plan.low`, `plan.medium` or `plan.high`)
/// is drawn on its seat, turned to its wall, and mirrored for its flips (spec §4.7).
pub fn scene_plan_svg(
    walls: &[(&TypeDefinition, &Evaluation)],
    objects: &[PlacedObject<'_>],
    lod: opo_model::Lod,
    scale: f64,
) -> Result<String, Error> {
    let plans = walls
        .iter()
        .map(|(_, ev)| opo_recipe::joins::WallPlan::from_evaluation(ev))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| Error::Recipe(e.to_string()))?;
    // Straight walls, and walls along arcs with the walls that meet them, as the engine joins
    // them.
    let (mut joined, arcs) =
        opo_recipe::curve_join::join_all(&plans, &[]).map_err(|e| Error::Recipe(e.to_string()))?;
    // A wall along an arc that meets no other is drawn from its own path (as a polyline).
    for (i, j) in joined.iter_mut().enumerate() {
        if plans[i].curve.is_some() && arcs[i].is_none() && j.shape.0.is_empty() {
            // From its polyline, which joins a closed path at its closing corner.
            let mut own = plans[i].clone();
            own.curve = None;
            if let Some(own) = opo_recipe::joins::join(&[own]).pop() {
                *j = own;
            }
        }
    }
    // Walls that no opening was cut from (they are put back on their own edges once, below).
    let mut cut_once = vec![false; joined.len()];
    // Where each object sits: a point on its wall, the wall's direction there, and its seat.
    let rec = |e: opo_recipe::Error| Error::Recipe(e.to_string());
    let mut seats = Vec::new();
    for o in objects {
        let (wdef, wev) = walls.get(o.wall).ok_or_else(|| {
            Error::Recipe(format!(
                "an object names wall {}, which is not in the scene",
                o.wall
            ))
        })?;
        let host = opo_recipe::host::provides(wdef, wev).map_err(rec)?;
        let mut seat = opo_recipe::host::flipped_seat_y(o.def, o.ev, &host);
        let (mut origin, mut dir) = opo_recipe::joins::point_at(&plans[o.wall].path, o.at);
        // An object in two walls stands at their corner (proposal 0072).
        let corner = match o.wall2 {
            Some(w2) => {
                let (_, wev2) = walls.get(w2).ok_or_else(|| {
                    Error::Recipe(format!(
                        "an object names wall {w2}, which is not in the scene"
                    ))
                })?;
                let _ = wev2;
                let others: Vec<&opo_recipe::joins::WallPlan> = plans
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != o.wall && *i != w2)
                    .map(|(_, p)| p)
                    .collect();
                let facing_back = host.get("exterior").and_then(|v| v.as_str()) == Some("back");
                Some(
                    opo_recipe::corner::find(&plans[o.wall], &plans[w2], facing_back, &others)
                        .map_err(rec)?,
                )
            }
            None => None,
        };
        if let Some(c) = &corner {
            (origin, dir, seat) = (c.origin, c.x, 0.0);
        }
        let h = opo_recipe::derive::cut_height(wev);
        let mut void =
            opo_recipe::host::void_footprint(o.def, o.ev, origin, dir, seat, h).map_err(rec)?;
        if corner.is_some() {
            let foot2 = opo_recipe::host::void2_footprint(o.def, o.ev, origin, dir, seat, h)
                .map_err(rec)?;
            void = opo_recipe::joins::union_exact(&void, &foot2);
        }
        // In a wall along an arc the opening is a chord with parallel sides, run on across the
        // wall until it passes right through (proposal 0013 §4), as the engine builds it: cut
        // along the tangent it would leave slivers of the wall's faces beside the jambs.
        if let Some(curve) = &plans[o.wall].curve {
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for poly in &void.0 {
                for c in poly.exterior().coords() {
                    let x = (c.x - origin[0]) * dir[0] + (c.y - origin[1]) * dir[1];
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
            }
            if hi - lo > 1e-9
                && let Ok(chord) = opo_recipe::chord::chord(curve, o.at, hi - lo)
            {
                let on_chord = opo_recipe::chord::on_chord_plane(&host, &chord);
                seat = opo_recipe::host::flipped_seat_y(o.def, o.ev, &on_chord);
                (origin, dir) = (chord.middle, chord.direction);
                void = opo_recipe::host::void_footprint(o.def, o.ev, origin, dir, seat, h)
                    .map_err(rec)?;
                let reach = plans[o.wall].thickness + 0.05;
                let half = (hi - lo) / 2.0;
                let strip = opo_recipe::chord::opening_strip(&chord, -half, half, reach);
                void = opo_recipe::joins::union_exact(&void, &strip);
            }
        }
        for (j, cut) in joined.iter_mut().zip(&mut cut_once) {
            // A wall whose box is clear of the opening is left as it is, as are its layers (it
            // may be tens of thousands of edges along an arc): the cost of cutting one object
            // from every wall would grow with the walls times the openings.
            if opo_recipe::joins::boxes_apart(&j.shape, &void)
                && j.layers
                    .iter()
                    .all(|l| opo_recipe::joins::boxes_apart(&l.0, &void))
            {
                continue;
            }
            *cut = true;
            // Exact, so a corner shared by two walls keeps the same coordinates in both and
            // the union of the layers later draws no seam along the mitre.
            j.shape = opo_recipe::joins::difference_exact(&j.shape, &void);
            for l in &mut j.layers {
                l.0 = opo_recipe::joins::difference_exact(&l.0, &void);
            }
        }
        seats.push((origin, dir, seat));
    }
    for (j, cut) in joined.iter_mut().zip(&cut_once) {
        if !*cut && !objects.is_empty() {
            j.shape = opo_recipe::joins::snapped_exact(&j.shape);
            for l in &mut j.layers {
                l.0 = opo_recipe::joins::snapped_exact(&l.0);
            }
        }
    }
    let (mut defs, mut body, mut bounds) = (String::new(), String::new(), Bounds::new());
    let p = pen(Some(LineClass::Cut), None);
    let thin = pen(Some(LineClass::Projected), None);
    let mut clip = 7000usize;
    // The outline of all walls, from the layers (which overlap a hair across mitres), so no
    // seam shows where walls meet.
    let all = opo_recipe::cuts::union_welded(joined.iter().flat_map(|j| {
        j.layers
            .iter()
            .map(|l| &l.0)
            .chain(std::iter::once(&j.shape))
    }));
    if lod == opo_model::Lod::Low {
        let mass = joined.iter().zip(walls).any(|(j, (def, _))| {
            j.layers.iter().any(|(_, m, f)| {
                f.as_deref() == Some("structure") && material_look(def, m.as_deref()).1
            })
        });
        region_fill(&all, &mut body, if mass { POCHE } else { "#ffffff" });
        region_svg(
            &all,
            None,
            &p,
            scale,
            &mut defs,
            &mut body,
            &mut clip,
            &mut bounds,
        );
    } else {
        // Merge layers by material across walls, in order of first appearance.
        // Two layers of one wall keep the line between them, even of one material.
        let merged: Vec<_> =
            opo_recipe::cuts::merge_by_layer(joined.iter().enumerate().flat_map(|(wi, j)| {
                j.layers
                    .iter()
                    .enumerate()
                    .map(move |(li, (shape, m, _))| (m.clone(), wi, li, shape.clone()))
            }))
            .into_iter()
            .map(|(m, wi, shape)| (m, shape, wi))
            .collect();
        region_fill(&all, &mut body, "#ffffff");
        for (m, shape, wi) in &merged {
            let (hatch, _) = material_look(walls[*wi].0, m.as_deref());
            region_svg(
                shape,
                hatch.as_ref(),
                &thin,
                scale,
                &mut defs,
                &mut body,
                &mut clip,
                &mut bounds,
            );
        }
        region_svg(
            &all,
            None,
            &p,
            scale,
            &mut defs,
            &mut body,
            &mut clip,
            &mut bounds,
        );
    }
    // Each object's own plan, on its seat and turned to its wall.
    let rep_id = match lod {
        opo_model::Lod::Low => "plan.low",
        opo_model::Lod::Medium => "plan.medium",
        _ => "plan.high",
    };
    // The drawing of an object depends on its type and evaluation only, not on where it stands:
    // objects that share both (the doors of a floor) are drawn once.
    type Drawn = (String, String, Bounds, String, String, Bounds);
    let mut drawn: std::collections::HashMap<(usize, usize), Drawn> =
        std::collections::HashMap::new();
    for (idx, (o, (origin, dir, seat))) in objects.iter().zip(&seats).enumerate() {
        let rep = representation(o.def, rep_id)?;
        let key = (
            o.def as *const TypeDefinition as usize,
            o.ev as *const Evaluation as usize,
        );
        if let std::collections::hash_map::Entry::Vacant(slot) = drawn.entry(key) {
            let (mut d2, mut b2, mut bb) = (String::new(), String::new(), Bounds::new());
            if let Some(d) = &rep.derive {
                derived_plan(
                    o.def,
                    o.ev,
                    d,
                    lod == opo_model::Lod::Low,
                    scale,
                    &mut d2,
                    &mut b2,
                    &mut bb,
                )?;
            }
            let (d3, b3, b3b) = draw_2d(o.def, o.ev, rep, scale, false)?;
            slot.insert((d2, b2, bb, d3, b3, b3b));
        }
        let (d2, b2, bb, d3, b3, b3b) = drawn[&key].clone();
        let (mut d2, mut b2) = (d2, b2);
        let mut bb = bb;
        let m = opo_recipe::host::flips(o.def, o.ev);
        // Every object numbers its clip paths from the same start, and all of them share one
        // document: give each object its own range, or a later object's hatch is clipped by an
        // earlier object's path of the same id.
        let (d3, b3) = (
            renumber_clips(&d3, 100_000 + 10_000 * idx),
            renumber_clips(&b3, 100_000 + 10_000 * idx),
        );
        d2 = renumber_clips(&d2, 100_000 + 10_000 * idx);
        b2 = renumber_clips(&b2, 100_000 + 10_000 * idx);
        d2.push_str(&d3);
        b2.push_str(&b3);
        if !b3b.empty() {
            bb.add(b3b.min);
            bb.add(b3b.max);
        }
        if !bb.empty() {
            for (x, y) in [
                (bb.min[0], bb.min[1]),
                (bb.max[0], bb.min[1]),
                (bb.max[0], bb.max[1]),
                (bb.min[0], bb.max[1]),
            ] {
                let [x, y, _] = opo_recipe::host::mirror_point([x, y, 0.0], m);
                let y = y + seat;
                bounds.add([
                    origin[0] + x * dir[0] - y * dir[1],
                    origin[1] + x * dir[1] + y * dir[0],
                ]);
            }
        }
        defs.push_str(&d2);
        // The drawing is y-down, so a turn of the wall is drawn the other way round.
        let turn = -dir[1].atan2(dir[0]).to_degrees();
        let sign = |f: bool| if f { -1.0 } else { 1.0 };
        writeln!(
            body,
            "<g transform=\"translate({} {}) rotate({}) translate(0 {}) scale({} {})\">\n{b2}</g>",
            n(origin[0]),
            n(-origin[1]),
            n(turn),
            n(-seat),
            n(sign(m[0])),
            n(sign(m[1]))
        )
        .unwrap();
    }
    let mut out = String::new();
    if !defs.is_empty() {
        writeln!(out, "<defs>\n{defs}</defs>").unwrap();
    }
    out.push_str(&body);
    Ok(svg_document(bounds, &out, true))
}

/// Adds `by` to the number of every clip path id (`id="cN"`) and every reference to one
/// (`url(#cN)`) in `svg`.
fn renumber_clips(svg: &str, by: usize) -> String {
    let mut out = String::with_capacity(svg.len() + 64);
    let mut rest = svg;
    while let Some(at) = rest.find(['"', '#']) {
        let (head, tail) = rest.split_at(at + 1);
        out.push_str(head);
        rest = tail;
        let digits_after_c = rest.strip_prefix('c').map(|r| {
            let len = r.bytes().take_while(u8::is_ascii_digit).count();
            (len, &r[..len])
        });
        if let Some((len, num)) = digits_after_c {
            let before = head.as_bytes();
            let is_id = before.len() >= 4 && before.ends_with(b"id=\"");
            let is_ref = head.ends_with("url(#");
            let is_hash = head.ends_with('#') && head.ends_with("(#");
            if len > 0 && (is_id || is_ref || is_hash) {
                out.push('c');
                out.push_str(&(num.parse::<usize>().unwrap_or(0) + by).to_string());
                rest = &rest[1 + len..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A material's cut hatch, and whether it is mass construction (concrete, masonry, earth),
/// which is filled solid at low detail.
fn material_look(def: &TypeDefinition, key: Option<&str>) -> (Option<opo_model::Hatch>, bool) {
    use opo_model::MaterialCategory as C;
    let Some(m) = key else { return (None, false) };
    let mat = def
        .materials
        .iter()
        .flatten()
        .find(|(k, _)| k.as_str() == m)
        .map(|(_, v)| v);
    let mass = mat.is_some_and(|v| matches!(v.category, C::Concrete | C::Masonry | C::Earth));
    let hatch = mat.and_then(|v| {
        def.hatches
            .iter()
            .flatten()
            .find(|(k, _)| **k == v.cut.hatch)
            .map(|(_, hd)| hd.clone())
    });
    (hatch, mass)
}

/// A plan derived from a 3D representation (spec §4.6): the cut through its solids at the
/// view's cut height, hatched by material, and the edges below the cut seen from above.
#[allow(clippy::too_many_arguments)]
fn derived_plan(
    def: &TypeDefinition,
    ev: &Evaluation,
    d: &opo_model::Derive,
    poche: bool,
    scale: f64,
    defs: &mut String,
    body: &mut String,
    bounds: &mut Bounds,
) -> Result<(), Error> {
    use opo_model::DeriveMethod;
    let h = opo_recipe::derive::plan_cut_height(ev, d);
    let solids: Vec<(opo_recipe::Solid, Option<opo_model::Hatch>, bool)> =
        opo_recipe::derive::source_solids(
            def,
            ev,
            d,
            Some(opo_model::DrawingView::Plan),
            &opo_model::LodTable::default(),
        )
        .map_err(|e| Error::Recipe(e.to_string()))?
        .into_iter()
        .map(|(s, key)| {
            use opo_model::MaterialCategory as C;
            // Only solid construction (concrete, masonry, earth) is filled at low detail.
            let mass = key.as_ref().is_some_and(|m| {
                def.materials.iter().flatten().any(|(k, mat)| {
                    k == m && matches!(mat.category, C::Concrete | C::Masonry | C::Earth)
                })
            });
            let hatch = key
                .and_then(|m| {
                    def.materials
                        .iter()
                        .flatten()
                        .find(|(k, _)| *k == m)
                        .map(|(_, mat)| mat.cut.hatch.clone())
                })
                .and_then(|h| {
                    def.hatches
                        .iter()
                        .flatten()
                        .find(|(k, _)| *k == h)
                        .map(|(_, hd)| hd.clone())
                });
            (s, hatch, mass)
        })
        .collect();
    if matches!(d.method, DeriveMethod::Project | DeriveMethod::CutOrProject) {
        let refs: Vec<&opo_recipe::Solid> = solids.iter().map(|(s, _, _)| s).collect();
        let p = pen(Some(LineClass::Projected), None);
        let mut path = String::new();
        for [a, b] in opo_recipe::derive::visible_edges_below(&refs, h) {
            bounds.add(a);
            bounds.add(b);
            write!(path, "M{} {}L{} {}", n(a[0]), n(-a[1]), n(b[0]), n(-b[1])).unwrap();
        }
        if !path.is_empty() {
            writeln!(body, "<path d=\"{path}\" {}/>", stroke(&p, scale)).unwrap();
        }
    }
    if matches!(d.method, DeriveMethod::Cut | DeriveMethod::CutOrProject) {
        let p = pen(Some(LineClass::Cut), None);
        let mut clip = 1000usize;
        for (s, hatch, mass) in &solids {
            let shape = opo_recipe::derive::section(s, h);
            if !shape.0.is_empty() {
                // White under the cut so the edges below it do not show through. At low detail
                // (small scales) cut concrete and masonry are filled solid and nothing is
                // hatched; frames and glass are outlined.
                region_fill(&shape, body, if poche && *mass { POCHE } else { "#ffffff" });
                region_svg(
                    &shape,
                    if poche { None } else { hatch.as_ref() },
                    &p,
                    scale,
                    defs,
                    body,
                    &mut clip,
                    bounds,
                );
            }
        }
    }
    Ok(())
}

/// A vertical section through an object that stands on its own (a wall, a slab, a roof, a
/// covering), at `at` metres along `axis` (`'x'`: the plane x = `at`, seen looking towards +x;
/// `'y'`: the plane y = `at`, seen looking towards +y). Each cut layer is hatched with its
/// material's cut hatch, so the hatch follows the layer set-up (decisions 0028 and 0031): the
/// layers come from the items of the model `model_id` with `role: layer_solid`, else from the
/// recipe step `layer_solids`, else from the model's solids. At low detail the cut is one
/// region filled solid where the material is mass construction. The edges beyond the cut are
/// drawn as projected lines.
pub fn section_svg(
    def: &TypeDefinition,
    ev: &Evaluation,
    model_id: &str,
    options: &SvgOptions,
) -> Result<String, Error> {
    let (axis, at, scale) = (options.axis, options.at, options.scale);
    let rep = representation(def, model_id)?;
    let poche = rep.lod == opo_model::Lod::Low;
    let rec = |e: opo_recipe::Error| Error::Recipe(e.to_string());
    let layer_items: Vec<RepresentationItem> = rep
        .items
        .iter()
        .flatten()
        .filter(|i| i.role.as_deref() == Some("layer_solid"))
        .cloned()
        .collect();
    let layer_step = || {
        ev.items("layer_solids")
            .map(|g| !g.is_empty())
            .unwrap_or(false)
    };
    // Where the cut is made of the parts of the model, not of layers, parts of one mass material
    // (cast concrete, masonry) that touch are one body: one outline and one hatch, as in a scene
    // (proposal 0011). Other materials (boards) and layers keep the line between them
    // (decision 0032).
    let layer_items_present = !layer_items.is_empty();
    let layer_step_on = layer_step();
    let parts = !((!layer_items.is_empty() || layer_step()) && !poche);
    let items: Vec<RepresentationItem> = if !layer_items.is_empty() && !poche {
        layer_items
    } else if layer_step() && !poche {
        vec![RepresentationItem::new("layer_solids").with_material("each.material")]
    } else {
        rep.items
            .iter()
            .flatten()
            .filter(|i| {
                i.role.as_deref() != Some("void") && i.role.as_deref() != Some("layer_solid")
            })
            .cloned()
            .collect()
    };
    // Where the cut is made of the layers, the other solids of the model are cut too, but only
    // where the layers do not already cover them (a parapet, an upstand, a thermal break): the
    // one solid whose layers are hatched is not cut twice.
    let layered = (layer_items_present || layer_step_on) && !poche;
    let extra_items: Vec<RepresentationItem> = if layered {
        rep.items
            .iter()
            .flatten()
            .filter(|i| {
                i.role.as_deref() != Some("void") && i.role.as_deref() != Some("layer_solid")
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let mut solids: Vec<(opo_recipe::Solid, Option<String>)> = Vec::new();
    let read = |list: &[RepresentationItem],
                solids: &mut Vec<(opo_recipe::Solid, Option<String>)>|
     -> Result<(), Error> {
        for item in list {
            for g in ev.items(&item.geometry).map_err(rec)? {
                let Some(s) = g.solid() else { continue };
                let key = match resolve_material(item, &ev.env, &g).map_err(rec)? {
                    Some(Value::String(k)) if !k.is_empty() => Some(k),
                    _ => None,
                };
                solids.push((s.clone(), key));
            }
        }
        Ok(())
    };
    read(&items, &mut solids)?;
    let main_count = solids.len();
    read(&extra_items, &mut solids)?;
    // Turn each solid so that the cut is horizontal and the view is x to the right, z up.
    let (turn, h): (fn(&opo_recipe::Solid) -> opo_recipe::Solid, f64) = match axis {
        'x' => (opo_recipe::host::for_x_section, -at),
        'y' => (
            |s| {
                opo_recipe::Solid::new(
                    s.points.iter().map(|p| [p[0], p[2], p[1]]).collect(),
                    s.faces.clone(),
                )
            },
            at,
        ),
        other => {
            return Err(Error::Recipe(format!(
                "a section axis is x or y, not {other}"
            )));
        }
    };
    let turned: Vec<_> = solids.iter().map(|(s, k)| (turn(s), k)).collect();
    let (mut defs, mut body, mut bounds) = (String::new(), String::new(), Bounds::new());
    // The solids after the layers' own that the layers do not cover: what they leave of the cut.
    let main_cover = opo_recipe::cuts::union_welded(
        turned[..main_count]
            .iter()
            .map(|(s, _)| opo_recipe::derive::section(s, h))
            .collect::<Vec<_>>()
            .iter(),
    );
    let mut left: Vec<Option<opo_recipe::MultiPolygon<f64>>> = vec![None; turned.len()];
    for (at, (s, _)) in turned.iter().enumerate().skip(main_count) {
        let own = opo_recipe::derive::section(s, h);
        let shape = opo_recipe::joins::difference_exact(&own, &main_cover);
        let area = |m: &opo_recipe::MultiPolygon<f64>| -> f64 {
            m.0.iter().map(opo_recipe::Area::unsigned_area).sum()
        };
        // What the layers leave is a part of the cut when it is more than the slivers that the
        // edges of the layers leave (a thousandth of the solid's own cut, or a square millimetre).
        if area(&shape) > 1e-6 && area(&shape) > 0.005 * area(&own) {
            left[at] = Some(shape);
        }
    }
    let refs: Vec<&opo_recipe::Solid> = turned
        .iter()
        .enumerate()
        .filter(|(at, _)| *at < main_count || left[*at].is_some())
        .map(|(_, (s, _))| s)
        .collect();
    let pp = pen(Some(LineClass::Projected), None);
    let mut path = String::new();
    for [a, b] in opo_recipe::derive::visible_edges_below(&refs, h) {
        bounds.add(a);
        bounds.add(b);
        write!(path, "M{} {}L{} {}", n(a[0]), n(-a[1]), n(b[0]), n(-b[1])).unwrap();
    }
    if !path.is_empty() {
        writeln!(body, "<path d=\"{path}\" {}/>", stroke(&pp, scale)).unwrap();
    }
    let p = pen(Some(LineClass::Cut), None);
    let mut clip = 9000usize;
    // The cut of each material's solids, united in one pass so that pieces of one material that
    // touch (a body split into flights and a landing) leave no line along their joints.
    let mut groups: Vec<(Option<&String>, Vec<opo_recipe::MultiPolygon<f64>>)> = Vec::new();
    let mut extras: Vec<(Option<&String>, opo_recipe::MultiPolygon<f64>)> = Vec::new();
    for (at, (s, key)) in turned.iter().enumerate() {
        let key = key.as_ref();
        if at >= main_count {
            if let Some(shape) = left[at].take() {
                extras.push((key, shape));
            }
            continue;
        }
        let shape = opo_recipe::derive::section(s, h);
        if shape.0.is_empty() {
            continue;
        }
        let mass = material_look(def, key.map(String::as_str)).1;
        match groups.iter_mut().find(|(k, _)| parts && mass && *k == key) {
            Some((_, all)) => all.push(shape),
            None => groups.push((key, vec![shape])),
        }
    }
    let mut cuts: Vec<(Option<&String>, opo_recipe::MultiPolygon<f64>)> = groups
        .into_iter()
        .map(|(key, mut all)| {
            // Pieces of cast concrete that meet along a curve leave a gap of a few millimetres
            // that nobody built: it is not drawn.
            let cast = key.is_some_and(|k| {
                def.materials
                    .iter()
                    .flatten()
                    .any(|(m, mat)| m == k && mat.category == opo_model::MaterialCategory::Concrete)
            });
            let whole = if all.len() == 1 {
                all.remove(0)
            } else {
                opo_recipe::cuts::union_welded_with(all.iter(), if cast { 4e-3 } else { 1e-3 })
            };
            (key, whole)
        })
        .collect();
    cuts.extend(extras);
    for (key, shape) in &cuts {
        let (hatch, mass) = material_look(def, key.map(String::as_str));
        region_fill(
            shape,
            &mut body,
            if poche && mass { POCHE } else { "#ffffff" },
        );
        region_svg(
            shape,
            if poche { None } else { hatch.as_ref() },
            &p,
            scale,
            &mut defs,
            &mut body,
            &mut clip,
            &mut bounds,
        );
    }
    let mut all = String::new();
    if !defs.is_empty() {
        writeln!(all, "<defs>\n{defs}</defs>").unwrap();
    }
    all.push_str(&body);
    Ok(svg_document(bounds, &all, true))
}

/// One cut region of a section of a scene: its shape in the view (x to the right, z up), and the
/// material, with the definition of the object that owns the material key.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SectionRegion<'a> {
    /// The cut area, in view coordinates (metres).
    pub shape: opo_recipe::MultiPolygon<f64>,
    /// The object whose `materials` and `hatches` give the look of `material`.
    pub def: &'a TypeDefinition,
    /// The material key.
    pub material: Option<String>,
}

impl<'a> SectionRegion<'a> {
    /// A cut region with its shape, the definition of the object that owns the material, and
    /// the material key.
    pub fn new(
        shape: opo_recipe::MultiPolygon<f64>,
        def: &'a TypeDefinition,
        material: Option<String>,
    ) -> SectionRegion<'a> {
        SectionRegion {
            shape,
            def,
            material,
        }
    }
}

/// Draw the cut regions of a section through a scene (walls, slabs, roofs…), each hatched with
/// the cut hatch of its material, so the hatch follows the layer set-up. With `poche`, regions of
/// mass construction (concrete, masonry, earth) are filled solid and nothing is hatched.
pub fn regions_section_svg(regions: &[SectionRegion<'_>], poche: bool, scale: f64) -> String {
    regions_section_svg_beyond(regions, &[], poche, scale)
}

/// [`regions_section_svg`] with the lines of what lies beyond the cut, seen from the cut: thin
/// projected lines in the view's coordinates (x to the right, z up), drawn under the cut areas.
pub fn regions_section_svg_beyond(
    regions: &[SectionRegion<'_>],
    beyond: &[[[f64; 2]; 2]],
    poche: bool,
    scale: f64,
) -> String {
    let (mut defs, mut body, mut bounds) = (String::new(), String::new(), Bounds::new());
    let mut path = String::new();
    // Each cut part has its own line: the heavy cut line, but the thin one where the part, or
    // the gap to its neighbour, is thinner than about two heavy lines on paper, and never wider
    // than a fifth of the part, so panes and boards stay readable at any scale (opo-rs#511).
    let heavy = pen(Some(LineClass::Cut), None).width * scale / 1000.0;
    let boxes: Vec<Option<([f64; 2], [f64; 2])>> = regions
        .iter()
        .map(|r| {
            if r.shape.0.is_empty() {
                return None;
            }
            let mut b = Bounds::new();
            for poly in &r.shape {
                for c in poly.exterior().coords() {
                    b.add([c.x, c.y]);
                }
            }
            Some((b.min, b.max))
        })
        .collect();
    let pen_of = |i: usize| -> Pen {
        let mut p = pen(Some(LineClass::Cut), None);
        let Some((lo, hi)) = boxes[i] else { return p };
        let side = (hi[0] - lo[0]).min(hi[1] - lo[1]);
        let near = boxes.iter().enumerate().any(|(j, o)| {
            let Some((l2, h2)) = o else { return false };
            if j == i {
                return false;
            }
            let gx = (l2[0] - hi[0]).max(lo[0] - h2[0]).max(0.0);
            let gy = (l2[1] - hi[1]).max(lo[1] - h2[1]).max(0.0);
            let gap = gx.hypot(gy);
            gap > 1e-4 && gap < 2.0 * heavy
        });
        if side < 2.0 * heavy || near {
            p = pen(Some(LineClass::Projected), None);
            let wide = p.width * scale / 1000.0;
            if side > 1e-4 && wide > side / 5.0 {
                p.width *= side / 5.0 / wide;
            }
        }
        p
    };
    // The lines of what lies beyond are never wider than a fifth of the thinnest cut part.
    let thinnest = boxes
        .iter()
        .flatten()
        .map(|(lo, hi)| (hi[0] - lo[0]).min(hi[1] - lo[1]))
        .filter(|s| *s > 1e-4)
        .fold(f64::INFINITY, f64::min);
    let limit = |mut p: Pen| {
        let wide = p.width * scale / 1000.0;
        if thinnest.is_finite() && wide > thinnest / 5.0 {
            p.width *= thinnest / 5.0 / wide;
        }
        p
    };
    for [a, b] in beyond {
        bounds.add(*a);
        bounds.add(*b);
        write!(path, "M{} {}L{} {}", n(a[0]), n(-a[1]), n(b[0]), n(-b[1])).unwrap();
    }
    if !path.is_empty() {
        let pp = limit(pen(Some(LineClass::Projected), None));
        writeln!(body, "<path d=\"{path}\" {}/>", stroke(&pp, scale)).unwrap();
    }
    let mut clip = 9000usize;
    for (ri, r) in regions.iter().enumerate() {
        if r.shape.0.is_empty() {
            continue;
        }
        let p = pen_of(ri);
        let (hatch, mass) = material_look(r.def, r.material.as_deref());
        region_fill(
            &r.shape,
            &mut body,
            if poche && mass { POCHE } else { "#ffffff" },
        );
        region_svg(
            &r.shape,
            if poche { None } else { hatch.as_ref() },
            &p,
            scale,
            &mut defs,
            &mut body,
            &mut clip,
            &mut bounds,
        );
    }
    let mut all = String::new();
    if !defs.is_empty() {
        writeln!(all, "<defs>\n{defs}</defs>").unwrap();
    }
    all.push_str(&body);
    svg_document(bounds, &all, true)
}

/// Fill of cut solids in a low-detail derived plan (poché).
const POCHE: &str = "#3c3c3c";

/// A plain fill under or of a cut region.
fn region_fill(shape: &opo_recipe::MultiPolygon<f64>, body: &mut String, colour: &str) {
    let mut d = String::new();
    for poly in shape {
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
            d.push_str(&ring_path(ring.coords().map(|c| [c.x, c.y]), -1.0));
            d.push(' ');
        }
    }
    writeln!(
        body,
        "<path d=\"{}\" fill=\"{colour}\" fill-rule=\"evenodd\" stroke=\"none\"/>",
        d.trim_end()
    )
    .unwrap();
}

/// One region on a plan: its hatch (if any) clipped to it, then its outline.
#[allow(clippy::too_many_arguments)]
fn region_svg(
    shape: &opo_recipe::MultiPolygon<f64>,
    hatch: Option<&opo_model::Hatch>,
    p: &Pen,
    scale: f64,
    defs: &mut String,
    body: &mut String,
    clip: &mut usize,
    bounds: &mut Bounds,
) {
    let k = scale / 1000.0;
    let mut d = String::new();
    let mut rings: Vec<Vec<[f64; 2]>> = Vec::new();
    for poly in shape {
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
            let pts: Vec<[f64; 2]> = ring.coords().map(|c| [c.x, c.y]).collect();
            pts.iter().for_each(|q| bounds.add([q[0], q[1]]));
            rings.push(pts.clone());
            d.push_str(&ring_path(pts.into_iter(), -1.0));
            d.push(' ');
        }
    }
    let d = d.trim_end().to_owned();
    if d.is_empty() {
        return;
    }
    match hatch.map(|h| h.kind) {
        Some(HatchKind::Solid) => {
            let h = hatch.expect("checked");
            writeln!(
                body,
                "<path d=\"{d}\" fill=\"{}\" fill-rule=\"evenodd\" stroke=\"none\"/>",
                h.colour.as_deref().unwrap_or("#333333")
            )
            .unwrap();
        }
        Some(HatchKind::Lines) => {
            let h = hatch.expect("checked");
            *clip += 1;
            writeln!(
                defs,
                "<clipPath id=\"c{clip}\"><path d=\"{d}\" clip-rule=\"evenodd\"/></clipPath>"
            )
            .unwrap();
            let hk = if h.scale_mode == Some(ScaleMode::Model) {
                1.0
            } else {
                scale
            };
            let colour = h.colour.as_deref().unwrap_or("#222222");
            let mut lines = String::new();
            let (half, centre) = region_bounds(shape);
            let r = half + 1e-3;
            for f in h.lines.iter().flatten() {
                let a = f.angle.to_radians();
                let (dx, dy) = (a.cos(), a.sin());
                let (nx, ny) = (-dy, dx);
                let o = f.origin.unwrap_or([0.0, 0.0]);
                let (ox, oy) = (o[0] * hk, o[1] * hk);
                let (along, across) = (f.offset[0] * hk, f.offset[1] * hk);
                if across.abs() < 1e-12 {
                    return;
                }
                let (cx, cy) = (centre[0], centre[1]);
                let c_n = (cx - ox) * nx + (cy - oy) * ny;
                let (mut i0, mut i1) = (
                    ((c_n - r) / across).floor() as i64,
                    ((c_n + r) / across).ceil() as i64,
                );
                if i0 > i1 {
                    std::mem::swap(&mut i0, &mut i1);
                }
                if i1 - i0 > 5000 {
                    return; // a hatch far too dense for the region: skip rather than flood
                }
                let dashes: Vec<f64> = f.dashes.iter().flatten().map(|x| x * hk).collect();
                let period: f64 = dashes.iter().map(|x| x.abs()).sum();
                let da = dash_array(&dashes);
                for i in i0..=i1 {
                    let (bx, by) = (
                        ox + i as f64 * (along * dx + across * nx),
                        oy + i as f64 * (along * dy + across * ny),
                    );
                    let tc = (cx - bx) * dx + (cy - by) * dy;
                    let mut t0 = tc - r;
                    if period > 0.0 {
                        t0 = (t0 / period).floor() * period; // dashes start at the line's base point
                    }
                    let t1 = tc + r;
                    write!(
                        lines,
                        "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"",
                        n(bx + t0 * dx),
                        n(-(by + t0 * dy)),
                        n(bx + t1 * dx),
                        n(-(by + t1 * dy))
                    )
                    .unwrap();
                    if !da.is_empty() && period > 0.0 {
                        let d: Vec<String> = da.iter().map(|x| n(*x)).collect();
                        write!(lines, " stroke-dasharray=\"{}\"", d.join(" ")).unwrap();
                    }
                    lines.push_str("/>");
                }
            }
            writeln!(
                body,
                "<g clip-path=\"url(#c{clip})\" stroke=\"{colour}\" stroke-width=\"{}\" stroke-linecap=\"round\">{lines}</g>",
                n(0.13 * k)
            )
            .unwrap();
        }
        _ => {}
    }
    if p.dash.is_empty() {
        writeln!(
            body,
            "<path d=\"{d}\" fill-rule=\"evenodd\" {}/>",
            stroke(p, scale)
        )
        .unwrap();
    } else {
        // A dashed outline is fitted to each ring, so a small circle is an even dashed circle.
        writeln!(
            body,
            "<path d=\"{d}\" fill-rule=\"evenodd\" stroke=\"none\"/>"
        )
        .unwrap();
        for ring in &rings {
            dashed_polyline(ring, p, scale, body);
        }
    }
}

/// The 2D items of a representation as SVG: clip and pattern definitions, the drawing, and its
/// bounds (y flipped for SVG). In an elevation, swing lines are drawn dashed like opening
/// symbols.
fn draw_2d(
    def: &TypeDefinition,
    ev: &Evaluation,
    rep: &opo_model::Representation,
    scale: f64,
    elevation: bool,
) -> Result<(String, String, Bounds), Error> {
    let mut bounds = Bounds::new();
    let mut defs = String::new();
    let mut body = String::new();
    let mut clip = 0usize;
    for item in items_of(rep) {
        let role = match item.role.as_deref() {
            Some("swing") if elevation => Some("opening"),
            r => r,
        };
        let p = pen(item.class, role);
        let geoms = ev
            .items(&item.geometry)
            .map_err(|e| Error::Recipe(e.to_string()))?;
        // Several unhatched regions of one dashed item (the steps above the cut of a stair) are
        // drawn by their outlines with every shared edge once: two dashed lines over each
        // other would fill each other's gaps and read as a solid line.
        if !p.dash.is_empty()
            && item.hatch.is_none()
            && geoms.len() > 1
            && geoms
                .iter()
                .all(|g| matches!(g.shape, Shape::Region { .. }))
        {
            let key = |q: [f64; 2]| [(q[0] * 1e6).round() as i64, (q[1] * 1e6).round() as i64];
            let mut seen = std::collections::HashSet::new();
            for g in &geoms {
                let Shape::Region { shape, .. } = &g.shape else {
                    continue;
                };
                for poly in shape {
                    for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
                        let pts: Vec<[f64; 2]> = ring.coords().map(|c| [c.x, c.y]).collect();
                        for w in pts.windows(2) {
                            let (ka, kb) = (key(w[0]), key(w[1]));
                            if ka == kb {
                                continue;
                            }
                            let id = if ka <= kb { (ka, kb) } else { (kb, ka) };
                            if seen.insert(id) {
                                bounds.add(w[0]);
                                bounds.add(w[1]);
                                dashed_polyline(&[w[0], w[1]], &p, scale, &mut body);
                            }
                        }
                    }
                }
            }
            continue;
        }
        for g in &geoms {
            match &g.shape {
                Shape::Region { shape, .. } => {
                    let hatch = item
                        .hatch
                        .as_deref()
                        .and_then(|h| material_key(h, item, ev, g))
                        .and_then(|m| {
                            def.materials
                                .iter()
                                .flatten()
                                .find(|(key, _)| *key == m)
                                .map(|(_, mat)| mat.cut.hatch.clone())
                        })
                        .and_then(|h| {
                            def.hatches
                                .iter()
                                .flatten()
                                .find(|(key, _)| *key == h)
                                .map(|(_, hd)| hd.clone())
                        });
                    region_svg(
                        shape,
                        hatch.as_ref(),
                        &p,
                        scale,
                        &mut defs,
                        &mut body,
                        &mut clip,
                        &mut bounds,
                    );
                }
                Shape::Curve { points, .. } => {
                    points.iter().for_each(|q| bounds.add(*q));
                    if p.dash.is_empty() {
                        let pts: Vec<String> = points
                            .iter()
                            .map(|q| format!("{},{}", n(q[0]), n(-q[1])))
                            .collect();
                        writeln!(
                            body,
                            "<polyline points=\"{}\" {}/>",
                            pts.join(" "),
                            stroke(&p, scale)
                        )
                        .unwrap();
                    } else {
                        dashed_polyline(points, &p, scale, &mut body);
                    }
                }
                Shape::Text {
                    at, value, height, ..
                } => {
                    bounds.add(*at);
                    let size = (height * scale).max(1e-4);
                    let escaped = value
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;");
                    writeln!(
                        body,
                        "<text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"{}\" text-anchor=\"middle\" dominant-baseline=\"central\">{escaped}</text>",
                        n(at[0]),
                        n(-at[1]),
                        n(size)
                    )
                    .unwrap();
                }
                Shape::Curve3 { .. } | Shape::Solid(_) | Shape::Face(_) => {}
            }
        }
    }
    Ok((defs, body, bounds))
}

/// The half-diagonal and the centre of the bounding box of a region.
fn region_bounds(shape: &opo_recipe::MultiPolygon<f64>) -> (f64, [f64; 2]) {
    let mut b = Bounds::new();
    for p in shape {
        for c in p.exterior().coords() {
            b.add([c.x, c.y]);
        }
    }
    (
        b.diagonal() / 2.0,
        [(b.min[0] + b.max[0]) / 2.0, (b.min[1] + b.max[1]) / 2.0],
    )
}

// ------------------------------------------------------------------ 3D

type V3 = [f64; 3];

fn hex(c: &str) -> [f64; 3] {
    let v =
        |i: usize| u8::from_str_radix(c.get(i..i + 2).unwrap_or("bb"), 16).unwrap_or(0xbb) as f64;
    if c.len() == 7 {
        [v(1), v(3), v(5)]
    } else {
        [187.0; 3]
    }
}

/// Draw the solids of a 3D representation in an axonometric view (elevation 24°, azimuth −58°),
/// coloured by material, shaded by a light from the upper left and outlined part by part. The
/// view is drawn with a depth buffer and embedded as an image, so hidden parts stay hidden;
/// glass is drawn see-through.
pub fn model_svg(
    def: &TypeDefinition,
    ev: &Evaluation,
    representation_id: &str,
) -> Result<String, Error> {
    model_svg_side(def, ev, representation_id, Side::Front)
}

/// The side of an object a 3D view looks from. `Front` is the default camera; `Back` turns it
/// half a turn about the vertical axis, to see what the front hides (for example a fixture on
/// the far face of a host wall). Not part of the format; a preview option only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    /// The default camera (azimuth −58°; elevation from the −y side).
    #[default]
    Front,
    /// The camera turned 180° about the vertical axis.
    Back,
}

impl Side {
    /// Degrees to add to the default azimuth.
    fn turn(self) -> f64 {
        match self {
            Side::Front => 0.0,
            Side::Back => 180.0,
        }
    }
}

/// As [`model_svg`], seen from the given [`Side`].
pub fn model_svg_side(
    def: &TypeDefinition,
    ev: &Evaluation,
    representation_id: &str,
    side: Side,
) -> Result<String, Error> {
    let rep = representation(def, representation_id)?;
    let (elev, azim) = (24f64.to_radians(), (-58f64 + side.turn()).to_radians());
    let eye: V3 = [elev.cos() * azim.cos(), elev.cos() * azim.sin(), elev.sin()];
    let right: V3 = [-azim.sin(), azim.cos(), 0.0];
    let up: V3 = [
        -elev.sin() * azim.cos(),
        -elev.sin() * azim.sin(),
        elev.cos(),
    ];
    let (tris, bounds) = view_triangles(def, ev, rep, eye, right, up)?;
    let body = if tris.is_empty() {
        String::new()
    } else {
        raster_image(&tris, &bounds)
    };
    Ok(svg_document(bounds, &body, true))
}

/// Draw an elevation: the 3D representation seen square from the −y side (x to the right, z
/// up), drawn as in [`model_svg`], with the 2D items of the elevation representation, if there
/// is one, drawn over it (opening symbols, outlines). `scale` sets the paper line widths.
/// Draw an elevation: the 3D representation seen square from the −y side (x to the right, z
/// up), drawn as in [`model_svg`], with the 2D items of the elevation representation named by
/// [`SvgOptions::overlay`], if any, drawn over it (opening symbols, outlines).
/// [`SvgOptions::scale`] sets the paper line widths. With [`SvgOptions::side`] `Back` it looks
/// from the +y side; the 2D overlay is drawn for the front and is left out from the back.
pub fn elevation_svg(
    def: &TypeDefinition,
    ev: &Evaluation,
    model_id: &str,
    options: &SvgOptions,
) -> Result<String, Error> {
    let (elevation_id, scale, side) = (options.overlay.as_deref(), options.scale, options.side);
    let rep = representation(def, model_id)?;
    let back = side == Side::Back;
    let elevation_id = if back { None } else { elevation_id };
    let (eye, right) = if back {
        ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0])
    } else {
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0])
    };
    let (tris, mut bounds) = view_triangles(def, ev, rep, eye, right, [0.0, 0.0, 1.0])?;
    let mut overlay = String::new();
    if let Some(id) = elevation_id {
        let (defs, body, b) = draw_2d(def, ev, representation(def, id)?, scale, true)?;
        if !defs.is_empty() {
            writeln!(overlay, "<defs>\n{defs}</defs>").unwrap();
        }
        overlay.push_str(&body);
        bounds.add(b.min);
        bounds.add(b.max);
    }
    let mut all = if tris.is_empty() {
        String::new()
    } else {
        raster_image(&tris, &bounds)
    };
    all.push_str(&overlay);
    Ok(svg_document(bounds, &all, true))
}

/// Every visible triangle of a 3D representation seen along `-eye`, with its screen bounds.
fn view_triangles(
    def: &TypeDefinition,
    ev: &Evaluation,
    rep: &opo_model::Representation,
    eye: V3,
    right: V3,
    up: V3,
) -> Result<(Vec<Tri>, Bounds), Error> {
    let mut parts = Vec::new();
    // Solids of one item category and one concrete material are cast in one piece (a flight and
    // its landing): they share an outline id, so no joint line is drawn where they meet.
    let mut cast: Vec<(String, usize)> = Vec::new();
    for item in items_of(rep) {
        // A void cuts the host; it is not drawn.
        if item.role.as_deref() == Some("void") {
            continue;
        }
        for g in ev
            .items(&item.geometry)
            .map_err(|e| Error::Recipe(e.to_string()))?
        {
            let Some(s) = g.solid() else { continue };
            let material = match resolve_material(item, &ev.env, &g).ok().flatten() {
                Some(Value::String(k)) if !k.is_empty() => Some(k),
                _ => None,
            };
            let concrete = material.as_ref().is_some_and(|m| {
                def.materials
                    .iter()
                    .flatten()
                    .any(|(k, mat)| k == m && mat.category == opo_model::MaterialCategory::Concrete)
            });
            let group = match (concrete, material) {
                (true, Some(m)) if item.role.as_deref() != Some("layer_solid") => {
                    let key = format!("{m}:{:?}", item.category);
                    match cast.iter().find(|(k, _)| *k == key) {
                        Some((_, n)) => *n,
                        None => {
                            cast.push((key, parts.len()));
                            parts.len()
                        }
                    }
                }
                _ => parts.len(),
            };
            parts.push((
                s.clone(),
                solid_colour(def, item, ev, &g),
                solid_is_glass(def, item, ev, &g),
                group,
            ));
        }
    }
    Ok(triangles(&parts, eye, right, up))
}

/// Every visible triangle of a list of solids (with colour and glass flag) seen along `-eye`.
fn triangles(
    parts: &[(opo_recipe::Solid, String, bool, usize)],
    eye: V3,
    right: V3,
    up: V3,
) -> (Vec<Tri>, Bounds) {
    let light = {
        let l: V3 = [
            eye[0] + 0.4 * up[0] - 0.5 * right[0],
            eye[1] + 0.4 * up[1] - 0.5 * right[1],
            eye[2] + 0.4 * up[2] - 0.5 * right[2],
        ];
        let len = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        [l[0] / len, l[1] / len, l[2] / len]
    };
    let dot = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut tris: Vec<Tri> = Vec::new();
    let mut bounds = Bounds::new();
    for (solid_no, (s, colour, glass, group)) in parts.iter().enumerate() {
        let base = hex(colour);
        for f in &s.faces {
            let [a, b, c] = f.map(|i| s.points[i]);
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let nrm = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let len = dot(nrm, nrm).sqrt();
            if len < 1e-15 || dot(nrm, eye) <= 0.0 {
                continue; // degenerate or facing away
            }
            let nrm = [nrm[0] / len, nrm[1] / len, nrm[2] / len];
            let shade = 0.55 + 0.45 * dot(nrm, light).max(0.0);
            let rgb = [0, 1, 2].map(|i| (base[i] * shade).round().clamp(0.0, 255.0) as u8);
            let proj = [a, b, c].map(|p| [dot(p, right), dot(p, up)]);
            proj.iter().for_each(|q| bounds.add(*q));
            tris.push(Tri {
                screen: proj,
                depth: [a, b, c].map(|p| dot(p, eye)),
                rgb,
                solid: solid_no as u32 + 1,
                group: *group as u32 + 1,
                alpha: if *glass { GLASS_ALPHA } else { 1.0 },
            });
        }
    }
    (tris, bounds)
}

/// Views of a host with one hosted object (see [`hosted_view_svg`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostedView {
    /// The shaded 3D view.
    Model,
    /// Square on to the host's outside face (decision 0024).
    Elevation,
    /// A vertical cut across the host through the hosted object's centre, seen along +x.
    Section,
}

/// A host with one hosted object at `x` (proposal 0004) in 3D, in elevation from the host's
/// outside face (decision 0024), or in section across the host through the object. The
/// hosted object's level of detail is that of `hosted_model`; elevation and section follow
/// the level-of-detail table. The host is one solid (decision 0028); a section hatches its
/// layers where it is cut. Cut regions are filled solid
/// at low detail (mass construction) and hatched otherwise.
///
/// [`SvgOptions::side`] turns the camera of a model or elevation view (relative to the default
/// camera, or to the host's outside face in elevation); a section ignores it.
pub fn hosted_view_svg(
    input: &HostedInput<'_>,
    view: HostedView,
    options: &SvgOptions,
) -> Result<String, Error> {
    let HostedInput {
        host_def,
        host_ev,
        layer_step,
        hosted_def,
        hosted_ev,
        representation: hosted_model,
        x,
    } = *input;
    let (scale, side) = (options.scale, options.side);
    use opo_model::Lod;
    let lod = representation(hosted_def, hosted_model)?.lod;
    let table = opo_model::LodTable::default();
    let drawing = match view {
        HostedView::Model => None,
        _ => Some((opo_model::DrawingView::SectionElevation, &table)),
    };
    let parts = opo_recipe::host::hosted_model(
        host_def,
        host_ev,
        layer_step,
        hosted_def,
        hosted_ev,
        hosted_model,
        x,
        view == HostedView::Section && lod != Lod::Low,
        drawing,
    )
    .map_err(|e| Error::Recipe(e.to_string()))?;
    let def_of = |p: &opo_recipe::host::ModelPart| if p.from_host { host_def } else { hosted_def };
    let colour = |p: &opo_recipe::host::ModelPart| {
        p.material
            .as_ref()
            .and_then(|m| {
                def_of(p)
                    .materials
                    .iter()
                    .flatten()
                    .find(|(k, _)| *k == *m)
                    .and_then(|(_, mat)| mat.colour.clone())
            })
            .unwrap_or_else(|| "#bbbbbb".into())
    };
    let glass = |p: &opo_recipe::host::ModelPart| {
        p.material.as_ref().is_some_and(|m| {
            def_of(p).materials.iter().flatten().any(|(k, mat)| {
                k == m && matches!(mat.category, opo_model::MaterialCategory::Glass)
            })
        })
    };
    match view {
        HostedView::Model | HostedView::Elevation => {
            let list: Vec<_> = parts
                .iter()
                .enumerate()
                .map(|(n, p)| (p.solid.clone(), colour(p), glass(p), n))
                .collect();
            let (eye, right, up) = if view == HostedView::Model {
                let (elev, azim) = (24f64.to_radians(), (-58f64 + side.turn()).to_radians());
                (
                    [elev.cos() * azim.cos(), elev.cos() * azim.sin(), elev.sin()],
                    [-azim.sin(), azim.cos(), 0.0],
                    [
                        -elev.sin() * azim.cos(),
                        -elev.sin() * azim.sin(),
                        elev.cos(),
                    ],
                )
            } else {
                let host = opo_recipe::host::provides(host_def, host_ev)
                    .map_err(|e| Error::Recipe(e.to_string()))?;
                let back = host.get("exterior").and_then(|v| v.as_str()) == Some("back");
                if back != (side == Side::Back) {
                    ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0])
                } else {
                    ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0])
                }
            };
            let (tris, bounds) = triangles(&list, eye, right, up);
            let body = if tris.is_empty() {
                String::new()
            } else {
                raster_image(&tris, &bounds)
            };
            Ok(svg_document(bounds, &body, true))
        }
        HostedView::Section => {
            let h = -x;
            let turned: Vec<_> = parts
                .iter()
                .map(|p| (opo_recipe::host::for_x_section(&p.solid), p))
                .collect();
            let (mut defs, mut body, mut bounds) = (String::new(), String::new(), Bounds::new());
            // The lines beyond the cut are those of the host as one solid: its layers are a
            // hatch on the cut, not faces (decision 0028), so the jamb of an opening is one
            // plain face, with no line where two layers meet.
            let plain_parts;
            let plain: Vec<_> = if lod != Lod::Low {
                plain_parts = opo_recipe::host::hosted_model(
                    host_def,
                    host_ev,
                    layer_step,
                    hosted_def,
                    hosted_ev,
                    hosted_model,
                    x,
                    false,
                    drawing,
                )
                .map_err(|e| Error::Recipe(e.to_string()))?;
                plain_parts
                    .iter()
                    .map(|p| opo_recipe::host::for_x_section(&p.solid))
                    .collect()
            } else {
                Vec::new()
            };
            let refs: Vec<&opo_recipe::Solid> = if lod != Lod::Low {
                plain.iter().collect()
            } else {
                turned.iter().map(|(s, _)| s).collect()
            };
            let pp = pen(Some(LineClass::Projected), None);
            let mut path = String::new();
            for [a, b] in opo_recipe::derive::visible_edges_below(&refs, h) {
                bounds.add(a);
                bounds.add(b);
                write!(path, "M{} {}L{} {}", n(a[0]), n(-a[1]), n(b[0]), n(-b[1])).unwrap();
            }
            if !path.is_empty() {
                writeln!(body, "<path d=\"{path}\" {}/>", stroke(&pp, scale)).unwrap();
            }
            let p = pen(Some(LineClass::Cut), None);
            let mut clip = 9000usize;
            let poche = lod == Lod::Low;
            // At low detail the host's layers are one region with its core's material.
            let mut cuts: Vec<(opo_recipe::MultiPolygon<f64>, &opo_recipe::host::ModelPart)> =
                Vec::new();
            let mut host_cut = opo_recipe::MultiPolygon::<f64>(Vec::new());
            let mut core: Option<&opo_recipe::host::ModelPart> = None;
            for (s, part) in &turned {
                let shape = opo_recipe::derive::section(s, h);
                if shape.0.is_empty() {
                    continue;
                }
                if poche && part.from_host {
                    use opo_recipe::BooleanOps;
                    host_cut = host_cut.union(&shape);
                    if core.is_none() || material_look(host_def, part.material.as_deref()).1 {
                        core = Some(part);
                    }
                } else {
                    cuts.push((shape, part));
                }
            }
            if let Some(c) = core {
                cuts.insert(0, (host_cut, c));
            }
            for (shape, part) in &cuts {
                let shape = shape.clone();
                let (hatch, mass) = material_look(def_of(part), part.material.as_deref());
                region_fill(
                    &shape,
                    &mut body,
                    if poche && mass { POCHE } else { "#ffffff" },
                );
                region_svg(
                    &shape,
                    if poche { None } else { hatch.as_ref() },
                    &p,
                    scale,
                    &mut defs,
                    &mut body,
                    &mut clip,
                    &mut bounds,
                );
            }
            let mut all = String::new();
            if !defs.is_empty() {
                writeln!(all, "<defs>\n{defs}</defs>").unwrap();
            }
            all.push_str(&body);
            Ok(svg_document(bounds, &all, true))
        }
    }
}

/// The lines of an elevation, to compare what the object draws with what its 3D shows (an
/// audit, not a drawing).
#[derive(Debug, Clone, Default)]
pub struct ElevationLines {
    /// The visible edges of every solid of the 3D representation seen from the front, with the
    /// hidden ones removed, as segments in (x, z).
    pub model: Vec<[[f64; 2]; 2]>,
    /// What the elevation draws: the visible edges of the solids its derivation keeps (the
    /// level-of-detail table hides some categories) and the lines and outlines of its own
    /// items, without the symbols below.
    pub drawn: Vec<[[f64; 2]; 2]>,
    /// The items that are symbols (the swing of a door, opening lines, annotations): they have
    /// no part to match.
    pub symbols: Vec<[[f64; 2]; 2]>,
}

/// Turn a solid so that seen from the front (from -y, x to the right, z up) it is seen from
/// above, the view `visible_edges_below` takes.
fn front_as_top(s: &opo_recipe::Solid) -> opo_recipe::Solid {
    opo_recipe::Solid {
        points: s.points.iter().map(|p| [p[0], p[2], -p[1]]).collect(),
        faces: s.faces.clone(),
    }
}

/// The edges seen from the front, the solids in groups: the joints between groups are edges.
fn edges_of_groups(groups: &[Vec<opo_recipe::Solid>]) -> Vec<[[f64; 2]; 2]> {
    let turned: Vec<Vec<opo_recipe::Solid>> = groups
        .iter()
        .map(|g| g.iter().map(front_as_top).collect())
        .collect();
    let refs: Vec<Vec<&opo_recipe::Solid>> = turned.iter().map(|g| g.iter().collect()).collect();
    opo_recipe::derive::visible_edges_below_groups(&refs, 1.0e6)
}

fn shape_segments(shape: &Shape, out: &mut Vec<[[f64; 2]; 2]>) {
    match shape {
        Shape::Region { shape, .. } => {
            for poly in shape {
                for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
                    let pts: Vec<[f64; 2]> = ring.coords().map(|c| [c.x, c.y]).collect();
                    out.extend(pts.windows(2).map(|w| [w[0], w[1]]));
                }
            }
        }
        Shape::Curve { points, .. } => out.extend(points.windows(2).map(|w| [w[0], w[1]])),
        _ => {}
    }
}

/// The lines of the elevation `elevation_id` of an object and of its 3D `model_id`, both seen
/// from the front (see [`ElevationLines`]). An elevation that is derived from the 3D draws the
/// edges of the solids the level-of-detail table keeps for it; its own items add to them.
pub fn elevation_lines(
    def: &TypeDefinition,
    ev: &Evaluation,
    model_id: &str,
    elevation_id: &str,
) -> Result<ElevationLines, Error> {
    let rec = |e: opo_recipe::Error| Error::Recipe(e.to_string());
    let model_rep = representation(def, model_id)?;
    let model_items: Vec<&opo_model::RepresentationItem> = items_of(model_rep)
        .filter(|item| item.role.as_deref() != Some("void"))
        .collect();
    let groups = opo_recipe::derive::groups_of_items(def, ev, &model_items).map_err(rec)?;
    let mut out = ElevationLines {
        model: edges_of_groups(&groups),
        ..ElevationLines::default()
    };
    let rep = representation(def, elevation_id)?;
    if let Some(d) = &rep.derive {
        let table = opo_model::LodTable::default();
        // An elevation for every level names its source as `model.{lod}`.
        let mut d = d.clone();
        d.from = d
            .from
            .replace("{lod}", model_id.strip_prefix("model.").unwrap_or(model_id));
        let groups = opo_recipe::derive::source_groups(
            def,
            ev,
            &d,
            Some(opo_model::DrawingView::SectionElevation),
            &table,
        )
        .map_err(rec)?;
        out.drawn = edges_of_groups(&groups);
    }
    for item in items_of(rep) {
        let symbol = item.role.is_some() || item.class == Some(opo_model::LineClass::Annotation);
        for g in ev.items(&item.geometry).map_err(rec)? {
            shape_segments(
                &g.shape,
                if symbol {
                    &mut out.symbols
                } else {
                    &mut out.drawn
                },
            );
        }
    }
    Ok(out)
}

/// What the section of an object cuts, against what its 3D cuts at the same plane (an audit,
/// not a drawing), in square metres.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SectionCut {
    /// The area of the cut of every solid of the 3D representation.
    pub model_m2: f64,
    /// The area of the cut of the solids the derived section keeps (the level-of-detail table
    /// hides or draws as a symbol some categories in sections).
    pub drawn_m2: f64,
    /// The area the 3D cuts that the section does not.
    pub missing_m2: f64,
    /// The area the section cuts that the 3D does not.
    pub extra_m2: f64,
}

/// Cut the 3D `model_id` and the solids the derived section `section_id` keeps at one plane
/// (`axis` `x`: across x; `y`: across y) at `fraction` of the way across the 3D's box (0.5 is
/// the middle) and compare the two cuts.
pub fn section_cut(
    def: &TypeDefinition,
    ev: &Evaluation,
    model_id: &str,
    section_id: &str,
    axis: char,
    fraction: f64,
) -> Result<SectionCut, Error> {
    use opo_recipe::{Area, BooleanOps};
    let rec = |e: opo_recipe::Error| Error::Recipe(e.to_string());
    let turn = |s: &opo_recipe::Solid| -> opo_recipe::Solid {
        if axis == 'x' {
            opo_recipe::host::for_x_section(s)
        } else {
            front_as_top(s)
        }
    };
    let model_rep = representation(def, model_id)?;
    let mut solids = Vec::new();
    for item in items_of(model_rep) {
        if item.role.as_deref() == Some("void") {
            continue;
        }
        for g in ev.items(&item.geometry).map_err(rec)? {
            if let Some(s) = g.solid() {
                solids.push(s.clone());
            }
        }
    }
    let k = usize::from(axis != 'x');
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in solids.iter().flat_map(|s| &s.points) {
        lo = lo.min(p[k]);
        hi = hi.max(p[k]);
    }
    let at = lo + (hi - lo) * fraction;
    let cut_of = |solids: &[opo_recipe::Solid]| {
        let mut all = opo_recipe::MultiPolygon::<f64>(Vec::new());
        for s in solids {
            all = all.union(&opo_recipe::derive::section(&turn(s), -at));
        }
        all
    };
    let rep = representation(def, section_id)?;
    let Some(d) = &rep.derive else {
        return Ok(SectionCut::default());
    };
    let mut d = d.clone();
    d.from = d
        .from
        .replace("{lod}", model_id.strip_prefix("model.").unwrap_or(model_id));
    let table = opo_model::LodTable::default();
    let kept: Vec<opo_recipe::Solid> = opo_recipe::derive::source_solids(
        def,
        ev,
        &d,
        Some(opo_model::DrawingView::SectionElevation),
        &table,
    )
    .map_err(rec)?
    .into_iter()
    .map(|(s, _)| s)
    .collect();
    let (full, drawn) = (cut_of(&solids), cut_of(&kept));
    Ok(SectionCut {
        model_m2: full.unsigned_area(),
        drawn_m2: drawn.unsigned_area(),
        missing_m2: full.difference(&drawn).unsigned_area(),
        extra_m2: drawn.difference(&full).unsigned_area(),
    })
}

/// What the plan of an object cuts, against what its 3D cuts at the plan's cut height (an
/// audit, not a drawing), in square metres.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlanCut {
    /// The cut height used (m).
    pub height: f64,
    /// Whether the plan is derived from the 3D (its cut parts are solids); else it is drawn
    /// and only its `cut` areas count.
    pub derived: bool,
    /// The area of the cut of every solid of the 3D representation.
    pub model_m2: f64,
    /// The area the plan cuts: the solids the level-of-detail table keeps for plans, cut, and
    /// the areas of the plan's own items of line class `cut` (symbols apart).
    pub drawn_m2: f64,
    /// The area the 3D cuts that the plan does not.
    pub missing_m2: f64,
    /// The area the plan cuts that the 3D does not.
    pub extra_m2: f64,
}

/// Cut the 3D `model_id` at the cut height of the plan `plan_id` and compare it with what the
/// plan draws as cut.
pub fn plan_cut_compare(
    def: &TypeDefinition,
    ev: &Evaluation,
    model_id: &str,
    plan_id: &str,
) -> Result<PlanCut, Error> {
    use opo_recipe::{Area, BooleanOps};
    let rec = |e: opo_recipe::Error| Error::Recipe(e.to_string());
    let model_rep = representation(def, model_id)?;
    let mut solids = Vec::new();
    for item in items_of(model_rep) {
        if item.role.as_deref() == Some("void") {
            continue;
        }
        for g in ev.items(&item.geometry).map_err(rec)? {
            if let Some(s) = g.solid() {
                solids.push(s.clone());
            }
        }
    }
    let rep = representation(def, plan_id)?;
    let height = match &rep.derive {
        Some(d) => opo_recipe::derive::plan_cut_height(ev, d),
        None => opo_recipe::derive::cut_height(ev),
    };
    let cut_of = |solids: &[opo_recipe::Solid]| {
        let mut all = opo_recipe::MultiPolygon::<f64>(Vec::new());
        for s in solids {
            all = all.union(&opo_recipe::derive::section(s, height));
        }
        all
    };
    let mut drawn = opo_recipe::MultiPolygon::<f64>(Vec::new());
    if let Some(d) = &rep.derive {
        let mut d = d.clone();
        d.from = d
            .from
            .replace("{lod}", model_id.strip_prefix("model.").unwrap_or(model_id));
        let table = opo_model::LodTable::default();
        let kept: Vec<opo_recipe::Solid> = opo_recipe::derive::source_solids(
            def,
            ev,
            &d,
            Some(opo_model::DrawingView::Plan),
            &table,
        )
        .map_err(rec)?
        .into_iter()
        .map(|(s, _)| s)
        .collect();
        drawn = cut_of(&kept);
    }
    for item in items_of(rep) {
        if item.class != Some(opo_model::LineClass::Cut) || item.role.is_some() {
            continue;
        }
        for g in ev.items(&item.geometry).map_err(rec)? {
            if let Shape::Region { shape, .. } = &g.shape {
                drawn = drawn.union(shape);
            }
        }
    }
    let full = cut_of(&solids);
    Ok(PlanCut {
        height,
        derived: rep.derive.is_some(),
        model_m2: full.unsigned_area(),
        drawn_m2: drawn.unsigned_area(),
        missing_m2: full.difference(&drawn).unsigned_area(),
        extra_m2: drawn.difference(&full).unsigned_area(),
    })
}

/// Opacity of glass in the 3D views.
const GLASS_ALPHA: f64 = 0.35;

/// True if a geometry's material (the item's, or the one a nested object gave it) is glass.
fn solid_is_glass(
    def: &TypeDefinition,
    item: &RepresentationItem,
    ev: &Evaluation,
    g: &Geometry,
) -> bool {
    let key = match item.material.as_deref() {
        Some(m) => material_key(m, item, ev, g),
        None => match &g.material {
            Some(Value::String(s)) => Some(s.clone()),
            _ => None,
        },
    };
    key.and_then(|m| {
        def.materials
            .iter()
            .flatten()
            .find(|(k, _)| **k == m)
            .map(|(_, mat)| mat.category == opo_model::MaterialCategory::Glass)
    })
    .unwrap_or(false)
}

/// One visible triangle of the 3D view.
struct Tri {
    screen: [[f64; 2]; 3],
    /// Distance towards the eye at each corner: larger is nearer.
    depth: [f64; 3],
    rgb: [u8; 3],
    solid: u32,
    /// The group of solids that are one cast piece: no outline where two of them meet flush.
    group: u32,
    /// 1 for opaque parts; less for glass, drawn over the opaque parts.
    alpha: f64,
}

/// Pixels on the longer side of the 3D image, before 2× supersampling.
const IMAGE_PIXELS: usize = 1600;

/// Draw the triangles with a depth buffer, so every part hides what is behind it, outline each
/// part, and return an SVG `<image>` over the drawing's bounds.
fn raster_image(tris: &[Tri], b: &Bounds) -> String {
    let ss = 2usize;
    let (w_m, h_m) = (b.max[0] - b.min[0], b.max[1] - b.min[1]);
    let scale = (IMAGE_PIXELS * ss) as f64 / w_m.max(h_m).max(1e-9);
    let (w, h) = (
        ((w_m * scale).ceil() as usize).max(1),
        ((h_m * scale).ceil() as usize).max(1),
    );
    let mut depth = vec![f64::NEG_INFINITY; w * h];
    let mut id = vec![0u32; w * h];
    let mut grp = vec![0u32; w * h];
    // Colour and coverage per pixel, so glass can be blended over what is behind it.
    let mut col = vec![[0f64; 3]; w * h];
    let mut cover = vec![0f64; w * h];
    let mut glass_id = vec![0u32; w * h];
    let to_px = |t: &Tri| {
        t.screen
            .map(|q| [(q[0] - b.min[0]) * scale, (b.max[1] - q[1]) * scale])
    };
    // Visit the pixels a triangle covers, with the depth there.
    let cover_tri = |t: &Tri, f: &mut dyn FnMut(usize, f64)| {
        let p = to_px(t);
        let area =
            (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area.abs() < 1e-12 {
            return;
        }
        let x0 = p
            .iter()
            .map(|q| q[0])
            .fold(f64::INFINITY, f64::min)
            .floor()
            .max(0.0) as usize;
        let x1 = (p
            .iter()
            .map(|q| q[0])
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil() as usize)
            .min(w);
        let y0 = p
            .iter()
            .map(|q| q[1])
            .fold(f64::INFINITY, f64::min)
            .floor()
            .max(0.0) as usize;
        let y1 = (p
            .iter()
            .map(|q| q[1])
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil() as usize)
            .min(h);
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let e = |i: usize, j: usize| {
                    ((p[j][0] - p[i][0]) * (py - p[i][1]) - (p[j][1] - p[i][1]) * (px - p[i][0]))
                        / area
                };
                let (l0, l1, l2) = (e(1, 2), e(2, 0), e(0, 1));
                if l0 < -1e-9 || l1 < -1e-9 || l2 < -1e-9 {
                    continue;
                }
                f(
                    y * w + x,
                    l0 * t.depth[0] + l1 * t.depth[1] + l2 * t.depth[2],
                );
            }
        }
    };
    // Opaque parts first, with the depth buffer.
    for t in tris.iter().filter(|t| t.alpha >= 1.0) {
        let c = t.rgb.map(f64::from);
        cover_tri(t, &mut |k, z| {
            // Ties go to the part drawn first, so touching faces don't flicker.
            if z > depth[k] + 1e-7 {
                depth[k] = z;
                id[k] = t.solid;
                grp[k] = t.group;
                col[k] = c;
                cover[k] = 1.0;
            }
        });
    }
    // Then glass, far to near, blended over whatever is behind it.
    let mut glass: Vec<&Tri> = tris.iter().filter(|t| t.alpha < 1.0).collect();
    glass.sort_by(|p, q| {
        let d = |t: &Tri| t.depth.iter().sum::<f64>();
        d(p).total_cmp(&d(q))
    });
    for t in glass {
        let c = t.rgb.map(f64::from);
        let a = t.alpha;
        cover_tri(t, &mut |k, z| {
            if z > depth[k] + 1e-7 {
                for i in 0..3 {
                    col[k][i] = if cover[k] > 0.0 {
                        (a * c[i] + (1.0 - a) * cover[k] * col[k][i]) / (a + (1.0 - a) * cover[k])
                    } else {
                        c[i]
                    };
                }
                cover[k] = a + (1.0 - a) * cover[k];
                glass_id[k] = t.solid;
            }
        });
    }
    // Outline where one part meets another or the background.
    // Two solids of one cast piece meeting flush (their faces in one plane) have no outline; one
    // that steps back from the other (a wall from its footing) does.
    const FLUSH: f64 = 2e-3;
    let differs = |k: usize, n: usize| {
        if glass_id[n] != glass_id[k] {
            return true;
        }
        if id[n] == id[k] {
            return false;
        }
        !(grp[k] != 0 && grp[k] == grp[n] && (depth[k] - depth[n]).abs() < FLUSH)
    };
    let edge = |k: usize, x: usize| {
        (x + 1 < w && differs(k, k + 1)) || (k + w < w * h && differs(k, k + w))
    };
    let (ow, oh) = (w.div_ceil(ss), h.div_ceil(ss));
    let mut out = vec![0u8; ow * oh * 4];
    for oy in 0..oh {
        for ox in 0..ow {
            let (mut acc, mut alpha) = ([0f64; 3], 0f64);
            for dy in 0..ss {
                for dx in 0..ss {
                    let (x, y) = (ox * ss + dx, oy * ss + dy);
                    if x >= w || y >= h {
                        continue;
                    }
                    let k = y * w + x;
                    let (c, a) = if edge(k, x) {
                        ([40.0, 40.0, 40.0], 1.0)
                    } else {
                        (col[k], cover[k])
                    };
                    for i in 0..3 {
                        acc[i] += c[i] * a;
                    }
                    alpha += a;
                }
            }
            let o = (oy * ow + ox) * 4;
            if alpha > 0.0 {
                for i in 0..3 {
                    out[o + i] = (acc[i] / alpha).round() as u8;
                }
                out[o + 3] = (255.0 * alpha / (ss * ss) as f64).round() as u8;
            }
        }
    }
    let mut png_bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_bytes, ow as u32, oh as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        if let Ok(mut wr) = enc.write_header() {
            let _ = wr.write_image_data(&out);
        }
    }
    format!(
        "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" href=\"data:image/png;base64,{}\"/>\n",
        n(b.min[0]),
        n(-b.max[1]),
        n(ow as f64 * ss as f64 / scale),
        n(oh as f64 * ss as f64 / scale),
        base64(&png_bytes)
    )
}

/// Standard base64 (RFC 4648) with padding.
fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let v = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                s.push(A[(v >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    /// A small closed outline is dashed in whole periods, so its first dash and its last do not
    /// run together (opo-rs#512).
    #[test]
    fn a_small_circle_is_a_whole_number_of_dash_periods() {
        let ring: Vec<[f64; 2]> = (0..=64)
            .map(|i| {
                let a = i as f64 / 64.0 * std::f64::consts::TAU;
                [0.1 * a.cos(), 0.1 * a.sin()]
            })
            .collect();
        let pen = Pen {
            width: 0.18,
            dash: &[3.0, 1.5],
            colour: "#000",
        };
        let mut svg = String::new();
        dashed_polyline(&ring, &pen, 50.0, &mut svg);
        let da = svg.split("stroke-dasharray=\"").nth(1).unwrap();
        let da: Vec<f64> = da
            .split('"')
            .next()
            .unwrap()
            .split(' ')
            .map(|v| v.parse().unwrap())
            .collect();
        let len = 2.0 * std::f64::consts::PI * 0.1;
        let reps = len / (da[0] + da[1]);
        assert!((reps - reps.round()).abs() < 0.02, "{reps} periods");
    }

    #[test]
    fn clip_numbers_are_moved_in_ids_and_references_only() {
        let svg = r##"<clipPath id="c1"><path d="M0 0 L1 1"/></clipPath><g clip-path="url(#c1)" fill="#c1c1c1"/>"##;
        let out = super::renumber_clips(svg, 100);
        assert!(out.contains(r#"id="c101""#));
        assert!(out.contains("url(#c101)"));
        assert!(out.contains(r##"fill="#c1c1c1""##) || out.contains("fill=\"#c1c1c1\""));
    }

    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(n(1.0), "1");
        assert_eq!(n(0.1234567), "0.123457");
        assert_eq!(n(-0.0000001), "0");
        assert_eq!(n(-2.5), "-2.5");
    }

    #[test]
    fn dash_arrays_alternate() {
        assert_eq!(dash_array(&[0.006, -0.0012]), vec![0.006, 0.0012]);
        assert_eq!(dash_array(&[0.0, -0.0027]), vec![0.0, 0.0027]);
        assert_eq!(dash_array(&[-0.1, 0.2]), vec![0.0, 0.1, 0.2, 0.0]);
        assert_eq!(dash_array(&[0.1, 0.2]), vec![0.1, 0.0, 0.2, 0.0]);
    }

    #[test]
    fn pens_follow_line_classes() {
        assert!(
            pen(Some(LineClass::Cut), None).width > pen(Some(LineClass::Projected), None).width
        );
        assert!(!pen(Some(LineClass::Hidden), None).dash.is_empty());
        assert_eq!(pen(None, Some("clearance")).colour, "#777777");
        assert!((pen(Some(LineClass::Cut), Some("outline")).width - 0.63).abs() < 1e-12);
    }

    #[test]
    fn nearer_parts_hide_farther_ones_whatever_the_order() {
        let tri = |depth: f64, rgb: [u8; 3], solid: u32| Tri {
            screen: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            depth: [depth; 3],
            rgb,
            solid,
            group: solid,
            alpha: 1.0,
        };
        let mut b = Bounds::new();
        b.add([0.0, 0.0]);
        b.add([1.0, 1.0]);
        // The near red triangle comes first; the far blue one must not cover it.
        let svg = raster_image(&[tri(1.0, [255, 0, 0], 1), tri(-1.0, [0, 0, 255], 2)], &b);
        let (buf, w, h) = decode(&svg);
        let k = ((h * 3 / 4) * w + w / 4) * 4;
        assert_eq!(&buf[k..k + 4], &[255, 0, 0, 255], "red in front");
        let corner = ((h / 8) * w + w * 7 / 8) * 4;
        assert_eq!(buf[corner + 3], 0, "empty outside the triangle");
    }

    /// Two solids of one cast piece have no outline where their faces lie in one plane, and have
    /// one where one steps back from the other (a wall from its footing).
    #[test]
    fn cast_pieces_have_an_outline_only_where_one_steps_back() {
        let tri = |screen: [[f64; 2]; 3], depth: f64, solid: u32| Tri {
            screen,
            depth: [depth; 3],
            rgb: [255, 0, 0],
            solid,
            group: 7,
            alpha: 1.0,
        };
        let mut b = Bounds::new();
        b.add([0.0, 0.0]);
        b.add([1.0, 1.0]);
        let seam = |back: f64| {
            let svg = raster_image(
                &[
                    tri([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], 1.0, 1),
                    tri([[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], 1.0 - back, 2),
                ],
                &b,
            );
            let (buf, w, h) = decode(&svg);
            // Along the diagonal where the two meet: the darkest pixel.
            (0..w.min(h) / 2)
                .map(|i| buf[((h / 4 + i) * w + (w * 3 / 4 - i)) * 4])
                .min()
                .unwrap()
        };
        assert_eq!(seam(0.0), 255, "flush: no outline");
        assert!(seam(0.1) < 100, "stepped back: outline");
    }

    #[test]
    fn glass_lets_what_is_behind_show_through() {
        let tri = |depth: f64, rgb: [u8; 3], solid: u32, alpha: f64| Tri {
            screen: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            depth: [depth; 3],
            rgb,
            solid,
            group: solid,
            alpha,
        };
        let mut b = Bounds::new();
        b.add([0.0, 0.0]);
        b.add([1.0, 1.0]);
        let svg = raster_image(
            &[
                tri(1.0, [255, 0, 0], 1, GLASS_ALPHA),
                tri(-1.0, [0, 0, 255], 2, 1.0),
            ],
            &b,
        );
        let (buf, w, h) = decode(&svg);
        let k = ((h * 3 / 4) * w + w / 4) * 4;
        let px = &buf[k..k + 4];
        assert!(px[0] > 40 && px[0] < 140, "some red from the glass: {px:?}");
        assert!(px[2] > 120, "the blue behind shows through: {px:?}");
        assert_eq!(px[3], 255);
    }

    fn decode(svg: &str) -> (Vec<u8>, usize, usize) {
        let data = svg
            .split("base64,")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let bytes = unbase64(data);
        let dec = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut r = dec.read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size()];
        let info = r.next_frame(&mut buf).unwrap();
        (buf, info.width as usize, info.height as usize)
    }

    fn unbase64(s: &str) -> Vec<u8> {
        const A: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let v: Vec<u32> = s
            .bytes()
            .filter(|c| *c != b'=')
            .map(|c| A.find(c as char).unwrap() as u32)
            .collect();
        let mut out = Vec::new();
        for c in v.chunks(4) {
            let n = c
                .iter()
                .enumerate()
                .fold(0u32, |a, (i, x)| a | x << (18 - 6 * i));
            for i in 0..c.len() - 1 {
                out.push((n >> (16 - 8 * i)) as u8);
            }
        }
        out
    }

    #[test]
    fn base64_matches_rfc_4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn colours_parse() {
        assert_eq!(hex("#ff0080"), [255.0, 0.0, 128.0]);
        assert_eq!(hex("red"), [187.0; 3]);
    }
}

#[cfg(test)]
mod arc_path_tests {
    use super::ring_path;

    /// Points on a straight line, give or take rounding, are not an arc of enormous radius: the
    /// outline of a body made of touching pieces stays lines.
    #[test]
    fn points_on_a_straight_line_are_not_written_as_an_arc() {
        let pts: Vec<[f64; 2]> = (0..=8)
            .map(|k| {
                let x = k as f64 * 0.3;
                [x, -0.6 * x + if k % 2 == 0 { 1e-9 } else { -1e-9 }]
            })
            .chain([[2.4, 3.0], [0.0, 3.0]])
            .collect();
        let d = ring_path(pts.iter().copied(), 1.0);
        assert!(!d.contains('A'), "{d}");
    }

    /// A ring made of a quarter circle of radius 2.5 about (1, 1), sampled finely, and a chord
    /// back, is written as one arc and one line: same radius, same start and end.
    #[test]
    fn a_polyline_on_a_circle_is_written_as_an_arc() {
        let r = 2.5;
        let pts: Vec<[f64; 2]> = (0..=90)
            .map(|k| {
                let a = (k as f64).to_radians();
                [1.0 + r * a.cos(), 1.0 + r * a.sin()]
            })
            .collect();
        let d = ring_path(pts.iter().copied(), 1.0);
        assert!(d.contains("A2.5 2.5 0 0 1 1 3.5"), "{d}");
        assert!(!d.contains("L3.2"), "{d}");
        assert!(d.starts_with("M3.5 1 "), "{d}");
        assert_eq!(d.matches('L').count(), 0, "{d}");
    }

    /// A coarse polygon whose corners happen to lie on a circle (a hexagon) stays lines.
    #[test]
    fn a_hexagon_stays_lines() {
        let pts: Vec<[f64; 2]> = (0..6)
            .map(|k| {
                let a = (k as f64 * 60.0).to_radians();
                [a.cos(), a.sin()]
            })
            .collect();
        let d = ring_path(pts.into_iter(), 1.0);
        assert!(!d.contains('A'), "{d}");
    }

    /// A full circle is several arcs, none of them over 170 degrees.
    #[test]
    fn a_full_circle_is_several_arcs() {
        let pts: Vec<[f64; 2]> = (0..360)
            .map(|k| {
                let a = (k as f64).to_radians();
                [3.0 * a.cos(), 3.0 * a.sin()]
            })
            .collect();
        let d = ring_path(pts.into_iter(), 1.0);
        assert!(d.matches('A').count() >= 3, "{d}");
        assert!(
            !d.contains(" 0 1 0 ") && !d.contains(" 0 1 1 "),
            "no large arc: {d}"
        );
    }
}
