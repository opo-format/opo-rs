//! The host agreement between a wall and the objects it hosts (proposal 0004, spec §4.7).
//!
//! A host (wall) provides named values ([`provides`]); a hosted object (door, window) reads
//! them as `host.<name>`, says where it seats ([`seat_y`]) and gives back its void and reveal
//! rules. The host applies them to its own drawing ([`cut_host_plan`]). This module covers a
//! straight host along +x with the hosted object at a distance along it, which is what the
//! reference renderer needs; applications with their own geometry engine do the same with it.

use geo::{BooleanOps, MultiPolygon};
use serde_json::{Map, Value as Json, json};

use crate::Error;
use crate::derive::{cut_height, section};
use crate::geometry::Solid;
use crate::run::{Evaluation, resolve_material};
use opo_model::TypeDefinition;

/// The values a host provides at its defaults: every `opo::host.provides` formula evaluated.
pub fn provides(def: &TypeDefinition, ev: &Evaluation) -> Result<Map<String, Json>, Error> {
    let mut out = Map::new();
    for (k, v) in def.host.iter().flat_map(|h| h.provides.iter().flatten()) {
        let expr = v
            .as_str()
            .ok_or_else(|| Error::Op(format!("host.provides.{k} is not a formula")))?;
        out.insert(k.clone(), ev.eval(expr)?.to_json());
    }
    Ok(out)
}

/// A hosted object's `seat` (proposal 0004): the plane of the host its y = 0 lines up with,
/// and an offset formula.
fn seat_of(def: &TypeDefinition) -> (String, Option<String>) {
    let seat = def.host.as_ref().and_then(|h| h.extra.get("seat"));
    let to = seat
        .and_then(|s| s.get("to"))
        .and_then(Json::as_str)
        .unwrap_or("axis")
        .to_owned();
    let offset = seat
        .and_then(|s| s.get("offset"))
        .and_then(Json::as_str)
        .map(str::to_owned);
    (to, offset)
}

/// The y of a named plane of the host (a seat name), from the host's values.
pub fn plane_y(name: &str, host: &Map<String, Json>) -> f64 {
    let g = |k: &str| host.get(k).and_then(Json::as_f64).unwrap_or(0.0);
    match name {
        "face_front" => g("face_front"),
        "face_back" => -g("face_back"),
        "core_front" => g("core_front"),
        "core_back" => -g("core_back"),
        "core_centre" => (g("core_front") - g("core_back")) / 2.0,
        _ => 0.0,
    }
}

/// Where a hosted object's y = 0 sits in the host: the seat plane plus the offset, evaluated
/// in the hosted object's own evaluation (which was run with the host's values).
pub fn seat_y(def: &TypeDefinition, ev: &Evaluation, host: &Map<String, Json>) -> f64 {
    let (to, offset) = seat_of(def);
    let off = offset
        .and_then(|e| ev.eval(&e).ok())
        .and_then(|v| v.to_json().as_f64())
        .unwrap_or(0.0);
    plane_y(&to, host) + off
}

/// The context to run a hosted object with: the host's values under `host`.
pub fn hosted_context(host: &Map<String, Json>) -> Map<String, Json> {
    let mut c = Map::new();
    // An object in two walls (proposal 0072) is given `host2` and `corner` inside the host
    // map ([`crate::corner::hosts`]); they are context values of their own.
    let mut inner = host.clone();
    for k in ["host2", "corner"] {
        if let Some(v) = inner.remove(k) {
            c.insert(k.into(), v);
        }
    }
    c.insert("host".into(), Json::Object(inner));
    c
}

/// The host's values with each declared input of the hosted object read by its own name: an
/// input `underside` with `from: "bottom"` (proposal 0048) is `host.underside`, the value the
/// host provides as `bottom`. An input with no `from`, or whose `from` the host does not
/// provide, is left as it is (the host gives it by its own name, or the object's default
/// stands).
pub fn host_for(def: &TypeDefinition, host: &Map<String, Json>) -> Map<String, Json> {
    match def.host.as_ref().and_then(|h| h.inputs.as_ref()) {
        Some(inputs) => read_inputs(inputs, host),
        None => host.clone(),
    }
}

/// [`host_for`] for the declared inputs themselves.
fn read_inputs(inputs: &Map<String, Json>, host: &Map<String, Json>) -> Map<String, Json> {
    let mut out = host.clone();
    for (name, decl) in inputs {
        if let Some(v) = decl
            .get("from")
            .and_then(Json::as_str)
            .filter(|f| *f != name)
            .and_then(|f| host.get(f))
        {
            out.insert(name.clone(), v.clone());
        }
    }
    out
}

/// The first declared value of a flip axis of a hosted object (`opo::host.flip`): the way the
/// object is drawn.
fn first_flip_value(def: &TypeDefinition, axis: &str) -> Option<Json> {
    def.host
        .as_ref()?
        .flip
        .as_ref()?
        .get(axis)?
        .get("values")?
        .as_array()?
        .first()
        .cloned()
}

/// Whether the flip axes `x` and `y` of a hosted object are turned from their first declared
/// value, in a map of flip values (`{x: "right", y: "back"}`). An object is drawn with each
/// axis at its first value; the engine mirrors it for the others (spec §4.7).
pub fn flips_in(def: &TypeDefinition, flip: Option<&Json>) -> [bool; 2] {
    ["x", "y"].map(|axis| {
        let given = flip.and_then(|f| f.get(axis));
        match (first_flip_value(def, axis), given) {
            (Some(first), Some(v)) => *v != first,
            _ => false,
        }
    })
}

/// [`flips_in`] for an evaluated object (its `flip` context).
pub fn flips(def: &TypeDefinition, ev: &Evaluation) -> [bool; 2] {
    let flip = ev.eval("flip").ok().map(|v| v.to_json());
    flips_in(def, flip.as_ref())
}

/// The host seen from its back: front and back faces, cores, exterior side and layer order
/// swapped. An object flipped on `y` is evaluated in it, then mirrored across the host's
/// location line, so it seats on the other side the way it would on the front.
pub fn swapped(host: &Map<String, Json>) -> Map<String, Json> {
    let mut h = host.clone();
    let mut swap = |a: &str, b: &str| {
        let (va, vb) = (host.get(a).cloned(), host.get(b).cloned());
        for (k, v) in [(a, vb), (b, va)] {
            match v {
                Some(v) => h.insert(k.into(), v),
                None => h.remove(k),
            };
        }
    };
    swap("face_front", "face_back");
    swap("core_front", "core_back");
    let neg = |k: &str| host.get(k).and_then(Json::as_f64).map(|v| json!(-v));
    for (k, v) in [("y_min", neg("y_max")), ("y_max", neg("y_min"))] {
        if let Some(v) = v {
            h.insert(k.into(), v);
        }
    }
    // Seen from the back the wall bends the other way (proposal 0073): the radius changes
    // sign and the two faces change places.
    let neg_r = |k: &str| match host.get(k) {
        Some(Json::Number(n)) => n.as_f64().map(|v| json!(-v)),
        Some(Json::Null) => Some(Json::Null),
        _ => None,
    };
    for (k, v) in [
        ("radius", neg_r("radius")),
        ("face_front_radius", neg_r("face_back_radius")),
        ("face_back_radius", neg_r("face_front_radius")),
    ] {
        if let Some(v) = v {
            h.insert(k.into(), v);
        }
    }
    if let Some(e) = host.get("exterior").and_then(Json::as_str) {
        let e = match e {
            "front" => "back",
            "back" => "front",
            other => other,
        };
        h.insert("exterior".into(), json!(e));
    }
    if let Some(Json::Array(ls)) = host.get("layers") {
        h.insert(
            "layers".into(),
            Json::Array(ls.iter().rev().cloned().collect()),
        );
    }
    h
}

/// The context to run a hosted object with, given its parameter values: the host's values
/// under `host`, seen from the back ([`swapped`]) when the values flip the object on `y`.
pub fn hosted_context_for(
    def: &TypeDefinition,
    values: &Map<String, Json>,
    host: &Map<String, Json>,
) -> Map<String, Json> {
    let host = host_for(def, host);
    if flips_in(def, values.get("flip"))[1] {
        hosted_context(&swapped(&host))
    } else {
        hosted_context(&host)
    }
}

/// A point of a hosted object mirrored for its flips: across x = 0 for `x` (the hinge side
/// of a door) and across y = 0 for `y` (its swing side).
pub fn mirror_point(p: [f64; 3], m: [bool; 2]) -> [f64; 3] {
    [
        if m[0] { -p[0] } else { p[0] },
        if m[1] { -p[1] } else { p[1] },
        p[2],
    ]
}

/// A solid mirrored for flips (see [`mirror_point`]), its faces kept outward.
pub fn mirrored(s: &Solid, m: [bool; 2]) -> Solid {
    let mut faces = s.faces.clone();
    if m[0] != m[1] {
        faces.iter_mut().for_each(|t| t.swap(1, 2));
    }
    Solid {
        points: s.points.iter().map(|p| mirror_point(*p, m)).collect(),
        faces,
    }
}

/// Where a hosted object's y = 0 sits in the host, as [`seat_y`], for an object whose
/// geometry is mirrored for its flips: flipped on `y`, it seats in the host seen from the
/// back, mirrored across the location line. `host` is the host's own values.
pub fn flipped_seat_y(def: &TypeDefinition, ev: &Evaluation, host: &Map<String, Json>) -> f64 {
    if flips(def, ev)[1] {
        -seat_y(def, ev, &swapped(host))
    } else {
        seat_y(def, ev, host)
    }
}

/// Move a solid.
pub fn translated(s: &Solid, d: [f64; 3]) -> Solid {
    Solid {
        points: s
            .points
            .iter()
            .map(|p| [p[0] + d[0], p[1] + d[1], p[2] + d[2]])
            .collect(),
        faces: s.faces.clone(),
    }
}

/// Place a hosted object's solid in the world: its local x runs along the host's path from
/// `origin` in direction `dir` (a unit vector), its local y towards the host's front (left of
/// the path) shifted by the seat, z unchanged.
pub fn placed(s: &Solid, origin: [f64; 2], dir: [f64; 2], seat: f64) -> Solid {
    Solid {
        points: s
            .points
            .iter()
            .map(|p| {
                let y = p[1] + seat;
                [
                    origin[0] + p[0] * dir[0] - y * dir[1],
                    origin[1] + p[0] * dir[1] + y * dir[0],
                    p[2],
                ]
            })
            .collect(),
        faces: s.faces.clone(),
    }
}

/// The plan footprint of a hosted object's void at height `h`, mirrored for its flips
/// ([`flips`]) and placed in the world (see [`placed`]; `seat` is [`flipped_seat_y`]).
pub fn void_footprint(
    hosted_def: &TypeDefinition,
    hosted_ev: &Evaluation,
    origin: [f64; 2],
    dir: [f64; 2],
    seat: f64,
    h: f64,
) -> Result<MultiPolygon<f64>, Error> {
    let step = hosted_def
        .host
        .as_ref()
        .and_then(|hh| hh.void.as_ref())
        .and_then(|v| v.get("geometry"))
        .and_then(Json::as_str)
        .unwrap_or("void");
    let m = flips(hosted_def, hosted_ev);
    let mut out = MultiPolygon::<f64>(Vec::new());
    for g in hosted_ev.items(step)? {
        if let Some(s) = g.solid() {
            out = out.union(&section(&placed(&mirrored(s, m), origin, dir, seat), h));
        }
    }
    Ok(out)
}

/// The plan footprint at height `h` of a hosted object's second void (proposal 0072: the
/// geometry named by `host.void2`, in the object's own frame), placed in the world as
/// [`void_footprint`] places the first. Empty for an object without one.
pub fn void2_footprint(
    hosted_def: &TypeDefinition,
    hosted_ev: &Evaluation,
    origin: [f64; 2],
    dir: [f64; 2],
    seat: f64,
    h: f64,
) -> Result<MultiPolygon<f64>, Error> {
    let step = hosted_def
        .host
        .as_ref()
        .and_then(|hh| hh.extra.get("void2"))
        .and_then(|v| v.get("geometry"))
        .and_then(Json::as_str);
    let mut out = MultiPolygon::<f64>(Vec::new());
    let Some(step) = step else { return Ok(out) };
    let m = flips(hosted_def, hosted_ev);
    for g in hosted_ev.items(step)? {
        if let Some(s) = g.solid() {
            out = out.union(&section(&placed(&mirrored(s, m), origin, dir, seat), h));
        }
    }
    Ok(out)
}

/// One cut region of a host's plan, with its material key and layer function.
#[derive(Debug, Clone)]
pub struct HostRegion {
    /// The cut shape.
    pub shape: MultiPolygon<f64>,
    /// Material key.
    pub material: Option<String>,
    /// Layer function (`structure`, `finish`…), if known.
    pub function: Option<String>,
}

/// The host's plan cut at the view's cut height with a hosted object at `x` along it: each
/// layer of the host (`opo::host.provides.layers`, front to back, matched to the host's layer
/// solids) minus the hosted object's void; openings cut the host square (decision 0028). At
/// `merge`, all layers are one region with the core's material (low detail).
#[allow(clippy::too_many_arguments)]
pub fn cut_host_plan(
    host_def: &TypeDefinition,
    host_ev: &Evaluation,
    layer_step: &str,
    hosted_def: &TypeDefinition,
    hosted_ev: &Evaluation,
    x: f64,
    merge: bool,
) -> Result<Vec<HostRegion>, Error> {
    let host = provides(host_def, host_ev)?;
    let h = cut_height(host_ev);
    let seat = seat_y(hosted_def, hosted_ev, &host);
    // The void, cut at the same height, in host coordinates.
    let mut void = MultiPolygon::<f64>(Vec::new());
    let void_step = hosted_def
        .host
        .as_ref()
        .and_then(|hh| hh.void.as_ref())
        .and_then(|v| v.get("geometry"))
        .and_then(Json::as_str)
        .unwrap_or("void");
    for g in hosted_ev.items(void_step)? {
        if let Some(s) = g.solid() {
            void = void.union(&section(&translated(s, [x, seat, 0.0]), h));
        }
    }
    let functions: Vec<Option<String>> = host
        .get("layers")
        .and_then(Json::as_array)
        .map(|ls| {
            ls.iter()
                .map(|l| l.get("function").and_then(Json::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let item = opo_model::RepresentationItem::new(layer_step).with_material("each.material");
    let mut layers = Vec::new();
    for (i, g) in host_ev.items(layer_step)?.iter().enumerate() {
        let Some(s) = g.solid() else { continue };
        let material = match resolve_material(&item, &host_ev.env, g)? {
            Some(opo_feel::Value::String(k)) if !k.is_empty() => Some(k),
            _ => None,
        };
        let shape = section(s, h);
        layers.push(HostRegion {
            shape,
            material,
            function: functions.get(i).cloned().flatten(),
        });
    }
    let mut out = Vec::new();
    for l in &layers {
        out.push(HostRegion {
            shape: l.shape.difference(&void),
            material: l.material.clone(),
            function: l.function.clone(),
        });
    }
    if merge {
        let core = out
            .iter()
            .find(|r| r.function.as_deref() == Some("structure"))
            .and_then(|r| r.material.clone());
        let shape = out
            .iter()
            .fold(MultiPolygon(Vec::new()), |acc, r| acc.union(&r.shape));
        return Ok(vec![HostRegion {
            shape,
            material: core,
            function: Some("structure".into()),
        }]);
    }
    Ok(out)
}

/// A solid of a host-and-hosted model, with its material key.
#[derive(Debug, Clone)]
pub struct ModelPart {
    /// The solid, in host coordinates.
    pub solid: Solid,
    /// Material key.
    pub material: Option<String>,
    /// True for the host's pieces, false for the hosted object's.
    pub from_host: bool,
}

/// The 3D model of a host with one hosted object at `x` (proposal 0004), for views of the
/// pair: the host as one solid with the hosted object's void cut out square (decision 0028),
/// or, with `layers`, one solid per layer (for hatching a section by layer), and the hosted
/// object's solids of `hosted_model` moved onto their seat. Straight hosts along +x with
/// voids of any number of boxes; applications with a solid modeller subtract the void.
/// With `drawing`, the hosted object's parts follow the level-of-detail table for that view.
#[allow(clippy::too_many_arguments)]
pub fn hosted_model(
    host_def: &TypeDefinition,
    host_ev: &Evaluation,
    layer_step: &str,
    hosted_def: &TypeDefinition,
    hosted_ev: &Evaluation,
    hosted_model: &str,
    x: f64,
    layers: bool,
    drawing: Option<(opo_model::DrawingView, &opo_model::LodTable)>,
) -> Result<Vec<ModelPart>, Error> {
    let host = provides(host_def, host_ev)?;
    // An object flipped on x or y is mirrored, and seats from the other side of the host
    // when flipped on y (decision 0030), as the engine builds it.
    let m = flips(hosted_def, hosted_ev);
    let seat = flipped_seat_y(hosted_def, hosted_ev, &host);
    let void_step = hosted_def
        .host
        .as_ref()
        .and_then(|hh| hh.void.as_ref())
        .and_then(|v| v.get("geometry"))
        .and_then(Json::as_str)
        .unwrap_or("void");
    // Every void solid on its own (its box, in host coordinates): the host is cut by each
    // one, not by the box around all of them, so notches stay notches.
    let mut voids: Vec<[f64; 6]> = Vec::new();
    // Each void's solid in host coordinates, to cut the host by its true outline.
    let mut shapes: Vec<Option<Solid>> = Vec::new();
    for g in hosted_ev.items(void_step)? {
        if let Some(s) = g.solid() {
            let mut b = [f64::INFINITY; 3].to_vec();
            b.extend([f64::NEG_INFINITY; 3]);
            let s = &mirrored(s, m);
            shapes.push(Some(translated(s, [x, seat, 0.0])));
            for p in &translated(s, [x, seat, 0.0]).points {
                for k in 0..3 {
                    b[k] = b[k].min(p[k]);
                    b[k + 3] = b[k + 3].max(p[k]);
                }
            }
            voids.push([b[0], b[1], b[2], b[3], b[4], b[5]]);
        }
    }
    let functions: Vec<Option<String>> = host
        .get("layers")
        .and_then(Json::as_array)
        .map(|ls| {
            ls.iter()
                .map(|l| l.get("function").and_then(Json::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let item = opo_model::RepresentationItem::new(layer_step).with_material("each.material");
    let mut out = Vec::new();
    let mut bands = Vec::new();
    for (i, g) in host_ev.items(layer_step)?.iter().enumerate() {
        let Some(s) = g.solid() else { continue };
        let material = match resolve_material(&item, &host_ev.env, g)? {
            Some(opo_feel::Value::String(k)) if !k.is_empty() => Some(k),
            _ => None,
        };
        let (zb, zt) = s
            .points
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
                (a.min(p[2]), b.max(p[2]))
            });
        let plan = section(s, (zb + zt) / 2.0);
        let ext = |f: fn(&geo::Coord<f64>) -> f64| {
            plan.0
                .iter()
                .flat_map(|p| p.exterior().coords())
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), c| {
                    (a.min(f(c)), b.max(f(c)))
                })
        };
        let ((lx0, lx1), (ly0, ly1)) = (ext(|c| c.x), ext(|c| c.y));
        // The layer's outline in elevation (x, z); the voids are cut out when it is made thick.
        bands.push((
            rectangle(lx0, zb, lx1, zt),
            ly0,
            ly1,
            material,
            functions.get(i).cloned().flatten(),
        ));
    }
    let slab = |face: MultiPolygon<f64>, y0: f64, y1: f64| -> Result<Vec<Solid>, Error> {
        let mut out = Vec::new();
        for (face, a, b) in cut_slices(&face, y0, y1, &voids, &shapes) {
            let region = crate::geometry::Geometry::new(crate::geometry::Shape::Region {
                plane: crate::geometry::Plane::Xz,
                shape: face,
            })
            .into_value();
            let v = crate::ops::extrude(&region, a, b)?;
            out.extend(
                crate::geometry::flatten(&v)?
                    .iter()
                    .filter_map(|g| g.solid().cloned()),
            );
        }
        Ok(out)
    };
    if layers {
        for (face, y0, y1, material, _) in bands {
            for solid in slab(face, y0, y1)? {
                out.push(ModelPart {
                    solid,
                    material: material.clone(),
                    from_host: true,
                });
            }
        }
    } else if let Some(first) = bands.first() {
        // One closed solid; its material is the core's.
        let y0 = bands.iter().map(|b| b.1).fold(f64::INFINITY, f64::min);
        let y1 = bands.iter().map(|b| b.2).fold(f64::NEG_INFINITY, f64::max);
        let material = bands
            .iter()
            .find(|b| b.4.as_deref() == Some("structure"))
            .unwrap_or(first)
            .3
            .clone();
        for solid in slab(first.0.clone(), y0, y1)? {
            out.push(ModelPart {
                solid,
                material: material.clone(),
                from_host: true,
            });
        }
    }
    let rep = hosted_def
        .representation(hosted_model)
        .ok_or_else(|| Error::Op(format!("no representation {hosted_model}")))?;
    for item in rep.items.iter().flatten() {
        let hidden = drawing.is_some_and(|(v, t)| {
            t.resolve(item.category, v, rep.lod, None) != opo_model::Visibility::Show
        });
        if hidden || item.role.as_deref() == Some("void") {
            continue;
        }
        for g in hosted_ev.items(&item.geometry)? {
            let Some(s) = g.solid() else { continue };
            let material = match resolve_material(item, &hosted_ev.env, &g)? {
                Some(opo_feel::Value::String(k)) if !k.is_empty() => Some(k),
                _ => None,
            };
            out.push(ModelPart {
                solid: translated(&mirrored(s, m), [x, seat, 0.0]),
                material,
                from_host: false,
            });
        }
    }
    Ok(out)
}

/// Turn a solid so that a horizontal cut at height `h` of the result is the vertical cut at
/// x = −`h` of the original, seen looking towards +x: (x, y, z) becomes (−y, z, −x).
pub fn for_x_section(s: &Solid) -> Solid {
    Solid::new(
        s.points.iter().map(|p| [-p[1], p[2], -p[0]]).collect(),
        s.faces.clone(),
    )
}

/// The outline `face` (in x and z) thick from `y0` to `y1`, less each void box
/// `[x0, y0, z0, x1, y1, z1]`: cut into slices along y wherever a void starts or stops, each
/// slice with the outlines of the voids that cross it taken out. Neighbouring slices cut by
/// the same voids are one.
fn cut_slices(
    face: &MultiPolygon<f64>,
    y0: f64,
    y1: f64,
    voids: &[[f64; 6]],
    shapes: &[Option<Solid>],
) -> Vec<(MultiPolygon<f64>, f64, f64)> {
    const EPS: f64 = 1e-9;
    if face.0.is_empty() || y1 - y0 < EPS {
        return Vec::new();
    }
    let mut cuts = vec![y0, y1];
    for v in voids {
        for y in [v[1], v[4]] {
            if y > y0 + EPS && y < y1 - EPS {
                cuts.push(y);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < EPS);
    let mut slices: Vec<(Vec<usize>, f64, f64)> = Vec::new();
    for w in cuts.windows(2) {
        let mid = (w[0] + w[1]) / 2.0;
        let set: Vec<usize> = (0..voids.len())
            .filter(|&i| voids[i][0] < voids[i][3] && voids[i][1] < mid && mid < voids[i][4])
            .collect();
        match slices.last_mut() {
            Some(last) if last.0 == set => last.2 = w[1],
            _ => slices.push((set, w[0], w[1])),
        }
    }
    slices
        .into_iter()
        .filter_map(|(set, a, b)| {
            let mut f = face.clone();
            for i in set {
                let v = voids[i];
                // The void's true outline in x and z where this slice cuts it (an arched head
                // leaves an arched opening); its box if the solid gives no outline.
                let outline = shapes
                    .get(i)
                    .and_then(Option::as_ref)
                    .map(|s| xz_outline(s, (a + b) / 2.0))
                    .filter(|o| !o.0.is_empty());
                f = f.difference(&outline.unwrap_or_else(|| rectangle(v[0], v[2], v[3], v[5])));
            }
            (!f.0.is_empty()).then_some((f, a, b))
        })
        .collect()
}

/// Where the plane y = `y` cuts a solid, as polygons in x and z: (x, y, z) is turned to
/// (x, z, −y), a proper rotation, so that the horizontal cut at −`y` is the one wanted.
fn xz_outline(s: &Solid, y: f64) -> MultiPolygon<f64> {
    let turned = Solid::new(
        s.points.iter().map(|p| [p[0], p[2], -p[1]]).collect(),
        s.faces.clone(),
    );
    crate::derive::section(&turned, -y)
}

fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> MultiPolygon<f64> {
    use geo::{LineString, Polygon};
    MultiPolygon(vec![Polygon::new(
        LineString::from(vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]),
        vec![],
    )])
}

/// The default host values (conformance/README.md): a 0.2 m wall of one structure layer on
/// its axis, 3 m high, internal.
pub fn default_host() -> Json {
    json!({
        "thickness": 0.2, "face_front": 0.1, "face_back": 0.1, "exterior": "none",
        "layers": [{"thickness": 0.2, "material": null, "function": "structure"}],
        "core_front": 0.1, "core_back": 0.1, "base": 0.0, "height": 3.0,
        "y_min": -0.1, "y_max": 0.1, "bottom": 0.0, "top": 3.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall() -> Map<String, Json> {
        json!({"face_front": 0.15, "face_back": 0.1, "core_front": 0.12, "core_back": 0.03})
            .as_object()
            .unwrap()
            .clone()
    }

    #[test]
    fn seen_from_the_back_the_wall_bends_the_other_way() {
        let host: Map<String, Json> = serde_json::from_value(json!({
            "face_front": 0.1, "face_back": 0.1, "radius": 5.0,
            "face_front_radius": 4.9, "face_back_radius": 5.1
        }))
        .unwrap();
        let s = swapped(&host);
        assert_eq!(s["radius"], json!(-5.0));
        assert_eq!(s["face_front_radius"], json!(-5.1));
        assert_eq!(s["face_back_radius"], json!(-4.9));
        let straight: Map<String, Json> = serde_json::from_value(json!({"radius": null})).unwrap();
        assert!(swapped(&straight)["radius"].is_null());
    }

    #[test]
    fn seat_planes_are_measured_from_the_location_line() {
        let h = wall();
        assert_eq!(plane_y("axis", &h), 0.0);
        assert_eq!(plane_y("face_front", &h), 0.15);
        assert_eq!(plane_y("face_back", &h), -0.1);
        assert_eq!(plane_y("core_front", &h), 0.12);
        assert_eq!(plane_y("core_back", &h), -0.03);
        assert!((plane_y("core_centre", &h) - 0.045).abs() < 1e-12);
    }

    #[test]
    fn an_input_is_read_from_the_value_it_names() {
        let inputs = json!({
            "underside": {"type": "length", "from": "bottom", "default": null},
            "thickness": {"type": "length", "from": "thickness", "default": 0.0},
            "kept": {"type": "length", "from": "missing", "default": 1.0}
        })
        .as_object()
        .unwrap()
        .clone();
        let slab = json!({"thickness": 0.26, "bottom": 2.74, "top": 3.0})
            .as_object()
            .unwrap()
            .clone();
        let h = read_inputs(&inputs, &slab);
        assert_eq!(h["underside"], json!(2.74));
        assert_eq!(h["bottom"], json!(2.74));
        assert_eq!(h["thickness"], json!(0.26));
        // A name the host does not provide is not invented.
        assert!(!h.contains_key("kept"));
    }

    #[test]
    fn a_host_seen_from_its_back() {
        let mut h = wall();
        h.insert("exterior".into(), json!("front"));
        h.insert("y_min".into(), json!(-0.1));
        h.insert("y_max".into(), json!(0.15));
        h.insert(
            "layers".into(),
            json!([{"material": "a"}, {"material": "b"}]),
        );
        let s = swapped(&h);
        assert_eq!(s["face_front"], json!(0.1));
        assert_eq!(s["face_back"], json!(0.15));
        assert_eq!(s["core_front"], json!(0.03));
        assert_eq!(s["core_back"], json!(0.12));
        assert_eq!(s["y_min"], json!(-0.15));
        assert_eq!(s["y_max"], json!(0.1));
        assert_eq!(s["exterior"], json!("back"));
        assert_eq!(s["layers"][0]["material"], json!("b"));
        assert_eq!(swapped(&s), h, "twice is the host again");
        // A seat on the front face, seen from the back, is the back face mirrored.
        assert_eq!(-plane_y("face_front", &s), plane_y("face_back", &h));
    }

    #[test]
    fn mirrored_points_and_solids() {
        assert_eq!(
            mirror_point([1.0, 2.0, 3.0], [true, false]),
            [-1.0, 2.0, 3.0]
        );
        assert_eq!(
            mirror_point([1.0, 2.0, 3.0], [true, true]),
            [-1.0, -2.0, 3.0]
        );
        let s = Solid {
            points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            faces: vec![[0, 1, 2]],
        };
        assert_eq!(mirrored(&s, [false, true]).faces, vec![[0, 2, 1]]);
        assert_eq!(mirrored(&s, [true, true]).faces, s.faces, "a half turn");
    }

    #[test]
    fn hosted_objects_get_the_host_values_as_context() {
        let c = hosted_context(&wall());
        assert_eq!(c["host"]["face_front"], json!(0.15));
        assert_eq!(default_host()["exterior"], json!("none"));
    }

    #[test]
    fn a_placed_solid_follows_the_wall() {
        let s = Solid {
            points: vec![[1.0, 0.5, 2.0]],
            faces: vec![],
        };
        // A wall running towards +y: local x is world y, local y (front) is world −x.
        let t = placed(&s, [10.0, 0.0], [0.0, 1.0], 0.25);
        assert_eq!(t.points[0], [9.25, 1.0, 2.0]);
    }

    #[test]
    fn a_notch_in_the_void_stays_a_notch() {
        use geo::Area;
        let face = rectangle(0.0, 0.0, 4.0, 3.0);
        // The opening x 1..3, z 1..2 through the depth y -0.1..0.1, and a notch of the sill
        // 0.02 wider and 0.02 lower, in the front half only.
        let voids = [
            [1.0, -0.1, 1.0, 3.0, 0.1, 2.0],
            [0.98, 0.0, 0.98, 3.02, 0.1, 1.0],
        ];
        let s = cut_slices(&face, -0.1, 0.1, &voids, &[]);
        assert_eq!(s.len(), 2, "back half and front half");
        assert!((s[0].2 - 0.0).abs() < 1e-12 && (s[1].1 - 0.0).abs() < 1e-12);
        assert!((s[0].0.unsigned_area() - 10.0).abs() < 1e-9);
        assert!((s[1].0.unsigned_area() - (10.0 - 2.04 * 0.02)).abs() < 1e-9);
        assert_eq!(cut_slices(&face, -0.1, 0.1, &[], &[]).len(), 1, "no void");
    }

    #[test]
    fn a_void_cuts_the_host_by_its_true_outline() {
        use geo::{Area, LineString, Polygon};
        let face = rectangle(0.0, 0.0, 4.0, 3.0);
        // A triangular opening: (1, 0), (3, 0), (1, 2) in x and z, through y -0.1..0.1.
        let tri = MultiPolygon(vec![Polygon::new(
            LineString::from(vec![(1.0, 0.0), (3.0, 0.0), (1.0, 2.0), (1.0, 0.0)]),
            vec![],
        )]);
        let region = crate::geometry::Geometry::new(crate::geometry::Shape::Region {
            plane: crate::geometry::Plane::Xz,
            shape: tri,
        })
        .into_value();
        let v = crate::ops::extrude(&region, -0.1, 0.1).unwrap();
        let solid = crate::geometry::flatten(&v)
            .unwrap()
            .iter()
            .find_map(|g| g.solid().cloned())
            .unwrap();
        let voids = [[1.0, -0.1, 0.0, 3.0, 0.1, 2.0]];
        let s = cut_slices(&face, -0.1, 0.1, &voids, &[Some(solid)]);
        assert_eq!(s.len(), 1);
        // The wall loses the triangle (area 2), not the box around it (area 4).
        assert!((s[0].0.unsigned_area() - 10.0).abs() < 1e-6);
        let boxed = cut_slices(&face, -0.1, 0.1, &voids, &[]);
        assert!((boxed[0].0.unsigned_area() - 8.0).abs() < 1e-9);
    }

    #[test]
    fn a_moved_solid_keeps_its_faces() {
        let s = Solid {
            points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            faces: vec![[0, 1, 2]],
        };
        let t = translated(&s, [1.0, 2.0, 3.0]);
        assert_eq!(t.points[1], [2.0, 2.0, 3.0]);
        assert_eq!(t.faces, s.faces);
    }
}
