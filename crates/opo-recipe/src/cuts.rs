//! Cuts between elements (proposal 0011): where a wall, a slab, a column or a roof share
//! space, one keeps it and the other loses it, layer by layer, by one fixed table. The
//! application passes the elements in a stable order (it decides ties) and may mark pairs
//! that stay whole; the engine returns each layer's remaining volume.
//!
//! This first version handles elements made of vertical prisms: each layer is a plan region
//! between two heights (walls, flat slabs, columns, beams along an axis…). Overlap is the plan
//! intersection over the shared height, which is exact for such layers. A sloped layer (a
//! sloped slab, a roof) is held as convex solids ([`crate::convex`]), and so is any layer it
//! cuts; such layers are cut, measured and drawn from their solids.

use geo::{Area, BooleanOps, MultiPolygon, Polygon};

use crate::convex::Convex;

/// The kind of an element, from its IFC class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// IfcWall.
    Wall,
    /// IfcSlab.
    Slab,
    /// IfcColumn.
    Column,
    /// IfcRoof.
    Roof,
    /// IfcBeam, IfcMember.
    Beam,
    /// IfcCurtainWall.
    CurtainWall,
    /// IfcStair, IfcStairFlight.
    Stair,
    /// Any other class: never cuts or gets cut.
    Other,
}

impl Kind {
    /// The kind of an IFC class name.
    pub fn from_ifc_class(class: &str) -> Kind {
        match class {
            "IfcWall" => Kind::Wall,
            "IfcSlab" => Kind::Slab,
            "IfcColumn" => Kind::Column,
            "IfcRoof" => Kind::Roof,
            "IfcBeam" | "IfcMember" => Kind::Beam,
            "IfcCurtainWall" => Kind::CurtainWall,
            "IfcStair" | "IfcStairFlight" => Kind::Stair,
            _ => Kind::Other,
        }
    }
}

/// One layer of an element: a plan region between two heights.
#[derive(Debug, Clone)]
pub struct Layer {
    /// The layer in plan.
    pub region: MultiPolygon<f64>,
    /// Bottom height.
    pub bottom: f64,
    /// Top height.
    pub top: f64,
    /// Whether the layer is core: marked `core` or of function `structure`.
    pub core: bool,
    /// The layer as convex solids, when it is not a vertical prism (a sloped slab, a roof).
    /// Then `region` is its footprint and `bottom` and `top` its lowest and highest point.
    pub solid: Option<Vec<Convex>>,
}

/// An element to cut.
#[derive(Debug, Clone)]
pub struct Element {
    /// Its kind.
    pub kind: Kind,
    /// Its layers.
    pub layers: Vec<Layer>,
}

impl Element {
    /// An element. A column, a beam, a curtain wall and a stair are all core; so is any
    /// element none of whose layers is core.
    pub fn new(kind: Kind, mut layers: Vec<Layer>) -> Element {
        let all = matches!(
            kind,
            Kind::Column | Kind::Beam | Kind::CurtainWall | Kind::Stair
        ) || layers.iter().all(|l| !l.core);
        if all {
            layers.iter_mut().for_each(|l| l.core = true);
        }
        Element { kind, layers }
    }
}

impl Element {
    /// A joined wall (see [`crate::joins`]) from `bottom` to `top`: its layer bands, core where
    /// the layer's function is `structure`.
    pub fn from_wall(wall: &crate::joins::JoinedWall, bottom: f64, top: f64) -> Element {
        Element::new(
            Kind::Wall,
            wall.layers
                .iter()
                .map(|(region, _, function)| Layer {
                    region: region.clone(),
                    bottom,
                    top,
                    core: function.as_deref() == Some("structure"),
                    solid: None,
                })
                .collect(),
        )
    }
}

/// A layer after the cuts.
#[derive(Debug, Clone)]
pub struct CutLayer {
    /// What is left, as plan regions over height ranges (bottom, top, region).
    pub pieces: Vec<(f64, f64, MultiPolygon<f64>)>,
    /// Its volume.
    pub volume: f64,
    /// What is left as convex solids, when the layer or a layer that cuts it is not a vertical
    /// prism (then `pieces` is empty).
    pub solids: Option<Vec<Convex>>,
    /// The layers that took space from this one, as (element, layer) positions.
    pub beaten_by: Vec<(usize, usize)>,
}

impl CutLayer {
    /// The footprint in plan of what is left.
    pub fn footprint(&self) -> MultiPolygon<f64> {
        let mut foot = MultiPolygon::<f64>(Vec::new());
        match &self.solids {
            None => {
                for (_, _, r) in &self.pieces {
                    foot = foot.union(r);
                }
            }
            Some(solids) => {
                for s in solids {
                    let pts: Vec<geo::Coord<f64>> = s
                        .points()
                        .map(|p| geo::Coord { x: p[0], y: p[1] })
                        .collect();
                    use geo::ConvexHull;
                    let hull = geo::MultiPoint::from(
                        pts.iter().map(|c| geo::Point::from(*c)).collect::<Vec<_>>(),
                    )
                    .convex_hull();
                    if hull.unsigned_area() > 1e-12 {
                        foot = foot.union(&MultiPolygon(vec![hull]));
                    }
                }
            }
        }
        foot
    }
}

/// A plane that cuts the layers for a drawing (proposal 0011, spec §4 "Joins merge by
/// material"): a section `x = c` (drawn in y and z), a section `y = c` (drawn in x and z) or a
/// plan `z = c` (drawn in x and y).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DrawingCut {
    /// A vertical plane `x = c`, drawn with y across and z up.
    SectionX(f64),
    /// A vertical plane `y = c`, drawn with x across and z up.
    SectionY(f64),
    /// A horizontal plane `z = c`, drawn in plan.
    Plan(f64),
}

impl CutLayer {
    /// What is left of the layer where the plane cuts it, in the drawing's coordinates. A
    /// plan at the height where two pieces meet takes the piece above. A layer held as convex
    /// solids (a sloped layer, or one cut by one) is drawn from where the plane cuts each
    /// solid; there a plane on a face where two solids meet takes the solid on its far side
    /// (greater x, y or z).
    ///
    /// Corners come back rounded to 10 nm. The polygon operations are good to about a
    /// billionth of the size of what they join, so regions drawn one by one can miss each other
    /// by a few nanometres; on a common grid the regions of one material meet exactly and
    /// [`merge_by_material`] joins them with no sliver between.
    pub fn drawn(&self, plane: DrawingCut) -> MultiPolygon<f64> {
        snap(&self.drawn_exact(plane))
    }

    fn drawn_exact(&self, plane: DrawingCut) -> MultiPolygon<f64> {
        if let Some(solids) = &self.solids {
            return drawn_solids(solids, plane);
        }
        let mut out = MultiPolygon::<f64>(Vec::new());
        for (bottom, top, region) in &self.pieces {
            let part = match plane {
                DrawingCut::Plan(z) => {
                    if *bottom <= z && z < *top {
                        region.clone()
                    } else {
                        continue;
                    }
                }
                DrawingCut::SectionX(c) | DrawingCut::SectionY(c) => {
                    let along_y = matches!(plane, DrawingCut::SectionX(_));
                    let (lo, hi) = across(region, along_y);
                    let line = if along_y {
                        geo::LineString::from(vec![(c, lo - 1.0), (c, hi + 1.0)])
                    } else {
                        geo::LineString::from(vec![(lo - 1.0, c), (hi + 1.0, c)])
                    };
                    let inside = region.clip(&geo::MultiLineString(vec![line]), false);
                    let rects = inside
                        .0
                        .iter()
                        .filter_map(|seg| {
                            let t: Vec<f64> = seg
                                .0
                                .iter()
                                .map(|p| if along_y { p.y } else { p.x })
                                .collect();
                            let (a, b) = t
                                .iter()
                                .fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
                            (b - a > 1e-12).then(|| rect_poly([a, b], [*bottom, *top]))
                        })
                        .collect();
                    MultiPolygon(rects)
                }
            };
            out = out.union(&part);
        }
        out
    }
}

/// The grid drawn regions are rounded to, in metres (see [`CutLayer::drawn`]).
const GRID: f64 = 1e-8;

/// A region with its corners on the grid; corners that fall together become one, and rings
/// left without area are dropped.
fn snap(region: &MultiPolygon<f64>) -> MultiPolygon<f64> {
    let ring = |r: &geo::LineString<f64>| {
        let mut pts: Vec<geo::Coord<f64>> = Vec::new();
        for c in &r.0 {
            let c = geo::Coord {
                x: (c.x / GRID).round() * GRID,
                y: (c.y / GRID).round() * GRID,
            };
            if pts.last() != Some(&c) {
                pts.push(c);
            }
        }
        geo::LineString(pts)
    };
    let big =
        |r: &geo::LineString<f64>| geo::Polygon::new(r.clone(), vec![]).unsigned_area() > 1e-12;
    MultiPolygon(
        region
            .0
            .iter()
            .map(|p| {
                geo::Polygon::new(
                    ring(p.exterior()),
                    p.interiors().iter().map(ring).filter(big).collect(),
                )
            })
            .filter(|p| big(p.exterior()))
            .collect(),
    )
}

/// Where a plane cuts convex solids, in the drawing's coordinates: each solid's section is a
/// convex polygon; the sections are joined.
fn drawn_solids(solids: &[Convex], plane: DrawingCut) -> MultiPolygon<f64> {
    use geo::ConvexHull;
    let (n, c, across) = match plane {
        DrawingCut::SectionX(c) => ([1.0, 0.0, 0.0], c, 1),
        DrawingCut::SectionY(c) => ([0.0, 1.0, 0.0], c, 0),
        DrawingCut::Plan(c) => ([0.0, 0.0, 1.0], c, 0),
    };
    let up = if matches!(plane, DrawingCut::Plan(_)) {
        1
    } else {
        2
    };
    let to2 = |p: &[f64; 3]| geo::Point::new(p[across], p[up]);
    let mut out = MultiPolygon::<f64>(Vec::new());
    for s in solids {
        let Some(pts) = s.section(n, c) else {
            continue;
        };
        let hull = geo::MultiPoint::from(pts.iter().map(to2).collect::<Vec<_>>()).convex_hull();
        if hull.unsigned_area() > 1e-12 {
            out = out.union(&MultiPolygon(vec![hull]));
        }
    }
    out
}

/// The extent of a region across the drawing: along y for a section `x = c`, else along x.
fn across(region: &MultiPolygon<f64>, along_y: bool) -> (f64, f64) {
    region
        .0
        .iter()
        .flat_map(|p| p.exterior().0.iter())
        .map(|c| if along_y { c.y } else { c.x })
        .fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)))
}

fn rect_poly(u: [f64; 2], v: [f64; 2]) -> geo::Polygon<f64> {
    geo::Polygon::new(
        geo::LineString::from(vec![
            (u[0], v[0]),
            (u[1], v[0]),
            (u[1], v[1]),
            (u[0], v[1]),
            (u[0], v[0]),
        ]),
        vec![],
    )
}

/// Merge cut regions by material: regions of the same material that touch or overlap become
/// one, so no line is drawn between them; regions of different materials keep their
/// boundary (spec §4, proposal 0011). Materials come back in order of first appearance;
/// each merged shape's polygons are its separate regions.
pub fn merge_by_material<M: PartialEq + Clone>(
    regions: impl IntoIterator<Item = (M, MultiPolygon<f64>)>,
) -> Vec<(M, MultiPolygon<f64>)> {
    let mut merged: Vec<(M, MultiPolygon<f64>)> = Vec::new();
    for (m, shape) in regions {
        match merged.iter_mut().find(|(k, _)| *k == m) {
            Some(e) => e.1 = e.1.union(&shape),
            None => merged.push((m, MultiPolygon(Vec::new()).union(&shape))),
        }
    }
    merged
}

/// Merge cut regions by material where they touch, but never two layers of one element: the
/// hatch follows the layers as they are set up, so double plasterboard keeps the line between
/// its two layers (decision 0032). Each region is `(material, element, layer, shape)`. Pieces of
/// the same material that share an edge become one area when they come from different elements
/// (a finish that runs round a corner or through a joint) or are the same layer of one element
/// (the slopes and corners of a roof layer); a join that would put two layers of one element in
/// one area is not made. Areas come back in order of first appearance, each with the position
/// of the element its first piece came from.
pub fn merge_by_layer<M: PartialEq + Clone>(
    regions: impl IntoIterator<Item = (M, usize, usize, MultiPolygon<f64>)>,
) -> Vec<(M, usize, MultiPolygon<f64>)> {
    struct Piece<M> {
        material: M,
        element: usize,
        layer: usize,
        shape: MultiPolygon<f64>,
    }
    let mut pieces: Vec<Piece<M>> = Vec::new();
    for (material, element, layer, shape) in regions {
        for p in shape.0 {
            pieces.push(Piece {
                material: material.clone(),
                element,
                layer,
                shape: MultiPolygon(vec![p]),
            });
        }
    }
    // Union-find over the pieces; each area knows which (element, layer) pairs it holds.
    let n = pieces.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let mut held: Vec<Vec<(usize, usize)>> =
        pieces.iter().map(|p| vec![(p.element, p.layer)]).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    // The box of each piece, a little wide: two pieces whose boxes do not meet share no edge
    // and no area, so the costly test is made only for neighbours.
    let boxes: Vec<[f64; 4]> = pieces
        .iter()
        .map(|p| {
            let mut b = [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ];
            for poly in &p.shape.0 {
                for c in poly.exterior().coords() {
                    b = [b[0].min(c.x), b[1].min(c.y), b[2].max(c.x), b[3].max(c.y)];
                }
            }
            [b[0] - 1e-5, b[1] - 1e-5, b[2] + 1e-5, b[3] + 1e-5]
        })
        .collect();
    for a in 0..n {
        for b in a + 1..n {
            if pieces[a].material != pieces[b].material {
                continue;
            }
            let (ba, bb) = (&boxes[a], &boxes[b]);
            if ba[0] > bb[2] || bb[0] > ba[2] || ba[1] > bb[3] || bb[1] > ba[3] {
                continue;
            }
            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
            if ra == rb {
                continue;
            }
            // One layer of one element, or different elements, may join; two layers of one
            // element never.
            let clash = held[ra]
                .iter()
                .any(|x| held[rb].iter().any(|y| x.0 == y.0 && x.1 != y.1));
            if clash {
                continue;
            }
            // They share an edge (touching at a point only does not join them).
            if !share_edge(&pieces[a].shape, &pieces[b].shape) {
                continue;
            }
            parent[rb] = ra;
            let moved = std::mem::take(&mut held[rb]);
            held[ra].extend(moved);
        }
    }
    let mut order: Vec<usize> = Vec::new();
    let mut shapes: Vec<(usize, Vec<Polygon<f64>>)> = Vec::new();
    for (i, piece) in pieces.iter().enumerate().take(n) {
        let r = find(&mut parent, i);
        match order.iter().position(|&o| o == r) {
            Some(k) => shapes[k].1.extend(piece.shape.0.iter().cloned()),
            None => {
                order.push(r);
                shapes.push((i, piece.shape.0.clone()));
            }
        }
    }
    // Each area is the union of its pieces in one pass, after welding corners that lie within
    // a few micrometres of each other: the polygon kernel moves the corners of what it returns
    // (by a few nanometres, and by up to a micrometre for coordinates of ten metres), so pieces
    // that came out of different runs no longer share an edge exactly, and a union of unions
    // would leave a line where they meet.
    shapes
        .into_iter()
        .map(|(i, polys)| {
            (
                pieces[i].material.clone(),
                pieces[i].element,
                geo::unary_union(weld(&polys, WELD).iter()),
            )
        })
        .collect()
}

/// The union of regions in one pass, welding corners within a few micrometres of each other
/// first (see [`merge_by_layer`]): for drawing the outline of walls that were cut and joined one
/// by one, where uniting them two at a time would leave a line along their joints.
pub fn union_welded<'a>(
    shapes: impl IntoIterator<Item = &'a MultiPolygon<f64>>,
) -> MultiPolygon<f64> {
    union_welded_with(shapes, SLIVER)
}

/// [`union_welded`] leaving out the holes thinner than `sliver` (their mean width, in metres):
/// pieces of one cast material that meet along a curve are cut into chords differently, which
/// leaves a gap of a few millimetres that nobody built.
pub fn union_welded_with<'a>(
    shapes: impl IntoIterator<Item = &'a MultiPolygon<f64>>,
    sliver: f64,
) -> MultiPolygon<f64> {
    let polys: Vec<Polygon<f64>> = shapes
        .into_iter()
        .flat_map(|m| m.0.iter().cloned())
        .collect();
    drop_slivers(
        geo::unary_union(snap_to_edges(weld(&polys, WELD), WELD).iter()),
        sliver,
    )
}

/// Holes this thin (twice their area over their length round: the mean width, in metres) are
/// not drawn: they are the gaps that meshes of one face leave between two parts, never
/// something built.
const SLIVER: f64 = 1e-3;

/// The area without the holes in it that are thinner than [`SLIVER`].
fn drop_slivers(m: MultiPolygon<f64>, sliver: f64) -> MultiPolygon<f64> {
    use geo::{Euclidean, Length};
    MultiPolygon(
        m.0.into_iter()
            .map(|p| {
                let (outer, holes) = p.into_inner();
                let holes = holes
                    .into_iter()
                    .filter(|h| {
                        let area = Polygon::new(h.clone(), Vec::new()).unsigned_area();
                        let round = Euclidean.length(h);
                        round < 1e-12 || 2.0 * area / round >= sliver
                    })
                    .collect();
                Polygon::new(outer, holes)
            })
            .collect(),
    )
}

/// Corners closer than this (m) are one corner when the pieces of an area are united.
const WELD: f64 = 3e-6;

/// The polygons with every group of corners within `eps` of each other moved to one of them
/// (the first met), the repeated corners that this leaves dropped, and the rings that collapse
/// removed.
fn weld(polys: &[Polygon<f64>], eps: f64) -> Vec<Polygon<f64>> {
    use std::collections::HashMap;
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for p in polys {
        for r in std::iter::once(p.exterior()).chain(p.interiors()) {
            pts.extend(r.coords().map(|c| (c.x, c.y)));
        }
    }
    let cell = |v: f64| (v / eps).floor() as i64;
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut rep: Vec<usize> = (0..pts.len()).collect();
    fn root(rep: &mut [usize], mut i: usize) -> usize {
        while rep[i] != i {
            rep[i] = rep[rep[i]];
            i = rep[i];
        }
        i
    }
    for i in 0..pts.len() {
        let (cx, cy) = (cell(pts[i].0), cell(pts[i].1));
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &j in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if (pts[i].0 - pts[j].0).hypot(pts[i].1 - pts[j].1) <= eps {
                        let (ri, rj) = (root(&mut rep, i), root(&mut rep, j));
                        if ri != rj {
                            // The earlier corner stays.
                            let (keep, go) = (ri.min(rj), ri.max(rj));
                            rep[go] = keep;
                        }
                    }
                }
            }
        }
        grid.entry((cx, cy)).or_default().push(i);
    }
    let mut at = 0usize;
    let mut ring = |r: &geo::LineString<f64>| -> Option<geo::LineString<f64>> {
        let mut out: Vec<(f64, f64)> = Vec::new();
        for _ in r.coords() {
            let q = pts[root(&mut rep, at)];
            at += 1;
            if out.last() != Some(&q) {
                out.push(q);
            }
        }
        if out.first() != out.last() {
            out.push(out[0]);
        }
        (out.len() >= 4).then(|| geo::LineString::from(out))
    };
    let mut out = Vec::new();
    for p in polys {
        let exterior = ring(p.exterior());
        let holes: Vec<_> = p.interiors().iter().filter_map(&mut ring).collect();
        if let Some(e) = exterior {
            out.push(Polygon::new(e, holes));
        }
    }
    out
}

/// The polygons with each corner that lies within `eps` of an edge of another polygon (not at its
/// ends) added to that edge as a corner, so that pieces that touch along a line, one corner of
/// which is a hair off the other's edge, are united there and leave no line along their joint.
/// Left as they are when there are too many corners for the pairwise search to be quick.
fn snap_to_edges(polys: Vec<Polygon<f64>>, eps: f64) -> Vec<Polygon<f64>> {
    const MAX_CORNERS: usize = 4000;
    let corners: Vec<(usize, (f64, f64))> = polys
        .iter()
        .enumerate()
        .flat_map(|(i, p)| {
            std::iter::once(p.exterior())
                .chain(p.interiors())
                .flat_map(move |r| r.coords().map(move |c| (i, (c.x, c.y))))
        })
        .collect();
    if polys.len() < 2 || corners.len() > MAX_CORNERS {
        return polys;
    }
    let fix = |own: usize, r: &geo::LineString<f64>| -> geo::LineString<f64> {
        let mut out: Vec<(f64, f64)> = Vec::with_capacity(r.0.len());
        for w in r.0.windows(2) {
            let (a, b) = ((w[0].x, w[0].y), (w[1].x, w[1].y));
            out.push(a);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            if len2 < 1e-18 {
                continue;
            }
            let mut on: Vec<(f64, (f64, f64))> = Vec::new();
            for (o, v) in &corners {
                if *o == own {
                    continue;
                }
                let t = ((v.0 - a.0) * dx + (v.1 - a.1) * dy) / len2;
                // Strictly inside the edge, by more than the weld distance from its ends.
                let len = len2.sqrt();
                if t * len <= eps || (1.0 - t) * len <= eps {
                    continue;
                }
                let off = ((v.0 - a.0) * -dy + (v.1 - a.1) * dx) / len;
                if off.abs() <= eps {
                    on.push((t, *v));
                }
            }
            on.sort_by(|x, y| x.0.total_cmp(&y.0));
            on.dedup_by(|x, y| (x.1.0 - y.1.0).hypot(x.1.1 - y.1.1) <= eps);
            out.extend(on.into_iter().map(|(_, v)| v));
        }
        if let Some(l) = r.0.last() {
            out.push((l.x, l.y));
        }
        geo::LineString::from(out)
    };
    polys
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let holes = p.interiors().iter().map(|h| fix(i, h)).collect();
            Polygon::new(fix(i, p.exterior()), holes)
        })
        .collect()
}

/// Whether two regions share part of an edge, or overlap (touching at a point does not count).
fn share_edge(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> bool {
    const TOL: f64 = WELD;
    const MIN: f64 = 1e-6;
    let segs = |m: &MultiPolygon<f64>| -> Vec<([f64; 2], [f64; 2])> {
        m.0.iter()
            .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
            .flat_map(|r| r.0.windows(2).map(|w| ([w[0].x, w[0].y], [w[1].x, w[1].y])))
            .collect()
    };
    let (sa, sb) = (segs(a), segs(b));
    for (p, q) in &sa {
        let d = [q[0] - p[0], q[1] - p[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if len < MIN {
            continue;
        }
        let u = [d[0] / len, d[1] / len];
        for (r, t) in &sb {
            // Both ends of the other segment on this segment's line, and their overlap along it.
            let off = |x: &[f64; 2]| (x[0] - p[0]) * -u[1] + (x[1] - p[1]) * u[0];
            if off(r).abs() > TOL || off(t).abs() > TOL {
                continue;
            }
            let along = |x: &[f64; 2]| (x[0] - p[0]) * u[0] + (x[1] - p[1]) * u[1];
            let (lo, hi) = (
                along(r).min(along(t)).max(0.0),
                along(r).max(along(t)).min(len),
            );
            if hi - lo > MIN {
                return true;
            }
        }
    }
    // One inside the other, with no edge in common.
    a.intersection(b).unsigned_area() > 1e-9
}

/// The drawn regions of layers that overlap (proposal 0023). `layers` are every cut layer of
/// every element in the view, in the order the application lists them (an element's layers
/// together, elements in listed order), each with its material, whether it is core, and its cut
/// region. The drawing order is: core before finish, then listed order. A layer's drawn region is
/// its region less the regions of the layers of other materials that come before it, so the
/// overlap belongs to the first one. The result has one entry per layer, in the same order;
/// merge them with [`merge_by_material`] to join regions of one material.
pub fn drawn_in_order<M: PartialEq + Clone>(
    layers: &[(M, bool, MultiPolygon<f64>)],
) -> Vec<(M, MultiPolygon<f64>)> {
    // The place of each layer in the drawing order.
    let mut order: Vec<usize> = (0..layers.len()).collect();
    order.sort_by_key(|&i| (!layers[i].1, i));
    let place = |i: usize| order.iter().position(|&j| j == i).unwrap();
    layers
        .iter()
        .enumerate()
        .map(|(i, (m, _, region))| {
            let mut drawn = region.clone();
            for (j, (n, _, other)) in layers.iter().enumerate() {
                if n != m && place(j) < place(i) {
                    drawn = drawn.difference(other);
                }
            }
            (m.clone(), drawn)
        })
        .collect()
}

/// A vertical prism layer as convex solids: its region split into triangles, each pulled up.
fn prism_solids(l: &Layer) -> Vec<Convex> {
    region_solids(&l.region, l.bottom, l.top)
}

/// A plan region between two heights as convex solids.
pub fn region_solids(region: &MultiPolygon<f64>, bottom: f64, top: f64) -> Vec<Convex> {
    let mut out = Vec::new();
    for poly in &region.0 {
        if let Ok(t) = crate::mesh::triangulate(poly) {
            for &[a, b, c] in &t.tris {
                let p = |i: usize| [t.verts[i][0], t.verts[i][1], bottom];
                out.push(Convex::prism([p(a), p(b), p(c)], [0.0, 0.0, top - bottom]));
            }
        }
    }
    out
}

/// Whether layer `a` (of element `ea`, listed at `ia`) takes space from layer `b` (of element
/// `eb`, listed at `ib`): the table of proposal 0011.
fn beats(ea: &Element, la: &Layer, ia: usize, eb: &Element, lb: &Layer, ib: usize) -> bool {
    use Kind::*;
    match (ea.kind, eb.kind) {
        (Wall, Slab) => la.core, // core against core or finish: the wall's core
        (Slab, Wall) => la.core && !lb.core,
        (Slab, Slab) => (la.core && !lb.core) || (la.core == lb.core && ia < ib),
        (Column, Wall) => true,
        (Roof, Slab) => !la.core && !lb.core,
        _ => false,
    }
}

/// Cut the elements. `whole` lists pairs of elements (positions in `elements`) that stay whole.
/// Each layer loses the union of the original shapes of every layer that beats it, so the
/// result does not depend on the order in which pairs are handled.
pub fn cut(elements: &[Element], whole: &[(usize, usize)]) -> Vec<Vec<CutLayer>> {
    let is_whole = |a: usize, b: usize| {
        whole
            .iter()
            .any(|&(x, y)| (x, y) == (a, b) || (y, x) == (a, b))
    };
    elements
        .iter()
        .enumerate()
        .map(|(ib, eb)| {
            eb.layers
                .iter()
                .map(|lb| {
                    // The layers that beat this one.
                    let beaters: Vec<(usize, usize, &Layer)> = elements
                        .iter()
                        .enumerate()
                        .filter(|&(ia, ea)| ia != ib && !is_whole(ia, ib) && ea.kind != Kind::Other)
                        .flat_map(|(ia, ea)| {
                            ea.layers
                                .iter()
                                .enumerate()
                                .filter(move |(_, la)| beats(ea, la, ia, eb, lb, ib))
                                .map(move |(k, la)| (ia, k, la))
                        })
                        .filter(|(_, _, la)| {
                            eb.kind != Kind::Other && la.top > lb.bottom && la.bottom < lb.top
                        })
                        .collect();
                    if lb.solid.is_some() || beaters.iter().any(|(_, _, m)| m.solid.is_some()) {
                        return cut_solids(lb, &beaters);
                    }
                    let beaters: Vec<&Layer> = beaters.into_iter().map(|b| b.2).collect();
                    let mut zs = vec![lb.bottom, lb.top];
                    for m in &beaters {
                        zs.extend(
                            [m.bottom, m.top]
                                .into_iter()
                                .filter(|z| *z > lb.bottom && *z < lb.top),
                        );
                    }
                    zs.sort_by(f64::total_cmp);
                    zs.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
                    let mut pieces: Vec<(f64, f64, MultiPolygon<f64>)> = Vec::new();
                    let mut volume = 0.0;
                    for z in zs.windows(2) {
                        let mid = (z[0] + z[1]) / 2.0;
                        let mut region = lb.region.clone();
                        for m in beaters.iter().filter(|m| m.bottom < mid && mid < m.top) {
                            region = region.difference(&m.region);
                        }
                        if region.0.is_empty() {
                            continue;
                        }
                        volume += region.unsigned_area() * (z[1] - z[0]);
                        match pieces.last_mut() {
                            Some(last) if last.2 == region && (last.1 - z[0]).abs() < 1e-12 => {
                                last.1 = z[1]
                            }
                            _ => pieces.push((z[0], z[1], region)),
                        }
                    }
                    CutLayer {
                        pieces,
                        volume,
                        solids: None,
                        beaten_by: Vec::new(),
                    }
                })
                .collect()
        })
        .collect()
}

/// Cut a layer by solids: the layer as convex pieces minus the pieces of every layer that
/// beats it, each in its original shape.
fn cut_solids(lb: &Layer, beaters: &[(usize, usize, &Layer)]) -> CutLayer {
    let mut left = lb.solid.clone().unwrap_or_else(|| prism_solids(lb));
    let mut beaten_by = Vec::new();
    for (ia, k, la) in beaters {
        let cutter = la.solid.clone().unwrap_or_else(|| prism_solids(la));
        let before = left.len();
        let vol: f64 = left.iter().map(Convex::volume).sum();
        for c in &cutter {
            let [clo, chi] = c.bounds();
            left = left
                .into_iter()
                .flat_map(|p| {
                    let [lo, hi] = p.bounds();
                    if (0..3).any(|i| clo[i] >= hi[i] - 1e-12 || chi[i] <= lo[i] + 1e-12) {
                        vec![p]
                    } else {
                        p.minus(c)
                    }
                })
                .collect();
        }
        let _ = before;
        if left.iter().map(Convex::volume).sum::<f64>() < vol - 1e-12 {
            beaten_by.push((*ia, *k));
        }
    }
    let volume = left.iter().map(Convex::volume).sum();
    CutLayer {
        pieces: Vec::new(),
        volume,
        solids: Some(left),
        beaten_by,
    }
}

#[cfg(test)]
mod tests {
    /// A gap of a few millimetres between pieces of cast concrete is left out where asked, and
    /// drawn where it is not.
    #[test]
    fn a_thin_gap_is_left_out_only_above_the_given_width() {
        let ring = |w: f64| {
            let hole = geo::LineString::from(vec![
                (0.4, 0.4),
                (0.6, 0.4),
                (0.6, 0.4 + w),
                (0.4, 0.4 + w),
                (0.4, 0.4),
            ]);
            MultiPolygon(vec![Polygon::new(
                geo::LineString::from(vec![
                    (0.0, 0.0),
                    (1.0, 0.0),
                    (1.0, 1.0),
                    (0.0, 1.0),
                    (0.0, 0.0),
                ]),
                vec![hole],
            )])
        };
        let gap = ring(0.0025);
        let holes = |m: &MultiPolygon<f64>| m.0.iter().map(|p| p.interiors().len()).sum::<usize>();
        assert_eq!(holes(&union_welded_with([&gap], 1e-3)), 1);
        assert_eq!(holes(&union_welded_with([&gap], 4e-3)), 0);
        let room = ring(0.05);
        assert_eq!(holes(&union_welded_with([&room], 4e-3)), 1);
    }

    /// A piece whose corner lies a hair off the edge of another piece it touches (a body cut in
    /// parts along a slope) is united with it: one polygon, no line along the joint.
    #[test]
    fn pieces_touching_with_a_corner_a_hair_off_the_edge_are_one_region() {
        // A triangle on the sloping edge of a block, its hypotenuse 1e-7 m inside the block's.
        let block = MultiPolygon(vec![Polygon::new(
            geo::LineString::from(vec![(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (0.0, 0.0)]),
            vec![],
        )]);
        let tri = MultiPolygon(vec![Polygon::new(
            geo::LineString::from(vec![
                (1.0, 0.5 + 1e-7),
                (3.0, 1.5 + 1e-7),
                (1.0, 1.5),
                (1.0, 0.5 + 1e-7),
            ]),
            vec![],
        )]);
        let whole = union_welded([&block, &tri]);
        assert_eq!(whole.0.len(), 1, "{whole:?}");
    }

    use super::*;
    use geo::{LineString, Polygon};

    fn rect(x: [f64; 2], y: [f64; 2]) -> MultiPolygon<f64> {
        MultiPolygon(vec![Polygon::new(
            LineString::from(vec![
                (x[0], y[0]),
                (x[1], y[0]),
                (x[1], y[1]),
                (x[0], y[1]),
                (x[0], y[0]),
            ]),
            vec![],
        )])
    }

    fn layer(x: [f64; 2], y: [f64; 2], z: [f64; 2], core: bool) -> Layer {
        Layer {
            region: rect(x, y),
            bottom: z[0],
            top: z[1],
            core,
            solid: None,
        }
    }

    /// Wall 4 m long, z −0.26 to 3: plaster 0.02, brick 0.2 (core), plaster 0.02, centred.
    fn wall() -> Element {
        let z = [-0.26, 3.0];
        let x = [0.0, 4.0];
        Element::new(
            Kind::Wall,
            vec![
                layer(x, [-0.12, -0.10], z, false),
                layer(x, [-0.10, 0.10], z, true),
                layer(x, [0.10, 0.12], z, false),
            ],
        )
    }

    /// Slab 4 m wide from y0 to 3 m, top at z = 0: screed 0.06 on concrete 0.2 (core).
    fn slab(y0: f64) -> Element {
        let x = [0.0, 4.0];
        Element::new(
            Kind::Slab,
            vec![
                layer(x, [y0, 3.0], [-0.06, 0.0], false),
                layer(x, [y0, 3.0], [-0.26, -0.06], true),
            ],
        )
    }

    fn vols(r: &[Vec<CutLayer>], e: usize) -> Vec<f64> {
        r[e].iter().map(|l| l.volume).collect()
    }

    fn near(got: &[f64], want: &[f64]) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert!(
                (g - w).abs() <= 1e-6 * w.abs().max(1e-3),
                "{got:?} vs {want:?}"
            );
        }
    }

    #[test]
    fn a_section_merges_the_core_and_the_slab_of_one_material() {
        // Wall core and slab both concrete, plasters apart: section at x = 2 (y across, z up).
        let wall = Element::new(
            Kind::Wall,
            vec![
                layer([0.0, 4.0], [-0.12, -0.10], [-0.2, 3.0], false),
                layer([0.0, 4.0], [-0.10, 0.10], [-0.2, 3.0], true),
                layer([0.0, 4.0], [0.10, 0.12], [-0.2, 3.0], false),
            ],
        );
        let slab = Element::new(
            Kind::Slab,
            vec![layer([0.0, 4.0], [-0.12, 3.0], [-0.2, 0.0], true)],
        );
        let r = cut(&[wall, slab], &[]);
        let plane = DrawingCut::SectionX(2.0);
        let names = ["plaster", "concrete", "plaster", "concrete"];
        let drawn = r
            .iter()
            .flatten()
            .zip(names)
            .map(|(l, m)| (m, l.drawn(plane)));
        let merged = merge_by_material(drawn);
        assert_eq!(merged.len(), 2);
        let concrete = &merged[1].1;
        assert_eq!(
            concrete.0.len(),
            1,
            "one region, no line between core and slab"
        );
        near(&[concrete.unsigned_area()], &[0.64 + 0.004 + 0.58]);
        assert_eq!(merged[0].1.0.len(), 2, "the two plasters stay apart");
        // A plan above the slab shows only the wall.
        let plan: f64 = r[1]
            .iter()
            .map(|l| l.drawn(DrawingCut::Plan(1.2)).unsigned_area())
            .sum();
        assert_eq!(plan, 0.0);
    }

    #[test]
    fn a_slab_through_a_wall_cuts_core_against_finish() {
        let r = cut(&[wall(), slab(-0.12)], &[]);
        // Wall 3.1296 -> 3.0976: both plasters lose the concrete.
        near(&vols(&r, 0), &[0.2608 - 0.016, 2.608, 0.2608 - 0.016]);
        // Screed 0.7488 -> 0.7008 (the brick runs through it); concrete 2.496 -> 2.336.
        near(&vols(&r, 1), &[0.7008, 2.336]);
    }

    #[test]
    fn a_slab_starting_at_the_outer_face_of_the_core() {
        let r = cut(&[wall(), slab(-0.10)], &[]);
        near(&vols(&r, 0), &[0.2608, 2.608, 0.2608 - 0.016]);
        near(&vols(&r, 1), &[0.696, 2.32]);
    }

    #[test]
    fn a_column_cuts_every_layer_of_a_wall() {
        let col = Element::new(
            Kind::Column,
            vec![layer([1.85, 2.15], [-0.15, 0.15], [-0.26, 3.0], true)],
        );
        let r = cut(&[wall(), col], &[]);
        let total: f64 = vols(&r, 0).iter().sum();
        near(&[total], &[3.1296 - 0.23472]);
        near(&vols(&r, 1), &[0.3 * 0.3 * 3.26]);
        // The same in the other order.
        let col = Element::new(
            Kind::Column,
            vec![layer([1.85, 2.15], [-0.15, 0.15], [-0.26, 3.0], true)],
        );
        let r = cut(&[col, wall()], &[]);
        let total: f64 = vols(&r, 1).iter().sum();
        near(&[total], &[3.1296 - 0.23472]);
    }

    #[test]
    fn two_slabs_overlapping_in_a_strip() {
        let first = Element::new(
            Kind::Slab,
            vec![
                layer([0.0, 4.0], [0.0, 3.0], [-0.06, 0.0], false),
                layer([0.0, 4.0], [0.0, 3.0], [-0.26, -0.06], true),
            ],
        );
        let second = Element::new(
            Kind::Slab,
            vec![layer([3.0, 7.0], [0.0, 3.0], [-0.2, 0.0], true)],
        );
        let r = cut(&[first.clone(), second.clone()], &[]);
        near(&vols(&r, 0), &[0.54, 2.4]);
        near(&vols(&r, 1), &[1.98]);
        // The listing order decides between layers of the same class.
        let r = cut(&[second, first], &[]);
        near(&vols(&r, 0), &[2.4]);
        near(&vols(&r, 1), &[0.54, 2.4 - 0.42]);
    }

    #[test]
    fn pairs_the_table_leaves_whole_and_pairs_the_application_marks_are_not_cut() {
        let z = [0.0, 1.0];
        let block = |kind| Element::new(kind, vec![layer([0.0, 2.0], [0.0, 2.0], z, true)]);
        let other = |kind| Element::new(kind, vec![layer([1.0, 3.0], [0.0, 2.0], z, true)]);
        for (a, b) in [
            (Kind::Roof, Kind::Wall),
            (Kind::Stair, Kind::Slab),
            (Kind::Beam, Kind::Slab),
            (Kind::Beam, Kind::Wall),
            (Kind::CurtainWall, Kind::Column),
            (Kind::Column, Kind::Slab),
            (Kind::Stair, Kind::Wall),
            (Kind::Other, Kind::Wall),
        ] {
            for swap in [false, true] {
                let es = if swap {
                    [other(b), block(a)]
                } else {
                    [block(a), other(b)]
                };
                let r = cut(&es, &[]);
                near(&vols(&r, 0), &[2.0 * 2.0]);
                near(&vols(&r, 1), &[2.0 * 2.0]);
            }
        }
        // A wall and a column cut each other unless the application says they stay whole.
        let es = [block(Kind::Column), other(Kind::Wall)];
        near(&vols(&cut(&es, &[]), 1), &[2.0]);
        near(&vols(&cut(&es, &[(1, 0)]), 1), &[4.0]);
    }

    #[test]
    fn a_roof_takes_finish_from_a_slab_and_nothing_else() {
        let z = [0.0, 1.0];
        let two = |kind, x: [f64; 2]| {
            Element::new(
                kind,
                vec![
                    layer(x, [0.0, 2.0], z, false),
                    layer(x, [0.0, 2.0], [1.0, 2.0], true),
                ],
            )
        };
        // Finish against finish only: the roof's finish is over the slab's finish.
        let finish_only = |kind, x| Element {
            kind,
            layers: vec![layer(x, [0.0, 2.0], z, false)],
        };
        let roof = finish_only(Kind::Roof, [0.0, 2.0]);
        let slab = finish_only(Kind::Slab, [1.0, 3.0]);
        let r = cut(&[roof, slab], &[]);
        near(&vols(&r, 0), &[4.0]);
        near(&vols(&r, 1), &[2.0]);
        let r = cut(
            &[two(Kind::Roof, [0.0, 2.0]), two(Kind::Slab, [1.0, 3.0])],
            &[],
        );
        near(&vols(&r, 0), &[2.0 * 2.0, 2.0 * 2.0]);
    }

    #[test]
    fn a_layer_that_loses_everything_stays_with_volume_zero() {
        let col = Element::new(
            Kind::Column,
            vec![layer([0.0, 5.0], [0.0, 5.0], [0.0, 1.0], true)],
        );
        let w = Element::new(
            Kind::Wall,
            vec![layer([1.0, 2.0], [1.0, 2.0], [0.0, 1.0], true)],
        );
        let r = cut(&[w, col], &[]);
        assert_eq!(r[0].len(), 1);
        assert!(r[0][0].volume.abs() < 1e-12 && r[0][0].pieces.is_empty());
    }

    #[test]
    fn a_joined_wall_becomes_an_element_with_its_core() {
        use crate::joins::{WallPlan, join};
        let w = WallPlan {
            path: vec![[0.0, 0.0], [4.0, 0.0]],
            left: 0.12,
            thickness: 0.24,
            layers: vec![
                (0.0, 0.02, None, Some("finish".into())),
                (0.02, 0.2, None, Some("structure".into())),
                (0.22, 0.02, None, Some("finish".into())),
            ],
            bottom: -0.26,
            top: 3.0,
            curve: None,
            top_line: None,
        };
        let j = join(&[w]);
        let e = Element::from_wall(&j[0], -0.26, 3.0);
        assert_eq!(
            e.layers.iter().map(|l| l.core).collect::<Vec<_>>(),
            [false, true, false]
        );
        let r = cut(&[e], &[]);
        near(&vols(&r, 0), &[0.2608, 2.608, 0.2608]);
    }

    /// A slab layer as convex solids instead of a prism.
    fn solidified(mut e: Element) -> Element {
        for l in &mut e.layers {
            l.solid = Some(prism_solids(l));
        }
        e
    }

    #[test]
    fn the_solid_path_agrees_with_the_prism_path() {
        for y0 in [-0.12, -0.10] {
            let flat = cut(&[wall(), slab(y0)], &[]);
            let solid = cut(&[solidified(wall()), solidified(slab(y0))], &[]);
            near(&vols(&solid, 0), &vols(&flat, 0));
            near(&vols(&solid, 1), &vols(&flat, 1));
        }
        // Mixed: a prism wall against a solid slab.
        let flat = cut(&[wall(), slab(-0.12)], &[]);
        let mixed = cut(&[wall(), solidified(slab(-0.12))], &[]);
        near(&vols(&mixed, 0), &vols(&flat, 0));
        near(&vols(&mixed, 1), &vols(&flat, 1));
        assert!(mixed[0][0].beaten_by == vec![(1, 1)] || !mixed[0][0].beaten_by.is_empty());
    }

    #[test]
    fn a_sloped_slab_cuts_the_finishes_of_a_wall() {
        use crate::exact::{Body, Loop};
        // A slab 0.24 m wide in y, 4 m long in x, 0.2 m thick, rising 10 m per m:
        // bottom z = 10 (y + 0.12) - 0.3.
        let body = Body::Extrusion {
            outer: Loop::polygon(&[
                [0.0, -0.12, -0.3],
                [0.0, 0.12, 2.1],
                [0.0, 0.12, 2.3],
                [0.0, -0.12, -0.1],
            ]),
            holes: vec![],
            direction: [4.0, 0.0, 0.0],
        };
        let solid = crate::convex::from_body(&body).unwrap();
        let slab = Element::new(
            Kind::Slab,
            vec![Layer {
                region: rect([0.0, 4.0], [-0.12, 0.12]),
                bottom: -0.3,
                top: 2.3,
                core: true,
                solid: Some(solid),
            }],
        );
        let r = cut(&[wall(), slab], &[]);
        // The brick runs through; the plasters lose what the slab takes.
        near(&vols(&r, 0), &[0.2608 - 0.01568, 2.608, 0.2608 - 0.016]);
        // The slab loses the part inside the brick.
        near(&vols(&r, 1), &[0.032]);
        assert_eq!(r[0][0].beaten_by, vec![(1, 0)]);
    }

    /// The area each layer shows where `plane` cuts it.
    fn drawn_areas(r: &[Vec<CutLayer>], plane: DrawingCut) -> Vec<f64> {
        r.iter()
            .flatten()
            .map(|l| l.drawn(plane).unsigned_area())
            .collect()
    }

    #[test]
    fn the_solid_path_draws_what_the_prism_path_draws() {
        let flat = cut(&[wall(), slab(-0.12)], &[]);
        let solid = cut(&[solidified(wall()), solidified(slab(-0.12))], &[]);
        assert!(solid.iter().flatten().all(|l| l.solids.is_some()));
        for plane in [
            DrawingCut::SectionX(2.0),
            DrawingCut::SectionX(0.7),
            DrawingCut::SectionY(-0.11),
            DrawingCut::SectionY(0.05),
            DrawingCut::SectionY(1.5),
            DrawingCut::Plan(-0.03),
            DrawingCut::Plan(1.0),
        ] {
            near(&drawn_areas(&solid, plane), &drawn_areas(&flat, plane));
        }
    }

    #[test]
    fn a_sloped_slab_is_drawn_in_section() {
        use crate::exact::{Body, Loop};
        // The steep slab of the test above (rising 10 m per m across the wall, 0.2 m thick
        // up and down): at x = 2 the brick takes y from -0.1 to 0.1, and the slab keeps two
        // slanted strips 0.02 wide and 0.2 high, 0.004 m2 each.
        let body = Body::Extrusion {
            outer: Loop::polygon(&[
                [0.0, -0.12, -0.3],
                [0.0, 0.12, 2.1],
                [0.0, 0.12, 2.3],
                [0.0, -0.12, -0.1],
            ]),
            holes: vec![],
            direction: [4.0, 0.0, 0.0],
        };
        let slab = Element::new(
            Kind::Slab,
            vec![Layer {
                region: rect([0.0, 4.0], [-0.12, 0.12]),
                bottom: -0.3,
                top: 2.3,
                core: true,
                solid: Some(crate::convex::from_body(&body).unwrap()),
            }],
        );
        let r = cut(&[wall(), slab], &[]);
        let s = r[1][0].drawn(DrawingCut::SectionX(2.0));
        let mut areas: Vec<f64> = s.0.iter().map(|p| p.unsigned_area()).collect();
        areas.sort_by(f64::total_cmp);
        near(&areas, &[0.004, 0.004]);
        // The plasters keep their whole height less what the slab takes: their volumes
        // over the 4 m length.
        let wall = drawn_areas(&r[..1], DrawingCut::SectionX(2.0));
        near(
            &wall,
            &[(0.2608 - 0.01568) / 4.0, 0.652, (0.2608 - 0.016) / 4.0],
        );
        // A plan at z = 1 meets the slab where 10 (y + 0.12) - 0.3 <= 1 <= that + 0.2, so
        // y from 0.0 to 0.01: a strip 4 m by 0.02 m, all inside the brick and so taken.
        assert_eq!(r[1][0].drawn(DrawingCut::Plan(1.0)).unsigned_area(), 0.0);
        // Away from the brick, at z = -0.2: y from -0.12 to -0.11, 4 x 0.01 left.
        near(
            &[r[1][0].drawn(DrawingCut::Plan(-0.2)).unsigned_area()],
            &[0.04],
        );
    }

    #[test]
    fn pieces_of_one_layer_whose_edges_differ_by_nanometres_are_one_area() {
        // The polygon kernel moves corners by a few nanometres, so pieces that were united in
        // different runs touch along edges that no longer coincide exactly. They are still one
        // area, with no line where they meet.
        let rect = |x0: f64, x1: f64| {
            MultiPolygon(vec![Polygon::new(
                geo::LineString::from(vec![
                    (x0, 3.54),
                    (x1, 3.54),
                    (x1, 3.6),
                    (x0, 3.6),
                    (x0, 3.54),
                ]),
                vec![],
            )])
        };
        let merged = merge_by_layer([
            ("slab", 0, 0, rect(-0.4315995, 0.15767479562)),
            ("slab", 0, 0, rect(0.15767480307, 0.8673140022)),
        ]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].2.0.len(), 1, "{:?}", merged[0].2);
    }

    #[test]
    fn regions_whose_joint_differs_by_a_micrometre_are_united_without_a_line() {
        // Coordinates of ten metres move by about a micrometre in the polygon kernel: two walls
        // cut one at a time no longer meet exactly along their mitre.
        let rect = |x0: f64, x1: f64| {
            MultiPolygon(vec![Polygon::new(
                geo::LineString::from(vec![
                    (x0, 11.0),
                    (x1, 11.0),
                    (x1, 11.3),
                    (x0, 11.3),
                    (x0, 11.0),
                ]),
                vec![],
            )])
        };
        let (a, b) = (rect(2.0, 5.1234567), rect(5.1234577, 9.0));
        let all = union_welded([&a, &b]);
        assert_eq!(all.0.len(), 1);
        assert_eq!(all.0[0].exterior().0.len(), 5, "{:?}", all.0[0].exterior());
    }
}
