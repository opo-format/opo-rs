//! Added and subtracted solids (proposal 0047): an optional ordered list on a wall, a slab or a
//! roof, applied after the recipe.
//!
//! The list is the value of a slot of type `solid_list`: `[{op, solid}, ...]` with `op` either
//! `add` or `subtract` and `solid` an exact solid given inline, in the form `opo exact` writes
//! it ([`Body`] as JSON). Each entry works on the result of the entries before it. The body of
//! the object, and its layer solids (the items with `role: layer_solid`), are rebuilt from it:
//!
//! - **Exact form.** The result is written in the *last writer wins* form: every part of the
//!   body, and every added solid, is cut by the later entries that overlap it, so the terms
//!   never overlap, and a union of them has the volume of its parts. A subtract is a
//!   difference; an add is a union.
//! - **Mesh form** (drawings, sections, baked geometry): the boundary of the same pieces, made
//!   of the convex pieces of [`crate::convex`], one closed mesh for each body of the recipe.
//! - **Layer solids** follow the subtracts only. An added solid is not a layer.
//!
//! Supported: bodies and solids made of extrusions of flat loops of straight edges (with holes),
//! and unions and differences of them; and the right circular cylinder (a circle pulled along
//! its axis, as `opo exact` writes a round bar) as an inline solid, where the engine can measure
//! the result exactly: a round hole that passes right through the body and its layers, or a
//! round bar that does not overlap the body (see [`strict_volume`]). Drawings and meshes show a
//! cylinder as chords ([`CHORDS`]); its exact solid and every volume stay exact. An inline solid
//! that is a revolution, a loft body, a face or has any other curved edge is refused, with the
//! reason and its position in the list; so is a solid that is not closed. A refused entry is left out: the body is as it was before it. When the
//! body of the object cannot be handled (curved edges, for example) every entry is refused.
//! Nothing ever stands in as a mesh (decision 0029).

use std::collections::HashMap;

use geo::orient::{Direction, Orient};
use geo::{Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon};
use opo_feel::{Env, Value};
use opo_model::{SlotType, TypeDefinition};
use serde_json::Value as Json;

use crate::convex::Convex;
use crate::exact::{Body, Exact};
use crate::geometry::{Geometry, Shape, Solid, flatten, list_value};

type V = [f64; 3];

/// A volume smaller than this, in m³, is no overlap: the solids only touch.
const TOUCH: f64 = 1e-10;
/// A gap in a loop larger than this, in metres, makes the loop open.
const CLOSED: f64 = 1e-6;
/// Largest distance of a corner from the plane of its loop, in metres.
const FLAT: f64 = 1e-7;
/// Chords of a circle in a drawing or a mesh (never in a measure).
pub const CHORDS: usize = 64;

/// What an entry does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// The solid is united into the body.
    Add,
    /// The solid is taken out of the body.
    Subtract,
}

impl Op {
    fn word(self) -> &'static str {
        match self {
            Op::Add => "add",
            Op::Subtract => "subtract",
        }
    }
}

/// One valid entry of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Position in the list, from 1.
    pub position: usize,
    /// Add or subtract.
    pub op: Op,
    /// The solid.
    pub solid: Body,
}

/// Read a list: its valid entries, and one message for each entry that is not valid (naming
/// its position and why, and saying it is left out). A missing list (`null`) or an empty one
/// is no entries and no messages.
pub fn parse(list: &Json) -> (Vec<Entry>, Vec<String>) {
    let items = match list {
        Json::Null => return (Vec::new(), Vec::new()),
        Json::Array(a) => a,
        _ => {
            return (
                Vec::new(),
                vec![
                    "solids: the list is not a list of {op, solid} entries; nothing is applied"
                        .to_string(),
                ],
            );
        }
    };
    let (mut entries, mut problems) = (Vec::new(), Vec::new());
    for (i, item) in items.iter().enumerate() {
        let position = i + 1;
        let fail = |op: Option<Op>, why: String| {
            let what = op.map_or(String::new(), |o| format!(" ({})", o.word()));
            format!("solids: entry {position}{what}: {why}; the entry is left out")
        };
        let Some(obj) = item.as_object() else {
            problems.push(fail(None, "it is not an object {op, solid}".into()));
            continue;
        };
        let op = match obj.get("op").and_then(Json::as_str) {
            Some("add") => Op::Add,
            Some("subtract") => Op::Subtract,
            Some(other) => {
                problems.push(fail(
                    None,
                    format!("op is \"{other}\", it must be \"add\" or \"subtract\""),
                ));
                continue;
            }
            None => {
                problems.push(fail(None, "it has no op (\"add\" or \"subtract\")".into()));
                continue;
            }
        };
        let Some(solid) = obj.get("solid").filter(|s| !s.is_null()) else {
            problems.push(fail(Some(op), "it has no solid".into()));
            continue;
        };
        let mut solid = solid.clone();
        integral(&mut solid);
        let body: Body = match serde_json::from_value(solid) {
            Ok(b) => b,
            Err(e) => {
                problems.push(fail(
                    Some(op),
                    format!("the solid is not in the form `opo exact` writes ({e})"),
                ));
                continue;
            }
        };
        match validate(&body) {
            Ok(()) => entries.push(Entry {
                position,
                op,
                solid: body,
            }),
            Err(why) => problems.push(fail(Some(op), why)),
        }
    }
    (entries, problems)
}

/// Numbers that are whole are written as integers: a list that went through formulas has every
/// number as a float (`degree: 1.0`), and a degree is an integer.
fn integral(j: &mut Json) {
    match j {
        Json::Number(n) => {
            if let Some(f) = n.as_f64() {
                if n.is_f64() && f.fract() == 0.0 && f.abs() < 9.0e15 {
                    *j = Json::from(f as i64);
                }
            }
        }
        Json::Array(a) => a.iter_mut().for_each(integral),
        Json::Object(o) => o.values_mut().for_each(integral),
        _ => {}
    }
}

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len(a: V) -> f64 {
    dot(a, a).sqrt()
}
fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Whether an inline solid is one the list can use: a closed extrusion of straight, flat
/// loops, or a union of such. The reason is in words for the user.
fn validate(body: &Body) -> Result<(), String> {
    match body {
        Body::Extrusion {
            outer,
            holes,
            direction,
        } => {
            if direction.iter().any(|x| !x.is_finite()) {
                return Err("the extrusion direction is not a number".into());
            }
            if outer
                .0
                .iter()
                .chain(holes.iter().flat_map(|h| h.0.iter()))
                .any(|c| !(c.degree == 1 && c.points.len() == 2))
            {
                return cylinder(outer, holes, direction).map(|_| ());
            }
            let mut corners: Vec<V> = Vec::new();
            for (what, l) in
                std::iter::once(("outer", outer)).chain(holes.iter().map(|h| ("hole", h)))
            {
                check_loop(what, &l.0)?;
                corners.extend(l.0.iter().map(|c| c.points[0]));
            }
            let n = outer.vector_area();
            if len(n) < 1e-12 {
                return Err("the outer outline encloses no area".into());
            }
            let n = scale(n, 1.0 / len(n));
            if let Some(p) = corners
                .iter()
                .find(|p| dot(sub(**p, corners[0]), n).abs() > FLAT)
            {
                return Err(format!(
                    "the outline is not flat (the corner {p:?} is off its plane)"
                ));
            }
            if dot(*direction, n).abs() < 1e-9 {
                return Err(
                    "the solid has no thickness: its direction lies in the plane of its outline, \
                     or is zero (it is not closed)"
                        .into(),
                );
            }
            Ok(())
        }
        Body::Union { of } => {
            if of.is_empty() {
                return Err("the union has no solids".into());
            }
            of.iter().try_for_each(validate)
        }
        Body::Difference { .. } => Err(
            "a solid that is itself a difference is not supported in a list yet; give its \
             parts as separate entries"
                .into(),
        ),
        Body::Revolution {
            outer,
            holes,
            center,
            axis,
            angle,
            rise,
        } => {
            let finite = center
                .iter()
                .chain(axis)
                .chain([angle, rise])
                .all(|x| x.is_finite())
                && outer
                    .0
                    .iter()
                    .chain(holes.iter().flat_map(|h| h.0.iter()))
                    .all(|c| c.points.iter().flatten().all(|x| x.is_finite()));
            if !finite {
                return Err("the revolution has a number that is not finite".into());
            }
            if rise.abs() > 1e-12 {
                return Err(
                    "a revolution that rises (a helix) is not supported in a list yet".into(),
                );
            }
            if *angle <= 0.0 || *angle > 360.0 + 1e-9 {
                return Err("the revolution turns by an angle outside 0 to 360 degrees".into());
            }
            if len(*axis) < 1e-12 {
                return Err("the revolution has no axis".into());
            }
            Ok(())
        }
        Body::Loft { .. } => Err(
            "a loft body is not supported in a list yet (extrusions with straight edges, and \
             unions of them, are)"
                .into(),
        ),
        Body::FlatSolid { .. } | Body::Polyhedron { .. } => Err(
            "a polyhedron is not supported in a list yet (extrusions with straight edges, and \
             unions of them, are)"
                .into(),
        ),
        Body::SpiralStep { .. } => Err(
            "a spiral step is not supported in a list yet (extrusions with straight edges, and \
             unions of them, are)"
                .into(),
        ),
        Body::Face { .. } => Err("a face has no volume: it is not a solid".into()),
    }
}

/// The corners of a right circular cylinder as `CHORDS` chords, and the direction it is pulled
/// along; the reason in words if the solid is not a right circular cylinder (as `opo exact`
/// writes a round bar: a circle pulled along its axis).
fn cylinder(
    outer: &crate::exact::Loop,
    holes: &[crate::exact::Loop],
    direction: &V,
) -> Result<(Vec<V>, V), String> {
    let c = crate::exact::right_cylinder(outer, holes, direction)?;
    Ok((c.ring(CHORDS, false), *direction))
}

/// Whether a solid has a round part (a cylinder, which the list keeps exact and draws as chords).
fn has_round(body: &Body) -> bool {
    match body {
        Body::Extrusion { outer, holes, .. } => outer
            .0
            .iter()
            .chain(holes.iter().flat_map(|h| h.0.iter()))
            .any(|c| !(c.degree == 1 && c.points.len() == 2)),
        Body::Union { of } => of.iter().any(has_round),
        Body::Difference { from, minus } => has_round(from) || minus.iter().any(has_round),
        // A revolution (a wedge of a cone, say) is kept exact and drawn as facets.
        Body::Revolution { .. } => true,
        _ => false,
    }
}

/// The volume of a solid, or why it cannot be measured exactly. A union adds its parts; a
/// difference is measured by [`Body::exact_volume`], which refuses a round cutter that does not
/// pass right through the body, and cutters that share space when one of them is round. Unlike
/// [`Body::volume`] it never falls back to an approximation.
pub fn strict_volume(body: &Body) -> Result<f64, String> {
    match body {
        Body::Union { of } => of.iter().map(strict_volume).sum(),
        Body::Difference { minus, .. } => {
            // A round cutter is measured by itself (its length inside the body): it must not
            // share space with another cutter, or that space would be taken twice.
            let mut cutters: Vec<&Body> = Vec::new();
            let mut stack: Vec<&Body> = minus.iter().collect();
            while let Some(m) = stack.pop() {
                match m {
                    Body::Union { of } => stack.extend(of.iter()),
                    other => cutters.push(other),
                }
            }
            for (i, r) in cutters.iter().enumerate().filter(|(_, c)| has_round(c)) {
                let rp = pieces(r)?;
                for (j, o) in cutters.iter().enumerate().filter(|(j, _)| *j != i) {
                    let _ = j;
                    // A wedge of a cone may share space with a straight cutter: it takes out
                    // only what the straight cutters leave (measured exactly in `exact_volume`).
                    if matches!(r, Body::Revolution { .. }) && !has_round(o) {
                        continue;
                    }
                    if overlap(&rp, &pieces(o)?) {
                        return Err(
                            "a round solid that shares space with another cutter is not \
                                    measured exactly"
                                .into(),
                        );
                    }
                }
            }
            body.exact_volume()
        }
        other => Ok(other.volume()),
    }
}

/// A loop of straight edges that closes on itself.
fn check_loop(what: &str, curves: &[crate::exact::NurbsCurve]) -> Result<(), String> {
    for (i, c) in curves.iter().enumerate() {
        if c.degree != 1 || c.points.len() != 2 {
            return Err(format!(
                "edge {} of the {what} outline is curved: only straight edges are supported in a \
                 list yet",
                i + 1
            ));
        }
        if c.points.iter().flatten().any(|x| !x.is_finite()) {
            return Err(format!(
                "edge {} of the {what} outline has a corner that is not a number",
                i + 1
            ));
        }
    }
    if curves.len() < 3 {
        return Err(format!(
            "the {what} outline has {} edges, it needs at least three",
            curves.len()
        ));
    }
    for (i, c) in curves.iter().enumerate() {
        let next = &curves[(i + 1) % curves.len()];
        let gap = len(sub(c.points[1], next.points[0]));
        if gap > CLOSED {
            return Err(format!(
                "the {what} outline is not closed: edge {} ends {gap:.6} m from where edge {} \
                 starts",
                i + 1,
                (i + 1) % curves.len() + 1
            ));
        }
    }
    Ok(())
}

/// The convex pieces of a solid: extrusions of straight flat loops, unions of them, and
/// differences. Pieces do not overlap each other for a body without overlapping unions. The
/// reason is in words when the solid has curved edges or is not a solid of those kinds.
pub fn pieces(body: &Body) -> Result<Vec<Convex>, String> {
    match body {
        Body::Extrusion {
            outer,
            holes,
            direction,
        } => {
            if let Some(p) = crate::convex::from_body(body) {
                return Ok(p);
            }
            // A right circular cylinder, as chords: one convex piece.
            if has_round(body) {
                if let Ok((ring, d)) = cylinder(outer, holes, direction) {
                    return crate::convex::Convex::polygon_prism(&ring, d)
                        .map(|c| vec![c])
                        .ok_or_else(|| "the round solid has no volume".to_string());
                }
            }
            // Any other outline with curved edges (an arch, say): chords, for its overlap with
            // the entries and its drawing; its volume stays the exact one.
            if has_round(body) {
                if let Some(p) = crate::convex::from_body(&body.faceted(CHORDS)) {
                    return Ok(p);
                }
            }
            Err(
                "it has an outline that is not flat; only extrusions of flat loops of straight \
                 edges, and right circular cylinders, can be added to or subtracted from"
                    .to_string(),
            )
        }
        Body::Union { of } => {
            let mut all = Vec::new();
            for b in of {
                all.extend(pieces(b)?);
            }
            Ok(all)
        }
        Body::Difference { from, minus } => {
            let mut left = pieces(from)?;
            for m in minus {
                left = take_away(left, &pieces(m)?);
            }
            Ok(left)
        }
        Body::Revolution { .. } => revolution_pieces(body),
        Body::Loft { .. } => Err("it contains a loft body".into()),
        Body::FlatSolid { .. } | Body::Polyhedron { .. } => Err("it contains a polyhedron".into()),
        Body::SpiralStep { .. } => Err("it contains a spiral step".into()),
        Body::Face { .. } => Err("it contains a face".into()),
    }
}

/// The convex pieces of a revolution of a convex profile of straight edges (a wedge of a cone, say): one piece for each step of the turn, the hull of the
/// profile at both ends of the step, so the pieces lie inside the solid. The reason in words
/// when the revolution is not of that kind.
fn revolution_pieces(body: &Body) -> Result<Vec<Convex>, String> {
    let Body::Revolution {
        outer,
        holes,
        center,
        axis,
        angle,
        ..
    } = body
    else {
        return Err("not a revolution".into());
    };
    let refuse = |why: &str| {
        Err(format!(
            "{why}; only a revolution of a convex profile of straight edges can be added to or subtracted from"
        ))
    };
    if !holes.is_empty() {
        return refuse("the revolution has a hole in its profile");
    }
    if outer
        .0
        .iter()
        .any(|c| !(c.degree == 1 && c.points.len() == 2))
    {
        return refuse("the profile of the revolution has curved edges");
    }
    let pts: Vec<V> = outer.0.iter().map(|c| c.points[0]).collect();
    if pts.len() < 3 {
        return refuse("the profile of the revolution has fewer than three corners");
    }
    let nrm = outer.vector_area();
    for i in 0..pts.len() {
        let (a, b, c) = (pts[i], pts[(i + 1) % pts.len()], pts[(i + 2) % pts.len()]);
        if dot(cross(sub(b, a), sub(c, b)), nrm) < -1e-12 {
            return refuse("the profile of the revolution is not convex");
        }
    }
    let l = len(*axis);
    let k = scale(*axis, 1.0 / l);
    let turn = |p: V, a: f64| -> V {
        let (s, c) = a.sin_cos();
        let d = sub(p, *center);
        let r = add(
            add(scale(d, c), scale(cross(k, d), s)),
            scale(k, dot(k, d) * (1.0 - c)),
        );
        add(*center, r)
    };
    let steps = ((angle / 360.0 * CHORDS as f64).ceil() as usize).max(4);
    let mut out = Vec::new();
    for i in 0..steps {
        let (a0, a1) = (
            angle.to_radians() * i as f64 / steps as f64,
            angle.to_radians() * (i + 1) as f64 / steps as f64,
        );
        let mut all: Vec<V> = pts.iter().map(|&p| turn(p, a0)).collect();
        all.extend(pts.iter().map(|&p| turn(p, a1)));
        if let Some(c) = Convex::hull(&all) {
            out.push(c);
        }
    }
    if out.is_empty() {
        return refuse("the revolution has no volume");
    }
    Ok(out)
}

/// `left` less the solid made of `cutter`.
fn take_away(left: Vec<Convex>, cutter: &[Convex]) -> Vec<Convex> {
    let mut left = left;
    for c in cutter {
        left = left.iter().flat_map(|p| p.minus(c)).collect();
    }
    left
}

fn volume(pieces: &[Convex]) -> f64 {
    pieces.iter().map(Convex::volume).sum()
}

/// Whether two solids share volume (not only a face or an edge).
fn overlap(a: &[Convex], b: &[Convex]) -> bool {
    a.iter().any(|p| {
        b.iter()
            .any(|q| p.meet(q).is_some_and(|m| m.volume() > TOUCH))
    })
}

/// A body as the part it cuts from (a leaf) and what it has cut from it already.
fn cut_from(body: &Body) -> (Body, Vec<Body>) {
    match body {
        Body::Difference { from, minus } => {
            let (leaf, mut cuts) = cut_from(from);
            cuts.extend(minus.iter().cloned());
            (leaf, cuts)
        }
        other => (other.clone(), Vec::new()),
    }
}

/// `body` less `cutters`, as one difference (a body that is a difference takes them too).
fn minus_all(body: &Body, cutters: Vec<Body>) -> Body {
    if cutters.is_empty() {
        return body.clone();
    }
    let (leaf, mut cuts) = cut_from(body);
    cuts.extend(cutters);
    Body::Difference {
        from: Box::new(leaf),
        minus: cuts,
    }
}

/// An entry with its pieces, for the work below.
#[derive(Clone)]
struct Work {
    entry: Entry,
    pieces: Vec<Convex>,
    /// For an added solid of a wall in a scene: what is left of it (exact body and pieces, less
    /// the later entries) after the openings and the cuts between elements have cut it with the
    /// core layer it joins. `None`: it has not been cut (a single object).
    cut: Option<(Body, Vec<Convex>)>,
}

impl Work {
    fn new(entry: Entry, pieces: Vec<Convex>) -> Work {
        Work {
            entry,
            pieces,
            cut: None,
        }
    }

    /// The pieces this entry takes from or gives to the others: those of an added solid after
    /// the cuts, if it has been cut.
    fn effective(&self) -> &[Convex] {
        match &self.cut {
            Some((_, p)) => p,
            None => &self.pieces,
        }
    }

    /// The exact solid this entry takes from or gives to the others (see [`Work::effective`]).
    fn effective_body(&self) -> &Body {
        match &self.cut {
            Some((b, _)) => b,
            None => &self.entry.solid,
        }
    }
}

/// The mesh of the boundary of a set of pieces that do not overlap, or `None` if it cannot be
/// made closed. Faces that two pieces share are left out, and faces in the same plane are
/// joined.
fn boundary(pieces: &[Convex]) -> Option<Solid> {
    let solid = mesh_of(pieces)?;
    let want = volume(pieces);
    let tol = 1e-6 * want.abs().max(1.0);
    (is_closed(&solid) && (solid.volume() - want).abs() <= tol).then_some(solid)
}

/// The convex pieces of what a body is, as one mesh to draw its edges: the boundary with the
/// faces that pieces share left out and faces in one plane joined where it can be made closed,
/// else the faces of every piece.
pub fn drawing_mesh(pieces: &[Convex]) -> Option<Solid> {
    drawing_mesh_with_seams(pieces).map(without_internal_faces)
}

/// The mesh of the pieces, as [`drawing_mesh`] says, before the faces inside it are taken out.
fn drawing_mesh_with_seams(pieces: &[Convex]) -> Option<Solid> {
    // Joining the faces of many pieces (a spiral stair) is slow, can fail and can hang inside the
    // geometry library; the faces of every piece draw the same edges where it matters.
    if pieces.len() <= 40 {
        let joined = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            boundary(pieces).or_else(|| mesh_of(pieces))
        }));
        if let Ok(Some(solid)) = joined {
            return Some(solid);
        }
    } else if pieces.len() <= 5000 {
        // More pieces (a wall with many openings, up to 5000) are joined too, on a thread that is given two
        // seconds: if the geometry library hangs on them (a spiral stair) they are drawn as
        // separate faces, as before (a build without optimisation is given longer).
        let own = pieces.to_vec();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                boundary(&own).or_else(|| mesh_of(&own))
            }));
            let _ = tx.send(r.ok().flatten());
        });
        if let Ok(Some(solid)) =
            rx.recv_timeout(std::time::Duration::from_secs(if cfg!(debug_assertions) {
                30
            } else {
                2
            }))
        {
            return Some(solid);
        }
    }
    let mut points = Vec::new();
    let mut faces = Vec::new();
    // Where there are many pieces their faces that lie against another piece are inside the
    // solid, not on its surface, and are left out: a face is inside when the points just in front
    // of it (at its middle and near each corner) are all inside some other piece.
    let seams = Seams::new(pieces);
    for (pi, piece) in pieces.iter().enumerate() {
        for t in piece.triangles() {
            if let Some(seams) = &seams
                && seams.is_inside(pi, t)
            {
                continue;
            }
            let i = points.len();
            points.extend(t);
            faces.push([i, i + 1, i + 2]);
        }
    }
    (!faces.is_empty()).then(|| Solid::new(points, faces))
}

/// The convex pieces as half-spaces with their boxes, to ask whether a point is inside one.
struct Seams {
    pieces: Vec<SeamPiece>,
}

/// A piece's box (min, max) and its planes (unit outward normal, offset).
type SeamPiece = ([f64; 3], [f64; 3], Vec<([f64; 3], f64)>);

impl Seams {
    fn new(pieces: &[Convex]) -> Option<Seams> {
        if pieces.len() <= 40 || pieces.len() > 4000 {
            return None;
        }
        let mut out = Vec::new();
        for p in pieces {
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            let mut planes = Vec::new();
            for f in p.faces() {
                for q in f {
                    for k in 0..3 {
                        lo[k] = lo[k].min(q[k]);
                        hi[k] = hi[k].max(q[k]);
                    }
                }
                let mut n = [0.0; 3];
                for i in 0..f.len() {
                    let (a, b) = (f[i], f[(i + 1) % f.len()]);
                    n[0] += (a[1] - b[1]) * (a[2] + b[2]);
                    n[1] += (a[2] - b[2]) * (a[0] + b[0]);
                    n[2] += (a[0] - b[0]) * (a[1] + b[1]);
                }
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                if l < 1e-12 {
                    continue;
                }
                let n = [n[0] / l, n[1] / l, n[2] / l];
                planes.push((n, n[0] * f[0][0] + n[1] * f[0][1] + n[2] * f[0][2]));
            }
            out.push((lo, hi, planes));
        }
        Some(Seams { pieces: out })
    }

    fn contains(&self, skip: usize, q: [f64; 3]) -> bool {
        const TOL: f64 = 1e-7;
        self.pieces.iter().enumerate().any(|(i, (lo, hi, planes))| {
            i != skip
                && (0..3).all(|k| q[k] >= lo[k] - TOL && q[k] <= hi[k] + TOL)
                && planes
                    .iter()
                    .all(|(n, d)| n[0] * q[0] + n[1] * q[1] + n[2] * q[2] - d <= TOL)
        })
    }

    /// Whether the triangle (of piece `skip`) is inside the solid.
    fn is_inside(&self, skip: usize, t: [[f64; 3]; 3]) -> bool {
        let u = [t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]];
        let v = [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]];
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l < 1e-14 {
            return false;
        }
        let eps = 2e-5 / l;
        let c = [
            (t[0][0] + t[1][0] + t[2][0]) / 3.0,
            (t[0][1] + t[1][1] + t[2][1]) / 3.0,
            (t[0][2] + t[1][2] + t[2][2]) / 3.0,
        ];
        let mut samples = vec![c];
        for corner in &t {
            samples.push(std::array::from_fn(|k| 0.8 * c[k] + 0.2 * corner[k]));
        }
        let inside = samples
            .iter()
            .filter(|p| self.contains(skip, std::array::from_fn(|k| p[k] + n[k] * eps)))
            .count();
        inside * 2 >= samples.len()
    }
}

/// The mesh without the triangles that lie against a triangle of the opposite facing in the same
/// plane: where two pieces of a wall meet (a cut across a wall, a mitre) each has a face there,
/// and the two together are a wall inside the solid, which a drawing must not show.
fn without_internal_faces(s: Solid) -> Solid {
    type V = [f64; 3];
    let key = |t: [V; 3]| -> Option<([i64; 4], V)> {
        let u = [t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]];
        let v = [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]];
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l < 1e-12 {
            return None;
        }
        let n = [n[0] / l, n[1] / l, n[2] / l];
        let d = n[0] * t[0][0] + n[1] * t[0][1] + n[2] * t[0][2];
        let q = |x: f64| (x * 1e4).round() as i64;
        Some(([q(n[0]), q(n[1]), q(n[2]), q(d)], n))
    };
    let tris: Vec<[V; 3]> = s
        .faces
        .iter()
        .map(|f| [s.points[f[0]], s.points[f[1]], s.points[f[2]]])
        .collect();
    let keys: Vec<Option<[i64; 4]>> = tris.iter().map(|t| key(*t).map(|k| k.0)).collect();
    let mut planes: HashMap<[i64; 4], Vec<usize>> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        if let Some(k) = k {
            planes.entry(*k).or_default().push(i);
        }
    }
    let inside = |p: V, t: &[V; 3]| {
        let sub = |a: V, b: V| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let (u, v, w) = (sub(t[1], t[0]), sub(t[2], t[0]), sub(p, t[0]));
        let (uu, uv, vv, wu, wv) = (dot(u, u), dot(u, v), dot(v, v), dot(w, u), dot(w, v));
        let den = uu * vv - uv * uv;
        if den.abs() < 1e-18 {
            return false;
        }
        let (a, b) = ((vv * wu - uv * wv) / den, (uu * wv - uv * wu) / den);
        a > 1e-9 && b > 1e-9 && a + b < 1.0 - 1e-9
    };
    let keep: Vec<bool> = (0..tris.len())
        .map(|i| {
            let Some(k) = keys[i] else { return true };
            let Some(others) = planes.get(&[-k[0], -k[1], -k[2], -k[3]]) else {
                return true;
            };
            let t = tris[i];
            let c = [
                (t[0][0] + t[1][0] + t[2][0]) / 3.0,
                (t[0][1] + t[1][1] + t[2][1]) / 3.0,
                (t[0][2] + t[1][2] + t[2][2]) / 3.0,
            ];
            !others.iter().any(|&j| inside(c, &tris[j]))
        })
        .collect();
    if keep.iter().all(|k| *k) {
        return s;
    }
    let faces = s
        .faces
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(f, _)| *f)
        .collect();
    Solid {
        points: s.points,
        faces,
    }
}

/// The union of faces that lie in one plane, given by their corners in the plane's (u, v)
/// coordinates; `reverse` turns faces that run clockwise there round first.
///
/// All the faces are joined in one operation. Joining them one after the other fed the result
/// of each step, whose corners the overlay library had rounded to its own grid, into the next,
/// and for the faces of a thin round part (a pipe 21 mm across) it failed on corners 1e-10 m
/// apart (opo-rs#460).
pub(crate) fn union_of_faces(faces: &[Vec<[f64; 2]>], reverse: bool) -> MultiPolygon<f64> {
    let mut polys = Vec::with_capacity(faces.len());
    for f in faces {
        let mut pts: Vec<Coord<f64>> = f.iter().map(|c| Coord { x: c[0], y: c[1] }).collect();
        if reverse {
            pts.reverse();
        }
        let poly = Polygon::new(LineString::new(pts), vec![]).orient(Direction::Default);
        if poly.unsigned_area() < 1e-14 {
            continue;
        }
        polys.push(poly);
    }
    geo::unary_union(&polys)
}

fn mesh_of(pieces: &[Convex]) -> Option<Solid> {
    struct Cluster {
        n: V,
        d: f64,
        faces: Vec<Vec<V>>,
    }
    let mut clusters: Vec<Cluster> = Vec::new();
    for p in pieces {
        for f in p.faces() {
            let mut n = [0.0; 3];
            for i in 0..f.len() {
                let (a, b) = (f[i], f[(i + 1) % f.len()]);
                n[0] += (a[1] - b[1]) * (a[2] + b[2]);
                n[1] += (a[2] - b[2]) * (a[0] + b[0]);
                n[2] += (a[0] - b[0]) * (a[1] + b[1]);
            }
            let l = len(n);
            if l < 1e-12 {
                continue;
            }
            let n = scale(n, 1.0 / l);
            let d = dot(n, f[0]);
            match clusters
                .iter_mut()
                .find(|c| len(sub(c.n, n)) < 1e-9 && (c.d - d).abs() < 1e-7)
            {
                Some(c) => c.faces.push(f.clone()),
                None => clusters.push(Cluster {
                    n,
                    d,
                    faces: vec![f.clone()],
                }),
            }
        }
    }
    // One outline of 3D corners (its first ring is the outer one) with the plane's basis.
    struct Outline {
        o: V,
        u: V,
        v: V,
        flip: bool,
        rings: Vec<Vec<V>>,
    }
    let mut weld = Weld::new();
    for p in pieces.iter().flat_map(|c| c.points()) {
        weld.at(p);
    }
    let mut outlines: Vec<Outline> = Vec::new();
    let mut done = vec![false; clusters.len()];
    for i in 0..clusters.len() {
        if done[i] {
            continue;
        }
        done[i] = true;
        let (n, d) = (clusters[i].n, clusters[i].d);
        let opposite = (0..clusters.len()).find(|&j| {
            !done[j] && len(add(clusters[j].n, n)) < 1e-9 && (clusters[j].d + d).abs() < 1e-7
        });
        if let Some(j) = opposite {
            done[j] = true;
        }
        let o = scale(n, d);
        let u = {
            let helper = if n[2].abs() < 0.9 {
                [0.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0]
            };
            let c = cross(n, helper);
            scale(c, 1.0 / len(c))
        };
        let v = cross(n, u);
        let to2 = |p: V| Coord {
            x: dot(sub(p, o), u),
            y: dot(sub(p, o), v),
        };
        // The union of the faces of one side, in this plane's (u, v) coordinates; the faces of
        // the other side turn clockwise there, so they are turned round first.
        let region = |faces: &[Vec<V>], reverse: bool| -> MultiPolygon<f64> {
            let flat: Vec<Vec<[f64; 2]>> = faces
                .iter()
                .map(|f| {
                    f.iter()
                        .map(|p| {
                            let c = to2(*p);
                            [c.x, c.y]
                        })
                        .collect()
                })
                .collect();
            union_of_faces(&flat, reverse)
        };
        let plus = region(&clusters[i].faces, false);
        let minus = match opposite {
            Some(j) => region(&clusters[j].faces, true),
            None => MultiPolygon(vec![]),
        };
        for (shape, flip) in [
            (plus.difference(&minus), false),
            (minus.difference(&plus), true),
        ] {
            for poly in shape.0 {
                if poly.unsigned_area() < 1e-10 {
                    continue;
                }
                let mut ring = |ls: &LineString<f64>| -> Vec<V> {
                    let mut r: Vec<V> = ls
                        .coords()
                        .map(|c| weld.at(add(o, add(scale(u, c.x), scale(v, c.y)))))
                        .collect();
                    if r.len() > 1 && r[0] == r[r.len() - 1] {
                        r.pop();
                    }
                    r.dedup();
                    r
                };
                let mut rings = vec![ring(poly.exterior())];
                for h in poly.interiors() {
                    if Polygon::new(h.clone(), vec![]).unsigned_area() >= 1e-10 {
                        rings.push(ring(h));
                    }
                }
                if rings[0].len() >= 3 {
                    outlines.push(Outline {
                        o,
                        u,
                        v,
                        flip,
                        rings,
                    });
                }
            }
        }
    }
    // Corners that lie on the edge of another outline's ring join that ring, so the mesh has
    // no T-junctions.
    let mut corners: Vec<V> = Vec::new();
    {
        let mut seen: HashMap<(i64, i64, i64), ()> = HashMap::new();
        for p in outlines.iter().flat_map(|o| o.rings.iter().flatten()) {
            let k = (
                (p[0] / 1e-7).round() as i64,
                (p[1] / 1e-7).round() as i64,
                (p[2] / 1e-7).round() as i64,
            );
            if seen.insert(k, ()).is_none() {
                corners.push(*p);
            }
        }
    }
    for outline in &mut outlines {
        for ring in &mut outline.rings {
            let mut out: Vec<V> = Vec::with_capacity(ring.len());
            for i in 0..ring.len() {
                let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                out.push(a);
                let ab = sub(b, a);
                let l2 = dot(ab, ab);
                if l2 < 1e-18 {
                    continue;
                }
                let mut on: Vec<(f64, V)> = corners
                    .iter()
                    .filter_map(|p| {
                        let t = dot(sub(*p, a), ab) / l2;
                        if t <= 1e-9 || t >= 1.0 - 1e-9 {
                            return None;
                        }
                        let q = add(a, scale(ab, t));
                        (len(sub(*p, q)) < 5e-7).then_some((t, *p))
                    })
                    .collect();
                on.sort_by(|x, y| x.0.total_cmp(&y.0));
                out.extend(on.into_iter().map(|(_, p)| p));
            }
            *ring = out;
        }
    }
    let mut tris: Vec<[V; 3]> = Vec::new();
    for outline in &outlines {
        let to2 = |p: V| Coord {
            x: dot(sub(p, outline.o), outline.u),
            y: dot(sub(p, outline.o), outline.v),
        };
        let ring2 = |r: &Vec<V>| LineString::new(r.iter().map(|p| to2(*p)).collect());
        let poly = Polygon::new(
            ring2(&outline.rings[0]),
            outline.rings[1..].iter().map(ring2).collect(),
        );
        // The triangulation reorders the corners (exterior, then holes), so match them back to
        // the 3D corners by the position in the plane.
        let all: Vec<V> = outline.rings.iter().flatten().copied().collect();
        let tri = crate::mesh::triangulate(&poly).ok()?;
        let find = |q: [f64; 2]| -> Option<V> {
            all.iter().copied().find(|p| {
                let c = to2(*p);
                (c.x - q[0]).abs() < 1e-9 && (c.y - q[1]).abs() < 1e-9
            })
        };
        for t in &tri.tris {
            let (a, b, c) = (
                find(tri.verts[t[0]])?,
                find(tri.verts[t[1]])?,
                find(tri.verts[t[2]])?,
            );
            tris.push(if outline.flip { [a, c, b] } else { [a, b, c] });
        }
    }
    // A triangle edge that passes through another corner is split there, and a triangle with no
    // area (three corners on a line) is dropped, so that every edge meets one edge the other
    // way round.
    let area2 = |t: &[V; 3]| len(cross(sub(t[1], t[0]), sub(t[2], t[0])));
    tris.retain(|t| area2(t) > 1e-12);
    // A triangle that no corner lies on stays as it is in every later pass (the corners do not
    // change), so only the triangles made by a split are looked at again.
    let mut settled: Vec<bool> = vec![false; tris.len()];
    let mut passes = 0;
    loop {
        passes += 1;
        if passes > MAX_SPLIT_PASSES {
            // Corners a few micrometres apart along one edge can make the splitting go round in
            // circles; the faces are then not closed, and the entry is refused.
            break;
        }
        let mut split = false;
        let mut next: Vec<[V; 3]> = Vec::with_capacity(tris.len());
        let mut next_settled: Vec<bool> = Vec::with_capacity(tris.len());
        for (t, &was_settled) in tris.iter().zip(&settled) {
            if was_settled {
                next.push(*t);
                next_settled.push(true);
                continue;
            }
            let mut done = false;
            for e in 0..3 {
                let (a, b, c) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
                let ab = sub(b, a);
                let l2 = dot(ab, ab);
                let (lo, hi): (V, V) = (
                    [0, 1, 2].map(|i| a[i].min(b[i]) - 5e-7),
                    [0, 1, 2].map(|i| a[i].max(b[i]) + 5e-7),
                );
                let found = corners.iter().copied().find(|p| {
                    if (0..3).any(|i| p[i] < lo[i] || p[i] > hi[i]) {
                        return false;
                    }
                    let k = dot(sub(*p, a), ab) / l2;
                    k > 1e-9 && k < 1.0 - 1e-9 && len(sub(*p, add(a, scale(ab, k)))) < 5e-7
                });
                if let Some(m) = found {
                    for child in [[a, m, c], [m, b, c]] {
                        if area2(&child) > 1e-12 {
                            next.push(child);
                            next_settled.push(false);
                        }
                    }
                    done = true;
                    break;
                }
            }
            if done {
                split = true;
            } else {
                next.push(*t);
                next_settled.push(true);
            }
        }
        tris = next;
        settled = next_settled;
        if !split {
            break;
        }
    }
    let mut points: Vec<V> = Vec::new();
    let mut index: HashMap<[u64; 3], usize> = HashMap::new();
    let mut at = |p: V| -> usize {
        let key = p.map(|x| (x + 0.0).to_bits());
        *index.entry(key).or_insert_with(|| {
            points.push(p);
            points.len() - 1
        })
    };
    let mut faces: Vec<[usize; 3]> = Vec::new();
    for t in &tris {
        faces.push([at(t[0]), at(t[1]), at(t[2])]);
    }
    Some(Solid::new(points, faces))
}

/// Corners that lie closer than [`WELD`] are one corner. The corners of the pieces are entered
/// first, so they win over the corners the plane unions return, which are good to a few nm.
struct Weld {
    pts: Vec<V>,
    cells: HashMap<(i64, i64, i64), Vec<usize>>,
}

/// The most passes of splitting triangle edges at corners that lie on them.
const MAX_SPLIT_PASSES: usize = 500;

/// Corners closer than this, in metres, are the same corner.
const WELD: f64 = 5e-7;

impl Weld {
    fn new() -> Weld {
        Weld {
            pts: Vec::new(),
            cells: HashMap::new(),
        }
    }

    fn cell(p: V) -> (i64, i64, i64) {
        (
            (p[0] / 1e-6).floor() as i64,
            (p[1] / 1e-6).floor() as i64,
            (p[2] / 1e-6).floor() as i64,
        )
    }

    /// The corner this point is, entering it if it is new.
    fn at(&mut self, p: V) -> V {
        let c = Weld::cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = self.cells.get(&(c.0 + dx, c.1 + dy, c.2 + dz)) {
                        for &i in list {
                            if len(sub(self.pts[i], p)) < WELD {
                                return self.pts[i];
                            }
                        }
                    }
                }
            }
        }
        self.cells.entry(c).or_default().push(self.pts.len());
        self.pts.push(p);
        p
    }
}

/// Whether every edge of the mesh is shared by exactly two triangles that run opposite ways.
fn is_closed(s: &Solid) -> bool {
    let mut edges: HashMap<(usize, usize), i32> = HashMap::new();
    for f in &s.faces {
        for i in 0..3 {
            let (a, b) = (f[i], f[(i + 1) % 3]);
            if a == b {
                continue;
            }
            *edges.entry((a, b)).or_insert(0) += 1;
        }
    }
    !edges.is_empty()
        && edges
            .iter()
            .all(|(&(a, b), &n)| n == 1 && edges.get(&(b, a)) == Some(&1))
}

type Steps = std::collections::BTreeMap<String, Value>;

/// The geometries of a step (nothing if the step is missing or empty).
fn solids_of(geometry: &Steps, step: &str) -> Vec<Geometry> {
    match geometry.get(step).map(flatten) {
        Some(Ok(g)) => g,
        _ => Vec::new(),
    }
}

fn exact_body(g: &Geometry) -> Option<&Body> {
    match (&g.shape, &g.exact) {
        (Shape::Solid(_), Some(Exact::Body { body })) => Some(body),
        _ => None,
    }
}

/// The steps of the model that hold the object's body and those that hold its layer solids:
/// the items of `model.*` representations, without voids, and the step `layer_solids` of the
/// archetypes where a model does not list it (a wall's, which the section reads).
fn model_steps(def: &TypeDefinition) -> (Vec<String>, Vec<String>) {
    let (mut body, mut layers) = (Vec::<String>::new(), Vec::<String>::new());
    for rep in &def.representations {
        if !rep.id.starts_with("model.") {
            continue;
        }
        for item in rep.items.iter().flatten() {
            match item.role.as_deref() {
                Some("void") => {}
                Some("layer_solid") => {
                    if !layers.contains(&item.geometry) {
                        layers.push(item.geometry.clone());
                    }
                }
                _ => {
                    if !body.contains(&item.geometry) {
                        body.push(item.geometry.clone());
                    }
                }
            }
        }
    }
    if def.recipe.iter().any(|s| s.id == "layer_solids")
        && !layers.iter().any(|s| s == "layer_solids")
    {
        layers.push("layer_solids".into());
    }
    // A step that is both stays a body.
    layers.retain(|s| !body.contains(s));
    (body, layers)
}

/// A solid of the object that the list works on: a body or a layer solid.
struct Part {
    step: String,
    at: usize,
    geometry: Geometry,
    body: Body,
    pieces: Vec<Convex>,
}

/// Read the solids of some steps as parts. `Err` names the step whose solid cannot be changed.
fn read_parts(geometry: &Steps, steps: &[String]) -> Result<Vec<Part>, (String, String)> {
    let mut out = Vec::new();
    for step in steps {
        for (at, g) in solids_of(geometry, step).into_iter().enumerate() {
            let Some(body) = exact_body(&g).cloned() else {
                continue;
            };
            if matches!(&body, Body::Union { of } if of.is_empty()) {
                continue;
            }
            let pieces = pieces(&body).map_err(|why| (step.clone(), why))?;
            out.push(Part {
                step: step.clone(),
                at,
                geometry: g,
                body,
                pieces,
            });
        }
    }
    Ok(out)
}

/// The entries that do something, in order, with their pieces. `result` is the body to start
/// from. An entry that does nothing (a subtract that misses, an add inside the body) is left out
/// without a word; one that cannot be used, or that would not leave one closed solid, is
/// reported in `warnings` and left out.
fn select(
    entries: Vec<Entry>,
    mut result: Vec<Convex>,
    parts: &[(Body, Vec<Convex>)],
    warnings: &mut Vec<String>,
) -> Vec<Work> {
    let mut work: Vec<Work> = Vec::new();
    for entry in entries {
        let ps = match pieces(&entry.solid) {
            Ok(p) => p,
            Err(why) => {
                warnings.push(format!(
                    "solids: entry {} ({}): {why}; the entry is left out",
                    entry.position,
                    entry.op.word()
                ));
                continue;
            }
        };
        let next = match entry.op {
            Op::Subtract => {
                if !overlap(&ps, &result) {
                    continue;
                }
                take_away(result.clone(), &ps)
            }
            Op::Add => {
                let new = take_away(ps.clone(), &result);
                if volume(&new) <= TOUCH {
                    warnings.push(format!(
                        "solids: entry {} (add): the solid lies wholly inside the body, so it \
                         adds nothing and is not drawn; the entry is left out",
                        entry.position
                    ));
                    continue;
                }
                let mut r = result.clone();
                r.extend(new);
                r
            }
        };
        // A round solid is kept exact (decision 0029), and only if the result can be measured
        // exactly with it. Every part the entries work on is tried, with the entries so far
        // (before the faces are closed: that is the dearer work, and a refused entry skips it).
        let round = work.iter().any(|w| has_round(&w.entry.solid)) || has_round(&entry.solid);
        if round {
            let trial = Work::new(entry.clone(), ps.clone());
            work.push(trial);
            let measured = measurable(parts, &work);
            work.pop();
            if let Err(why) = measured {
                warnings.push(format!(
                    "solids: entry {} ({}): with the round solid the result cannot be measured \
                     exactly ({why}); a round solid is supported where the length of the bar inside \
                     the body changes in a straight line across its circle; the entry is left out",
                    entry.position,
                    entry.op.word()
                ));
                continue;
            }
        }
        // A body with an arch (many small pieces) may have faces that cannot be joined into one
        // closed mesh; its exact solid is what counts, and it is drawn as the faces of its pieces.
        let drawn_in_pieces = parts.iter().any(|(b, _)| has_round(b));
        if next.is_empty() || (!drawn_in_pieces && boundary(&next).is_none()) {
            warnings.push(format!(
                "solids: entry {} ({}): the result would not be one closed solid (nothing would \
                 be left, or the engine cannot close the faces); the entry is left out",
                entry.position,
                entry.op.word()
            ));
            continue;
        }
        work.push(Work::new(entry, ps));
        result = next;
    }
    for a in 0..work.len() {
        if work[a].entry.op == Op::Add && added_term(&work, a).is_none() {
            warnings.push(format!(
                "solids: entry {} (add): the entries after it take all of it away, so it is not \
                 drawn",
                work[a].entry.position
            ));
        }
    }
    work
}

/// Whether every part the entries work on is measured exactly with them (see [`strict_volume`]).
fn measurable(parts: &[(Body, Vec<Convex>)], work: &[Work]) -> Result<(), String> {
    for (body, pieces) in parts {
        if let Some((exact, _)) = rebuild_one(body, pieces, work, true) {
            strict_volume(&exact)?;
        }
    }
    Ok(())
}

/// What a list did to a body: the entries that had an effect, for [`apply_to_body`] and
/// [`apply_to_area`].
#[derive(Clone)]
pub struct Worked(Vec<Work>);

impl Worked {
    /// Whether no entry had an effect.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether any entry adds a solid.
    pub fn adds(&self) -> bool {
        self.0.iter().any(|w| w.entry.op == Op::Add)
    }

    /// The solid of a layer or of a layer's part (an element's `CutPart`), with the list
    /// applied, last writer wins: it loses every entry that overlaps it, and if `gains` (the
    /// core layer) it gains what is added. The exact body and the same solid as straight-edged
    /// convex pieces. `None` when no entry touches it, or when the solid has curved edges (it is
    /// left as it is).
    pub fn apply_to_solid(&self, body: &Body, gains: bool) -> Option<(Body, Vec<Convex>)> {
        let pieces = pieces(body).ok()?;
        rebuild_one(body, &pieces, &self.0, gains)
    }

    /// The same for convex pieces that stand for the solid (a layer under a top line, which is
    /// not an extrusion): only the pieces come back, there is no exact body for them.
    pub fn apply_to_pieces(&self, pieces: &[Convex], gains: bool) -> Option<Vec<Convex>> {
        let body = Body::Union { of: Vec::new() };
        rebuild_one(&body, pieces, &self.0, gains).map(|(_, p)| p)
    }

    /// The exact solid of `body` with the list applied, last writer wins: the body loses every
    /// entry that overlaps it, and the added solids are united in (each as it is left after the
    /// later entries and, in a scene, after the cuts: see [`Worked::with_cut`]). `None`, with a
    /// message, when the body cannot be changed (curved edges).
    pub fn apply_to_body(&self, body: &Body, warnings: &mut Vec<String>) -> Option<Body> {
        let base = match pieces(body) {
            Ok(p) => p,
            Err(why) => {
                warnings.push(format!(
                    "solids: the body of the object cannot be changed by the list: {why}; no \
                     entry is applied"
                ));
                return None;
            }
        };
        let hits: Vec<&Work> = self
            .0
            .iter()
            .filter(|w| overlap(w.effective(), &base))
            .collect();
        let mut terms = vec![minus_all(
            body,
            hits.iter().map(|w| w.effective_body().clone()).collect(),
        )];
        terms.extend(add_terms(&self.0));
        Some(if terms.len() == 1 {
            terms.pop().expect("one term")
        } else {
            Body::Union { of: terms }
        })
    }

    /// The added solids of the list, each as it is left after the entries that come later: the
    /// position of its entry in the list (from 1), its exact solid and its pieces. An added solid
    /// that the later entries take completely is not in the list.
    pub fn added(&self) -> Vec<Added> {
        (0..self.0.len())
            .filter(|&a| self.0[a].entry.op == Op::Add)
            .filter_map(|a| {
                let (body, pieces) = added_term(&self.0, a)?;
                Some(Added {
                    index: a,
                    position: self.0[a].entry.position,
                    body,
                    pieces,
                })
            })
            .collect()
    }

    /// The same list with the added solids as they are left after the cuts of a scene: for each
    /// `(index, left)`, the entry [`Added::index`] keeps `left` (its exact solid and pieces; an
    /// empty set of pieces if the cuts took all of it) in place of what the later entries leave.
    /// An added solid is then cut as the core layer it joins is cut, by the openings of its wall
    /// (through its whole depth) and by the other elements.
    pub fn with_cut(&self, left: Vec<(usize, (Body, Vec<Convex>))>) -> Worked {
        let mut out = self.clone();
        for (i, l) in left {
            out.0[i].cut = Some(l);
        }
        out
    }

    /// The entries (positions from 1) of added solids of which nothing is left after the cuts
    /// given to [`Worked::with_cut`]: they are not drawn.
    pub fn vanished(&self) -> Vec<usize> {
        self.0
            .iter()
            .filter(|w| w.entry.op == Op::Add)
            .filter(|w| w.cut.as_ref().is_some_and(|(_, p)| volume(p) <= TOUCH))
            .map(|w| w.entry.position)
            .collect()
    }

    /// The volume the list adds to the core layer: each added solid less the entries after it.
    pub fn added_volume(&self) -> f64 {
        add_terms(&self.0).iter().map(Body::volume).sum()
    }

    /// Every effective entry in list order: what it does and its pieces, for a vertical section
    /// across a wall ([`vertical_section`]).
    pub fn entries(&self) -> Vec<(Op, Vec<Convex>)> {
        self.0
            .iter()
            .map(|w| (w.entry.op, w.effective().to_vec()))
            .collect()
    }
}

/// One added solid of a list, as the later entries leave it (see [`Worked::added`]).
#[derive(Debug, Clone)]
pub struct Added {
    /// Its place among the effective entries, for [`Worked::with_cut`].
    pub index: usize,
    /// The position of its entry in the list, from 1.
    pub position: usize,
    /// What is left of it, exact.
    pub body: Body,
    /// What is left of it as straight-edged convex pieces.
    pub pieces: Vec<Convex>,
}

/// Where a vertical plane cuts the pieces of an entry, as a region of `(height, offset)`: the
/// plane stands on the point `at` of the plan and runs across the direction `dir` (a unit
/// vector), and the offset is the distance to the left of `dir` (the offset of a wall's
/// section). The first coordinate is the height, as in a wall's section.
pub fn vertical_section(pieces: &[Convex], at: [f64; 2], dir: [f64; 2]) -> MultiPolygon<f64> {
    let n = [dir[0], dir[1], 0.0];
    let c = dir[0] * at[0] + dir[1] * at[1];
    let mut acc = MultiPolygon::<f64>(vec![]);
    for p in pieces {
        let Some(mut pts) = p.section(n, c) else {
            continue;
        };
        let m = scale(
            pts.iter().fold([0.0; 3], |a, q| add(a, *q)),
            1.0 / pts.len() as f64,
        );
        let to2 = |q: &V| (q[2], -dir[1] * (q[0] - at[0]) + dir[0] * (q[1] - at[1]));
        let cm = to2(&m);
        pts.sort_by(|a, b| {
            let (a, b) = (to2(a), to2(b));
            (a.1 - cm.1)
                .atan2(a.0 - cm.0)
                .total_cmp(&(b.1 - cm.1).atan2(b.0 - cm.0))
        });
        let poly = Polygon::new(
            LineString::new(
                pts.iter()
                    .map(|q| {
                        let (x, y) = to2(q);
                        Coord { x, y }
                    })
                    .collect(),
            ),
            vec![],
        );
        if poly.unsigned_area() > 1e-12 {
            acc = crate::joins::union_exact(&acc, &MultiPolygon(vec![poly]));
        }
    }
    acc
}

/// The exact body with the list applied, in the last-writer-wins form, for a body that is not
/// held as a recipe step (a wall of a scene, after its joins and openings). Entries that cannot
/// be used are reported in `warnings`. `None`, with a message, when the body cannot be changed
/// (curved edges), and `None` without one when no entry has an effect.
pub fn apply_to_body(
    entries: Vec<Entry>,
    body: &Body,
    warnings: &mut Vec<String>,
) -> Option<(Body, Worked)> {
    let worked = work_out(entries, body, warnings)?;
    let exact = worked.apply_to_body(body, warnings)?;
    Some((exact, worked))
}

/// What the list does to `body`: the entries that have an effect, in order. Entries that cannot
/// be used, and added solids that add nothing (they lie wholly inside the body, or the later
/// entries take all of them), are reported in `warnings`. `None`, with a message, when the
/// body cannot be changed (curved edges), and `None` without one when no entry has an effect.
pub fn work_out(entries: Vec<Entry>, body: &Body, warnings: &mut Vec<String>) -> Option<Worked> {
    if entries.is_empty() {
        return None;
    }
    let base = match pieces(body) {
        Ok(p) => p,
        Err(why) => {
            warnings.push(format!(
                "solids: the body of the object cannot be changed by the list: {why}; no entry \
                 is applied"
            ));
            return None;
        }
    };
    let work = select(entries, base.clone(), &[(body.clone(), base)], warnings);
    if work.is_empty() {
        return None;
    }
    Some(Worked(work))
}

/// What an added solid contributes: the solid less the entries after it that overlap it, or, if
/// it has been cut (a wall in a scene), what is left after the cuts. `None` when nothing is left.
fn added_term(work: &[Work], a: usize) -> Option<(Body, Vec<Convex>)> {
    let w = &work[a];
    if let Some((body, pieces)) = &w.cut {
        return (volume(pieces) > TOUCH).then(|| (body.clone(), pieces.clone()));
    }
    let later: Vec<&Work> = work[a + 1..]
        .iter()
        .filter(|l| overlap(l.effective(), &w.pieces))
        .collect();
    let mut kept = w.pieces.clone();
    for l in &later {
        kept = take_away(kept, l.effective());
    }
    if volume(&kept) <= TOUCH {
        return None;
    }
    Some((
        minus_all(
            &w.entry.solid,
            later.iter().map(|l| l.effective_body().clone()).collect(),
        ),
        kept,
    ))
}

/// The added solids as terms, each less the entries after it that overlap it.
fn add_terms(work: &[Work]) -> Vec<Body> {
    (0..work.len())
        .filter(|&a| work[a].entry.op == Op::Add)
        .filter_map(|a| added_term(work, a).map(|(b, _)| b))
        .collect()
}

/// What part of the wall's cut area a region is, for [`apply_to_area`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaRole {
    /// The whole outline, or the core layer: it gains what is added.
    Whole,
    /// Any other layer: it loses what is added over it.
    Layer,
}

/// A region of the plan (a wall's outline or one layer) with the list applied at the height `z`
/// of the plan cut: every subtract is taken out of it, and what is added is united into the
/// outline and the core layer and taken out of the other layers, in order.
pub fn apply_to_area(
    area: &MultiPolygon<f64>,
    worked: &Worked,
    z: f64,
    role: AreaRole,
) -> MultiPolygon<f64> {
    let mut area = area.clone();
    for w in &worked.0 {
        let cut = section_at(w.effective(), z);
        if cut.0.is_empty() {
            continue;
        }
        area = match (w.entry.op, role) {
            (Op::Add, AreaRole::Whole) => area.union(&cut),
            _ => area.difference(&cut),
        };
    }
    area
}

/// One solid rebuilt by the entries, last writer wins: it loses what any entry that overlaps it
/// adds or takes away, and, if `gains`, gains the added solids (each less the entries after it).
/// The exact body, and the convex pieces of the same solid. `None` when no entry touches it and
/// it gains nothing.
fn rebuild_one(
    body: &Body,
    pieces: &[Convex],
    work: &[Work],
    gains: bool,
) -> Option<(Body, Vec<Convex>)> {
    let hits: Vec<&Work> = work
        .iter()
        .filter(|w| overlap(w.effective(), pieces))
        .collect();
    let adds: Vec<usize> = (0..work.len())
        .filter(|&a| work[a].entry.op == Op::Add)
        .collect();
    let gains = gains && !adds.is_empty();
    if hits.is_empty() && !gains {
        return None;
    }
    let mut mesh_pieces = pieces.to_vec();
    for w in &hits {
        mesh_pieces = take_away(mesh_pieces, w.effective());
    }
    let mut terms: Vec<Body> = vec![minus_all(
        body,
        hits.iter().map(|w| w.effective_body().clone()).collect(),
    )];
    if gains {
        for a in adds {
            let Some((term, kept)) = added_term(work, a) else {
                continue;
            };
            mesh_pieces.extend(kept);
            terms.push(term);
        }
    }
    let exact = if terms.len() == 1 {
        terms.pop().expect("one term")
    } else {
        Body::Union { of: terms }
    };
    Some((exact, mesh_pieces))
}

/// The parts rebuilt by the entries, last writer wins: each part loses what any entry that
/// overlaps it adds or takes away, and the part named `attach` gains the added solids (each
/// less the entries after it). A part the entries do not touch is not in the result.
fn rebuild(
    parts: &[Part],
    attach: usize,
    work: &[Work],
    warnings: &mut Vec<String>,
) -> HashMap<(String, usize), Geometry> {
    let mut rebuilt: HashMap<(String, usize), Geometry> = HashMap::new();
    let adds: Vec<(usize, &Work)> = work
        .iter()
        .enumerate()
        .filter(|(_, w)| w.entry.op == Op::Add)
        .collect();
    for (k, part) in parts.iter().enumerate() {
        let gains = k == attach && !adds.is_empty();
        let Some((exact, mesh_pieces)) = rebuild_one(&part.body, &part.pieces, work, gains) else {
            continue;
        };
        let mut ng = part.geometry.clone();
        if mesh_pieces.is_empty() {
            // Nothing of this part is left.
            ng.shape = Shape::Solid(Solid::new(Vec::new(), Vec::new()));
            ng.exact = Some(Exact::Body {
                body: Body::Union { of: Vec::new() },
            });
        } else if let Some(mesh) = boundary(&mesh_pieces) {
            ng.shape = Shape::Solid(mesh);
            ng.exact = Some(Exact::Body { body: exact });
        } else {
            warnings.push(format!(
                "solids: the engine could not close the faces of the result for step {}; \
                 that part of the object is as before the list",
                part.step
            ));
            continue;
        }
        rebuilt.insert((part.step.clone(), part.at), ng);
    }
    rebuilt
}

/// Put the rebuilt geometries back into their steps.
fn put_back(
    geometry: &mut Steps,
    steps: &[String],
    mut rebuilt: HashMap<(String, usize), Geometry>,
) {
    for step in steps {
        let old = solids_of(geometry, step);
        if old.is_empty() || !rebuilt.keys().any(|(s, _)| s == step) {
            continue;
        }
        let new: Vec<Geometry> = old
            .into_iter()
            .enumerate()
            .map(|(i, g)| rebuilt.remove(&(step.clone(), i)).unwrap_or(g))
            .collect();
        geometry.insert(step.clone(), list_value(new));
    }
}

/// Where the horizontal plane at `z` cuts a solid, in plan.
fn section_at(pieces: &[Convex], z: f64) -> MultiPolygon<f64> {
    let mut acc = MultiPolygon::<f64>(vec![]);
    for p in pieces {
        let Some(mut pts) = p.section([0.0, 0.0, 1.0], z) else {
            continue;
        };
        let m = scale(
            pts.iter().fold([0.0; 3], |a, q| add(a, *q)),
            1.0 / pts.len() as f64,
        );
        pts.sort_by(|a, b| {
            (a[1] - m[1])
                .atan2(a[0] - m[0])
                .total_cmp(&(b[1] - m[1]).atan2(b[0] - m[0]))
        });
        let poly = Polygon::new(
            LineString::new(pts.iter().map(|q| Coord { x: q[0], y: q[1] }).collect()),
            vec![],
        );
        if poly.unsigned_area() > 1e-12 {
            acc = acc.union(&MultiPolygon(vec![poly]));
        }
    }
    acc
}

/// The cut areas the plan draws (items of class `cut`): the entries are applied to them at the
/// plan's cut height, in order. The whole outline and the core layer gain what is added; every
/// layer loses what is taken, and the other layers what an add covers.
fn plan_regions(
    def: &TypeDefinition,
    env: &opo_feel::Scope,
    geometry: &mut Steps,
    worked: &Worked,
) {
    use opo_model::LineClass;
    let z = match env.get("view").map(Value::to_json) {
        Some(v) => v["cut_height"].as_f64().unwrap_or(1.2),
        None => 1.2,
    };
    let core = match env.get("core_index") {
        Some(Value::Number(n)) => Some(*n as usize),
        _ => None,
    };
    // (step, whether its items are layers) of every cut region item of the plan representations.
    let mut steps: Vec<(String, bool)> = Vec::new();
    for rep in &def.representations {
        if !rep.id.starts_with("plan.") {
            continue;
        }
        for item in rep.items.iter().flatten() {
            if item.class != Some(LineClass::Cut) {
                continue;
            }
            let layer = item.role.as_deref() == Some("layer");
            if !steps.iter().any(|(s, _)| *s == item.geometry) {
                steps.push((item.geometry.clone(), layer));
            }
        }
    }
    for (step, layer) in steps {
        let old = solids_of(geometry, &step);
        if old.is_empty() {
            continue;
        }
        let mut new = Vec::with_capacity(old.len());
        let mut changed = false;
        for mut g in old {
            let Shape::Region {
                plane: crate::Plane::Xy,
                shape,
            } = &g.shape
            else {
                new.push(g);
                continue;
            };
            let role = if !layer || core.is_none() || g.index == core {
                AreaRole::Whole
            } else {
                AreaRole::Layer
            };
            let area = apply_to_area(shape, worked, z, role);
            if area != *shape {
                changed = true;
                // The exact form of a region of straight edges is its polygons.
                if let Some(Exact::Profile { plane, profile }) = &g.exact {
                    if profile.to_polygons().is_some() {
                        g.exact = Some(Exact::Profile {
                            plane: *plane,
                            profile: crate::exact::Profile::polygons(&area),
                        });
                    }
                }
                g.shape = Shape::Region {
                    plane: crate::Plane::Xy,
                    shape: area,
                };
            }
            new.push(g);
        }
        if changed {
            geometry.insert(step, list_value(new));
        }
    }
}

/// Apply the list of the object's `solid_list` slot to its geometry. A missing or empty list
/// changes nothing at all. Problems with an entry, or with the body, go to `warnings`, each
/// naming the entry; the entry is then left out and the body is as it was before it.
pub(crate) fn apply(
    def: &TypeDefinition,
    env: &opo_feel::Scope,
    geometry: &mut Steps,
    warnings: &mut Vec<String>,
) {
    let Some(slot) = def
        .slots
        .iter()
        .flatten()
        .find(|s| s.kind == SlotType::SolidList)
    else {
        return;
    };
    let Some(list) = env.get(&slot.name).map(Value::to_json) else {
        return;
    };
    let (entries, problems) = parse(&list);
    warnings.extend(problems);
    if entries.is_empty() {
        return;
    }
    let (body_steps, layer_steps) = model_steps(def);
    let bodies = match read_parts(geometry, &body_steps) {
        Ok(b) if !b.is_empty() => b,
        Ok(_) => {
            warnings.push(
                "solids: the object has no solid body with an exact form, so the list is not \
                 applied"
                    .into(),
            );
            return;
        }
        Err((step, why)) => {
            warnings.push(format!(
                "solids: the body of the object (step {step}) cannot be changed by the list: \
                 {why}; no entry is applied"
            ));
            return;
        }
    };
    // The layer solids partition the body, so what is measured exactly for the body must be for
    // them too: they are read before the entries are chosen.
    let layers = read_parts(geometry, &layer_steps);
    let mut parts: Vec<(Body, Vec<Convex>)> = bodies
        .iter()
        .map(|b| (b.body.clone(), b.pieces.clone()))
        .collect();
    if let Ok(ls) = &layers {
        parts.extend(ls.iter().map(|l| (l.body.clone(), l.pieces.clone())));
    }
    let work = select(
        entries,
        bodies.iter().flat_map(|b| b.pieces.clone()).collect(),
        &parts,
        warnings,
    );
    if work.is_empty() {
        return;
    }
    let rebuilt = rebuild(&bodies, 0, &work, warnings);
    put_back(geometry, &body_steps, rebuilt);
    // The layer solids partition the body: they lose what the entries take and what an add
    // covers, and the core layer gains what is added, so hatches and quantities agree.
    match layers {
        Ok(layers) if !layers.is_empty() => {
            let core = match env.get("core_index") {
                Some(Value::Number(n)) => Some(*n as usize),
                _ => None,
            };
            let attach = layers
                .iter()
                .position(|l| l.geometry.index == core && core.is_some())
                .unwrap_or(0);
            let rebuilt = rebuild(&layers, attach, &work, warnings);
            put_back(geometry, &layer_steps, rebuilt);
        }
        Ok(_) => {}
        Err((step, why)) => warnings.push(format!(
            "solids: the layers (step {step}) cannot be changed by the list: {why}; they are as \
             before the list"
        )),
    }
    plan_regions(def, env, geometry, &Worked(work));
}

#[cfg(test)]
mod tests {
    /// Pieces that lie side by side: the faces they share are inside the solid, so the seams
    /// are left out and only the outside faces of the row remain.
    #[test]
    fn the_faces_that_pieces_share_are_not_on_the_surface() {
        let cube = |x: f64| {
            let (lo, hi) = ([x, 0.0, 0.0], [x + 1.0, 1.0, 1.0]);
            let pts: Vec<[f64; 3]> = (0..8)
                .map(|i| {
                    [
                        if i & 1 == 0 { lo[0] } else { hi[0] },
                        if i & 2 == 0 { lo[1] } else { hi[1] },
                        if i & 4 == 0 { lo[2] } else { hi[2] },
                    ]
                })
                .collect();
            Convex::hull(&pts).unwrap()
        };
        let row: Vec<Convex> = (0..50).map(|i| cube(i as f64)).collect();
        let seams = Seams::new(&row).expect("many pieces");
        let mut kept = 0;
        for (i, piece) in row.iter().enumerate() {
            for t in piece.triangles() {
                if !seams.is_inside(i, t) {
                    kept += 1;
                }
            }
        }
        // 4 long sides of 50 squares and 2 ends: 2 triangles each.
        assert_eq!(kept, (4 * 50 + 2) * 2);
    }

    use super::*;

    #[test]
    fn the_faces_of_a_thin_pipe_in_one_plane_join_without_the_overlay_library_failing() {
        // The faces of a pipe of 21 mm across, cut by a plane, as `opo section` meets them
        // (opo-rs#460): the overlay library panics on them unless the corners are snapped.
        let (reverse, faces): (bool, Vec<Vec<[f64; 2]>>) = serde_json::from_str(include_str!(
            "../tests/fixtures/pipe-faces-in-one-plane.json"
        ))
        .unwrap();
        let joined = union_of_faces(&faces, reverse);
        let area: f64 = joined.0.iter().map(|p| p.unsigned_area()).sum();
        // About 76 mm² of faces: the exact figure is not the point, a result is.
        assert!(area > 5e-5 && area < 1e-3, "{area}");
    }
    use crate::exact::Loop;
    use serde_json::json;

    fn cuboid(lo: V, hi: V) -> Body {
        Body::cuboid(lo, hi)
    }

    fn as_json(b: &Body) -> Json {
        serde_json::to_value(b).unwrap()
    }

    #[test]
    fn the_inline_form_is_what_opo_exact_writes() {
        let b = cuboid([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]);
        let text = serde_json::to_string(&b).unwrap();
        let back: Body = serde_json::from_str(&text).unwrap();
        assert_eq!(back, b);
        assert!(validate(&b).is_ok());
    }

    #[test]
    fn an_empty_or_missing_list_is_no_entries() {
        assert_eq!(parse(&Json::Null), (vec![], vec![]));
        assert_eq!(parse(&json!([])), (vec![], vec![]));
    }

    #[test]
    fn entries_are_read_in_order_with_their_positions() {
        let a = as_json(&cuboid([0.0; 3], [1.0; 3]));
        let list = json!([
            {"op": "subtract", "solid": a, "ref": "any id the engine ignores"},
            {"op": "add", "solid": a},
        ]);
        let (e, p) = parse(&list);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].position, e[0].op), (1, Op::Subtract));
        assert_eq!((e[1].position, e[1].op), (2, Op::Add));
    }

    #[test]
    fn a_bad_entry_is_reported_with_its_position_and_the_rest_are_kept() {
        let a = as_json(&cuboid([0.0; 3], [1.0; 3]));
        let list = json!([
            {"op": "add", "solid": a},
            {"op": "carve", "solid": a},
            {"op": "add"},
            {"op": "subtract", "solid": {"kind": "ghost"}},
            "text",
        ]);
        let (e, p) = parse(&list);
        assert_eq!(e.len(), 1);
        assert_eq!(p.len(), 4, "{p:?}");
        assert!(p[0].starts_with("solids: entry 2:") && p[0].contains("carve"));
        assert!(p[1].starts_with("solids: entry 3 (add): it has no solid"));
        assert!(p[2].starts_with("solids: entry 4 (subtract):"));
        assert!(p[3].starts_with("solids: entry 5:"));
        assert!(p.iter().all(|m| m.ends_with("the entry is left out")));
    }

    #[test]
    fn an_open_loop_is_reported() {
        let mut b = cuboid([0.0; 3], [1.0; 3]);
        if let Body::Extrusion { outer, .. } = &mut b {
            outer.0[3].points[0][0] += 0.01;
            outer.0[3].points[1][0] += 0.01;
        }
        let why = validate(&b).unwrap_err();
        assert!(why.contains("not closed"), "{why}");
    }

    #[test]
    fn solids_that_are_not_supported_are_refused_with_the_reason() {
        // An arch (a half circle closed by a line) has a curved edge and is not a cylinder.
        let arch = Body::Extrusion {
            outer: Loop(vec![
                crate::exact::NurbsCurve::arc([0.0, 0.0], 1.0, 0.0, std::f64::consts::PI, 0.0),
                crate::exact::NurbsCurve {
                    degree: 1,
                    knots: vec![0.0, 0.0, 2.0, 2.0],
                    points: vec![[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
                    weights: vec![1.0, 1.0],
                },
            ]),
            holes: vec![],
            direction: [0.0, 0.0, 1.0],
        };
        assert!(validate(&arch).unwrap_err().contains("not a circle"));
        // A circle pulled along a slant is not a right cylinder.
        let slanted = Body::Extrusion {
            outer: Loop::circle([0.0, 0.0], 1.0, 0.0),
            holes: vec![],
            direction: [0.5, 0.0, 1.0],
        };
        assert!(validate(&slanted).unwrap_err().contains("right cylinder"));
        // A circle with a hole in it.
        let ring = Body::Extrusion {
            outer: Loop::circle([0.0, 0.0], 1.0, 0.0),
            holes: vec![Loop::circle([0.0, 0.0], 0.5, 0.0).reversed()],
            direction: [0.0, 0.0, 1.0],
        };
        assert!(validate(&ring).unwrap_err().contains("holes"));
        let face = Body::Face {
            outer: Loop::polygon(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]),
            holes: vec![],
        };
        assert!(validate(&face).unwrap_err().contains("no volume"));
        let flat = Body::Extrusion {
            outer: Loop::polygon(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]),
            holes: vec![],
            direction: [0.0, 0.0, 0.0],
        };
        assert!(validate(&flat).unwrap_err().contains("no thickness"));
        let diff = Body::Difference {
            from: Box::new(cuboid([0.0; 3], [1.0; 3])),
            minus: vec![],
        };
        assert!(validate(&diff).unwrap_err().contains("difference"));
    }

    fn mesh_volume(ps: &[Convex]) -> f64 {
        let ps: Vec<Convex> = ps.to_vec();
        match boundary(&ps) {
            Some(s) => s.volume(),
            None => panic!("not closed; pieces volume {}", volume(&ps)),
        }
    }

    #[test]
    fn the_boundary_of_one_box_is_that_box() {
        let ps = pieces(&cuboid([0.0; 3], [2.0, 3.0, 4.0])).unwrap();
        let s = boundary(&ps).unwrap();
        assert!((s.volume() - 24.0).abs() < 1e-9);
        // Six faces of two triangles each: the pieces' shared faces are gone.
        assert_eq!(s.faces.len(), 12, "{}", s.faces.len());
    }

    fn turned_prism(c: [f64; 2], w: f64, d: f64, z: (f64, f64), deg: f64) -> Body {
        let (s, k) = deg.to_radians().sin_cos();
        let p = |x: f64, y: f64| [c[0] + x * k - y * s, c[1] + x * s + y * k, z.0];
        Body::Extrusion {
            outer: Loop::polygon(&[p(-w, -d), p(w, -d), p(w, d), p(-w, d)]),
            holes: vec![],
            direction: [0.0, 0.0, z.1 - z.0],
        }
    }

    #[test]
    fn turned_boxes_give_a_closed_solid_with_the_right_volume() {
        // A wall turned 30 degrees, 4 × 0.2 × 3, with a niche turned 30 degrees and one at 77.
        let wall = turned_prism([1.0, 2.0], 2.0, 0.1, (0.0, 3.0), 30.0);
        let niche = turned_prism([1.5, 2.0], 0.25, 0.1, (1.0, 1.5), 30.0);
        let skew = turned_prism([-0.5, 1.5], 0.4, 0.4, (2.0, 2.6), 77.0);
        let mut left = pieces(&wall).unwrap();
        for c in [&niche, &skew] {
            left = take_away(left, &pieces(c).unwrap());
        }
        let m = boundary(&left).expect("closed");
        // The niche (0.5 × 0.2 × 0.5, all of it in the wall) takes 0.05 and the second solid
        // takes some more: the mesh has the volume of the pieces, to 1e-9.
        assert!(m.volume() < 2.4 - 0.05 + 1e-9, "{}", m.volume());
        assert!((m.volume() - volume(&left)).abs() < 1e-9);
    }

    #[test]
    fn the_boundary_of_a_box_with_a_hole_through_it() {
        let slab = pieces(&cuboid([0.0; 3], [6.0, 4.0, 0.2])).unwrap();
        let hole = pieces(&cuboid([1.0, 1.0, -0.1], [2.0, 2.0, 0.4])).unwrap();
        let left = take_away(slab, &hole);
        assert!((mesh_volume(&left) - 4.6).abs() < 1e-9);
    }

    #[test]
    fn the_boundary_of_a_block_standing_on_a_slab() {
        let mut all = pieces(&cuboid([0.0; 3], [6.0, 4.0, 0.2])).unwrap();
        all.extend(pieces(&cuboid([1.0, 1.0, 0.2], [1.5, 1.5, 0.3])).unwrap());
        assert!((mesh_volume(&all) - 4.825).abs() < 1e-9);
    }

    #[test]
    fn a_block_flush_with_the_edge_of_a_slab() {
        let mut all = pieces(&cuboid([0.0; 3], [6.0, 4.0, 0.2])).unwrap();
        all.extend(pieces(&cuboid([5.5, 1.0, 0.2], [6.0, 1.5, 0.3])).unwrap());
        assert!((mesh_volume(&all) - 4.825).abs() < 1e-9);
    }

    #[test]
    fn the_boundary_of_a_wall_with_a_niche_open_to_its_face() {
        let wall = pieces(&cuboid([0.0, -0.115, 0.0], [5.0, 0.115, 3.0])).unwrap();
        let niche = pieces(&cuboid([2.2, -0.005, 1.0], [2.8, 0.115, 2.0])).unwrap();
        let left = take_away(wall, &niche);
        assert!((mesh_volume(&left) - (3.45 - 0.072)).abs() < 1e-9);
    }

    #[test]
    fn a_vertical_section_is_in_height_and_offset_to_the_left() {
        // A box 2 m along x, y from -0.1 to 0.3, 3 m high, cut across the direction +x at x = 1:
        // the offset is the distance to the left (+y), the first coordinate the height.
        let b = pieces(&cuboid([0.0, -0.1, 0.0], [2.0, 0.3, 3.0])).unwrap();
        let region = vertical_section(&b, [1.0, 0.0], [1.0, 0.0]);
        assert!((region.unsigned_area() - 3.0 * 0.4).abs() < 1e-9);
        let xs: Vec<f64> = region
            .0
            .iter()
            .flat_map(|p| p.exterior().coords())
            .map(|c| c.x)
            .collect();
        let ys: Vec<f64> = region
            .0
            .iter()
            .flat_map(|p| p.exterior().coords())
            .map(|c| c.y)
            .collect();
        let (lo, hi) = (
            ys.iter().cloned().fold(f64::INFINITY, f64::min),
            ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        );
        assert!((lo + 0.1).abs() < 1e-9 && (hi - 0.3).abs() < 1e-9);
        assert!(xs.iter().all(|x| (-1e-9..=3.0 + 1e-9).contains(x)));
        // Across the direction -x the left is the other way round.
        let back = vertical_section(&b, [1.0, 0.0], [-1.0, 0.0]);
        let ys: Vec<f64> = back
            .0
            .iter()
            .flat_map(|p| p.exterior().coords())
            .map(|c| c.y)
            .collect();
        let lo = ys.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!((lo + 0.3).abs() < 1e-9);
        // A plane that misses the box gives nothing.
        assert!(vertical_section(&b, [5.0, 0.0], [1.0, 0.0]).0.is_empty());
    }

    fn bar(c: [f64; 3], r: f64, d: V) -> Body {
        Body::cylinder(c, add(c, d), r).unwrap()
    }

    #[test]
    fn a_round_bar_is_accepted_and_drawn_as_one_convex_piece() {
        let b = bar([1.0, -1.0, 1.5], 0.05, [0.0, 2.0, 0.0]);
        assert!(validate(&b).is_ok());
        let p = pieces(&b).unwrap();
        assert_eq!(p.len(), 1);
        // The chords are inside the circle: a little less than pi r^2 x 2, within 2e-3 (64 chords).
        let exact = std::f64::consts::PI * 0.05 * 0.05 * 2.0;
        assert!(volume(&p) < exact && volume(&p) > exact * (1.0 - 2e-3));
    }

    /// The space above the cone z = 1 - r/2 for a quarter turn from +x to +y about the z axis.
    fn cone_wedge() -> Body {
        let pts = [
            [0.0, 0.0, 1.0],
            [2.0, 0.0, 0.0],
            [2.0, 0.0, 3.0],
            [0.0, 0.0, 3.0],
        ];
        Body::Revolution {
            outer: crate::exact::Loop::polygon(&pts),
            holes: vec![],
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise: 0.0,
        }
    }

    #[test]
    fn a_cone_wedge_is_accepted_exact_and_drawn_as_convex_pieces() {
        let w = cone_wedge();
        assert!(validate(&w).is_ok());
        assert!(has_round(&w));
        let p = pieces(&w).unwrap();
        // Facets lie inside the cone's wedge: a little less than the exact volume.
        let exact = w.volume();
        assert!(
            volume(&p) < exact && volume(&p) > exact * 0.995,
            "{} {exact}",
            volume(&p)
        );
    }

    #[test]
    fn a_wall_cut_by_a_cone_wedge_is_measured_exactly() {
        let wall = cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        let cut = Body::Difference {
            from: Box::new(wall),
            minus: vec![cone_wedge()],
        };
        let v = strict_volume(&cut).unwrap();
        assert!(v < 1.0 && v > 0.5, "{v}");
        let drawn = volume(&pieces(&cut).unwrap());
        assert!((drawn - v).abs() < 5e-3, "{drawn} vs {v}");
    }

    /// An arched door cut through a wall (an extrusion of an outline with an arc), from side to
    /// side: in the xy plane first, then turned so that y is the height and z the depth.
    fn arched_door(x0: f64, width: f64, height: f64) -> Body {
        use crate::exact::{Loop, NurbsCurve};
        let r = width / 2.0;
        let top = height - r;
        let loop_ = Loop(vec![
            NurbsCurve::line([x0, 0.0, -0.5], [x0 + width, 0.0, -0.5]),
            NurbsCurve::line([x0 + width, 0.0, -0.5], [x0 + width, top, -0.5]),
            NurbsCurve::arc([x0 + r, top], r, 0.0, std::f64::consts::PI, -0.5),
            NurbsCurve::line([x0, top, -0.5], [x0, 0.0, -0.5]),
        ]);
        Body::Extrusion {
            outer: loop_,
            holes: vec![],
            direction: [0.0, 0.0, 1.0],
        }
        .transformed(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ])
    }

    /// The common case outside the pavilion: a wall with an arched door and a niche beside it,
    /// under a roof corner. The list is applied, the wall is measured exactly, and the door's
    /// arch is the true arch.
    #[test]
    fn a_wall_with_an_arched_door_and_a_niche_takes_a_cone_wedge() {
        let wall = cuboid([0.0, -0.115, 0.0], [5.0, 0.115, 3.0]);
        let door = arched_door(2.0, 0.9, 2.2);
        let niche = cuboid([3.2, -0.115, 0.9], [4.0, 0.0, 1.9]);
        let body = Body::Difference {
            from: Box::new(wall.clone()),
            minus: vec![door, niche],
        };
        let wedge = cone_wedge();
        let list = serde_json::json!([{"op": "subtract", "solid": as_json(&wedge)}]);
        let (entries, mut problems) = parse(&list);
        assert!(problems.is_empty(), "{problems:?}");
        let worked = work_out(entries, &body, &mut problems).expect("the wedge is applied");
        assert!(problems.is_empty(), "{problems:?}");
        let mut warnings = Vec::new();
        let result = worked.apply_to_body(&body, &mut warnings).expect("a body");
        assert!(warnings.is_empty(), "{warnings:?}");
        // The wall less the arched door (a rectangle and a half circle), the niche and the wedge.
        let door_area = 0.9 * (2.2 - 0.45) + std::f64::consts::PI * 0.45 * 0.45 / 2.0;
        let plain = 5.0 * 0.23 * 3.0 - door_area * 0.23 - 0.8 * 0.115 * 1.0;
        let wedge_only = strict_volume(&Body::Difference {
            from: Box::new(wall.clone()),
            minus: vec![wedge],
        })
        .unwrap();
        let wedge_takes = 5.0 * 0.23 * 3.0 - wedge_only;
        assert!(wedge_takes > 1e-4);
        let got = strict_volume(&result).unwrap();
        assert!(
            (got - (plain - wedge_takes)).abs() < 1e-9,
            "{got} vs {}",
            plain - wedge_takes
        );
    }

    /// A wedge over an arched door's wall, in a wall made of two extrusions (the parts of a
    /// wall at a join): the arch goes through the part it meets.
    #[test]
    fn an_arch_through_one_part_of_a_wall_in_parts_is_measured_exactly() {
        let a = cuboid([0.0, -0.115, 0.0], [3.0, 0.115, 3.0]);
        let b = cuboid([3.0, -0.115, 0.0], [5.0, 0.115, 3.0]);
        let body = Body::Difference {
            from: Box::new(Body::Union { of: vec![a, b] }),
            minus: vec![arched_door(1.0, 0.9, 2.2)],
        };
        let door_area = 0.9 * (2.2 - 0.45) + std::f64::consts::PI * 0.45 * 0.45 / 2.0;
        let want = 5.0 * 0.23 * 3.0 - door_area * 0.23;
        assert!((strict_volume(&body).unwrap() - want).abs() < 1e-9);
    }

    #[test]
    fn a_pipe_through_a_wall_is_measured_exactly() {
        let wall = cuboid([0.0, -0.115, 0.0], [5.0, 0.115, 3.0]);
        let pipe = bar([2.5, -1.0, 1.5], 0.05, [0.0, 2.0, 0.0]);
        let cut = Body::Difference {
            from: Box::new(wall),
            minus: vec![pipe],
        };
        let want = 5.0 * 3.0 * 0.23 - std::f64::consts::PI * 0.05 * 0.05 * 0.23;
        assert!((strict_volume(&cut).unwrap() - want).abs() < 1e-9);
    }

    #[test]
    fn a_blind_pipe_is_measured_exactly_too() {
        let wall = cuboid([0.0, -0.115, 0.0], [5.0, 0.115, 3.0]);
        // From beyond the front face to 0.1 m into the wall: the length inside is 0.1 + ... = 0.215 - 0.115.
        let pipe = bar([2.5, 0.2, 1.5], 0.05, [0.0, -0.2, 0.0]);
        let cut = Body::Difference {
            from: Box::new(wall),
            minus: vec![pipe],
        };
        // Axis from y = 0.2 to y = 0: inside the wall from 0.115 to 0.
        let want = 5.0 * 3.0 * 0.23 - std::f64::consts::PI * 0.05 * 0.05 * 0.115;
        assert!((strict_volume(&cut).unwrap() - want).abs() < 1e-9);
    }

    #[test]
    fn a_pipe_that_meets_the_end_of_the_wall_is_refused_with_the_entry_number() {
        let wall = cuboid([0.0, -0.115, 0.0], [5.0, 0.115, 3.0]);
        let base = pieces(&wall).unwrap();
        let entries = |op: Op, solid: Body| {
            vec![Entry {
                position: 3,
                op,
                solid,
            }]
        };
        let mut warnings = Vec::new();
        // Half in the wall, half past its end: the bar's length inside changes across its width.
        let edge = bar([0.02, -1.0, 1.5], 0.05, [0.0, 2.0, 0.0]);
        let work = select(
            entries(Op::Subtract, edge),
            base.clone(),
            &[(wall.clone(), base.clone())],
            &mut warnings,
        );
        assert!(work.is_empty());
        assert!(
            warnings[0].starts_with("solids: entry 3 (subtract): ")
                && warnings[0].contains("exactly")
                && warnings[0].ends_with("the entry is left out"),
            "{warnings:?}"
        );
        // Through it, clear of the ends: kept.
        let mut warnings = Vec::new();
        let through = bar([2.5, -1.0, 1.5], 0.05, [0.0, 2.0, 0.0]);
        let work = select(
            entries(Op::Subtract, through),
            base.clone(),
            &[(wall.clone(), base.clone())],
            &mut warnings,
        );
        assert_eq!(work.len(), 1);
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}
