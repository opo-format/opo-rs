//! Cuts between elements (proposal 0011): where a wall, a slab, a column or a roof share
//! space, one keeps it and the other loses it, layer by layer, by one fixed table. The
//! application passes the elements in a stable order (it decides ties) and may mark pairs
//! that stay whole; the engine returns each layer's remaining volume.
//!
//! This first version handles elements made of vertical prisms: each layer is a plan region
//! between two heights (walls, flat slabs, columns, beams along an axis…). Overlap is the plan
//! intersection over the shared height, which is exact for such layers; sloped layers need 3D
//! solids and are left for later.

use geo::{Area, BooleanOps, MultiPolygon};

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
                    let beaters: Vec<&Layer> = elements
                        .iter()
                        .enumerate()
                        .filter(|&(ia, ea)| ia != ib && !is_whole(ia, ib) && ea.kind != Kind::Other)
                        .flat_map(|(ia, ea)| {
                            ea.layers
                                .iter()
                                .filter(move |la| beats(ea, la, ia, eb, lb, ib))
                        })
                        .filter(|la| {
                            eb.kind != Kind::Other && la.top > lb.bottom && la.bottom < lb.top
                        })
                        .collect();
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
                    CutLayer { pieces, volume }
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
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
}
