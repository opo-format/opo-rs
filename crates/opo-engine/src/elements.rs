//! Slabs, columns and other elements of a scene, and the cuts between them and the walls
//! (proposal 0011).
//!
//! An element is read from the layer solids of its model: each layer must be a prism, a
//! straight-edged plan region between two heights. An element with a layer that is not (an arc,
//! a slope) is passed through whole: it takes part in no cut yet.

use opo_recipe::MultiPolygon;
use opo_recipe::cuts::{CutLayer, Element, Kind, Layer};
use opo_recipe::exact::{Body, Loop, Profile};
use serde::Serialize;

use crate::{Error, Evaluated};

/// One layer of an element after the cuts.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct CutPart {
    /// The layer's material key.
    pub material: Option<String>,
    /// What is left of the layer as a solid (an empty union if nothing).
    pub body: Body,
    /// Its volume after the cuts, in m³.
    pub volume: f64,
    /// Its footprint in plan after the cuts (an empty union if nothing).
    pub footprint: Profile,
    /// The layer as straight-edged convex solids, when it follows a top line, a bottom line or
    /// a top face and so is not an extrusion (for drawing sections); `None` otherwise.
    #[serde(skip)]
    pub trimmed: Option<Vec<opo_recipe::convex::Convex>>,
    /// The layer it belongs to, as a position in the element's `layers`. An element can give
    /// several solids for one layer (a roof: a plane for each slope, a cone for each corner).
    pub layer: usize,
}

/// An element of a scene other than a wall (a slab, a column…) with its layers cut by the
/// table of proposal 0011.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct SceneElement {
    /// Its IFC class.
    pub class: String,
    /// Its layers after the cuts, in the order of its model.
    pub layers: Vec<CutPart>,
    /// The element as one solid: the union of its remaining layers.
    pub body: Body,
}

/// The straight-edged plan region of a prism (a vertical extrusion of a flat loop), and its
/// lowest and highest height.
fn prism(body: &Body) -> Option<(MultiPolygon<f64>, f64, f64)> {
    let Body::Extrusion {
        outer,
        holes,
        direction,
    } = body
    else {
        return None;
    };
    if direction[0].abs() > 1e-12 || direction[1].abs() > 1e-12 {
        return None;
    }
    let ring = |l: &Loop| -> Option<(Vec<(f64, f64)>, f64)> {
        let mut pts = Vec::new();
        let z = l.0.first()?.points.first()?[2];
        for c in &l.0 {
            if c.degree != 1 || c.points.iter().any(|p| (p[2] - z).abs() > 1e-9) {
                return None;
            }
            pts.push((c.points[0][0], c.points[0][1]));
        }
        pts.push(pts[0]);
        Some((pts, z))
    };
    let (o, z) = ring(outer)?;
    let holes = holes
        .iter()
        .map(|h| ring(h).map(|(p, _)| opo_recipe::LineString::from(p)))
        .collect::<Option<Vec<_>>>()?;
    let (a, b) = (z, z + direction[2]);
    Some((
        MultiPolygon(vec![opo_recipe::Polygon::new(
            opo_recipe::LineString::from(o),
            holes,
        )]),
        a.min(b),
        a.max(b),
    ))
}

/// A region extruded between two heights.
pub(crate) fn extruded(region: &MultiPolygon<f64>, lo: f64, hi: f64) -> Option<Body> {
    Profile::polygons(region).extruded(opo_recipe::Plane::Xy, lo, hi)
}

/// An element read from an evaluated object: what the cuts need, and what to return when the
/// element is left whole.
pub(crate) struct Read {
    pub class: String,
    pub kind: Kind,
    pub element: Element,
    pub materials: Vec<Option<String>>,
    pub original: Vec<Body>,
    /// The layer of each part, as a position in `layers`.
    pub layer_of: Vec<usize>,
    /// Whether the object has a list of added and subtracted solids (proposal 0047): its parts
    /// are then given their straight-edged pieces for a drawing of a section.
    pub listed: bool,
}

/// Read an evaluated object as an element: its class, and its layer solids (the medium model,
/// else the one at `lod`) with the core flag of each layer from its `layers` value.
pub(crate) fn read(ev: &Evaluated<'_>, lod: opo_model::Lod) -> Result<Read, Error> {
    let class = ev.object.def.ifc.class.clone();
    let kind = Kind::from_ifc_class(&class);
    // The layers are the items with `role: layer_solid` (decision 0031); an object that has none
    // (an older one) is read from its model, whose solids are then its layers.
    let mut parts = ev.layer_parts(opo_model::Lod::Medium)?;
    let mut layer_of = ev.layer_indices(opo_model::Lod::Medium)?;
    if parts.is_empty() {
        layer_of.clear();
        parts = ev
            .model(opo_model::Lod::Medium)
            .or_else(|_| ev.model(lod))?;
    }
    let cores: Vec<bool> = match ev.ev.eval("layers") {
        Ok(opo_feel::Value::List(ls)) if ls.len() == parts.len() => ls
            .iter()
            .map(|l| match l {
                opo_feel::Value::Context(m) => {
                    matches!(m.get("core"), Some(opo_feel::Value::Bool(true)))
                        || matches!(m.get("function"), Some(opo_feel::Value::String(s)) if s == "structure")
                }
                _ => false,
            })
            .collect(),
        _ => vec![false; parts.len()],
    };
    // Whether the object has a list of added and subtracted solids (proposal 0047).
    let listed = ev
        .solid_list()
        .is_some_and(|l| l.as_array().is_some_and(|a| !a.is_empty()));
    // A layer is a vertical prism, or else straight-edged solids (a sloped slab, a roof).
    let layers: Option<Vec<Layer>> = parts
        .iter()
        .zip(&cores)
        .map(|(p, core)| {
            if let Some((region, bottom, top)) = prism(&p.body) {
                return Some(Layer {
                    region,
                    bottom,
                    top,
                    core: *core,
                    solid: None,
                });
            }
            // A layer the list of added and subtracted solids changed is a difference or a union
            // of them (proposal 0047): its straight-edged pieces are its solid.
            let solid = opo_recipe::convex::from_body(&p.body).or_else(|| {
                listed
                    .then(|| opo_recipe::solids::pieces(&p.body).ok())
                    .flatten()
            })?;
            let [mut lo, mut hi] = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
            let mut foot = MultiPolygon::<f64>(Vec::new());
            for s in &solid {
                let [a, b] = s.bounds();
                for k in 0..3 {
                    lo[k] = lo[k].min(a[k]);
                    hi[k] = hi[k].max(b[k]);
                }
            }
            let probe = Layer {
                region: MultiPolygon(Vec::new()),
                bottom: lo[2],
                top: hi[2],
                core: *core,
                solid: Some(solid),
            };
            let cl = CutLayer {
                pieces: Vec::new(),
                volume: 0.0,
                solids: probe.solid.clone(),
                beaten_by: Vec::new(),
            };
            {
                use opo_recipe::BooleanOps;
                foot = foot.union(&cl.footprint());
            }
            Some(Layer {
                region: foot,
                ..probe
            })
        })
        .collect();
    let (kind, layers) = match layers {
        Some(ls) if kind != Kind::Other => (kind, ls),
        // Not made of straight-edged solids: whole, and cutting nothing.
        _ => (Kind::Other, Vec::new()),
    };
    Ok(Read {
        class,
        kind,
        element: Element::new(kind, layers),
        materials: parts.iter().map(|p| p.material.clone()).collect(),
        original: parts.into_iter().map(|p| p.body).collect(),
        layer_of,
        listed,
    })
}

/// A plan region over a height range.
pub(crate) type Piece = (f64, f64, MultiPolygon<f64>);

/// An opening of a wall, taken as a prism: its footprint at the plan's cut height over its
/// height range.
pub(crate) type Void = (MultiPolygon<f64>, f64, f64);

/// An opening of a wall as a band across the wall: the opening's extent along the wall and its
/// heights, with no limit across. A solid that the wall's list of solids adds (proposal 0058) is
/// cut through its whole depth by the band, also where it stands proud of the wall.
#[derive(Debug, Clone)]
pub(crate) struct Through {
    /// A point of the wall's path and the direction along the wall there (a unit vector).
    at: [f64; 2],
    dir: [f64; 2],
    /// Where the opening starts and ends along the wall, from `at`.
    along: (f64, f64),
    /// Its lowest and highest height.
    heights: (f64, f64),
}

impl Through {
    /// The band of an opening whose footprint is `foot`, standing at `at` of a wall running
    /// along `dir`, between two heights. `None` for an empty footprint.
    pub(crate) fn of(
        foot: &MultiPolygon<f64>,
        at: [f64; 2],
        dir: [f64; 2],
        low: f64,
        high: f64,
    ) -> Option<Through> {
        let mut along = (f64::INFINITY, f64::NEG_INFINITY);
        for poly in &foot.0 {
            for c in poly.exterior().coords() {
                let s = (c.x - at[0]) * dir[0] + (c.y - at[1]) * dir[1];
                along = (along.0.min(s), along.1.max(s));
            }
        }
        (along.0 < along.1).then_some(Through {
            at,
            dir,
            along,
            heights: (low, high),
        })
    }

    /// The band as a prism over the plan area `room` (the added solid's footprint corners), as
    /// the footprint to cut and its heights: wide enough across the wall to pass right through
    /// `room`.
    pub(crate) fn prism(&self, room: &[[f64; 2]]) -> Option<Void> {
        let n = [-self.dir[1], self.dir[0]];
        let mut across = (f64::INFINITY, f64::NEG_INFINITY);
        for q in room {
            let t = (q[0] - self.at[0]) * n[0] + (q[1] - self.at[1]) * n[1];
            across = (across.0.min(t), across.1.max(t));
        }
        if across.0 > across.1 {
            return None;
        }
        // A little more than the solid on both sides, so that the cut is clean.
        let (t0, t1) = (across.0 - 0.01, across.1 + 0.01);
        let corner = |s: f64, t: f64| {
            (
                self.at[0] + s * self.dir[0] + t * n[0],
                self.at[1] + s * self.dir[1] + t * n[1],
            )
        };
        let ring = vec![
            corner(self.along.0, t0),
            corner(self.along.1, t0),
            corner(self.along.1, t1),
            corner(self.along.0, t1),
        ];
        let rect = MultiPolygon(vec![opo_recipe::Polygon::new(
            opo_recipe::LineString::from(ring),
            vec![],
        )]);
        Some((rect, self.heights.0, self.heights.1))
    }
}

/// The pieces with the voids taken out, split at the heights where a void starts or stops.
pub(crate) fn with_voids(pieces: &[Piece], voids: &[Void]) -> Vec<Piece> {
    use opo_recipe::BooleanOps;
    let mut out: Vec<Piece> = Vec::new();
    for (lo, hi, region) in pieces {
        let mut zs = vec![*lo, *hi];
        for (_, a, b) in voids {
            zs.extend([*a, *b].into_iter().filter(|z| z > lo && z < hi));
        }
        zs.sort_by(f64::total_cmp);
        zs.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        for z in zs.windows(2) {
            let mid = (z[0] + z[1]) / 2.0;
            let mut r = region.clone();
            for (foot, _, _) in voids.iter().filter(|(_, a, b)| *a < mid && mid < *b) {
                r = r.difference(foot);
            }
            if r.0.is_empty() {
                continue;
            }
            match out.last_mut() {
                Some(last) if last.2 == r && (last.1 - z[0]).abs() < 1e-12 => last.1 = z[1],
                _ => out.push((z[0], z[1], r)),
            }
        }
    }
    out
}

/// The volume of pieces.
pub(crate) fn volume(pieces: &[Piece]) -> f64 {
    use opo_recipe::Area;
    pieces
        .iter()
        .map(|(lo, hi, r)| r.unsigned_area() * (hi - lo))
        .sum()
}

/// The solid of pieces: an empty union if there are none.
pub(crate) fn solid(pieces: &[Piece]) -> Body {
    let of: Vec<Body> = pieces
        .iter()
        .filter_map(|(lo, hi, r)| extruded(r, *lo, *hi))
        .collect();
    Body::Union { of }
}

/// A layer's solid less the layers that took space from it. The volume of the layer is in
/// [`CutPart::volume`]: the cutting layers can overlap each other, which `Body::volume` does
/// not allow for.
pub(crate) fn difference(
    from: &Body,
    by: &[(usize, usize)],
    bodies: &dyn Fn((usize, usize)) -> Option<Body>,
) -> Body {
    let minus: Vec<Body> = by.iter().filter_map(|k| bodies(*k)).collect();
    if minus.is_empty() {
        from.clone()
    } else {
        Body::Difference {
            from: Box::new(from.clone()),
            minus,
        }
    }
}

/// The plan footprint of a cut layer, as a profile.
pub(crate) fn footprint_of(c: &CutLayer) -> Profile {
    match &c.solids {
        None => footprint(&c.pieces),
        Some(_) => {
            let foot = c.footprint();
            if foot.0.is_empty() {
                Profile::Union { of: Vec::new() }
            } else {
                Profile::polygons(&foot)
            }
        }
    }
}

/// The plan footprint of pieces.
pub(crate) fn footprint(pieces: &[Piece]) -> Profile {
    let foot = union_all(pieces.iter().map(|(_, _, r)| r));
    if foot.0.is_empty() {
        Profile::Union { of: Vec::new() }
    } else {
        Profile::polygons(&foot)
    }
}

/// The grid the corners of united areas are rounded to, in metres: about a thousand times the
/// grid the polygon library works on, so slivers and almost-coinciding corners fall together.
const UNION_GRID: f64 = 1e-6;

/// An area with its corners on [`UNION_GRID`]: corners that fall together become one, a spike
/// of no width (out to a corner and straight back) is cut off, and rings left without area are
/// dropped.
fn tidy(region: &MultiPolygon<f64>) -> MultiPolygon<f64> {
    use opo_recipe::{Area, LineString, Polygon};
    let ring = |r: &LineString<f64>| -> Option<LineString<f64>> {
        let mut pts: Vec<(f64, f64)> = Vec::new();
        let push = |c: (f64, f64), pts: &mut Vec<(f64, f64)>| {
            if pts.last() == Some(&c) {
                return;
            }
            // Out to a corner and back to the one before it: the spike goes.
            if pts.len() >= 2 && pts[pts.len() - 2] == c {
                pts.pop();
                return;
            }
            pts.push(c);
        };
        for c in &r.0 {
            let c = (
                (c.x / UNION_GRID).round() * UNION_GRID,
                (c.y / UNION_GRID).round() * UNION_GRID,
            );
            push(c, &mut pts);
        }
        // The ring is closed: the last corner is the first.
        while pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        if pts.len() < 3 {
            return None;
        }
        pts.push(pts[0]);
        let line = LineString::from(pts);
        (Polygon::new(line.clone(), vec![]).unsigned_area() > 1e-10).then_some(line)
    };
    MultiPolygon(
        region
            .0
            .iter()
            .filter_map(|p| {
                let outer = ring(p.exterior())?;
                Some(Polygon::new(
                    outer,
                    p.interiors().iter().filter_map(ring).collect(),
                ))
            })
            .collect(),
    )
}

/// The union of areas. The corners are put on a grid before and after each step, so that the
/// result of one union is not the sliver-ridden input of the next, and the areas are united
/// in pairs, not one after another. If the polygon library gives up on a pair, the pair is
/// kept side by side (their footprint is then not merged, but it is not lost).
pub(crate) fn union_all<'a>(
    areas: impl IntoIterator<Item = &'a MultiPolygon<f64>>,
) -> MultiPolygon<f64> {
    use opo_recipe::BooleanOps;
    let mut level: Vec<MultiPolygon<f64>> = areas
        .into_iter()
        .map(tidy)
        .filter(|a| !a.0.is_empty())
        .collect();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        for pair in level.chunks(2) {
            let [a, b] = pair else {
                next.push(pair[0].clone());
                continue;
            };
            let united = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| a.union(b)))
                .map(|u| tidy(&u))
                .unwrap_or_else(|_| MultiPolygon(a.0.iter().chain(&b.0).cloned().collect()));
            next.push(united);
        }
        level = next;
    }
    level.pop().unwrap_or_else(|| MultiPolygon(Vec::new()))
}

/// What `a` has that `b` has not, as solids: `b` lies inside `a`.
pub(crate) fn minus(a: &[Piece], b: &[Piece]) -> Vec<Body> {
    use opo_recipe::BooleanOps;
    let mut zs: Vec<f64> = a
        .iter()
        .chain(b)
        .flat_map(|(lo, hi, _)| [*lo, *hi])
        .collect();
    zs.sort_by(f64::total_cmp);
    zs.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
    let at = |ps: &[Piece], mid: f64| -> MultiPolygon<f64> {
        union_all(
            ps.iter()
                .filter(|(lo, hi, _)| *lo < mid && mid < *hi)
                .map(|(_, _, r)| r),
        )
    };
    let mut out = Vec::new();
    for z in zs.windows(2) {
        let mid = (z[0] + z[1]) / 2.0;
        let left = at(a, mid).difference(&at(b, mid));
        if left.0.is_empty() {
            continue;
        }
        if let Some(body) = extruded(&left, z[0], z[1]) {
            out.push(body);
        }
    }
    out
}

/// A layer's whole pieces: its region over its heights.
pub(crate) fn whole(layer: &Layer) -> Vec<Piece> {
    vec![(layer.bottom, layer.top, layer.region.clone())]
}

/// Build the result for an element that is not a wall.
pub(crate) fn result(
    r: &Read,
    cuts: &[CutLayer],
    bodies: &dyn Fn((usize, usize)) -> Option<Body>,
) -> SceneElement {
    let mut layers = Vec::new();
    if r.kind == Kind::Other {
        for (i, (b, m)) in r.original.iter().zip(&r.materials).enumerate() {
            layers.push(CutPart {
                material: m.clone(),
                body: b.clone(),
                volume: b.volume(),
                footprint: Profile::Union { of: Vec::new() },
                trimmed: r
                    .listed
                    .then(|| opo_recipe::solids::pieces(b).ok())
                    .flatten(),
                layer: r.layer_of.get(i).copied().unwrap_or(i),
            });
        }
    } else {
        for (i, (((l, c), b), m)) in r
            .element
            .layers
            .iter()
            .zip(cuts)
            .zip(&r.original)
            .zip(&r.materials)
            .enumerate()
        {
            let (body, whole_volume) = if l.solid.is_some() || c.solids.is_some() {
                (
                    difference(b, &c.beaten_by, bodies),
                    l.solid
                        .as_ref()
                        .map_or_else(|| volume(&whole(l)), |s| s.iter().map(|c| c.volume()).sum()),
                )
            } else {
                // A layer that lost nothing keeps its exact solid.
                let uncut = c.pieces.len() == 1
                    && (c.volume - volume(&whole(l))).abs() <= 1e-12 * c.volume.abs().max(1.0);
                (
                    if uncut { b.clone() } else { solid(&c.pieces) },
                    volume(&whole(l)),
                )
            };
            let _ = whole_volume;
            layers.push(CutPart {
                material: m.clone(),
                body,
                volume: c.volume,
                footprint: footprint_of(c),
                // The pieces of a layer the list changed, for a drawing of a section.
                trimmed: if r.listed { c.solids.clone() } else { None },
                layer: r.layer_of.get(i).copied().unwrap_or(i),
            });
        }
    }
    let of: Vec<Body> = layers
        .iter()
        .filter(|l| l.volume > 0.0)
        .map(|l| l.body.clone())
        .collect();
    SceneElement {
        class: r.class.clone(),
        layers,
        body: Body::Union { of },
    }
}

/// The cut regions of a drawing with the regions of the same material merged (proposal 0011):
/// where parts that touch or overlap have the same material, no line is drawn between them.
/// `regions` are the cut areas of every part in the view (the layers of walls, slabs, roofs,
/// beams and columns, as the application cuts them), each with its material key. The result
/// has one entry per material, in order of first appearance, with the union of its regions;
/// regions of different materials keep their boundaries. A region with a curved edge is
/// kept as it is, apart from the others of its material.
pub fn merge_by_material(regions: &[(Profile, Option<String>)]) -> Vec<(Profile, Option<String>)> {
    use opo_recipe::BooleanOps;
    let mut merged: Vec<(Option<String>, MultiPolygon<f64>)> = Vec::new();
    let mut curved: Vec<(Profile, Option<String>)> = Vec::new();
    for (p, m) in regions {
        let Some(mp) = p.to_polygons() else {
            curved.push((p.clone(), m.clone()));
            continue;
        };
        match merged.iter_mut().find(|(k, _)| k == m) {
            Some(e) => e.1 = e.1.union(&mp),
            None => merged.push((m.clone(), mp)),
        }
    }
    merged
        .into_iter()
        .filter(|(_, mp)| !mp.0.is_empty())
        .map(|(m, mp)| (Profile::polygons(&mp), m))
        .chain(curved)
        .collect()
}

/// Like [`merge_by_material`], but never two layers of one element (decision 0032): the hatch
/// follows the layers as set up, so double plasterboard keeps the line between its layers.
/// Each region is `(shape, material, element, layer)`; the same layer of one element in pieces
/// (a roof's slopes and corners) and the same material of different elements join. Regions
/// with a curved edge are kept as they are.
pub fn merge_by_layer(
    regions: &[(Profile, Option<String>, usize, usize)],
) -> Vec<(Profile, Option<String>)> {
    let mut straight = Vec::new();
    let mut curved: Vec<(Profile, Option<String>)> = Vec::new();
    for (p, m, e, l) in regions {
        match p.to_polygons() {
            Some(mp) => straight.push((m.clone(), *e, *l, mp)),
            None => curved.push((p.clone(), m.clone())),
        }
    }
    opo_recipe::cuts::merge_by_layer(straight)
        .into_iter()
        .filter(|(_, _, mp)| !mp.0.is_empty())
        .map(|(m, _, mp)| (Profile::polygons(&mp), m))
        .chain(curved)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use opo_recipe::{Area, LineString, Polygon};

    fn square(x: f64, y: f64, w: f64) -> MultiPolygon<f64> {
        MultiPolygon(vec![Polygon::new(
            LineString::from(vec![(x, y), (x + w, y), (x + w, y + w), (x, y + w), (x, y)]),
            vec![],
        )])
    }

    #[test]
    fn touching_areas_are_united_and_the_area_adds_up() {
        let all = [
            square(0.0, 0.0, 1.0),
            square(1.0, 0.0, 1.0),
            square(5.0, 5.0, 2.0),
        ];
        let foot = union_all(all.iter());
        assert!((foot.unsigned_area() - 6.0).abs() < 1e-9);
        assert_eq!(foot.0.len(), 2);
    }

    #[test]
    fn corners_a_few_nanometres_apart_do_not_leave_slivers() {
        // The second square is 4e-9 m off the first: they are one area, not a square with a
        // sliver beside it.
        let all = [square(0.0, 0.0, 1.0), square(1.0 + 4e-9, 4e-9, 1.0)];
        let foot = union_all(all.iter());
        assert_eq!(foot.0.len(), 1);
        assert!((foot.unsigned_area() - 2.0).abs() < 1e-6);
    }

    #[test]
    fn a_spike_of_no_width_is_cut_off() {
        let spiked = MultiPolygon(vec![Polygon::new(
            LineString::from(vec![
                (0.0, 0.0),
                (2.0, 0.0),
                (2.0, 2.0),
                (3.0, 3.0),
                (2.0, 2.0),
                (0.0, 2.0),
                (0.0, 0.0),
            ]),
            vec![],
        )]);
        let foot = union_all([&spiked, &square(2.0, 0.0, 1.0)]);
        assert!((foot.unsigned_area() - 5.0).abs() < 1e-9);
    }

    #[test]
    fn nothing_united_is_empty() {
        assert!(union_all(std::iter::empty()).0.is_empty());
        let flat = MultiPolygon(vec![Polygon::new(
            LineString::from(vec![(0.0, 0.0), (1.0, 0.0), (0.0, 0.0)]),
            vec![],
        )]);
        assert!(union_all([&flat]).0.is_empty());
    }
}
