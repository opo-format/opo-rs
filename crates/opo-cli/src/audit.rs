//! `opo audit`: build every object of a built library at each of its choices and levels of
//! detail, and look for solids that overlap (two parts, or a part and the wall it stands in).
//! Parts that float free of the rest, parts with no volume and hardware and posts set into their host are
//! reported as warnings.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use opo_engine::{Body, Library, Part, Placement, build_scene};
use opo_model::Lod;
use opo_recipe::convex::{self, Convex};
use serde_json::{Map, Value, json};

type Bounds = ([f64; 3], [f64; 3]);

/// Overlaps smaller than this (m³) are rounding.
pub(crate) const OVERLAP: f64 = 1e-7;
/// A post of a guard may be set this far (m³) into a step, and any two parts may share this
/// much (5 cm³) where they join.
const SET_IN: f64 = 2e-5;
const JOINT: f64 = 5e-6;
/// Parts closer than this (m) touch.
const TOUCH: f64 = 1e-6;

pub(crate) fn points(b: &Body, out: &mut Vec<[f64; 3]>) -> bool {
    match b {
        Body::Extrusion {
            outer, direction, ..
        } => {
            for c in &outer.faceted(24).0 {
                for p in &c.points {
                    out.push(*p);
                    out.push([
                        p[0] + direction[0],
                        p[1] + direction[1],
                        p[2] + direction[2],
                    ]);
                }
            }
            true
        }
        Body::Loft { sections } => {
            sections.iter().for_each(|s| out.extend(s.iter().copied()));
            true
        }
        Body::Polyhedron { faces } => {
            faces.iter().for_each(|f| out.extend(f.iter().copied()));
            true
        }
        Body::FlatSolid { faces } => {
            faces
                .iter()
                .for_each(|f| out.extend(f.outer.iter().copied()));
            true
        }
        Body::SpiralStep { .. } => match spiral_step_pieces(b, 5.0, 0.0) {
            Some(p) => {
                for c in &p {
                    out.extend(c.bounds());
                }
                true
            }
            None => false,
        },
        Body::Union { of } => of.iter().all(|x| points(x, out)),
        Body::Difference { from, .. } => points(from, out),
        Body::Revolution { .. } => match revolution_pieces(b) {
            Some(p) => {
                for c in &p {
                    out.extend(c.bounds());
                }
                true
            }
            None => false,
        },
        _ => false,
    }
}

/// The box around a body; `None` for a body with no known extent (a revolution).
pub(crate) fn bounds(b: &Body) -> Option<Bounds> {
    let mut v = Vec::new();
    // A difference is the box round what is left: a member cut by planes (a mitred rail) is
    // shorter than the body it is cut from.
    if matches!(b, Body::Difference { .. })
        && let Some(left) = pieces(b)
        && !left.is_empty()
    {
        for c in &left {
            v.extend(c.bounds());
        }
    } else if !points(b, &mut v) || v.is_empty() {
        return None;
    }
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for p in v {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    Some((lo, hi))
}

/// How far apart two boxes are (negative: they overlap).
fn gap(a: &Bounds, b: &Bounds) -> f64 {
    (0..3).fold(f64::MIN, |g, i| g.max(a.0[i] - b.1[i]).max(b.0[i] - a.1[i]))
}

/// The convex pieces of a solid (a difference is cut piece by piece; a curved edge is cut
/// into chords), or `None` for a body that cannot be cut up.
pub(crate) fn pieces(b: &Body) -> Option<Vec<Convex>> {
    match b {
        Body::Difference { from, minus } => {
            let mut left = pieces(from)?;
            for m in minus {
                for c in pieces(m)? {
                    left = left.iter().flat_map(|p| p.minus(&c)).collect();
                }
            }
            Some(left)
        }
        // The parts of a union that overlap are counted once: each is cut by those before it.
        Body::Union { of } => {
            let mut all: Vec<Convex> = Vec::new();
            for x in of {
                let mut fresh = pieces(x)?;
                for old in &all {
                    fresh = fresh.iter().flat_map(|p| p.minus(old)).collect();
                }
                all.extend(fresh);
            }
            Some(all)
        }
        // A surface has no volume.
        Body::Face { .. } => Some(Vec::new()),
        // Tight turns need finer steps than wide ones to stay within the volume check.
        Body::Revolution { .. } => [5.0, 2.0, 1.0]
            .iter()
            .find_map(|d| revolution_pieces_by(b, *d).and_then(|p| checked(b, p))),
        Body::Loft { sections } => [1, 4, 16, 64]
            .iter()
            .find_map(|k| loft_pieces(sections, *k).and_then(|p| checked(b, p))),
        // A spiral step (proposal 0063) as the hulls of its slices of at most 5, 2 or 1 degree.
        Body::SpiralStep { .. } => [1.0, 2.0, 5.0]
            .iter()
            .find_map(|d| spiral_step_pieces(b, *d, 0.0).and_then(|p| checked(b, p))),
        // A roof or slab of flat faces (proposal 0064's falls_solid) is exact: a convex piece
        // between each top triangle and each bottom triangle above it.
        Body::FlatSolid { faces } => convex::from_flat_solid(faces),
        _ => convex::from_body(b).or_else(|| convex::from_body(&b.faceted(32))),
    }
}

/// The pieces of a curved body if their volume is within 3 % of the body's own: a measure
/// that does not add up is not used (the pair is then reported as unmeasured).
fn checked(b: &Body, p: Vec<Convex>) -> Option<Vec<Convex>> {
    let v: f64 = p.iter().map(Convex::volume).sum();
    let exact = b.volume();
    ((v - exact).abs() <= 0.03 * exact.abs().max(1e-9)).then_some(p)
}

/// A revolved or screwed profile as small convex pieces: each triangle of the profile
/// carried through a step of at most 5°, as the hull of its two positions (the surface is
/// within a few mm³ of the true one for bodies the size of a stair). A hollow profile (a duct)
/// is each step less the same step of its holes. The pieces are for drawing sections and for
/// finding overlaps only: a reported volume, a quantity or the IFC never comes from them
/// (proposal 0029).
pub(crate) fn revolution_pieces(b: &Body) -> Option<Vec<Convex>> {
    revolution_pieces_by(b, 5.0)
}

/// As [`revolution_pieces`], with steps of at most `step` degrees.
fn revolution_pieces_by(b: &Body, step: f64) -> Option<Vec<Convex>> {
    let Body::Revolution {
        outer,
        holes,
        center,
        axis,
        angle,
        rise,
    } = b
    else {
        return None;
    };
    let triangles = |l: &opo_recipe::exact::Loop| {
        let pts: Vec<[f64; 3]> = l
            .faceted(24)
            .0
            .iter()
            .flat_map(|c| c.points.iter().copied())
            .collect();
        convex::flat_triangles(&pts)
    };
    let tris = triangles(outer)?;
    // A hollow profile (a duct): each step of the outer solid less the same step of each hole.
    let hole_tris: Vec<_> = holes.iter().map(triangles).collect::<Option<_>>()?;
    let steps = ((angle.abs() / step).ceil() as usize).max(2);
    let a = {
        let l = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        [axis[0] / l, axis[1] / l, axis[2] / l]
    };
    let at = |p: [f64; 3], f: f64| {
        let th = angle.to_radians() * f;
        let d = [p[0] - center[0], p[1] - center[1], p[2] - center[2]];
        let k = [
            a[1] * d[2] - a[2] * d[1],
            a[2] * d[0] - a[0] * d[2],
            a[0] * d[1] - a[1] * d[0],
        ];
        let dot = a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        let (s, c) = th.sin_cos();
        [
            center[0] + d[0] * c + k[0] * s + a[0] * dot * (1.0 - c) + a[0] * rise * f,
            center[1] + d[1] * c + k[1] * s + a[1] * dot * (1.0 - c) + a[1] * rise * f,
            center[2] + d[2] * c + k[2] * s + a[2] * dot * (1.0 - c) + a[2] * rise * f,
        ]
    };
    let mut out = Vec::new();
    for i in 0..steps {
        let (f0, f1) = (i as f64 / steps as f64, (i + 1) as f64 / steps as f64);
        let step_hull = |t: &[[f64; 3]; 3]| {
            let six: Vec<[f64; 3]> = t
                .iter()
                .map(|p| at(*p, f0))
                .chain(t.iter().map(|p| at(*p, f1)))
                .collect();
            Convex::hull(&six)
        };
        let cutters: Vec<Convex> = hole_tris.iter().flatten().filter_map(step_hull).collect();
        for h in tris.iter().filter_map(step_hull) {
            let mut left = vec![h];
            for c in &cutters {
                left = left.iter().flat_map(|p| p.minus(c)).collect();
            }
            out.extend(left);
        }
    }
    Some(out)
}

/// A spiral step (proposal 0063) as small convex pieces: the hull of the eight corners of each
/// slice of at most `step` degrees.
///
/// With `ratio` above 1 each slice is also cut into rings whose outer radius is `ratio` times
/// the inner one: near the column the underside is steep and its slope changes quickly with
/// the radius, so a drawing needs small cells there to show it as one smooth surface.
pub(crate) fn spiral_step_pieces(b: &Body, step: f64, ratio: f64) -> Option<Vec<Convex>> {
    let Body::SpiralStep {
        inner,
        outer,
        angle,
        top,
        bottom,
        ..
    } = b
    else {
        return None;
    };
    let n = ((angle.abs() / step).ceil() as usize).max(1);
    let mut radii = vec![*inner];
    while ratio > 1.0 && *radii.last()? * ratio < *outer - 1e-9 {
        radii.push(*radii.last()? * ratio);
    }
    radii.push(*outer);
    let corners = |f: f64, r0: f64, r1: f64| {
        let zb = bottom[0] + (bottom[1] - bottom[0]) * f;
        [(r0, *top), (r1, *top), (r0, zb), (r1, zb)]
            .map(|(r, z)| opo_recipe::exact::spiral_step_point(b, r, f, z))
    };
    let mut out = Vec::new();
    for i in 0..n {
        for r in radii.windows(2) {
            let (a, c) = (
                corners(i as f64 / n as f64, r[0], r[1]),
                corners((i + 1) as f64 / n as f64, r[0], r[1]),
            );
            let pts: Option<Vec<[f64; 3]>> = a.into_iter().chain(c).collect();
            out.push(Convex::hull(&pts?)?);
        }
    }
    Some(out)
}

/// A loft as the hulls of each triangle of its first section with the same triangle in the
/// next section.
fn loft_pieces(sections: &[Vec<[f64; 3]>], slices: usize) -> Option<Vec<Convex>> {
    let first = sections.first()?;
    let tris = convex::flat_triangles(first)?;
    let index = |p: &[f64; 3]| {
        first
            .iter()
            .position(|q| (0..3).all(|k| (q[k] - p[k]).abs() < 1e-9))
    };
    let tri_ix: Vec<[usize; 3]> = tris
        .iter()
        .map(|t| Some([index(&t[0])?, index(&t[1])?, index(&t[2])?]))
        .collect::<Option<_>>()?;
    let mut out = Vec::new();
    for w in sections.windows(2) {
        // The ruled surfaces are straight between the sections: cut the loft into slices
        // (sections in between), each the hull of its two ends.
        let at = |i: usize, f: f64| -> [f64; 3] {
            let (a, b) = (w[0][i], w[1][i]);
            [
                a[0] + (b[0] - a[0]) * f,
                a[1] + (b[1] - a[1]) * f,
                a[2] + (b[2] - a[2]) * f,
            ]
        };
        for k in 0..slices {
            let (f0, f1) = (k as f64 / slices as f64, (k + 1) as f64 / slices as f64);
            for t in &tri_ix {
                let six: Vec<[f64; 3]> = t
                    .iter()
                    .map(|&i| at(i, f0))
                    .chain(t.iter().map(|&i| at(i, f1)))
                    .collect();
                if let Some(h) = Convex::hull(&six) {
                    out.push(h);
                }
            }
        }
    }
    Some(out)
}

/// Whether a body is made of revolutions or lofts, which are measured by pieces that follow
/// the surface to within 3 % of the body's volume.
fn is_curved(b: &Body) -> bool {
    match b {
        Body::Revolution { .. } | Body::Loft { .. } => true,
        Body::Union { of } => of.iter().any(is_curved),
        Body::Difference { from, minus } => is_curved(from) || minus.iter().any(is_curved),
        _ => false,
    }
}

/// How far a measure of the volume two solids share can be out: 0 for straight-edged solids,
/// else 3 % of the smaller solid (the pieces of a curved solid follow it to within 3 % of its
/// volume). A share inside it is reported as a warning, not an error.
fn error_margin(a: &Body, b: &Body) -> f64 {
    let by_volume = if is_curved(a) || is_curved(b) {
        0.03 * a.volume().abs().min(b.volume().abs())
    } else {
        0.0
    };
    by_volume.max(coincident_arc_margin(a, b))
}

/// Whether a body has curved faces or edges: a revolution, a loft, or a prism whose outline has
/// an arc (an arched head), or a union or difference of them.
fn has_arcs(b: &Body) -> bool {
    match b {
        Body::Extrusion { outer, holes, .. } => std::iter::once(outer)
            .chain(holes)
            .any(|l| l.0.iter().any(|c| c.degree > 1)),
        Body::Union { of } => of.iter().any(has_arcs),
        Body::Difference { from, minus } => has_arcs(from) || minus.iter().any(has_arcs),
        _ => is_curved(b),
    }
}

/// How much volume two curved parts can seem to share where their curved faces coincide (a
/// frame and its stop on one arc): each is cut into straight pieces of at most 5 degrees, so
/// the two surfaces, equal in fact, differ by up to the height of a chord, `r (1 - cos 2.5 deg)`,
/// over the face they share. That face is at most the surface of the smaller part (its area
/// when it is a prism; else the faces of its box). Only for two curved parts.
fn coincident_arc_margin(a: &Body, b: &Body) -> f64 {
    let (Some(ba), Some(bb)) = (bounds(a), bounds(b)) else {
        return 0.0;
    };
    if !(has_arcs(a) && has_arcs(b)) {
        return 0.0;
    }
    let radius = |x: &Bounds| (0..3).map(|k| x.1[k] - x.0[k]).fold(0.0_f64, f64::max) / 2.0;
    let box_area = |x: &Bounds| {
        let d: Vec<f64> = (0..3).map(|k| x.1[k] - x.0[k]).collect();
        2.0 * (d[0] * d[1] + d[1] * d[2] + d[0] * d[2])
    };
    let area = |body: &Body, x: &Bounds| body.surface_area().unwrap_or_else(|| box_area(x));
    let sag = radius(&ba).min(radius(&bb)) * (1.0 - 2.5_f64.to_radians().cos());
    sag * area(a, &ba).min(area(b, &bb))
}

/// How many pairs of solids were measured, and how many could not be.
static MEASURED: AtomicUsize = AtomicUsize::new(0);
static UNMEASURED: AtomicUsize = AtomicUsize::new(0);

/// The volume two solids share, or `None` when it cannot be measured (counted: the audit
/// reports every pair it could not measure as an error, and how many it measured).
pub(crate) fn shared(a: &Body, b: &Body) -> Option<f64> {
    let v = measure(a, b);
    let counter = if v.is_some() { &MEASURED } else { &UNMEASURED };
    counter.fetch_add(1, Ordering::Relaxed);
    v
}

fn measure(a: &Body, b: &Body) -> Option<f64> {
    let cut = |a: &Body, b: &Body| Body::Difference {
        from: Box::new(a.clone()),
        minus: vec![b.clone()],
    };
    // A difference cut again is read by `exact_volume` as one difference with the cutters of
    // both, which counts the space two overlapping cutters share twice (opo-rs: a liner in a
    // shaft, a door in an opening): such a solid is measured by its pieces instead.
    if !matches!(a, Body::Difference { .. }) {
        if let Ok(left) = cut(a, b).exact_volume() {
            return Some(a.volume() - left);
        }
    }
    let (pa, pb) = (pieces(a)?, pieces(b)?);
    let boxes = |p: &[Convex]| p.iter().map(Convex::bounds).collect::<Vec<_>>();
    let (ba, bb) = (boxes(&pa), boxes(&pb));
    let mut total = 0.0;
    for (i, x) in pa.iter().enumerate() {
        for (j, y) in pb.iter().enumerate() {
            if (0..3).any(|k| ba[i][0][k] >= bb[j][1][k] || bb[j][0][k] >= ba[i][1][k]) {
                continue;
            }
            if let Some(m) = x.meet(y) {
                total += m.volume();
            }
        }
    }
    Some(total)
}

/// Whether an evaluated object's own rules refuse it: a check of severity error that does not
/// hold.
fn refused_by_rules(ev: &opo_engine::Evaluated<'_>) -> bool {
    ev.object().definition().checks().iter().any(|c| {
        matches!(c.severity, opo_model::Severity::Error)
            && matches!(ev.value(&c.expr), Ok(Value::Bool(false)))
    })
}

pub(crate) fn name(p: &Part) -> String {
    format!(
        "{}/{}",
        p.part.clone().unwrap_or_default(),
        p.material.clone().unwrap_or_default()
    )
}

/// The ways an object is built: its defaults, and each choice and flipped switch alone.
pub(crate) fn variants(obj: &opo_engine::Object) -> Vec<(String, Map<String, Value>)> {
    let mut out = vec![("default".to_string(), Map::new())];
    for p in obj.parameters() {
        for o in &p.options {
            out.push((
                format!("{}={o}", p.name),
                Map::from_iter([(p.name.clone(), json!(o))]),
            ));
        }
        if p.kind == "boolean" || p.kind == "bool" {
            let flipped = !p.default.as_bool().unwrap_or(false);
            out.push((
                format!("{}={flipped}", p.name),
                Map::from_iter([(p.name.clone(), json!(flipped))]),
            ));
        }
    }
    out
}

/// Rows (one value index per parameter) that together contain every pair of values of two
/// different parameters at least once, given how many values each parameter has. Built greedily
/// from the first pair still uncovered, in a fixed order.
fn pairwise_rows(sizes: &[usize]) -> Vec<Vec<usize>> {
    let n = sizes.len();
    let mut todo: std::collections::BTreeSet<(usize, usize, usize, usize)> = Default::default();
    for i in 0..n {
        for j in i + 1..n {
            for a in 0..sizes[i] {
                for b in 0..sizes[j] {
                    todo.insert((i, a, j, b));
                }
            }
        }
    }
    let mut rows = Vec::new();
    while let Some(&(i0, a0, j0, b0)) = todo.iter().next() {
        let mut row: Vec<Option<usize>> = vec![None; n];
        row[i0] = Some(a0);
        row[j0] = Some(b0);
        for k in 0..n {
            if row[k].is_some() {
                continue;
            }
            let mut best = (0_usize, 0_usize);
            for v in 0..sizes[k] {
                let gain = (0..n)
                    .filter_map(|m| row[m].map(|x| (m, x)))
                    .filter(|(m, x)| {
                        if *m < k {
                            todo.contains(&(*m, *x, k, v))
                        } else {
                            todo.contains(&(k, v, *m, *x))
                        }
                    })
                    .count();
                if gain > best.0 {
                    best = (gain, v);
                }
            }
            row[k] = Some(best.1);
        }
        let row: Vec<usize> = row.into_iter().map(|x| x.unwrap_or(0)).collect();
        for i in 0..n {
            for j in i + 1..n {
                todo.remove(&(i, row[i], j, row[j]));
            }
        }
        rows.push(row);
    }
    rows
}

/// A set of option combinations that covers every pair of option values of two different
/// parameters at least once (a pairwise set): a fault that needs two options at the same time
/// shows in one of them, without building every combination. Each value of a parameter is its
/// default (left out of the row), one of its options, or the opposite of a switch. Lengths are
/// not varied. The rows are built greedily and in a fixed order, so a run can be repeated.
pub(crate) fn pair_variants(obj: &opo_engine::Object) -> Vec<(String, Map<String, Value>)> {
    // Per parameter: its name and its values (None is the default).
    let mut domains: Vec<(String, Vec<Option<Value>>)> = Vec::new();
    for p in obj.parameters() {
        let mut vals: Vec<Option<Value>> = vec![None];
        for o in &p.options {
            if Some(o) != p.default.as_str().map(|d| d.to_string()).as_ref() {
                vals.push(Some(json!(o)));
            }
        }
        if p.kind == "boolean" || p.kind == "bool" {
            vals.push(Some(json!(!p.default.as_bool().unwrap_or(false))));
        }
        if vals.len() > 1 {
            domains.push((p.name.clone(), vals));
        }
    }
    let sizes: Vec<usize> = domains.iter().map(|d| d.1.len()).collect();
    let mut out = Vec::new();
    for row in pairwise_rows(&sizes) {
        let row: Vec<Option<usize>> = row.into_iter().map(Some).collect();
        let mut label = Vec::new();
        let mut values = Map::new();
        for (k, v) in row.iter().enumerate() {
            if let Some(Some(val)) = v.and_then(|x| domains[k].1.get(x)) {
                label.push(format!(
                    "{}={}",
                    domains[k].0,
                    val.to_string().trim_matches('"')
                ));
                values.insert(domains[k].0.clone(), val.clone());
            }
        }
        out.push((format!("pair[{}]", label.join(",")), values));
    }
    out
}

/// Each length at half and at twice its default (kept within its limits), one at a time: the
/// extremes of a realistic size.
fn size_variants(obj: &opo_engine::Object) -> Vec<(String, Map<String, Value>)> {
    let mut out = Vec::new();
    for p in &obj.definition().parameters {
        let Some(d) = p.default.as_f64().filter(|d| *d > 0.0) else {
            continue;
        };
        if serde_json::to_value(p.kind).ok() != Some(json!("length")) {
            continue;
        }
        for (label, k) in [("x0.5", 0.5), ("x2", 2.0)] {
            let mut v = d * k;
            if let Some(l) = &p.limits {
                v = v
                    .max(l.min.unwrap_or(f64::MIN))
                    .min(l.max.unwrap_or(f64::MAX));
            }
            if (v - d).abs() > 1e-9 {
                out.push((
                    format!("{}={label}", p.name),
                    Map::from_iter([(p.name.clone(), json!(v))]),
                ));
            }
        }
    }
    out
}

/// Findings for the parts of one model: `(is_error, finding)`.
/// A `union` body whose members share space (more than 0.1 cm³): the audit lists each such pair
/// as a warning, because a union with curved members that share space reports the plain sum of
/// its members' volumes (opo-rs#441), so the volume and the IFC quantity are too large by what
/// they share. Straight-edged unions are measured exactly and are listed too, so the pair can be
/// fixed in the object.
fn check_unions(parts: &[Part], base: &Value) -> Vec<(bool, Value)> {
    fn walk(b: &Body, out: &mut Vec<(Body, Body)>) {
        match b {
            Body::Union { of } => {
                for (i, x) in of.iter().enumerate() {
                    walk(x, out);
                    for y in &of[i + 1..] {
                        if let (Some(bx), Some(by)) = (bounds(x), bounds(y))
                            && (0..3).all(|k| bx.0[k] < by.1[k] && by.0[k] < bx.1[k])
                        {
                            out.push((x.clone(), y.clone()));
                        }
                    }
                }
            }
            Body::Difference { from, .. } => walk(from, out),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for p in parts.iter().filter(|p| p.kind() == "solid") {
        let mut pairs = Vec::new();
        walk(&p.body, &mut pairs);
        for (x, y) in pairs {
            if let Some(v) = shared(&x, &y)
                && v > 1e-7
            {
                let mut f = base.clone();
                f["kind"] = json!("union-members-overlap");
                f["part"] = json!(name(p));
                f["m3"] = json!(v);
                out.push((false, f));
            }
        }
    }
    out
}

fn check_parts(parts: &[Part], base: &Value) -> Vec<(bool, Value)> {
    let mut out = Vec::new();
    let add = |kind: &str, extra: Value| {
        let mut f = base.clone();
        f["kind"] = json!(kind);
        if let (Some(m), Some(e)) = (f.as_object_mut(), extra.as_object()) {
            m.extend(e.clone());
        }
        f
    };
    let solids: Vec<(&Part, Option<Bounds>)> = parts
        .iter()
        .filter(|p| p.kind() == "solid")
        .map(|p| (p, bounds(&p.body)))
        .collect();
    for (p, _) in &solids {
        let v = p.volume();
        if !v.is_finite() || v <= 1e-9 {
            out.push((false, add("empty-part", json!({ "part": name(p) }))));
        }
    }
    for a in 0..solids.len() {
        for b in a + 1..solids.len() {
            let (Some(ba), Some(bb)) = (&solids[a].1, &solids[b].1) else {
                // A body with no known extent (a revolution) cannot be placed against the
                // others: say so.
                out.push((
                    true,
                    add(
                        "unmeasured",
                        json!({ "a": name(solids[a].0), "b": name(solids[b].0), "why": "a part has no known extent" }),
                    ),
                ));
                UNMEASURED.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            if gap(ba, bb) > -1e-7 {
                continue;
            }
            let Some(v) = shared(&solids[a].0.body, &solids[b].0.body) else {
                out.push((
                    true,
                    add(
                        "unmeasured",
                        json!({ "a": name(solids[a].0), "b": name(solids[b].0), "why": "the volume they share cannot be measured" }),
                    ),
                ));
                continue;
            };
            if v > OVERLAP {
                let f = json!({
                    "a": name(solids[a].0), "b": name(solids[b].0), "m3": v,
                    "a_box": [ba.0, ba.1], "b_box": [bb.0, bb.1],
                });
                // Hardware (hinges, handles, spindles) is set into the part it is fixed to, a
                // guard's post is set into the step it stands on, and the joints of small
                // fittings touch: those are warnings, not errors.
                let fitting = |p: &Part| {
                    p.part
                        .as_deref()
                        .is_some_and(|n| n == "Hardware" || n.starts_with("Handle"))
                };
                // Parts that are fixed into what they hang on: a guard post, a hinge, a
                // bracket, a valve.
                let set_into = |p: &Part| {
                    p.part.as_deref().is_some_and(|n| {
                        ["Railing", "Hinge", "Bracket", "Valve"]
                            .iter()
                            .any(|k| n.starts_with(k))
                    })
                };
                let (pa, pb) = (solids[a].0, solids[b].0);
                let margin = error_margin(&pa.body, &pb.body);
                let set_in = fitting(pa)
                    || fitting(pb)
                    || v <= margin
                    || ((set_into(pa) || set_into(pb)) && v <= SET_IN)
                    || v <= JOINT;
                let kind = if v <= margin {
                    "overlap-within-measure-error"
                } else if set_in {
                    "set-in-overlap"
                } else {
                    "overlap"
                };
                out.push((!set_in, add(kind, f)));
            }
        }
    }
    // Groups of parts that touch: more than one group means a part floats.
    let known: Vec<usize> = (0..solids.len())
        .filter(|&i| solids[i].1.is_some())
        .collect();
    let mut group: Vec<usize> = (0..solids.len()).collect();
    for &a in &known {
        for &b in &known {
            let (Some(ba), Some(bb)) = (&solids[a].1, &solids[b].1) else {
                continue;
            };
            if a < b && gap(ba, bb) <= TOUCH {
                let (from, to) = (group[b], group[a]);
                for g in group.iter_mut().filter(|g| **g == from) {
                    *g = to;
                }
            }
        }
    }
    let mut groups = std::collections::BTreeMap::<usize, Vec<String>>::new();
    for &a in &known {
        groups.entry(group[a]).or_default().push(name(solids[a].0));
    }
    if groups.len() > 1 {
        let mut all: Vec<Vec<String>> = groups.into_values().collect();
        all.sort_by_key(Vec::len);
        // The closest two parts that lie in different groups: how far the floating part is
        // from the rest, so it can be told from a part that is meant to stand apart.
        let mut nearest: Option<(f64, String, String)> = None;
        for &a in &known {
            for &b in &known {
                let (Some(ba), Some(bb)) = (&solids[a].1, &solids[b].1) else {
                    continue;
                };
                if a < b && group[a] != group[b] {
                    let g = gap(ba, bb);
                    if nearest.as_ref().is_none_or(|n| g < n.0) {
                        nearest = Some((g, name(solids[a].0), name(solids[b].0)));
                    }
                }
            }
        }
        let mut f = json!({ "groups": all.len(), "smallest": all[0] });
        if let Some((g, a, b)) = nearest {
            f["nearest_gap_m"] = json!(g);
            f["nearest_parts"] = json!([a, b]);
        }
        out.push((false, add("floating", f)));
    }
    out
}

/// Walls the hosted objects are tried in: `(label, wall id, inputs, placement at, second wall)`.
/// Straight, along an arc, under a sloped top, round a corner and near a T join, and two
/// openings close together.
fn scene_walls() -> Vec<(&'static str, Value, Vec<f64>, bool)> {
    let arc = json!({"type": "path", "segments": [
        {"arc": {"start": [4.0, 0.0], "end": [0.0, 4.0], "center": [0.0, 0.0], "ccw": true}}]});
    vec![
        (
            "straight",
            json!({"path": [[0.0, 0.0], [6.0, 0.0]]}),
            vec![2.5],
            true,
        ),
        (
            "t-join",
            json!({"path": [[0.0, 0.0], [6.0, 0.0]]}),
            vec![2.0],
            true,
        ),
        (
            "near-end",
            json!({"path": [[0.0, 0.0], [6.0, 0.0]]}),
            vec![1.5],
            true,
        ),
        (
            "two-close",
            json!({"path": [[0.0, 0.0], [8.0, 0.0]]}),
            vec![2.5, 4.4],
            true,
        ),
        (
            "sloped-top",
            json!({"path": [[0.0, 0.0], [6.0, 0.0]], "top_line": [[0.0, 2.8], [6.0, 4.2]]}),
            vec![2.5],
            true,
        ),
        (
            "corner",
            json!({"path": [[0.0, 0.0], [6.0, 0.0], [6.0, 4.0]]}),
            vec![4.5],
            true,
        ),
        ("arc", json!({"path": arc}), vec![3.1], false),
    ]
}

/// The object as drawn, and with each way of flipping it (hinge side, swing side, both).
fn flip_variants(obj: &opo_engine::Object) -> Vec<(String, Map<String, Value>)> {
    let mut out = vec![("default".to_string(), Map::new())];
    // Every shape of the head of the opening (arched, pointed, slanted, round...): the hole in
    // the wall must follow it, with nothing floating or standing in the wall.
    for p in obj.parameters() {
        if p.name == "top_shape" || p.name == "outline_mode" {
            for o in &p.options {
                out.push((
                    format!("{}={o}", p.name),
                    Map::from_iter([(p.name.clone(), json!(o))]),
                ));
            }
        }
    }
    let Some(flip) = obj.definition().host.as_ref().and_then(|h| h.flip.as_ref()) else {
        return out;
    };
    let second = |axis: &str| {
        flip.get(axis)
            .and_then(|a| a.get("values"))
            .and_then(Value::as_array)
            .and_then(|v| v.get(1))
            .cloned()
    };
    let (x, y) = (second("x"), second("y"));
    for (label, fx, fy) in [
        ("flip x", &x, &None),
        ("flip y", &None, &y),
        ("flip x and y", &x, &y),
    ] {
        if (fx.is_some() || fy.is_some())
            && (label != "flip x and y" || (x.is_some() && y.is_some()))
        {
            let mut f = Map::new();
            if let Some(v) = fx {
                f.insert("x".into(), v.clone());
            }
            if let Some(v) = fy {
                f.insert("y".into(), v.clone());
            }
            out.push((
                label.to_string(),
                Map::from_iter([("flip".to_string(), Value::Object(f))]),
            ));
        }
    }
    out
}

/// The volume the drawing path removes from a straight wall (6 m, the object at 2.5 m): the
/// plain wall's volume less that of the host solids of `hosted_model`, as `opo render --in`
/// builds them for the elevation and model views.
fn render_path_removed(
    built: &Path,
    wall: &str,
    id: &str,
    values: &Map<String, Value>,
    plain_volume: f64,
) -> Result<f64, String> {
    let root = built
        .parent()
        .and_then(Path::parent)
        .ok_or("no build root")?
        .to_path_buf();
    let resolver = opo_check::DirResolver {
        prefix: "opo-format.org/".into(),
        root,
    };
    let hdef = opo_check::load_type(&built.join(wall))?;
    let hin = opo_recipe::Input::new().with_inputs(
        json!({"path": [[0.0, 0.0], [6.0, 0.0]]})
            .as_object()
            .cloned()
            .unwrap_or_default(),
    );
    let hev = opo_recipe::run(&hdef, &hin, &resolver).map_err(|e| e.to_string())?;
    let provided = opo_recipe::host::provides(&hdef, &hev).map_err(|e| e.to_string())?;
    let def = opo_check::load_type(&built.join(id))?;
    let input = opo_recipe::Input::new()
        .with_values(values.clone())
        .with_context(opo_recipe::host::hosted_context_for(
            &def, values, &provided,
        ));
    let ev = opo_recipe::run(&def, &input, &resolver).map_err(|e| e.to_string())?;
    let table = opo_model::LodTable::default();
    let parts = opo_recipe::host::hosted_model(
        &hdef,
        &hev,
        "layer_solids",
        &def,
        &ev,
        "model.medium",
        2.5,
        false,
        Some((opo_model::DrawingView::SectionElevation, &table)),
    )
    .map_err(|e| e.to_string())?;
    let host: f64 = parts
        .iter()
        .filter(|p| p.from_host)
        .map(|p| p.solid.volume())
        .sum();
    Ok(plain_volume - host)
}

/// A curtain wall meeting walls and the floor slab, as in the example house: a curtain wall
/// on the west side between the south and north walls, on the ground slab (its base is 30 mm
/// above the slab). No curtain
/// part may share space with a wall or the slab. (Its ends and foot stand 25 mm and 30 mm clear
/// of the walls and the slab in the example, so touching is not asked.)
fn curtain_scene(lib: &Library, built: &Path, report: &mut impl FnMut((bool, Value))) {
    let (Ok(wall_t), Ok(curtain_t), Ok(slab_t)) = (
        lib.load(&built.join("wall-brick-cavity")),
        lib.load(&built.join("curtain-wall-stick")),
        lib.load(&built.join("../templates/IfcSlab")),
    ) else {
        return;
    };
    let none = Map::new();
    let ctx = opo_engine::Context::default();
    let wall = |path: Value| {
        let inputs = json!({ "path": path });
        wall_t.evaluate_in(
            lib,
            &Map::from_iter([("is_external".to_string(), json!(true))]),
            inputs.as_object().unwrap_or(&none),
            None,
            &ctx,
        )
    };
    let (south, north) = match (
        wall(json!([[9.813, 0.187], [0.187, 0.187]])),
        wall(json!([[0.187, 6.813], [9.813, 6.813]])),
    ) {
        (Ok(e), Ok(w)) => (e, w),
        (Err(e), _) | (_, Err(e)) => {
            report((
                false,
                json!({"kind": "scene-wall-error", "scene": "curtain-wall", "message": e.to_string()}),
            ));
            return;
        }
    };
    let curtain_in =
        json!({"surface": {"baseline": [[0.151, 0.25], [0.151, 6.75]], "base": 0.03, "top": 2.68}});
    let curtain = match curtain_t.evaluate_in(
        lib,
        &none,
        curtain_in.as_object().unwrap_or(&none),
        None,
        &ctx,
    ) {
        Ok(c) => c,
        Err(e) => {
            report((
                true,
                json!({"kind": "scene-evaluate-error", "scene": "curtain-wall", "id": "curtain-wall-stick", "message": e.to_string()}),
            ));
            return;
        }
    };
    let foot = json!({"boundary": [[0, 0], [10, 0], [10, 7], [0, 7]]});
    let slab = slab_t.evaluate_in(lib, &none, foot.as_object().unwrap_or(&none), None, &ctx);
    let refs: Vec<&opo_engine::Evaluated> = vec![&south, &north];
    let Ok(scene) = build_scene(&refs, &[], Lod::High) else {
        return;
    };
    let Ok(parts) = curtain.model(Lod::High) else {
        return;
    };
    let solids: Vec<&Part> = parts.iter().filter(|p| p.kind() == "solid").collect();
    let slab_parts = slab
        .as_ref()
        .ok()
        .and_then(|s| s.model(Lod::High).ok())
        .unwrap_or_default();
    let slab_solids: Vec<&Part> = slab_parts.iter().filter(|p| p.kind() == "solid").collect();
    let neighbours: Vec<(&str, &Body)> = vec![
        ("south wall", &scene.walls[0].body),
        ("north wall", &scene.walls[1].body),
    ];
    for (what, body) in &neighbours {
        for p in &solids {
            match shared(body, &p.body) {
                Some(v) if v > OVERLAP => report((
                    true,
                    json!({"kind": "curtain-in-neighbour", "scene": "curtain-wall", "with": what, "part": name(p), "m3": v}),
                )),
                Some(_) => {}
                None => report((
                    true,
                    json!({"kind": "unmeasured", "scene": "curtain-wall", "with": what, "part": name(p)}),
                )),
            }
        }
    }
    for sp in &slab_solids {
        for p in &solids {
            match shared(&sp.body, &p.body) {
                Some(v) if v > OVERLAP => report((
                    true,
                    json!({"kind": "curtain-in-slab", "scene": "curtain-wall", "part": name(p), "m3": v}),
                )),
                Some(_) => {}
                None => report((
                    true,
                    json!({"kind": "unmeasured", "scene": "curtain-wall", "with": "slab", "part": name(p)}),
                )),
            }
        }
    }
}

/// A curtain wall in a gable under the pitched roof, as a flat face whose top follows the
/// roof's underside (a gable, proposal 0029): no part of it may share space with the roof, the
/// eaves walls beside it or the slab under it, and its top must come within 3 cm of the roof.
fn gable_curtain_scene(lib: &Library, built: &Path, report: &mut impl FnMut((bool, Value))) {
    const ANGLE: f64 = 30.0;
    const OVERHANG: f64 = 0.3;
    let (Ok(wall_t), Ok(roof_t), Ok(curtain_t)) = (
        lib.load(&built.join("wall-brick-cavity")),
        lib.load(&built.join("roof-pitched")),
        lib.load(&built.join("curtain-wall-stick")),
    ) else {
        return;
    };
    let none = Map::new();
    let ctx = |z: f64| opo_engine::Context::new().with_level_elevation(z);
    let outline = json!([
        [-OVERHANG, -OVERHANG],
        [10.0 + OVERHANG, -OVERHANG],
        [10.0 + OVERHANG, 7.0 + OVERHANG],
        [-OVERHANG, 7.0 + OVERHANG]
    ]);
    let Ok(roof) = roof_t.evaluate_in(
        lib,
        &none,
        json!({ "boundary": outline }).as_object().unwrap_or(&none),
        None,
        &ctx(6.0),
    ) else {
        return;
    };
    let Ok(roof_parts) = roof.model(Lod::High) else {
        return;
    };
    let roof_parts: Vec<Part> = roof_parts
        .into_iter()
        .map(|mut p| {
            p.body = p.body.mapped(&|q| [q[0], q[1], q[2] + 3.0]);
            p
        })
        .collect();
    let eaves_underside = roof_parts
        .iter()
        .filter(|p| p.kind() == "solid")
        .filter_map(|p| bounds(&p.body))
        .map(|b| b.0[2])
        .fold(f64::MAX, f64::min);
    let tan = f64::to_radians(ANGLE).tan();
    let at_axis = eaves_underside + OVERHANG * tan;
    let eaves = json!({
        "is_external": true, "top_face_on": true, "top_face_height": at_axis,
        "top_face_slope_along": 0.0, "top_face_slope_across": ANGLE,
    });
    let walls: Vec<_> = [json!([[0.187, 0], [10, 0]]), json!([[10, 7], [0.187, 7]])]
        .into_iter()
        .filter_map(|path| {
            wall_t
                .evaluate_in(
                    lib,
                    eaves.as_object().unwrap_or(&none),
                    json!({ "path": path }).as_object().unwrap_or(&none),
                    None,
                    &ctx(3.0),
                )
                .ok()
        })
        .collect();
    let refs: Vec<&opo_engine::Evaluated> = walls.iter().collect();
    let Ok(scene) = build_scene(&refs, &[], Lod::High) else {
        return;
    };
    // The face stands at x = 0.151 (between the eaves walls), counter-clockwise seen from the
    // front (outside: y rises to the right when looking at it from the west). Its top follows the roof's
    // underside, 5 mm below it.
    // The edges of the face are the middle lines of the boundary members (0.05 m wide), so the
    // face is set in by half a member from the walls, the floor and, square to the slope, the roof.
    let half = 0.025;
    let (x, zb, gap) = (
        0.151,
        0.03 + half,
        0.005 + half / f64::to_radians(ANGLE).cos(),
    );
    let (y0, y1) = (0.25 + half, 6.75 - half);
    let rise = |y: f64| at_axis + (3.5 - (y - 3.5).abs()) * tan - gap;
    let face = json!([
        [x, y0, zb],
        [x, y1, zb],
        [x, y1, rise(y1)],
        [x, 3.5, rise(3.5)],
        [x, y0, rise(y0)]
    ]);
    let curtain = match curtain_t.evaluate_in(
        lib,
        &none,
        json!({ "surface": { "face": face } })
            .as_object()
            .unwrap_or(&none),
        None,
        &ctx(0.0),
    ) {
        Ok(c) => c,
        Err(e) => {
            report((
                false,
                json!({"kind": "scene-curtain-error", "scene": "gable-curtain", "message": e.to_string()}),
            ));
            return;
        }
    };
    let Ok(parts) = curtain.model(Lod::High) else {
        return;
    };
    let solids: Vec<&Part> = parts.iter().filter(|p| p.kind() == "solid").collect();
    let base = json!({"scene": "gable-curtain"});
    // The members that meet the sloping edges of a gable are cut to the inside face of the
    // boundary members (opo-rs#395), so no part may share space with another.
    for (error, f) in check_parts(&parts, &base) {
        report((error, f));
    }
    let mut check = |what: &str, body: &Body| {
        for p in &solids {
            match shared(body, &p.body) {
                Some(v) if v > OVERLAP => report((
                    true,
                    json!({"kind": "curtain-in-neighbour", "scene": "gable-curtain", "with": what, "part": name(p), "m3": v, "box": bounds(&p.body)}),
                )),
                Some(_) => {}
                None => report((
                    true,
                    json!({"kind": "unmeasured", "scene": "gable-curtain", "with": what, "part": name(p)}),
                )),
            }
        }
    };
    for (i, sw) in scene.walls.iter().enumerate() {
        check(if i == 0 { "south wall" } else { "north wall" }, &sw.body);
    }
    for rp in roof_parts.iter().filter(|p| p.kind() == "solid") {
        check("roof", &rp.body);
    }
}

/// A curtain wall that turns a corner (and one set at an angle) on its own: no part of it may
/// share space with another part of it, or with the slab it stands on. The straight run is
/// checked with the default audit; here the members, panels and corner posts meet at the turn.
fn curtain_corner_scene(lib: &Library, built: &Path, report: &mut impl FnMut((bool, Value))) {
    let (Ok(curtain_t), Ok(slab_t)) = (
        lib.load(&built.join("curtain-wall-stick")),
        lib.load(&built.join("../templates/IfcSlab")),
    ) else {
        return;
    };
    let none = Map::new();
    let ctx = opo_engine::Context::default();
    let slab = slab_t.evaluate_in(
        lib,
        &none,
        json!({ "boundary": [[-1, -1], [9, -1], [9, 8], [-1, 8]] })
            .as_object()
            .unwrap_or(&none),
        None,
        &ctx,
    );
    let slab_parts = slab
        .as_ref()
        .ok()
        .and_then(|s| s.model(Lod::High).ok())
        .unwrap_or_default();
    let slab_solids: Vec<&Part> = slab_parts.iter().filter(|p| p.kind() == "solid").collect();
    let runs = [
        (
            "right-angle corner",
            json!([[0.5, 0.5], [0.5, 5.0], [4.0, 5.0]]),
        ),
        (
            "two corners",
            json!([[0.5, 0.5], [0.5, 5.0], [4.0, 5.0], [4.0, 1.0]]),
        ),
        ("obtuse corner", json!([[0.5, 0.5], [2.0, 4.0], [6.0, 5.0]])),
        ("acute corner", json!([[0.5, 0.5], [4.0, 4.0], [0.5, 5.0]])),
    ];
    for (what, baseline) in runs {
        let inputs = json!({"surface": {"baseline": baseline, "base": 0.03, "top": 2.68}});
        let curtain = match curtain_t.evaluate_in(
            lib,
            &none,
            inputs.as_object().unwrap_or(&none),
            None,
            &ctx,
        ) {
            Ok(c) => c,
            Err(e) => {
                report((
                    false,
                    json!({"kind": "scene-curtain-error", "scene": "curtain-corner", "run": what, "message": e.to_string()}),
                ));
                continue;
            }
        };
        let Ok(parts) = curtain.model(Lod::High) else {
            continue;
        };
        let base = json!({"scene": "curtain-corner", "run": what});
        for (is_error, f) in check_parts(&parts, &base) {
            report((is_error, f));
        }
        for sp in &slab_solids {
            for p in parts.iter().filter(|p| p.kind() == "solid") {
                if let Some(v) = shared(&sp.body, &p.body) {
                    if v > OVERLAP {
                        report((
                            true,
                            json!({"kind": "curtain-in-slab", "scene": "curtain-corner", "run": what, "part": name(p), "m3": v}),
                        ));
                    }
                }
            }
        }
    }
}

/// A stair with its railings between two floors of a 3 m storey: the upper floor is a slab
/// whose top is at 3 m, with an opening the size of the stair's plan (the application's job;
/// the stair only names it). No part of the stair, railings included, may share space with the
/// slab outside that opening, or with a wall standing 5 cm clear of the stair's sides.
/// Stairs with a handrail on a wall (`railing_*_fixing` = wall): a wall stands along each side
/// of the flight, its face on the outer edge of the steps. The handrail's brackets must reach
/// the wall and no part may share space with it.
fn stair_wall_scene(lib: &Library, built: &Path, report: &mut impl FnMut((bool, Value))) {
    let ctx = opo_engine::Context::new().with_level_elevation(0.0);
    for id in ["stair-straight", "stair-l-shaped", "stair-u-shaped"] {
        let Ok(stair_t) = lib.load(&built.join(id)) else {
            continue;
        };
        let params: Map<String, Value> = [
            ("railing_left", json!(true)),
            ("railing_left_fixing", json!("wall")),
            ("railing_right", json!(true)),
            ("railing_right_fixing", json!("wall")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let none = Map::new();
        let stair = match stair_t.evaluate_in(lib, &params, &none, None, &ctx) {
            Ok(e) => e,
            Err(e) => {
                report((
                    false,
                    json!({"kind": "scene-stair-error", "scene": "stair-wall", "id": id, "message": e.to_string()}),
                ));
                continue;
            }
        };
        let Ok(parts) = stair.model(Lod::High) else {
            continue;
        };
        let solids: Vec<&Part> = parts.iter().filter(|p| p.kind() == "solid").collect();
        let is_railing = |p: &Part| {
            let n = name(p).to_lowercase();
            n.contains("rail")
                || n.contains("baluster")
                || n.contains("post")
                || n.contains("bracket")
        };
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for p in solids.iter().filter(|p| !is_railing(p)) {
            if let Some((a, b)) = bounds(&p.body) {
                for k in 0..3 {
                    lo[k] = lo[k].min(a[k]);
                    hi[k] = hi[k].max(b[k]);
                }
            }
        }
        if lo[0] > hi[0] {
            continue;
        }
        // The stair's long side is the one with the wall (a flight runs along its longer extent).
        let across = if hi[0] - lo[0] < hi[1] - lo[1] { 0 } else { 1 };
        for side in 0..2 {
            let mut wl = [lo[0] - 1.0, lo[1] - 1.0, lo[2]];
            let mut wh = [hi[0] + 1.0, hi[1] + 1.0, hi[2] + 3.0];
            if side == 0 {
                wl[across] = lo[across] - 0.2;
                wh[across] = lo[across];
            } else {
                wl[across] = hi[across];
                wh[across] = hi[across] + 0.2;
            }
            let wall = Body::cuboid(wl, wh);
            for p in &solids {
                let part = name(p);
                match shared(&wall, &p.body) {
                    Some(v) if v > OVERLAP => report((
                        true,
                        json!({"kind": "stair-in-wall", "scene": "stair-wall", "id": id, "side": side, "part": part, "m3": v}),
                    )),
                    Some(_) => {}
                    None => report((
                        true,
                        json!({"kind": "unmeasured", "scene": "stair-wall", "id": id, "part": part}),
                    )),
                }
            }
        }
    }
}

fn stair_scene(lib: &Library, built: &Path, report: &mut impl FnMut((bool, Value))) {
    let Ok(slab_t) = lib.load(&built.join("../templates/IfcSlab")) else {
        return;
    };
    let none = Map::new();
    let ctx = |z: f64| opo_engine::Context::new().with_level_elevation(z);
    for id in [
        "stair-straight",
        "stair-l-shaped",
        "stair-u-shaped",
        "stair-curved",
        "stair-spiral",
        "stair-walkline",
    ] {
        let Ok(stair_t) = lib.load(&built.join(id)) else {
            continue;
        };
        let stair = match stair_t.evaluate_in(lib, &none, &none, None, &ctx(0.0)) {
            Ok(e) => e,
            Err(e) => {
                report((
                    false,
                    json!({"kind": "scene-stair-error", "scene": "stair-slab", "id": id, "message": e.to_string()}),
                ));
                continue;
            }
        };
        let Ok(parts) = stair.model(Lod::High) else {
            continue;
        };
        let solids: Vec<&Part> = parts.iter().filter(|p| p.kind() == "solid").collect();
        let is_railing = |p: &Part| {
            let n = name(p).to_lowercase();
            n.contains("rail") || n.contains("baluster") || n.contains("post")
        };
        // The opening: the plan box of the stair without its railings.
        let mut lo = [f64::MAX; 2];
        let mut hi = [f64::MIN; 2];
        for p in solids.iter().filter(|p| !is_railing(p)) {
            if let Some((a, b)) = bounds(&p.body) {
                for k in 0..2 {
                    lo[k] = lo[k].min(a[k]);
                    hi[k] = hi[k].max(b[k]);
                }
            }
        }
        if lo[0] > hi[0] {
            continue;
        }
        let m = 1.5;
        let boundary = json!([
            [lo[0] - m, lo[1] - m],
            [hi[0] + m, lo[1] - m],
            [hi[0] + m, hi[1] + m],
            [lo[0] - m, hi[1] + m]
        ]);
        let hole = json!([
            [lo[0], lo[1]],
            [hi[0], lo[1]],
            [hi[0], hi[1]],
            [lo[0], hi[1]]
        ]);
        let inputs = json!({ "boundary": boundary, "holes": [hole] });
        let slab = match slab_t.evaluate_in(
            lib,
            &none,
            inputs.as_object().unwrap_or(&none),
            None,
            &ctx(3.0),
        ) {
            Ok(s) => s,
            Err(e) => {
                report((
                    false,
                    json!({"kind": "scene-slab-error", "scene": "stair-slab", "id": id, "message": e.to_string()}),
                ));
                continue;
            }
        };
        let slab_parts = slab.model(Lod::High).unwrap_or_default();
        for sp in slab_parts.iter().filter(|p| p.kind() == "solid") {
            for p in &solids {
                match shared(&sp.body, &p.body) {
                    Some(v) if v > OVERLAP => report((
                        true,
                        json!({"kind": "stair-in-slab", "scene": "stair-slab", "id": id, "part": name(p), "m3": v}),
                    )),
                    Some(_) => {}
                    None => report((
                        true,
                        json!({"kind": "unmeasured", "scene": "stair-slab", "id": id, "part": name(p)}),
                    )),
                }
            }
        }
    }
}

/// A house's first storey under a pitched roof, as in the example house: the walls end on the
/// roof's underside (a plane under the eaves, a line up to the ridge at the gables). No wall
/// may share space with a roof part, and each wall's top must meet the roof, not stop short.
fn roof_scene(lib: &Library, built: &Path, report: &mut impl FnMut((bool, Value))) {
    const ANGLE: f64 = 30.0;
    const OVERHANG: f64 = 0.3;
    let (Ok(wall_t), Ok(roof_t)) = (
        lib.load(&built.join("wall-brick-cavity")),
        lib.load(&built.join("roof-pitched")),
    ) else {
        return;
    };
    let none = Map::new();
    let ctx = |z: f64| opo_engine::Context::new().with_level_elevation(z);
    let outline = json!([
        [-OVERHANG, -OVERHANG],
        [10.0 + OVERHANG, -OVERHANG],
        [10.0 + OVERHANG, 7.0 + OVERHANG],
        [-OVERHANG, 7.0 + OVERHANG]
    ]);
    let roof = match roof_t.evaluate_in(
        lib,
        &none,
        json!({ "boundary": outline }).as_object().unwrap_or(&none),
        None,
        &ctx(6.0),
    ) {
        Ok(r) => r,
        Err(e) => {
            report((
                false,
                json!({"kind": "scene-evaluate-error", "scene": "house-roof", "id": "roof-pitched", "message": e.to_string()}),
            ));
            return;
        }
    };
    // The underside of the roof above the eaves line: the lowest point of the roof, seen from
    // the walls' storey (the roof's own storey is 3 m higher).
    let Ok(roof_parts) = roof.model(Lod::High) else {
        return;
    };
    let eaves_underside = roof_parts
        .iter()
        .filter(|p| p.kind() == "solid")
        .filter_map(|p| bounds(&p.body))
        .map(|b| b.0[2] + 3.0)
        .fold(f64::MAX, f64::min);
    let tan = f64::to_radians(ANGLE).tan();
    let at_axis = eaves_underside + OVERHANG * tan;
    let ridge = at_axis + 3.5 * tan;
    let eaves = json!({
        "is_external": true, "top_face_on": true, "top_face_height": at_axis,
        "top_face_slope_along": 0.0, "top_face_slope_across": ANGLE,
    });
    // The top line goes on past both ends of the path, so the corner of the wall beyond its
    // end does not stand above the roof (docs/applications/walls-under-roofs.md, opo-rs#284).
    let gable = json!({"is_external": true, "top_line": [[-0.5, at_axis - 0.5 * tan], [0.0, at_axis], [3.5, ridge], [7.0, at_axis], [7.5, at_axis - 0.5 * tan]]});
    let specs = [
        ("south", json!([[0, 0], [10, 0]]), &eaves),
        ("east", json!([[10, 0], [10, 7]]), &gable),
        ("north", json!([[10, 7], [0, 7]]), &eaves),
        ("west", json!([[0, 7], [0, 0]]), &gable),
    ];
    let mut walls = Vec::new();
    for (name, path, values) in &specs {
        let inputs = json!({ "path": path });
        match wall_t.evaluate_in(
            lib,
            values.as_object().unwrap_or(&none),
            inputs.as_object().unwrap_or(&none),
            None,
            &ctx(3.0),
        ) {
            Ok(w) => walls.push((*name, w)),
            Err(e) => {
                report((
                    false,
                    json!({"kind": "scene-wall-error", "scene": "house-roof", "wall": name, "message": e.to_string()}),
                ));
                return;
            }
        }
    }
    let refs: Vec<&opo_engine::Evaluated> = walls.iter().map(|(_, w)| w).collect();
    let scene = match build_scene(&refs, &[], Lod::High) {
        Ok(s) => s,
        Err(e) => {
            report((
                true,
                json!({"kind": "scene-error", "scene": "house-roof", "message": e.to_string()}),
            ));
            return;
        }
    };
    let Ok(parts) = roof.model(Lod::High) else {
        return;
    };
    // The roof is a storey above the walls' own: its coordinates start 3 m higher.
    let parts: Vec<Part> = parts
        .into_iter()
        .map(|mut p| {
            p.body = p.body.mapped(&|q| [q[0], q[1], q[2] + 3.0]);
            p
        })
        .collect();
    // The floor slab the walls stand on: no wall may share space with it, and each wall's
    // foot must meet it (a wall pushed down 2 mm reaches the slab).
    let slab_folder = built.join("../templates/IfcSlab");
    match lib.load(&slab_folder) {
        Err(e) => report((
            true,
            json!({"kind": "unmeasured", "scene": "house-roof", "id": "IfcSlab", "message": e.to_string()}),
        )),
        Ok(slab_t) => {
            let foot = json!([[0, 0], [10, 0], [10, 7], [0, 7]]);
            let inputs = json!({ "boundary": foot });
            match slab_t.evaluate_in(
                lib,
                &none,
                inputs.as_object().unwrap_or(&none),
                None,
                &ctx(3.0),
            ) {
                Ok(slab) => {
                    let slab_parts = slab.model(Lod::High).unwrap_or_default();
                    if !slab_parts.iter().any(|p| p.kind() == "solid") {
                        report((
                            true,
                            json!({"kind": "unmeasured", "scene": "house-roof", "id": "IfcSlab", "message": "no solid"}),
                        ));
                    }
                    for ((name, _), sw) in walls.iter().zip(&scene.walls) {
                        let down = sw.body.mapped(&|q| [q[0], q[1], q[2] - 0.002]);
                        let mut touching = false;
                        for p in slab_parts.iter().filter(|p| p.kind() == "solid") {
                            match shared(&sw.body, &p.body) {
                                Some(v) if v > OVERLAP => report((
                                    true,
                                    json!({"kind": "wall-in-slab", "scene": "house-roof", "wall": name, "part": self::name(p), "m3": v}),
                                )),
                                Some(_) => {}
                                None => report((
                                    true,
                                    json!({"kind": "unmeasured", "scene": "house-roof", "wall": name, "part": self::name(p)}),
                                )),
                            }
                            if shared(&down, &p.body).is_some_and(|v| v > OVERLAP) {
                                touching = true;
                            }
                        }
                        if !touching {
                            report((
                                false,
                                json!({"kind": "wall-floats-above-slab", "scene": "house-roof", "wall": name}),
                            ));
                        }
                    }
                }
                Err(e) => report((
                    false,
                    json!({"kind": "scene-evaluate-error", "scene": "house-roof", "id": "IfcSlab", "message": e.to_string()}),
                )),
            }
        }
    }
    let solids: Vec<&Part> = parts.iter().filter(|p| p.kind() == "solid").collect();
    for ((name, _), sw) in walls.iter().zip(&scene.walls) {
        let mut touching = false;
        // The wall pushed up 2 mm must reach the roof if its top meets the roof's underside.
        let up = sw.body.mapped(&|q| [q[0], q[1], q[2] + 0.002]);
        for p in &solids {
            match shared(&sw.body, &p.body) {
                Some(v) if v > OVERLAP => report((
                    true,
                    json!({"kind": "wall-in-roof", "scene": "house-roof", "wall": name, "part": self::name(p), "m3": v}),
                )),
                Some(_) => {}
                None => report((
                    true,
                    json!({"kind": "unmeasured", "scene": "house-roof", "wall": name, "part": self::name(p)}),
                )),
            }
            if shared(&up, &p.body).is_some_and(|v| v > OVERLAP) {
                touching = true;
            }
        }
        if !touching {
            report((
                false,
                json!({"kind": "wall-stops-short-of-roof", "scene": "house-roof", "wall": name}),
            ));
        }
    }
}

/// Hosted objects in walls of several kinds: the opening is cut, no part stands in the wall
/// that is left, and (in straight walls) the object's parts touch the wall at both sides and
/// the head, so nothing floats in its opening.
fn scenes(lib: &Library, built: &Path, ids: &[&String], report: &mut impl FnMut((bool, Value))) {
    for wall in ["wall-block", "wall-brick-cavity", "wall-stud-partition"] {
        let Ok(w) = lib.load(&built.join(wall)) else {
            continue;
        };
        for (label, inputs, ats, straight) in scene_walls() {
            let Some(inputs) = inputs.as_object() else {
                continue;
            };
            let wev = match w.evaluate(lib, &Map::new(), inputs, None) {
                Ok(e) => e,
                Err(e) => {
                    report((
                        false,
                        json!({"kind": "scene-wall-error", "wall": wall, "scene": label, "message": e.to_string()}),
                    ));
                    continue;
                }
            };
            // With the curvature of the wall where the first object stands (proposal 0073).
            let provides = match wev.provides_hosted(ats.first().copied().unwrap_or(0.0)) {
                Ok(p) => p,
                Err(e) => {
                    report((
                        false,
                        json!({"kind": "scene-wall-error", "wall": wall, "scene": label, "message": e.to_string()}),
                    ));
                    continue;
                }
            };
            // A second wall butts into the first at 3.4 m.
            let t_wall = (label == "t-join")
                .then(|| {
                    let p = json!({"path": [[3.4, 0.0], [3.4, 4.0]]});
                    w.evaluate(lib, &Map::new(), p.as_object()?, None).ok()
                })
                .flatten();
            for id in ids {
                // Surface-mounted and pocket doors have no jambs in the opening; a garage door
                // does not fit twice in a wall that short.
                let skip_touch = id.as_str() == "door-sliding";
                if (id.as_str() == "door-sliding" && label == "arc")
                    || (id.as_str() == "door-garage" && label == "two-close")
                {
                    continue;
                }
                let Ok(o) = lib.load(&built.join(id.as_str())) else {
                    continue;
                };
                for (variant, values) in flip_variants(&o) {
                    let base =
                        json!({ "id": id, "variant": variant, "wall": wall, "scene": label });
                    let oev = match o.evaluate(lib, &values, &Map::new(), Some(&provides)) {
                        Ok(e) => e,
                        Err(e) => {
                            let mut f = base;
                            f["kind"] = json!("scene-evaluate-error");
                            f["message"] = json!(e.to_string());
                            report((false, f));
                            continue;
                        }
                    };
                    // The object's own rules refuse this wall (a bay window on a curved
                    // wall, proposal 0073): it says it cannot stand there, so nothing to audit.
                    if refused_by_rules(&oev) {
                        let mut f = base;
                        f["kind"] = json!("scene-refused");
                        report((false, f));
                        continue;
                    }
                    let placements: Vec<Placement> =
                        ats.iter().map(|at| Placement::new(&oev, 0, *at)).collect();
                    let walls: Vec<&opo_engine::Evaluated> = match &t_wall {
                        Some(t) => vec![&wev, t],
                        None => vec![&wev],
                    };
                    let plain_body = build_scene(&walls, &[], Lod::High)
                        .map(|s| s.walls[0].body.clone())
                        .unwrap_or_else(|_| Body::cuboid([0.0; 3], [0.0; 3]));
                    let plain_volume = plain_body.volume();
                    let scene = match build_scene(&walls, &placements, Lod::High) {
                        Ok(s) => s,
                        Err(e) => {
                            let mut f = base;
                            f["kind"] = json!("scene-error");
                            f["message"] = json!(e.to_string());
                            report((false, f));
                            continue;
                        }
                    };
                    if straight && label == "straight" {
                        // The section across the wall must be the 3D wall cut by the same
                        // plane, along the whole opening (the cut is the exact void, not
                        // its box).
                        for k in 0..=40 {
                            let at = 2.5 - 0.8 + 0.04 * k as f64 + 0.0123;
                            let slab = Body::cuboid([at, -1.0, -1.0], [at + 1e-3, 1.0, 6.0]);
                            let Some(v) = shared(&scene.walls[0].body, &slab) else {
                                continue;
                            };
                            let in_3d = v / 1e-3;
                            let in_section: f64 = scene.walls[0]
                                .section(at + 5e-4)
                                .iter()
                                .map(|(p, _)| p.area())
                                .sum();
                            // A curved head is a polygon in the section and in the measure of the
                            // solid: the two agree to within 1 % of the area, not to the mm².
                            let curved = ["round", "arch", "pointed"]
                                .iter()
                                .any(|k| variant.contains(k));
                            let tol = if curved {
                                0.01 * in_3d.abs().max(0.1)
                            } else {
                                1e-3
                            };
                            if (in_3d - in_section).abs() > tol {
                                let mut f = base.clone();
                                f["kind"] = json!("section-differs-from-model");
                                f["at"] = json!(at);
                                f["model_m2"] = json!(in_3d);
                                f["section_m2"] = json!(in_section);
                                report((true, f));
                            }
                        }
                        // What the drawing path (elevation and model views of `opo render --in`)
                        // cuts out of the wall must be what the engine cuts: the same opening
                        // outline, not its box (opo-rs#282).
                        let removed_engine = plain_volume - scene.walls[0].body.volume();
                        {
                            match render_path_removed(built, wall, id, &values, plain_volume) {
                                Ok(removed_render) => {
                                    let curved = ["round", "arch", "pointed"]
                                        .iter()
                                        .any(|k| variant.contains(k));
                                    let tol = if curved {
                                        0.01 * removed_engine.abs().max(0.05)
                                    } else {
                                        1e-4
                                    };
                                    if (removed_engine - removed_render).abs() > tol {
                                        let mut f = base.clone();
                                        f["kind"] = json!("render-cut-differs-from-model");
                                        f["engine_m3"] = json!(removed_engine);
                                        f["render_m3"] = json!(removed_render);
                                        report((true, f));
                                    }
                                }
                                Err(e) => {
                                    let mut f = base.clone();
                                    f["kind"] = json!("render-path-error");
                                    f["message"] = json!(e);
                                    report((false, f));
                                }
                            }
                        }
                    }
                    for obj in &scene.objects {
                        let solids: Vec<&Part> =
                            obj.parts.iter().filter(|p| p.kind() == "solid").collect();
                        if straight && label == "straight" {
                            let named: Vec<(String, &Body)> =
                                solids.iter().map(|p| (name(p), &p.body)).collect();
                            if let Some(slit) =
                                slit_under_sill(&plain_body, &scene.walls[0].body, &named)
                                && slit > 1e-6
                            {
                                let mut f = base.clone();
                                f["kind"] = json!("open-slit-under-sill");
                                f["m3"] = json!(slit);
                                report((true, f));
                            }
                        }
                        // Trim laid flat on a curved wall face stands in it by the sag of the arc.
                        let trim = |p: &Part| {
                            p.part.as_deref().is_some_and(|n| {
                                [
                                    "Casing",
                                    "Surround",
                                    "Sill",
                                    "Architrave",
                                    "Trim",
                                    "Cover",
                                    "Track",
                                ]
                                .iter()
                                .any(|k| n.starts_with(k))
                            })
                        };
                        for p in solids.iter().filter(|p| straight || !trim(p)) {
                            match shared(&scene.walls[0].body, &p.body) {
                                Some(v) if v > OVERLAP => {
                                    let mut f = base.clone();
                                    f["kind"] = json!("part-in-wall");
                                    f["part"] = json!(name(p));
                                    f["m3"] = json!(v);
                                    report((true, f));
                                }
                                Some(_) => {}
                                None => {
                                    let mut f = base.clone();
                                    f["kind"] = json!("unmeasured");
                                    f["part"] = json!(name(p));
                                    report((true, f));
                                }
                            }
                        }
                        if !straight || skip_touch || solids.is_empty() {
                            continue;
                        }
                        // Touching: the parts moved 1 mm towards a side of the opening reach
                        // into the wall there.
                        let low = id.starts_with("window-") || id.starts_with("opening-");
                        for (side, d) in [
                            ("left", [-1e-3, 0.0, 0.0]),
                            ("right", [1e-3, 0.0, 0.0]),
                            ("head", [0.0, 0.0, 1e-3]),
                            ("sill", [0.0, 0.0, -1e-3]),
                        ] {
                            if (side == "sill" && !low)
                                || (side == "left" && id.as_str() == "door-pocket")
                            {
                                continue;
                            }
                            let hit = solids
                                .iter()
                                .filter_map(|p| {
                                    let moved =
                                        p.body.mapped(&|q| [q[0] + d[0], q[1] + d[1], q[2] + d[2]]);
                                    shared(&scene.walls[0].body, &moved)
                                })
                                .fold(f64::MIN, f64::max);
                            if hit <= 1e-9 {
                                let mut f = base.clone();
                                f["kind"] = json!("not-touching-wall");
                                f["side"] = json!(side);
                                report((false, f));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The volume of wall that an opening takes away under the top of its sill boards and that no
/// sill board fills: an open slit under the window (a notch wider than its board). `plain` is
/// the wall before the opening, `cut` after it, `parts` every solid of the object by name.
/// `None` when the object has no sill board (or the wall is not under it) or a volume cannot be
/// measured.
fn slit_under_sill(plain: &Body, cut: &Body, parts: &[(String, &Body)]) -> Option<f64> {
    let boards: Vec<&Body> = parts
        .iter()
        .filter(|(n, _)| n.starts_with("Sill"))
        .map(|(_, b)| *b)
        .collect();
    let top = boards
        .iter()
        .filter_map(|b| bounds(b))
        .map(|b| b.1[2])
        .fold(f64::MIN, f64::max);
    let floor = bounds(plain)?.0[2];
    if boards.is_empty() || top - floor < 1e-3 {
        return None;
    }
    let slab = Body::cuboid([-1e4, -1e3, floor - 1.0], [1e4, 1e3, top]);
    let removed = shared(plain, &slab)? - shared(cut, &slab)?;
    let mut filled = 0.0;
    for b in boards {
        // A board counts by what it shares with the plain wall: the part of the notch it fills.
        filled += shared(plain, b)?;
    }
    Some(removed - filled)
}

/// The plan-view box (x, y) of points.
fn xy_box(pts: impl Iterator<Item = [f64; 3]>) -> Option<[f64; 4]> {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut any = false;
    for p in pts {
        any = true;
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    any.then_some(b)
}

pub(crate) fn curve_points(c: &opo_engine::NurbsCurve) -> Vec<[f64; 3]> {
    let (t0, t1) = (c.knots[c.degree], c.knots[c.points.len()]);
    (0..=64)
        .map(|k| c.point_at(t0 + (t1 - t0) * k as f64 / 64.0))
        .collect()
}

/// Points along the outer boundaries of a profile that is not all straight lines (a difference
/// counts as its first profile: a box that may be a little too big, for a warning).
fn profile_points(p: &opo_engine::Profile) -> Vec<[f64; 3]> {
    use opo_engine::Profile;
    match p {
        Profile::Area { outer, .. } => outer.0.iter().flat_map(curve_points).collect(),
        Profile::Union { of } => of.iter().flat_map(profile_points).collect(),
        Profile::Difference { from, .. } => profile_points(from),
    }
}

/// Where an object's plan reaches (x, y) at a level of detail: what is cut from the 3D and
/// the symbols that are not swings or opening lines. `None` when there is no plan.
pub(crate) fn plan_box(ev: &opo_engine::Evaluated, lod: Lod) -> Option<[f64; 4]> {
    let mut pts: Vec<[f64; 3]> = Vec::new();
    for part in ev.plan_cut(lod).ok()? {
        if let Some((lo, hi)) = bounds(&part.body) {
            pts.push(lo);
            pts.push(hi);
        }
    }
    for item in ev.plan_symbols(lod).ok()? {
        if matches!(item.role.as_deref(), Some("swing" | "opening")) {
            continue;
        }
        for c in &item.curves {
            pts.extend(curve_points(c));
        }
        if let Some(area) = &item.area {
            match area.to_polygons() {
                Some(mp) => {
                    for poly in &mp.0 {
                        pts.extend(poly.exterior().coords().map(|c| [c.x, c.y, 0.0]));
                    }
                }
                // An area with a curved edge (a round table top): its outer boundary.
                None => pts.extend(profile_points(area)),
            }
        }
    }
    xy_box(pts.into_iter())
}

/// Whether a port at `at` lies on or within 1 mm of the box round all the solid `boxes` together.
/// A pipe or duct opening is the empty middle of a hollow part, so the test is on the whole
/// box, not on each part.
fn port_reached(at: [f64; 3], boxes: &[Bounds]) -> bool {
    let whole = boxes.iter().copied().reduce(|(l1, h1), (l2, h2)| {
        (
            [l1[0].min(l2[0]), l1[1].min(l2[1]), l1[2].min(l2[2])],
            [h1[0].max(h2[0]), h1[1].max(h2[1]), h1[2].max(h2[2])],
        )
    });
    whole.is_some_and(|(lo, hi)| {
        (0..3).all(|k| at[k] >= lo[k] - PORT_REACH && at[k] <= hi[k] + PORT_REACH)
    })
}

/// How far the box round the solids may differ between two levels of detail (5 mm).
const LOD_BOX: f64 = 5e-3;

/// The box round all solid parts, or none when there is no solid or one has no known extent.
fn solid_box(parts: &[Part]) -> Option<Bounds> {
    parts
        .iter()
        .filter(|p| p.kind() == "solid")
        .map(|p| bounds(&p.body))
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .reduce(|(l1, h1), (l2, h2)| {
            (
                [l1[0].min(l2[0]), l1[1].min(l2[1]), l1[2].min(l2[2])],
                [h1[0].max(h2[0]), h1[1].max(h2[1]), h1[2].max(h2[2])],
            )
        })
}

/// One level of detail: its label, the box round its solids, and each solid with its box.
type LodBoxes<'a> = (&'a str, Option<Bounds>, Vec<(String, Bounds)>);

/// Each solid part with its name and its box.
fn solid_boxes(parts: &[Part]) -> Vec<(String, Bounds)> {
    parts
        .iter()
        .filter(|p| p.kind() == "solid")
        .filter_map(|p| Some((name(p).to_string(), bounds(&p.body)?)))
        .collect()
}

/// The solid parts a derived elevation or section shows at `lod`, with the categories it hides
/// and those it leaves to an overlay symbol (proposal 0005): `(shown, hidden, symbol)`, the last
/// two as category names with the part that is left out.
type DrawnParts = (Vec<Part>, Vec<(String, Part)>, Vec<(String, Part)>);

/// Split the solids of the 3D model at `lod` by what the level-of-detail table does with their
/// category in sections and elevations.
fn elevation_split(def: &opo_model::TypeDefinition, lod: Lod, parts: Vec<Part>) -> DrawnParts {
    use opo_model::{DrawingView, LodTable, Visibility};
    let table = LodTable::default();
    let id = match lod {
        Lod::Low => "elevation.low",
        Lod::Medium => "elevation.medium",
        _ => "elevation.high",
    };
    let exceptions = [id, "elevation"]
        .into_iter()
        .filter_map(|i| def.representation(i))
        .find_map(|r| r.derive.as_ref().and_then(|d| d.lod_exceptions.clone()));
    let (mut shown, mut hidden, mut symbol) = (Vec::new(), Vec::new(), Vec::new());
    for p in parts.into_iter().filter(|p| p.kind() == "solid") {
        match table.resolve(
            p.category,
            DrawingView::SectionElevation,
            lod,
            exceptions.as_ref(),
        ) {
            Visibility::Show => shown.push(p),
            Visibility::Hide => hidden.push((format!("{:?}", p.category), p)),
            _ => symbol.push((format!("{:?}", p.category), p)),
        }
    }
    (shown, hidden, symbol)
}

/// Sorted part names with their x-z boxes in millimetres.
type XzSignature = Vec<(String, [i64; 4])>;

/// The x-z box (x, z min and max) of some solids, rounded to a millimetre.
fn xz_signature(parts: &[Part]) -> XzSignature {
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let mut out: Vec<(String, [i64; 4])> = parts
        .iter()
        .filter_map(|p| {
            let (lo, hi) = bounds(&p.body)?;
            Some((name(p), [mm(lo[0]), mm(lo[2]), mm(hi[0]), mm(hi[2])]))
        })
        .collect();
    out.sort();
    out
}

/// A set of segments in the plane, searched by cell, to ask how far a point is from the nearest.
struct SegmentIndex {
    cell: f64,
    cells: std::collections::HashMap<(i64, i64), Vec<[[f64; 2]; 2]>>,
}

impl SegmentIndex {
    fn new(segments: &[[[f64; 2]; 2]], cell: f64) -> Self {
        let mut cells: std::collections::HashMap<(i64, i64), Vec<[[f64; 2]; 2]>> =
            std::collections::HashMap::new();
        for s in segments {
            let len = ((s[1][0] - s[0][0]).powi(2) + (s[1][1] - s[0][1]).powi(2)).sqrt();
            let n = ((len / (cell / 2.0)).ceil() as usize).max(1);
            let mut seen = std::collections::HashSet::new();
            for k in 0..=n {
                let t = k as f64 / n as f64;
                let p = [
                    s[0][0] + (s[1][0] - s[0][0]) * t,
                    s[0][1] + (s[1][1] - s[0][1]) * t,
                ];
                let c = ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
                if seen.insert(c) {
                    cells.entry(c).or_default().push(*s);
                }
            }
        }
        SegmentIndex { cell, cells }
    }

    /// Whether some segment passes within `tol` of `p` (`tol` at most one cell).
    fn near(&self, p: [f64; 2], tol: f64) -> bool {
        let c = (
            (p[0] / self.cell).floor() as i64,
            (p[1] / self.cell).floor() as i64,
        );
        for dx in -1..=1 {
            for dy in -1..=1 {
                for s in self.cells.get(&(c.0 + dx, c.1 + dy)).into_iter().flatten() {
                    let d = [s[1][0] - s[0][0], s[1][1] - s[0][1]];
                    let l2 = d[0] * d[0] + d[1] * d[1];
                    let t = if l2 < 1e-18 {
                        0.0
                    } else {
                        (((p[0] - s[0][0]) * d[0] + (p[1] - s[0][1]) * d[1]) / l2).clamp(0.0, 1.0)
                    };
                    let q = [s[0][0] + d[0] * t, s[0][1] + d[1] * t];
                    if (p[0] - q[0]).hypot(p[1] - q[1]) <= tol {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// The length of `lines` that has no line of `others` within `tol`, and the box of that length.
fn uncovered(lines: &[[[f64; 2]; 2]], others: &SegmentIndex, tol: f64) -> (f64, Option<[f64; 4]>) {
    let (mut total, mut b) = (0.0, None::<[f64; 4]>);
    for s in lines {
        let len = ((s[1][0] - s[0][0]).powi(2) + (s[1][1] - s[0][1]).powi(2)).sqrt();
        let n = ((len / 0.01).ceil() as usize).max(1);
        for k in 0..n {
            let t = (k as f64 + 0.5) / n as f64;
            let p = [
                s[0][0] + (s[1][0] - s[0][0]) * t,
                s[0][1] + (s[1][1] - s[0][1]) * t,
            ];
            if !others.near(p, tol) {
                total += len / n as f64;
                b = Some(match b {
                    None => [p[0], p[1], p[0], p[1]],
                    Some(q) => [
                        q[0].min(p[0]),
                        q[1].min(p[1]),
                        q[2].max(p[0]),
                        q[3].max(p[1]),
                    ],
                });
            }
        }
    }
    (total, b)
}

/// Compare the lines an object's elevation draws with the edges its 3D shows from the front
/// (hidden ones removed), at each level of detail (a report: warnings). Findings: `drawing-empty`
/// (nothing drawn and no symbol, though the 3D has edges), `elevation-lacks-3d-lines` (3D edges
/// with no drawn line within 5 mm, 0.1 m or more in all) and `elevation-line-without-3d` (drawn
/// lines, symbols apart, with no 3D edge within 10 mm, 0.1 m or more). An object that has no
/// elevation of its own is counted as `elevation-from-3d`, once.
fn check_lines(
    built: &Path,
    id: &str,
    obj: &opo_engine::Object,
    report: &mut impl FnMut((bool, Value)),
) -> Result<(), String> {
    let root = built
        .parent()
        .and_then(Path::parent)
        .ok_or("no build root")?
        .to_path_buf();
    let resolver = opo_check::DirResolver {
        prefix: "opo-format.org/".into(),
        root,
    };
    let def = opo_check::load_type(&built.join(id))?;
    for (variant, values) in variants(obj) {
        for lod in ["low", "medium", "high"] {
            let base = json!({ "id": id, "variant": variant, "lod": lod });
            let elevation = [format!("elevation.{lod}"), "elevation".to_string()]
                .into_iter()
                .find(|e| def.representation(e).is_some());
            let Some(elevation) = elevation else {
                if variant == "default" && lod == "low" {
                    let mut f = base.clone();
                    f["kind"] = json!("elevation-from-3d");
                    report((false, f));
                }
                continue;
            };
            let input = opo_recipe::Input::new().with_values(values.clone());
            let Ok(ev) = opo_recipe::run(&def, &input, &resolver) else {
                continue;
            };
            let lines =
                match opo_render::elevation_lines(&def, &ev, &format!("model.{lod}"), &elevation) {
                    Ok(l) => l,
                    Err(e) => {
                        let mut f = base;
                        f["kind"] = json!("elevation-lines-error");
                        f["message"] = json!(e.to_string());
                        report((true, f));
                        continue;
                    }
                };
            if lines.model.is_empty() {
                continue;
            }
            if lines.drawn.is_empty() && lines.symbols.is_empty() {
                let mut f = base;
                f["kind"] = json!("drawing-empty");
                f["drawing"] = json!("elevation");
                f["model_edges"] = json!(lines.model.len());
                report((false, f));
                continue;
            }
            let drawn = SegmentIndex::new(&lines.drawn, 0.02);
            let model = SegmentIndex::new(&lines.model, 0.02);
            let (missing, mbox) = uncovered(&lines.model, &drawn, 0.015);
            if missing >= 0.1 {
                let mut f = base.clone();
                f["kind"] = json!("elevation-lacks-3d-lines");
                f["length_m"] = json!(missing);
                f["model_length_m"] = json!(
                    lines
                        .model
                        .iter()
                        .map(|s| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]))
                        .sum::<f64>()
                );
                f["box_xz"] = json!(mbox);
                report((false, f));
            }
            let (extra, ebox) = uncovered(&lines.drawn, &model, 0.015);
            if extra >= 0.1 {
                let mut f = base;
                f["kind"] = json!("elevation-line-without-3d");
                f["length_m"] = json!(extra);
                f["drawn_length_m"] = json!(
                    lines
                        .drawn
                        .iter()
                        .map(|s| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]))
                        .sum::<f64>()
                );
                f["box_xz"] = json!(ebox);
                report((false, f));
            }
        }
    }
    Ok(())
}

/// Compare what the section of an object cuts with what its 3D cuts at the same plane, across
/// x and across y at a quarter, the middle and three quarters of the way, at each level of
/// detail (a report: warnings). `section-lacks-3d-cut` where the 3D cuts 1 cm2 or more that the
/// section leaves out (the level-of-detail table hides a category in sections, or the section
/// is derived from a simpler model), `section-cut-without-3d` where the section cuts more than
/// the 3D. An object with no section of its own is counted once as `section-from-3d`.
fn check_sections(
    built: &Path,
    id: &str,
    obj: &opo_engine::Object,
    report: &mut impl FnMut((bool, Value)),
) -> Result<(), String> {
    let root = built
        .parent()
        .and_then(Path::parent)
        .ok_or("no build root")?
        .to_path_buf();
    let resolver = opo_check::DirResolver {
        prefix: "opo-format.org/".into(),
        root,
    };
    let def = opo_check::load_type(&built.join(id))?;
    for (variant, values) in variants(obj) {
        for lod in ["low", "medium", "high"] {
            let base = json!({ "id": id, "variant": variant, "lod": lod });
            let section = [format!("section.{lod}"), "section".to_string()]
                .into_iter()
                .find(|e| def.representation(e).is_some());
            let Some(section) = section else {
                if variant == "default" && lod == "low" {
                    let mut f = base.clone();
                    f["kind"] = json!("section-from-3d");
                    report((false, f));
                }
                continue;
            };
            let input = opo_recipe::Input::new().with_values(values.clone());
            let Ok(ev) = opo_recipe::run(&def, &input, &resolver) else {
                continue;
            };
            for axis in ['x', 'y'] {
                for fraction in [0.25, 0.5, 0.75] {
                    let cut = match opo_render::section_cut(
                        &def,
                        &ev,
                        &format!("model.{lod}"),
                        &section,
                        axis,
                        fraction,
                    ) {
                        Ok(c) => c,
                        Err(e) => {
                            let mut f = base.clone();
                            f["kind"] = json!("section-cut-error");
                            f["message"] = json!(e.to_string());
                            report((true, f));
                            continue;
                        }
                    };
                    for (kind, m2) in [
                        ("section-lacks-3d-cut", cut.missing_m2),
                        ("section-cut-without-3d", cut.extra_m2),
                    ] {
                        if m2 >= 1e-4 {
                            let mut f = base.clone();
                            f["kind"] = json!(kind);
                            f["axis"] = json!(axis.to_string());
                            f["fraction"] = json!(fraction);
                            f["area_m2"] = json!(m2);
                            f["model_m2"] = json!(cut.model_m2);
                            report((false, f));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Compare what the plan of an object cuts with what its 3D cuts at the plan's cut height, at
/// medium and high detail (a report: warnings): `plan-lacks-3d-cut` where the 3D cuts 1 cm2 or
/// more that the plan does not draw as cut, `plan-cut-without-3d` where the plan cuts more.
/// `derived` says whether the plan is made from the 3D (its cut parts are solids) or drawn (only
/// its areas of line class `cut` count). Symbols and swings are left out.
fn check_plan_cuts(
    built: &Path,
    id: &str,
    obj: &opo_engine::Object,
    report: &mut impl FnMut((bool, Value)),
) -> Result<(), String> {
    let root = built
        .parent()
        .and_then(Path::parent)
        .ok_or("no build root")?
        .to_path_buf();
    let resolver = opo_check::DirResolver {
        prefix: "opo-format.org/".into(),
        root,
    };
    let def = opo_check::load_type(&built.join(id))?;
    for (variant, values) in variants(obj) {
        let input = opo_recipe::Input::new().with_values(values.clone());
        let Ok(ev) = opo_recipe::run(&def, &input, &resolver) else {
            continue;
        };
        for lod in ["medium", "high"] {
            let base = json!({ "id": id, "variant": variant, "lod": lod });
            let plan = format!("plan.{lod}");
            if def.representation(&plan).is_none() {
                continue;
            }
            let cut = match opo_render::plan_cut_compare(&def, &ev, &format!("model.{lod}"), &plan)
            {
                Ok(c) => c,
                Err(e) => {
                    let mut f = base;
                    f["kind"] = json!("plan-cut-error");
                    f["message"] = json!(e.to_string());
                    report((true, f));
                    continue;
                }
            };
            for (kind, m2) in [
                ("plan-lacks-3d-cut", cut.missing_m2),
                ("plan-cut-without-3d", cut.extra_m2),
            ] {
                if m2 >= 1e-4 {
                    let mut f = base.clone();
                    f["kind"] = json!(kind);
                    f["derived"] = json!(cut.derived);
                    f["cut_height"] = json!(cut.height);
                    f["area_m2"] = json!(m2);
                    f["model_m2"] = json!(cut.model_m2);
                    f["drawn_m2"] = json!(cut.drawn_m2);
                    report((false, f));
                }
            }
        }
    }
    Ok(())
}

/// Whether the object has an elevation drawing for `lod`: an `elevation` of every level, or
/// one for that level.
fn has_drawing(def: &opo_model::TypeDefinition, context: opo_model::Context, lod: Lod) -> bool {
    def.representations
        .iter()
        .any(|r| r.context == context && (r.lod == lod || r.lod == Lod::All))
}

/// What is wrong with the drawings of one object at one level of detail (a report, not a
/// failure): a plan, elevation or section the object does not have, an empty plan, an
/// elevation that is empty or smaller than the 3D because a category is hidden or left to a
/// symbol that the object does not draw. Warnings only.
fn check_drawings(
    def: &opo_model::TypeDefinition,
    ev: &opo_engine::Evaluated,
    parts: &[Part],
    lod: Lod,
    base: &Value,
) -> Vec<(bool, Value)> {
    use opo_model::Context;
    let mut out = Vec::new();
    let mut add = |kind: &str, f: Value| {
        let mut g = base.clone();
        g["kind"] = json!(kind);
        if let (Some(m), Some(n)) = (g.as_object_mut(), f.as_object()) {
            m.extend(n.clone());
        }
        out.push((false, g));
    };
    for (context, label) in [
        (Context::Plan, "plan"),
        (Context::Elevation, "elevation"),
        (Context::Section, "section"),
    ] {
        // Said once per object, for the default options.
        if !has_drawing(def, context, lod) && base["variant"] == "default" {
            add("drawing-missing", json!({ "drawing": label }));
        }
    }
    if has_drawing(def, Context::Plan, lod) && plan_box(ev, lod).is_none() {
        add("drawing-empty", json!({ "drawing": "plan" }));
    }
    if !has_drawing(def, Context::Elevation, lod) && !has_drawing(def, Context::Section, lod) {
        return out;
    }
    let all = solid_box(parts);
    let (shown, hidden, symbol) = elevation_split(def, lod, parts.to_vec());
    let drawn = solid_box(&shown);
    // Overlay symbols of the elevation: the items that carry a category.
    let overlay_cats: Vec<String> = def
        .representations
        .iter()
        .filter(|r| r.context == Context::Elevation || r.context == Context::Section)
        .flat_map(|r| r.overlay.iter().flatten())
        .filter_map(|i| i.category.map(|c| format!("{c:?}")))
        .collect();
    if all.is_some() && drawn.is_none() && !symbol.iter().any(|(c, _)| overlay_cats.contains(c)) {
        add("drawing-empty", json!({ "drawing": "elevation" }));
    }
    let missing: Vec<&str> = symbol
        .iter()
        .map(|(c, _)| c.as_str())
        .filter(|c| !overlay_cats.iter().any(|o| o == c))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    if !missing.is_empty() {
        add(
            "elevation-symbol-missing",
            json!({ "categories": missing, "note": "left to a symbol the object does not draw" }),
        );
    }
    if let (Some((alo, ahi)), Some((dlo, dhi))) = (all, drawn) {
        let diff = [0, 2]
            .into_iter()
            .map(|k| (dlo[k] - alo[k]).abs().max((ahi[k] - dhi[k]).abs()))
            .fold(0.0, f64::max);
        if diff > LOD_BOX && !hidden.is_empty() {
            let mut cats: Vec<String> = hidden.iter().map(|(c, _)| c.clone()).collect();
            cats.sort();
            cats.dedup();
            add(
                "elevation-smaller-than-3d",
                json!({ "difference_m": diff, "hidden_categories": cats }),
            );
        }
    }
    out
}

/// What an elevation shows of the object, and what the 3D shows, at the high level of detail,
/// as sorted part boxes in x and z (a change in depth alone does not show in an elevation).
fn drawing_signature(
    def: &opo_model::TypeDefinition,
    ev: &opo_engine::Evaluated,
) -> Option<(XzSignature, XzSignature)> {
    let parts = ev.model(Lod::High).ok()?;
    let (shown, _, _) = elevation_split(def, Lod::High, parts.clone());
    Some((xz_signature(&parts), xz_signature(&shown)))
}

/// The levels of detail of one object must stand in the same place and have the same outer
/// size: each side of the box round the solids may differ by 5 mm between two levels. A level
/// that differs is a warning naming the two levels, the side and the difference.
fn check_lod_boxes(boxes: &[LodBoxes<'_>], base: &Value) -> Vec<(bool, Value)> {
    let mut out = Vec::new();
    for (i, (la, a, pa)) in boxes.iter().enumerate() {
        for (lb, b, pb) in &boxes[i + 1..] {
            let (Some(a), Some(b)) = (a, b) else { continue };
            let mut worst = (0.0_f64, "");
            for k in 0..3 {
                for (x, y) in [(a.0[k], b.0[k]), (a.1[k], b.1[k])] {
                    let d = (x - y).abs();
                    if d > worst.0 {
                        worst = (d, ["x", "y", "z"][k]);
                    }
                }
            }
            if worst.0 > LOD_BOX {
                let mut f = base.clone();
                f["kind"] = json!("lod-box-differs");
                f["levels"] = json!([la, lb]);
                f["axis"] = json!(worst.1);
                f["difference_m"] = json!(worst.0);
                f["boxes"] = json!([a, b]);
                // The parts of either level that stand outside the other level's box.
                let outside = |parts: &[(String, Bounds)], other: &Bounds| -> Vec<String> {
                    parts
                        .iter()
                        .filter(|(_, (lo, hi))| {
                            (0..3).any(|k| {
                                lo[k] < other.0[k] - LOD_BOX || hi[k] > other.1[k] + LOD_BOX
                            })
                        })
                        .map(|(n, _)| n.clone())
                        .collect()
                };
                f["second_parts_outside_first"] = json!(outside(pb, a));
                f["first_parts_outside_second"] = json!(outside(pa, b));
                out.push((false, f));
            }
        }
    }
    out
}

/// How far a connection point may lie from the geometry that should reach it (1 mm).
const PORT_REACH: f64 = 1e-3;

/// Every connection point of the object that exists must lie on or within 1 mm of the box round
/// the solid parts at this detail level: a port in the air (a duct ending above an air terminal
/// whose plenum is drawn at high detail only) is an error naming the object, the port and the
/// level; at low detail it is only a warning. The test is on the whole box, so a port at the opening of a hollow fitting is reached.
fn check_ports(
    ev: &opo_engine::Evaluated,
    parts: &[Part],
    lod: Lod,
    base: &Value,
) -> Vec<(bool, Value)> {
    let Some(ports) = ev.object().definition().ports.as_ref() else {
        return Vec::new();
    };
    let boxes: Vec<Bounds> = parts
        .iter()
        .filter(|p| p.kind() == "solid")
        .filter_map(|p| bounds(&p.body))
        .collect();
    let mut out = Vec::new();
    for port in ports {
        if let Some(w) = &port.when
            && !matches!(ev.value(w), Ok(Value::Bool(true)))
        {
            continue;
        }
        let at = match ev.value(&port.position) {
            Ok(Value::Array(a)) if a.len() == 3 => {
                let n: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
                if n.len() != 3 {
                    continue;
                }
                [n[0], n[1], n[2]]
            }
            _ => continue,
        };
        if !port_reached(at, &boxes) {
            let mut f = base.clone();
            f["kind"] = json!("port-in-the-air");
            f["port"] = json!(port.name);
            f["position"] = json!(at);
            // Low detail is a simplified shape and need not reach its ports: only listed.
            out.push((lod != Lod::Low, f));
        }
    }
    out
}

/// The plan must reach as far as the 3D model does in x and y, and no further (1 cm).
fn check_plan(
    ev: &opo_engine::Evaluated,
    parts: &[Part],
    lod: Lod,
    base: &Value,
) -> Vec<(bool, Value)> {
    let solids = parts.iter().filter(|p| p.kind() == "solid");
    let model = xy_box(
        solids
            .filter_map(|p| bounds(&p.body))
            .flat_map(|(a, b)| [a, b]),
    );
    let (Some(model), Some(plan)) = (model, plan_box(ev, lod)) else {
        return Vec::new();
    };
    let off: Vec<f64> = (0..4).map(|i| plan[i] - model[i]).collect();
    // plan min above model min, or plan max below model max: the plan stops short.
    let short = off[0] > 0.01 || off[1] > 0.01 || -off[2] > 0.01 || -off[3] > 0.01;
    let beyond = -off[0] > 0.01 || -off[1] > 0.01 || off[2] > 0.01 || off[3] > 0.01;
    let mut out = Vec::new();
    if short || beyond {
        let mut f = base.clone();
        f["kind"] = json!(if short { "plan-short" } else { "plan-beyond" });
        f["model"] = json!(model);
        f["plan"] = json!(plan);
        out.push((false, f));
    }
    out
}

/// One entry of the known-overlaps list: an overlap that is not yet fixed.
struct Known {
    id: String,
    a: String,
    b: String,
    /// The largest overlap (m³) listed: the audit fails if it grows.
    m3: f64,
}

/// Parse the known-overlaps list: one entry per line, `object | part | part | cm3 | reason`;
/// blank lines and lines starting with `#` are ignored.
fn parse_known(text: &str) -> Result<Vec<Known>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('|').map(str::trim).collect();
        if f.len() < 5 || f[4].is_empty() {
            return Err(format!(
                "known list line {}: expected `object | part | part | cm3 | reason`",
                n + 1
            ));
        }
        let cm3: f64 = f[3]
            .parse()
            .map_err(|_| format!("known list line {}: '{}' is not a number", n + 1, f[3]))?;
        out.push(Known {
            id: f[0].into(),
            a: f[1].into(),
            b: f[2].into(),
            m3: cm3 * 1e-6,
        });
    }
    Ok(out)
}

/// `opo audit --floor SPEC.json`: the slabs and objects of a `opo scene --view above` spec as
/// solids, checked for shared space. Each slab is built with its top at `floor_z`, each object
/// at its base (placement `at`/`angle` must be zero: the objects stand where they were built).
/// The openings that objects make in slabs (`opened_by`, `slab_cut`, proposal 0068) are cut
/// first, as `opo scene` does. With a top-level `headroom` (metres), each object is also lifted
/// by that height and must still share no space with a slab: the clearance under the slab is
/// nowhere less than the headroom. Parts named Railing, Handrail or Balustrade are left out of
/// that second test (a guard may stand beside the opening). Prints every pair that fails;
/// returns whether none does.
pub fn floor(spec: &Path) -> Result<bool, String> {
    let text = std::fs::read_to_string(spec).map_err(|e| format!("{}: {e}", spec.display()))?;
    let mut j: Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", spec.display()))?;
    crate::slab_cut::resolve(&mut j)?;
    let headroom = j.get("headroom").and_then(Value::as_f64);
    let root = Path::new(j.get("root").and_then(Value::as_str).unwrap_or("."));
    let floor_z = j
        .get("floor_z")
        .and_then(Value::as_f64)
        .ok_or("the spec needs floor_z")?;
    let lib = Library::new(root);
    let obj = |v: Option<&Value>| match v {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let list = |k: &str| {
        j.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let build = |e: &Value, z: f64| -> Result<Vec<Part>, String> {
        // A slab's top is its origin: it is lifted to `z`.
        let folder = e
            .get("folder")
            .and_then(Value::as_str)
            .ok_or("each entry needs a folder")?;
        let t = lib.load(&root.join(folder)).map_err(|e| e.to_string())?;
        let ctx = opo_engine::Context::new();
        let ev = t
            .evaluate_in(
                &lib,
                &obj(e.get("values")),
                &obj(e.get("inputs")),
                None,
                &ctx,
            )
            .map_err(|e| e.to_string())?;
        let lift = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, z],
        ];
        let mut parts: Vec<Part> = ev
            .model(Lod::High)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|p| p.kind() == "solid")
            .collect();
        for p in &mut parts {
            p.body = p.body.transformed(&lift);
        }
        Ok(parts)
    };
    let mut slabs = Vec::new();
    for e in list("elements") {
        slabs.extend(build(&e, floor_z)?);
    }
    let mut clean = true;
    for o in list("objects") {
        if o.get("wall").is_some() || o.get("element").is_some() {
            continue;
        }
        let parts = build(&o, 0.0)?;
        for sp in &slabs {
            for p in &parts {
                match shared(&sp.body, &p.body) {
                    Some(v) if v > OVERLAP => {
                        clean = false;
                        println!("{}: shares {:.3} cm3 with a slab", name(p), v * 1e6);
                    }
                    Some(_) => {}
                    None => {
                        clean = false;
                        println!("{}: could not be measured", name(p));
                    }
                }
            }
        }
        let Some(h) = headroom else { continue };
        let up = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, h],
        ];
        for p in &parts {
            let n = name(p);
            if ["Railing", "Handrail", "Balustrade"]
                .iter()
                .any(|g| n.starts_with(g))
            {
                continue;
            }
            let lifted = p.body.transformed(&up);
            for sp in &slabs {
                match shared(&sp.body, &lifted) {
                    Some(v) if v > OVERLAP => {
                        clean = false;
                        println!(
                            "{n}: less than {h} m under a slab ({:.3} cm3 of it is closer)",
                            v * 1e6
                        );
                    }
                    Some(_) => {}
                    None => {
                        clean = false;
                        println!("{n}: could not be measured against the headroom");
                    }
                }
            }
        }
    }
    println!(
        "{}",
        if clean {
            "no object shares space with a slab"
        } else {
            "overlaps found"
        }
    );
    Ok(clean)
}

/// What `opo audit` checks besides the overlaps of the parts.
#[derive(Clone, Copy, Default)]
pub struct Checks {
    /// Compare each plan with the 3D model.
    pub plans: bool,
    /// Also audit each length at half and twice its value.
    pub sizes: bool,
    /// Check that every connection point lies on drawn geometry.
    pub ports: bool,
    /// Compare the levels of detail with each other.
    pub lods: bool,
    /// Audit a pairwise set of option combinations instead of each option alone.
    pub pairs: bool,
    /// Report empty or missing drawings and settings an elevation does not show.
    pub drawings: bool,
    /// Compare the lines of each elevation with the edges of the 3D.
    pub lines: bool,
    /// Compare the cut of each section with the 3D's cut.
    pub sections: bool,
    /// Compare the cut of each plan with the 3D's cut at the plan height.
    pub plan_cuts: bool,
}

/// Audit the built objects under `root/library/objects` (all, or those named).
/// With `in_scenes`, instead try the hosted objects in walls of several kinds ([`scenes`]).
/// With `sizes`, build only each length at half and twice its default instead.
/// With `plans`, also compare each plan with the 3D model (warnings only: a plan may show
/// clearances, swings and simplified shapes on purpose).
pub fn run(
    root: &Path,
    only: &[String],
    checks: Checks,
    in_scenes: bool,
    known: Option<&Path>,
) -> Result<bool, String> {
    let Checks {
        plans,
        sizes,
        ports,
        lods,
        pairs,
        drawings,
        lines,
        sections,
        plan_cuts,
    } = checks;
    let use_known = known.is_some();
    let known = match known {
        Some(p) => {
            parse_known(&std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?)?
        }
        None => Vec::new(),
    };
    // Largest overlap seen per (object, part, part): what the known list is checked against.
    let mut seen: std::collections::BTreeMap<(String, String, String), f64> = Default::default();
    let built = root.join("library/objects");
    let lib = Library::new(root);
    let mut ids: Vec<String> = std::fs::read_dir(&built)
        .map_err(|e| format!("{}: {e}", built.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|i| only.is_empty() || only.contains(i))
        .collect();
    ids.sort();
    let (mut errors, mut warnings) = (0, 0);
    let mut report = |(is_error, f): (bool, Value)| {
        if is_error && use_known && f["kind"] == "overlap" {
            let key = (
                f["id"].as_str().unwrap_or("").to_string(),
                f["a"].as_str().unwrap_or("").to_string(),
                f["b"].as_str().unwrap_or("").to_string(),
            );
            let v = f["m3"].as_f64().unwrap_or(0.0);
            let e = seen.entry(key).or_insert(0.0);
            *e = e.max(v);
            return;
        }
        if is_error {
            errors += 1;
        } else {
            warnings += 1;
        }
        println!("{} {f}", if is_error { "error" } else { "warning" });
    };
    let mut refused_total = 0_usize;
    for id in ids.iter().filter(|_| !in_scenes) {
        let obj = lib
            .load(&built.join(id))
            .map_err(|e| format!("{id}: {e}"))?;
        let (mut refused, mut audited_variants) = (0_usize, 0_usize);
        let mut default_sig = None;
        if plan_cuts && let Err(e) = check_plan_cuts(&built, id, &obj, &mut report) {
            report((
                true,
                json!({ "kind": "plan-cut-error", "id": id, "message": e }),
            ));
        }
        if sections && let Err(e) = check_sections(&built, id, &obj, &mut report) {
            report((
                true,
                json!({ "kind": "section-cut-error", "id": id, "message": e }),
            ));
        }
        if lines && let Err(e) = check_lines(&built, id, &obj, &mut report) {
            report((
                true,
                json!({ "kind": "elevation-lines-error", "id": id, "message": e }),
            ));
        }
        for (variant, values) in if sizes {
            size_variants(&obj)
        } else if pairs {
            pair_variants(&obj)
        } else {
            variants(&obj)
        } {
            let base = json!({ "id": id, "variant": variant });
            let ev = match obj.evaluate(&lib, &values, &Map::new(), None) {
                Ok(e) => e,
                Err(e) => {
                    let mut f = base;
                    f["kind"] = json!("evaluate-error");
                    f["message"] = json!(e.to_string());
                    report((true, f));
                    continue;
                }
            };
            // A size or option the object's own rules refuse (an error check that does not
            // hold: the side lights leave no room for the leaf) is not a geometry defect: the
            // object says it cannot work there, so it is not audited.
            if refused_by_rules(&ev) {
                refused += 1;
                let mut f = base;
                f["kind"] = json!("variant-refused");
                report((false, f));
                continue;
            }
            audited_variants += 1;
            let mut lod_boxes: Vec<LodBoxes<'static>> = Vec::new();
            for (lod, label) in [
                (Lod::Low, "low"),
                (Lod::Medium, "medium"),
                (Lod::High, "high"),
            ] {
                let mut b = base.clone();
                b["lod"] = json!(label);
                match ev.model(lod) {
                    Ok(parts) => {
                        lod_boxes.push((label, solid_box(&parts), solid_boxes(&parts)));
                        if plans {
                            check_plan(&ev, &parts, lod, &b)
                                .into_iter()
                                .for_each(&mut report);
                        }
                        if ports {
                            check_ports(&ev, &parts, lod, &b)
                                .into_iter()
                                .for_each(&mut report);
                        }
                        if drawings {
                            check_drawings(obj.definition(), &ev, &parts, lod, &b)
                                .into_iter()
                                .for_each(&mut report);
                        }
                        check_unions(&parts, &b).into_iter().for_each(&mut report);
                        check_parts(&parts, &b).into_iter().for_each(&mut report)
                    }
                    Err(e) => {
                        b["kind"] = json!("model-error");
                        b["message"] = json!(e.to_string());
                        report((true, b));
                    }
                }
            }
            if lods {
                check_lod_boxes(&lod_boxes, &base)
                    .into_iter()
                    .for_each(&mut report);
            }
            if drawings && let Some(sig) = drawing_signature(obj.definition(), &ev) {
                match &default_sig {
                    None => default_sig = Some(sig),
                    Some(d) if d.0 != sig.0 && d.1 == sig.1 => {
                        let mut f = base.clone();
                        f["kind"] = json!("setting-not-in-elevation");
                        f["note"] =
                            json!("the 3D changes in width or height, the elevation does not");
                        report((false, f));
                    }
                    _ => {}
                }
            }
        }
        // An object whose rules refuse every variant would look clean: say so.
        if audited_variants == 0 && refused > 0 {
            report((
                true,
                json!({ "kind": "all-variants-refused", "id": id, "refused": refused }),
            ));
        }
        refused_total += refused;
    }
    if in_scenes {
        let hosted: Vec<&String> = ids
            .iter()
            .filter(|i| {
                (i.starts_with("window-") || i.starts_with("door-") || i.starts_with("opening-"))
                    && i.as_str() != "window-roof"
            })
            .collect();
        scenes(&lib, &built, &hosted, &mut report);
        roof_scene(&lib, &built, &mut report);
        curtain_scene(&lib, &built, &mut report);
        stair_scene(&lib, &built, &mut report);
        stair_wall_scene(&lib, &built, &mut report);
        curtain_corner_scene(&lib, &built, &mut report);
        gable_curtain_scene(&lib, &built, &mut report);
        println!(
            "audited {} hosted objects in scenes: {errors} errors, {warnings} warnings",
            hosted.len()
        );
        return Ok(errors == 0);
    }
    // Hosted objects stand in a wall at their defaults: none of their parts may share space
    // with the wall that is left after the opening is cut.
    let hosted: Vec<&String> = ids
        .iter()
        .filter(|i| i.starts_with("window-") || i.starts_with("door-") || i.starts_with("opening-"))
        .collect();
    for wall in ["wall-block", "wall-brick-cavity", "wall-stud-partition"] {
        let Ok(w) = lib.load(&built.join(wall)) else {
            continue;
        };
        let path = Map::from_iter([("path".to_string(), json!([[0.0, 0.0], [6.0, 0.0]]))]);
        let Ok(wev) = w.evaluate(&lib, &Map::new(), &path, None) else {
            continue;
        };
        let Ok(provides) = wev.provides() else {
            continue;
        };
        for id in &hosted {
            let Ok(o) = lib.load(&built.join(id.as_str())) else {
                continue;
            };
            let Ok(oev) = o.evaluate(&lib, &Map::new(), &Map::new(), Some(&provides)) else {
                continue;
            };
            let Ok(scene) = build_scene(&[&wev], &[Placement::new(&oev, 0, 2.5)], Lod::High) else {
                continue;
            };
            for p in scene.objects[0]
                .parts
                .iter()
                .filter(|p| p.kind() == "solid")
            {
                match shared(&scene.walls[0].body, &p.body) {
                    Some(v) if v > OVERLAP => {
                        let f = json!({ "kind": "part-in-wall", "id": id, "wall": wall, "part": name(p), "m3": v });
                        report((true, f));
                    }
                    Some(_) => {}
                    None => report((
                        true,
                        json!({ "kind": "unmeasured", "id": id, "wall": wall, "part": name(p) }),
                    )),
                }
            }
        }
    }
    if use_known {
        for ((id, a, b), v) in &seen {
            let entry = known.iter().find(|k| &k.id == id && &k.a == a && &k.b == b);
            match entry {
                None => {
                    errors += 1;
                    println!(
                        "error {}",
                        json!({ "kind": "overlap", "id": id, "a": a, "b": b, "m3": v })
                    );
                }
                Some(k) if *v > k.m3 * 1.01 + 1e-9 => {
                    errors += 1;
                    println!(
                        "error {}",
                        json!({ "kind": "overlap-grew", "id": id, "a": a, "b": b, "m3": v, "listed": k.m3 })
                    );
                }
                Some(_) => warnings += 1,
            }
        }
        for k in &known {
            let audited = ids.contains(&k.id);
            if audited && !seen.contains_key(&(k.id.clone(), k.a.clone(), k.b.clone())) {
                errors += 1;
                println!(
                    "error {}",
                    json!({ "kind": "known-overlap-fixed", "id": k.id, "a": k.a, "b": k.b,
                            "message": "no longer overlaps: remove it from the known list" })
                );
            }
        }
    }
    println!(
        "audited {} objects: {errors} errors, {warnings} warnings; {} pairs measured, {} not measured; {refused_total} sizes or options skipped because the object's own rules refuse them (listed as variant-refused)",
        ids.len(),
        MEASURED.load(Ordering::Relaxed),
        UNMEASURED.load(Ordering::Relaxed)
    );
    Ok(errors == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_members_that_share_space_are_found() {
        // Two boxes sharing 0.5 x 1 x 1 = 0.5 m3, and two crossing round bars sharing space.
        let boxes = Body::Union {
            of: vec![
                Body::cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
                Body::cuboid([0.5, 0.0, 0.0], [1.5, 1.0, 1.0]),
            ],
        };
        let apart = Body::Union {
            of: vec![
                Body::cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
                Body::cuboid([2.0, 0.0, 0.0], [3.0, 1.0, 1.0]),
            ],
        };
        let found = |b: Body| -> Vec<(bool, Value)> {
            let part = Part::new(b).with_part("P");
            check_unions(&[part], &json!({}))
        };
        let hit = found(boxes);
        assert_eq!(hit.len(), 1);
        assert!((hit[0].1["m3"].as_f64().unwrap() - 0.5).abs() < 1e-9);
        assert!(found(apart).is_empty());
    }

    #[test]
    fn a_pairwise_set_covers_every_pair_of_values_and_is_smaller_than_all_combinations() {
        let sizes = [3, 2, 4, 2, 3];
        let rows = pairwise_rows(&sizes);
        for i in 0..sizes.len() {
            for j in i + 1..sizes.len() {
                for a in 0..sizes[i] {
                    for b in 0..sizes[j] {
                        assert!(rows.iter().any(|r| r[i] == a && r[j] == b), "{i}{a} {j}{b}");
                    }
                }
            }
        }
        assert!(rows.len() < 3 * 2 * 4 * 2 * 3 / 2, "{} rows", rows.len());
        assert_eq!(pairwise_rows(&[]), Vec::<Vec<usize>>::new());
    }

    #[test]
    fn levels_of_detail_that_differ_in_size_or_place_are_found() {
        let b = |lo: [f64; 3], hi: [f64; 3]| -> Option<Bounds> { Some((lo, hi)) };
        let same = [
            ("low", b([0.0; 3], [1.0, 1.0, 2.0]), vec![]),
            ("medium", b([0.002; 3], [1.0, 1.0, 2.004]), vec![]),
            ("high", b([0.0; 3], [1.0, 1.0, 2.0]), vec![]),
        ];
        assert!(check_lod_boxes(&same, &json!({})).is_empty());
        let taller = [
            ("low", b([0.0; 3], [1.0, 1.0, 2.0]), vec![]),
            (
                "medium",
                b([0.0; 3], [1.0, 1.0, 2.9]),
                vec![("Mast".to_string(), ([0.0; 3], [1.0, 1.0, 2.9]))],
            ),
            ("high", None, vec![]),
        ];
        let hit = check_lod_boxes(&taller, &json!({}));
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].1["axis"], "z");
        assert!((hit[0].1["difference_m"].as_f64().unwrap() - 0.9).abs() < 1e-9);
        assert!(!hit[0].0, "only a warning");
        assert_eq!(hit[0].1["second_parts_outside_first"], json!(["Mast"]));
    }

    #[test]
    fn a_port_in_the_air_is_found_and_one_at_a_hollow_opening_is_not() {
        // A plenum box drawn at 0..0.3 and a short duct stub above it: the port at the stub's
        // end is reached, one 5 cm above the stub is in the air, and the 1 mm margin holds.
        let boxes: Vec<Bounds> = vec![
            ([0.0, 0.0, 0.0], [0.3, 0.3, 0.2]),
            ([0.1, 0.1, 0.2], [0.2, 0.2, 0.35]),
        ];
        assert!(port_reached([0.15, 0.15, 0.35], &boxes));
        assert!(port_reached([0.15, 0.15, 0.3509], &boxes));
        assert!(!port_reached([0.15, 0.15, 0.4], &boxes));
        assert!(!port_reached([0.15, 0.15, 0.4], &[]));
    }

    #[test]
    fn a_bend_with_a_hollow_section_is_cut_into_pieces_of_its_own_volume() {
        // A rectangular duct bend: a 0.3 x 0.2 section with a 2 mm wall, turned 90 degrees about
        // an upright axis 0.45 m from it (the duct-bend object's sheet metal).
        let rect = |x0: f64, x1: f64, z0: f64, z1: f64| {
            opo_recipe::exact::Loop::polygon(&[
                [0.0, x0, z0],
                [0.0, x1, z0],
                [0.0, x1, z1],
                [0.0, x0, z1],
            ])
        };
        let bend = Body::Revolution {
            outer: rect(-0.15, 0.15, 2.5, 2.7),
            holes: vec![rect(-0.148, 0.148, 2.502, 2.698)],
            center: [0.0, 0.45, 2.6],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise: 0.0,
        };
        let pieces = revolution_pieces(&bend).expect("a hollow bend is cut into pieces");
        let by_pieces: f64 = pieces.iter().map(Convex::volume).sum();
        let exact = bend.volume();
        assert!(exact > 0.0, "{exact}");
        assert!(
            (by_pieces - exact).abs() < 0.03 * exact,
            "{by_pieces} against {exact}"
        );
    }

    #[test]
    fn the_pieces_measure_agrees_with_the_engines_exact_volume() {
        // Two cut boxes that overlap by 0.5 x 1 x 1 = 0.5 m³: the exact volume of the first
        // minus the second, and the sum of their convex pieces, must give the same share.
        let a = Body::Difference {
            from: Box::new(Body::cuboid([0.0, 0.0, 0.0], [2.0, 1.0, 1.0])),
            minus: vec![Body::cuboid([0.0, 0.0, 0.0], [0.5, 1.0, 0.5])],
        };
        let b = Body::cuboid([1.5, 0.0, 0.0], [2.5, 1.0, 1.0]);
        let exact = a.volume()
            - Body::Difference {
                from: Box::new(a.clone()),
                minus: vec![b.clone()],
            }
            .exact_volume()
            .unwrap();
        let (pa, pb) = (pieces(&a).unwrap(), pieces(&b).unwrap());
        let by_pieces: f64 = pa
            .iter()
            .flat_map(|x| pb.iter().filter_map(|y| x.meet(y)))
            .map(|m| m.volume())
            .sum();
        assert!((exact - 0.5).abs() < 1e-9, "exact {exact}");
        assert!(
            (by_pieces - exact).abs() < 1e-9,
            "pieces {by_pieces} exact {exact}"
        );
        assert!((measure(&a, &b).unwrap() - exact).abs() < 1e-9);
    }

    #[test]
    fn the_box_of_a_cut_body_is_the_box_of_what_is_left() {
        // A member 3 m long with its last metre cut away: it ends at 2, not at the 3 of the
        // body it is cut from (a mitred rail is longer before its cut).
        let cut = Body::Difference {
            from: Box::new(Body::cuboid([0.0, 0.0, 0.0], [3.0, 0.1, 0.1])),
            minus: vec![Body::cuboid([2.0, -1.0, -1.0], [4.0, 1.0, 1.0])],
        };
        let (lo, hi) = bounds(&cut).unwrap();
        assert!(
            (lo[0]).abs() < 1e-9 && (hi[0] - 2.0).abs() < 1e-9,
            "{lo:?} {hi:?}"
        );
    }

    #[test]
    fn a_notch_wider_than_its_board_is_an_open_slit() {
        // A wall 0.2 thick, an opening from z 0.9 with a notch under it for a sill board.
        let plain = Body::cuboid([0.0, -0.1, 0.0], [4.0, 0.1, 3.0]);
        let cut = |notch: [f64; 2]| Body::Difference {
            from: Box::new(plain.clone()),
            minus: vec![
                Body::cuboid([1.0, -0.2, 0.9], [2.0, 0.2, 2.0]),
                Body::cuboid([notch[0], -0.2, 0.87], [notch[1], 0.2, 0.9]),
            ],
        };
        let frame = Body::cuboid([1.0, -0.05, 0.9], [2.0, 0.05, 2.0]);
        let board = Body::cuboid([0.97, -0.1, 0.87], [2.03, 0.1, 0.9]);
        let parts = |b: &Body, f: &Body| {
            vec![
                ("Frame/x".to_string(), f.clone()),
                ("Sill/x".to_string(), b.clone()),
            ]
        };
        // The notch is as wide as the board: nothing is open.
        let ok = parts(&board, &frame);
        let named: Vec<(String, &Body)> = ok.iter().map(|(n, b)| (n.clone(), b)).collect();
        let v = slit_under_sill(&plain, &cut([0.97, 2.03]), &named).unwrap();
        assert!(v.abs() < 1e-9, "{v}");
        // The notch is 2 cm wider on each side: 2 x 0.02 x 0.2 x 0.03 is open.
        let v = slit_under_sill(&plain, &cut([0.95, 2.05]), &named).unwrap();
        assert!((v - 2.0 * 0.02 * 0.2 * 0.03).abs() < 1e-9, "{v}");
        // An object with no sill board has nothing to measure.
        let low = Body::cuboid([1.0, -0.05, 0.0], [2.0, 0.05, 2.0]);
        let floor = vec![("Frame/x".to_string(), &low)];
        assert!(slit_under_sill(&plain, &cut([0.97, 2.03]), &floor).is_none());
    }

    #[test]
    fn a_size_the_objects_own_rules_refuse_is_not_audited() {
        // The example door refuses a leaf under 400 mm (an error check): a 0.3 m door is not a
        // geometry defect to report, a 0.9 m one is audited.
        let spec = std::env::var_os("OPO_SPEC_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"));
        let folder = spec.join("conformance/fixtures/examples/door/single-swing-door");
        if !folder.exists() {
            return;
        }
        let lib = Library::new(&spec.join("conformance/fixtures"));
        let door = lib.load(&folder).unwrap();
        let values = |w: f64| Map::from_iter([("nominal_width".to_string(), json!(w))]);
        let narrow = door
            .evaluate(&lib, &values(0.3), &Map::new(), None)
            .unwrap();
        assert!(refused_by_rules(&narrow));
        let normal = door
            .evaluate(&lib, &values(0.9), &Map::new(), None)
            .unwrap();
        assert!(!refused_by_rules(&normal));
    }

    #[test]
    fn the_known_list_is_read_with_its_reasons() {
        let k =
            parse_known("# c\n\nstair | Railing/steel | Step/oak | 12.5 | posts set into steps\n")
                .unwrap();
        assert_eq!(
            (k[0].id.as_str(), k[0].a.as_str(), k[0].b.as_str()),
            ("stair", "Railing/steel", "Step/oak")
        );
        assert!((k[0].m3 - 12.5e-6).abs() < 1e-12);
        assert!(
            parse_known("stair | a | b | 1 |").is_err(),
            "a reason is required"
        );
        assert!(parse_known("stair | a | b | many | why").is_err());
    }

    #[test]
    fn two_boxes_that_share_space_are_found() {
        let a = Body::cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        let b = Body::cuboid([0.5, 0.0, 0.0], [1.5, 1.0, 1.0]);
        let c = Body::cuboid([1.0, 0.0, 0.0], [2.0, 1.0, 1.0]);
        let v = shared(&a, &b).unwrap();
        assert!((v - 0.5).abs() < 1e-9, "{v}");
        // Boxes that only touch share nothing, and their boxes are 0 apart.
        assert!(shared(&a, &c).unwrap().abs() < 1e-9);
        assert!(gap(&bounds(&a).unwrap(), &bounds(&c).unwrap()).abs() < 1e-12);
        assert!(gap(&bounds(&a).unwrap(), &bounds(&b).unwrap()) < 0.0);
    }

    #[test]
    fn a_wall_with_an_opening_can_be_measured() {
        // A wall with a hole through it (a difference cannot be cut from) and a box that
        // stands 1 cm in it.
        let wall = Body::Difference {
            from: Box::new(Body::cuboid([0.0, 0.0, 0.0], [4.0, 0.3, 3.0])),
            minus: vec![Body::cuboid([1.0, -1.0, 0.0], [2.0, 1.0, 2.0])],
        };
        let frame = Body::cuboid([0.99, 0.0, 0.0], [1.0, 0.3, 2.0]);
        let v = shared(&wall, &frame).unwrap();
        assert!((v - 0.01 * 0.3 * 2.0).abs() < 1e-9, "{v}");
        let clear = Body::cuboid([1.0, 0.0, 0.0], [2.0, 0.3, 2.0]);
        assert!(shared(&wall, &clear).unwrap().abs() < 1e-9);
    }

    #[test]
    fn overlapping_pieces_of_a_union_are_counted_once() {
        // Two boxes that overlap by 0.5 and a wall with a hole, so the measure goes by pieces:
        // the union is 3 long, and the box cut through it shares 3 x 0.2 x 1 with it.
        let union = Body::Union {
            of: vec![
                Body::cuboid([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]),
                Body::cuboid([1.5, 0.0, 0.0], [3.0, 1.0, 1.0]),
            ],
        };
        let wall = Body::Difference {
            from: Box::new(Body::cuboid([-1.0, 0.0, 0.0], [4.0, 0.2, 1.0])),
            minus: vec![Body::cuboid([5.0, 0.0, 0.0], [6.0, 1.0, 1.0])],
        };
        let hole = Body::Difference {
            from: Box::new(wall),
            minus: vec![Body::cuboid([-2.0, -1.0, 2.0], [-1.0, 1.0, 3.0])],
        };
        let v = shared(&hole, &union).unwrap();
        assert!((v - 3.0 * 0.2 * 1.0).abs() < 1e-9, "{v}");
    }

    #[test]
    fn revolutions_and_lofts_are_measured_by_pieces() {
        let ring = Body::Revolution {
            outer: opo_engine::Loop::polygon(&[
                [1.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [2.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
            ]),
            holes: vec![],
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 360.0,
            rise: 0.0,
        };
        let v: f64 = pieces(&ring).unwrap().iter().map(Convex::volume).sum();
        let exact = std::f64::consts::PI * 3.0;
        assert!((v - exact).abs() / exact < 0.02, "{v} {exact}");
        // A box as a loft, against a box that shares half of it.
        let sq = |z: f64| vec![[0.0, 0.0, z], [1.0, 0.0, z], [1.0, 1.0, z], [0.0, 1.0, z]];
        let loft = Body::Loft {
            sections: vec![sq(0.0), sq(1.0)],
        };
        let half = Body::cuboid([0.5, 0.0, 0.0], [1.5, 1.0, 1.0]);
        let s = shared(&loft, &half).unwrap();
        assert!((s - 0.5).abs() < 1e-9, "{s}");
    }

    #[test]
    fn a_round_bar_turned_a_short_way_is_measured() {
        // A 25 mm bar swept 20 degrees about an axis 1 m away: a round bar of a spiral handrail.
        let bar = Body::Revolution {
            outer: opo_engine::Loop::circle([0.5, 1.0], 0.0125, 0.0),
            holes: vec![],
            center: [0.0; 3],
            axis: [1.0, 0.0, 0.0],
            angle: 20.0,
            rise: 0.0,
        };
        let v: f64 = pieces(&bar)
            .expect("a thin round bar has pieces")
            .iter()
            .map(Convex::volume)
            .sum();
        let exact = std::f64::consts::PI * 0.0125f64.powi(2) * 1.0 * 20f64.to_radians();
        assert!((v - exact).abs() / exact < 0.03, "{v} {exact}");
    }

    #[test]
    fn a_cone_of_a_curved_roof_has_pieces_a_section_can_cut() {
        // The corner of a roof: a parallelogram profile turned 90 degrees about the corner's
        // centre, as `layer_cones` of roof-pitched makes it.
        let cone = Body::Revolution {
            outer: opo_engine::Loop::polygon(&[
                [0.0, 0.0, 1.2],
                [1.0, 0.0, 0.6],
                [1.0, 0.0, 0.2],
                [0.0, 0.0, 0.8],
            ]),
            holes: vec![],
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise: 0.0,
        };
        let p = revolution_pieces(&cone).unwrap();
        let v: f64 = p.iter().map(Convex::volume).sum();
        assert!((v - cone.volume()).abs() / cone.volume() < 0.02, "{v}");
        // A vertical plane through the cone's centre cuts it in a flat parallelogram.
        let cut: Vec<_> = p
            .iter()
            .filter_map(|c| c.section([0.0, 1.0, 0.0], 0.5))
            .collect();
        assert!(!cut.is_empty());
    }

    #[test]
    fn a_part_that_floats_is_a_warning_and_an_overlap_an_error() {
        let part = |lo: [f64; 3], hi: [f64; 3]| Part::new(Body::cuboid(lo, hi)).with_part("P");
        let base = json!({ "id": "t" });
        let touching = [
            part([0.0; 3], [1.0; 3]),
            part([1.0, 0.0, 0.0], [2.0, 1.0, 1.0]),
        ];
        assert!(check_parts(&touching, &base).is_empty());
        let apart = [
            part([0.0; 3], [1.0; 3]),
            part([2.0, 0.0, 0.0], [3.0, 1.0, 1.0]),
        ];
        let f = check_parts(&apart, &base);
        assert!(f.len() == 1 && !f[0].0 && f[0].1["kind"] == "floating");
        // The finding says how far apart the closest two groups are.
        assert!((f[0].1["nearest_gap_m"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        let over = [
            part([0.0; 3], [1.0; 3]),
            part([0.5, 0.0, 0.0], [1.5, 1.0, 1.0]),
        ];
        let f = check_parts(&over, &base);
        assert!(f.len() == 1 && f[0].0 && f[0].1["kind"] == "overlap");
    }

    /// A round area (a table top) reaches its whole circle in plan, not nothing.
    #[test]
    fn a_circle_area_gives_its_whole_box() {
        let top = opo_engine::Profile::Area {
            outer: opo_engine::Loop::circle([0.0, 0.8], 0.8, 0.0),
            holes: Vec::new(),
        };
        assert!(top.to_polygons().is_none(), "a circle is not made of lines");
        let b = xy_box(profile_points(&top).into_iter()).unwrap();
        for (got, want) in b.iter().zip([-0.8, 0.0, 0.8, 1.6]) {
            assert!((got - want).abs() < 1e-9, "box {b:?}");
        }
    }

    /// A union counts every part; a difference its first.
    #[test]
    fn a_union_counts_every_part() {
        let disc = |x: f64| opo_engine::Profile::Area {
            outer: opo_engine::Loop::circle([x, 0.0], 0.5, 0.0),
            holes: Vec::new(),
        };
        let both = opo_engine::Profile::Union {
            of: vec![disc(0.0), disc(2.0)],
        };
        let b = xy_box(profile_points(&both).into_iter()).unwrap();
        assert!(
            (b[0] + 0.5).abs() < 1e-9 && (b[2] - 2.5).abs() < 1e-9,
            "box {b:?}"
        );
        let cut = opo_engine::Profile::Difference {
            from: Box::new(disc(0.0)),
            minus: vec![disc(2.0)],
        };
        let b = xy_box(profile_points(&cut).into_iter()).unwrap();
        assert!((b[2] - 0.5).abs() < 1e-9, "box {b:?}");
    }

    /// The x-z signature ignores depth: moving a part in y does not change it, moving it in x does.
    #[test]
    fn the_elevation_signature_ignores_depth() {
        let at = |x: f64, y: f64| {
            vec![Part::new(Body::cuboid([x, y, 0.0], [x + 1.0, y + 1.0, 1.0])).with_part("P")]
        };
        assert_eq!(xz_signature(&at(0.0, 0.0)), xz_signature(&at(0.0, 2.0)));
        assert_ne!(xz_signature(&at(0.0, 0.0)), xz_signature(&at(0.5, 0.0)));
    }

    /// Two rings that touch at exactly one radius share no volume, whether each is a revolution
    /// or an extrusion of circles; mixed, the measure may show a sliver, which the error margin
    /// of two curved parts covers (a frame and its stop on one arc).
    #[test]
    fn rings_that_touch_at_one_radius_share_nothing_within_the_margin() {
        use opo_engine::Loop;
        let revolved = |r0: f64, r1: f64| Body::Revolution {
            outer: Loop::polygon(&[
                [r0, 0.0, 0.0],
                [r1, 0.0, 0.0],
                [r1, 0.0, 0.1],
                [r0, 0.0, 0.1],
            ]),
            holes: Vec::new(),
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            angle: 360.0,
            rise: 0.0,
        };
        let extruded = |r0: f64, r1: f64| Body::Extrusion {
            outer: Loop::circle([0.0, 0.0], r1, 0.0),
            holes: vec![Loop::circle([0.0, 0.0], r0, 0.0)],
            direction: [0.0, 0.0, 0.1],
        };
        for (name, a, b) in [
            ("revolved, extruded", revolved(0.9, 1.0), extruded(1.0, 1.1)),
            ("extruded, revolved", extruded(0.9, 1.0), revolved(1.0, 1.1)),
            ("both revolved", revolved(0.9, 1.0), revolved(1.0, 1.1)),
            ("both extruded", extruded(0.9, 1.0), extruded(1.0, 1.1)),
        ] {
            let v = shared(&a, &b).expect("measured");
            assert!(
                v <= error_margin(&a, &b),
                "{name}: share {v} over the margin {}",
                error_margin(&a, &b)
            );
        }
        // A ring that really sits 5 mm into the other is not hidden by the margin.
        let (a, b) = (revolved(0.9, 1.0), extruded(0.995, 1.1));
        let v = shared(&a, &b).expect("measured");
        assert!(
            v > error_margin(&a, &b),
            "share {v}, margin {}",
            error_margin(&a, &b)
        );
    }

    /// A line is covered where another passes within the distance, and uncovered where none
    /// does: 1 m of a 2 m line has a line 5 mm from it, the rest has none.
    #[test]
    fn uncovered_length_is_what_no_line_is_near() {
        let long = [[[0.0, 0.0], [2.0, 0.0]]];
        let near = SegmentIndex::new(&[[[0.0, 0.005], [1.0, 0.005]]], 0.02);
        let (missing, b) = uncovered(&long, &near, 0.015);
        assert!((missing - 1.0).abs() < 0.02, "missing {missing}");
        assert!(b.is_some_and(|b| b[0] > 0.9), "box {b:?}");
        let far = SegmentIndex::new(&[[[0.0, 0.05], [2.0, 0.05]]], 0.02);
        assert!((uncovered(&long, &far, 0.015).0 - 2.0).abs() < 0.02);
        let same = SegmentIndex::new(&long, 0.02);
        assert!(uncovered(&long, &same, 0.015).0 < 1e-9);
    }
}
