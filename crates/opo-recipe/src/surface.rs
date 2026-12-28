//! The top surface of a host under the footprint of a hosted object (proposal 0075).
//!
//! A host gives `host.top`, one height. A rooflight on a roof that falls stands on a surface
//! that is higher on one side of its kerb than on the other, so it also wants `host.top_max`
//! and `host.top_min`: the highest and the lowest height of the host's top surface over the
//! object's footprint in plan. The surface is a set of flat faces, so both are exact: on each
//! face the height is linear, and the extremes of a linear function over a polygon are at
//! its corners. A ridge or a valley that crosses the footprint is the edge of two faces, so
//! each face's piece of the footprint ends on it and the extreme is found there.

use geo::{Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon};

use crate::exact::{Body, LoftFace, PolyFace, area_vector};

/// A face of the top surface: its plan polygon (holes left out) and the plane `z = a x + b y +
/// c` over it.
#[derive(Debug, Clone)]
struct Up {
    plan: MultiPolygon<f64>,
    plane: [f64; 3],
}

/// Pieces of the footprint smaller than this (m²) are the touching of two edges, not overlap.
const SLIVER: f64 = 1e-13;
/// A face whose normal leans less than this from the horizontal is a wall, not the top.
const UPRIGHT: f64 = 1e-9;

fn ring(points: &[[f64; 3]]) -> LineString<f64> {
    let mut cs: Vec<Coord<f64>> = points.iter().map(|p| Coord { x: p[0], y: p[1] }).collect();
    if let Some(first) = cs.first().copied() {
        cs.push(first);
    }
    LineString::new(cs)
}

/// The plane `z = a x + b y + c` of a flat loop of points whose area vector is `n`, or `None`
/// if it stands upright.
fn plane_of(outer: &[[f64; 3]], n: [f64; 3]) -> Option<[f64; 3]> {
    if n[2].abs() <= UPRIGHT {
        return None;
    }
    let p = outer.first()?;
    let (a, b) = (-n[0] / n[2], -n[1] / n[2]);
    Some([a, b, p[2] - a * p[0] - b * p[1]])
}

/// A face that looks up: its plan polygon (with its holes) and plane.
fn up_face(outer: &[[f64; 3]], inner: &[Vec<[f64; 3]>]) -> Option<Up> {
    let mut n = area_vector(outer);
    for h in inner {
        let m = area_vector(h);
        for k in 0..3 {
            n[k] += m[k];
        }
    }
    if n[2] <= UPRIGHT {
        return None;
    }
    let plane = plane_of(outer, n)?;
    let poly = Polygon::new(ring(outer), inner.iter().map(|h| ring(h)).collect());
    Some(Up {
        plan: MultiPolygon(vec![poly]),
        plane,
    })
}

fn flat_up(f: &PolyFace) -> Option<Up> {
    up_face(&f.outer, &f.inner)
}

/// The loop of an extrusion as points, or an error if it has a curve.
fn loop_points(l: &crate::exact::Loop) -> Result<Vec<[f64; 3]>, String> {
    let mut pts = Vec::new();
    for c in &l.0 {
        if c.degree != 1 || c.points.len() != 2 {
            return Err("a curved edge in the top surface".into());
        }
        pts.push(c.points[0]);
    }
    Ok(pts)
}

/// What a body covers in plan: the union of the plan hulls of its convex pieces.
pub fn plan_outline(body: &Body) -> Option<MultiPolygon<f64>> {
    let pieces = crate::convex::from_body(body)
        .or_else(|| crate::convex::from_body(&body.faceted(24)))
        .or_else(|| crate::convex::exact_pieces(body))?;
    let mut out = MultiPolygon::<f64>(Vec::new());
    for piece in pieces {
        let h = hull(piece.points().map(|p| [p[0], p[1]]).collect());
        if h.len() < 3 {
            continue;
        }
        let mut cs: Vec<Coord<f64>> = h.iter().map(|p| Coord { x: p[0], y: p[1] }).collect();
        cs.push(cs[0]);
        out = out.union(&MultiPolygon(vec![Polygon::new(
            LineString::new(cs),
            vec![],
        )]));
    }
    Some(out)
}

/// The convex hull of points in plan, counter-clockwise.
fn hull(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut out: Vec<[f64; 2]> = Vec::new();
    for pass in 0..2 {
        let start = out.len();
        let order: Vec<[f64; 2]> = if pass == 0 {
            pts.clone()
        } else {
            pts.iter().rev().copied().collect()
        };
        for p in order {
            while out.len() >= start + 2 && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0.0
            {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// The faces of a body that look up, with the plan area that holes cut straight down take
/// out of them. An error naming what it cannot read (a curved face, a revolution).
fn up_faces(body: &Body) -> Result<Vec<Up>, String> {
    match body {
        Body::FlatSolid { faces } => Ok(faces.iter().filter_map(flat_up).collect()),
        Body::Polyhedron { faces } => Ok(faces.iter().filter_map(|f| up_face(f, &[])).collect()),
        Body::Union { of } => {
            let mut all = Vec::new();
            for b in of {
                all.extend(up_faces(b)?);
            }
            Ok(all)
        }
        Body::Extrusion {
            outer,
            holes,
            direction,
        } => {
            // The cap that looks up: the loop itself or the loop moved along the direction.
            let lift = if direction[2] > 0.0 {
                *direction
            } else {
                [0.0; 3]
            };
            let lifted = |l: &crate::exact::Loop| -> Result<Vec<[f64; 3]>, String> {
                Ok(loop_points(l)?
                    .iter()
                    .map(|p| [p[0] + lift[0], p[1] + lift[1], p[2] + lift[2]])
                    .collect())
            };
            let mut o = lifted(outer)?;
            let mut hs = holes.iter().map(lifted).collect::<Result<Vec<_>, _>>()?;
            // The loop may run either way round: the cap that looks up is the top, so turn the
            // loops to look up.
            if area_vector(&o)[2] < 0.0 {
                o.reverse();
                hs.iter_mut().for_each(|h| h.reverse());
            }
            Ok(up_face(&o, &hs).into_iter().collect())
        }
        Body::Loft { sections } => {
            let mut out = Vec::new();
            for f in crate::exact::loft_faces(sections) {
                match f {
                    LoftFace::Cap(pts) => out.extend(up_face(&pts, &[])),
                    LoftFace::Patch { corners, planar } => {
                        let n = area_vector(&corners);
                        if n[2] > UPRIGHT {
                            if !planar {
                                return Err("a twisted face in the top surface".into());
                            }
                            out.extend(up_face(&corners, &[]));
                        }
                    }
                }
            }
            Ok(out)
        }
        Body::Difference { from, minus } => {
            let mut faces = up_faces(from)?;
            // Holes are cut straight down through every layer: what they take from the top is
            // their outline in plan.
            for m in minus {
                let Some(hole) = plan_outline(m) else {
                    return Err("a cut in the top surface that is not made of flat faces".into());
                };
                for f in &mut faces {
                    f.plan = f.plan.difference(&hole);
                }
            }
            Ok(faces)
        }
        _ => Err("a top surface that is not made of flat faces".into()),
    }
}

/// The lowest and the highest height of the top surface of `body` (a solid whose top is flat
/// faces) over `footprint` in plan, as `[lowest, highest]`. `None` when no part of the
/// footprint is over the surface (the object is wholly over an edge or an opening). Faces
/// are cut by the footprint and the extremes read at the corners of the pieces, so a ridge or
/// a valley across the footprint counts. An error names what the body is made of when it is
/// not flat faces.
pub fn top_range(body: &Body, footprint: &MultiPolygon<f64>) -> Result<Option<[f64; 2]>, String> {
    let mut range: Option<[f64; 2]> = None;
    for face in up_faces(body)? {
        for piece in face.plan.intersection(footprint) {
            if piece.unsigned_area() < SLIVER {
                continue;
            }
            let [a, b, c] = face.plane;
            let corners = piece
                .exterior()
                .coords()
                .chain(piece.interiors().iter().flat_map(|r| r.coords()));
            for q in corners {
                let z = a * q.x + b * q.y + c;
                range = Some(match range {
                    Some([lo, hi]) => [lo.min(z), hi.max(z)],
                    None => [z, z],
                });
            }
        }
    }
    Ok(range)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exact::PolyFace;

    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> MultiPolygon<f64> {
        MultiPolygon(vec![Polygon::new(
            LineString::from(vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]),
            vec![],
        )])
    }

    /// A roof of two faces meeting in the ridge x = 2 (z = 0 at x = 0 and x = 4, 0.2 at the
    /// ridge), 4 x 2 m, with an underside at z = -1: a closed solid of seven faces.
    fn ridge_roof() -> Body {
        let p = |x: f64, y: f64, z: f64| [x, y, z];
        Body::FlatSolid {
            faces: vec![
                // The two top faces (counter-clockwise seen from above).
                PolyFace::new(vec![
                    p(0.0, 0.0, 0.0),
                    p(2.0, 0.0, 0.2),
                    p(2.0, 2.0, 0.2),
                    p(0.0, 2.0, 0.0),
                ]),
                PolyFace::new(vec![
                    p(2.0, 0.0, 0.2),
                    p(4.0, 0.0, 0.0),
                    p(4.0, 2.0, 0.0),
                    p(2.0, 2.0, 0.2),
                ]),
                // The underside, level.
                PolyFace::new(vec![
                    p(0.0, 0.0, -1.0),
                    p(0.0, 2.0, -1.0),
                    p(4.0, 2.0, -1.0),
                    p(4.0, 0.0, -1.0),
                ]),
            ],
        }
    }

    #[test]
    fn a_footprint_across_the_ridge_reaches_the_ridge() {
        let r = top_range(&ridge_roof(), &square(1.0, 0.5, 3.0, 1.5))
            .unwrap()
            .unwrap();
        // Ridge 0.2 inside; at x = 1 and x = 3 the faces are at 0.1.
        assert!((r[1] - 0.2).abs() < 1e-12, "{r:?}");
        assert!((r[0] - 0.1).abs() < 1e-12, "{r:?}");
    }

    #[test]
    fn a_footprint_on_one_face_has_its_own_range() {
        let r = top_range(&ridge_roof(), &square(0.0, 0.0, 1.0, 1.0))
            .unwrap()
            .unwrap();
        assert!((r[1] - 0.1).abs() < 1e-12 && r[0].abs() < 1e-12, "{r:?}");
    }

    #[test]
    fn a_footprint_over_the_edge_counts_only_what_is_over_the_surface() {
        let r = top_range(&ridge_roof(), &square(3.0, 0.5, 6.0, 1.5))
            .unwrap()
            .unwrap();
        // x from 3 to 4 on the falling face: 0.1 down to 0.
        assert!((r[1] - 0.1).abs() < 1e-12 && r[0].abs() < 1e-12, "{r:?}");
    }

    #[test]
    fn a_footprint_off_the_surface_has_no_range() {
        assert_eq!(
            top_range(&ridge_roof(), &square(5.0, 0.0, 6.0, 1.0)).unwrap(),
            None
        );
    }

    fn loop_of(points: &[[f64; 3]]) -> crate::exact::Loop {
        crate::exact::Loop::polygon(points)
    }

    #[test]
    fn a_plane_loft_has_its_top_cap_as_the_surface() {
        // The single plane z = 0.1 + 0.02 x over 0..4 x 0..2, as the roof of one fall.
        let z = |x: f64| 0.1 + 0.02 * x;
        let bottom = [
            [0.0, 0.0, -1.0],
            [4.0, 0.0, -1.0],
            [4.0, 2.0, -1.0],
            [0.0, 2.0, -1.0],
        ];
        let top = [
            [0.0, 0.0, z(0.0)],
            [4.0, 0.0, z(4.0)],
            [4.0, 2.0, z(4.0)],
            [0.0, 2.0, z(0.0)],
        ];
        let body = Body::Loft {
            sections: vec![bottom.to_vec(), top.to_vec()],
        };
        let r = top_range(&body, &square(1.0, 0.5, 3.0, 1.5))
            .unwrap()
            .unwrap();
        assert!(
            (r[0] - 0.12).abs() < 1e-12 && (r[1] - 0.16).abs() < 1e-12,
            "{r:?}"
        );
    }

    #[test]
    fn the_top_of_a_slab_pulled_down_from_a_clockwise_loop_is_its_surface() {
        // Seen from above the loop runs clockwise and the slab goes down from it.
        let slab = Body::Extrusion {
            outer: loop_of(&[
                [0.0, 0.0, 0.5],
                [0.0, 2.0, 0.5],
                [4.0, 2.0, 0.5],
                [4.0, 0.0, 0.5],
            ]),
            holes: vec![],
            direction: [0.0, 0.0, -0.3],
        };
        let r = top_range(&slab, &square(1.0, 0.5, 3.0, 1.5))
            .unwrap()
            .unwrap();
        assert!(
            (r[0] - 0.5).abs() < 1e-12 && (r[1] - 0.5).abs() < 1e-12,
            "{r:?}"
        );
    }

    #[test]
    fn a_hole_cut_straight_down_takes_its_plan_from_the_surface() {
        let slab = Body::Extrusion {
            outer: loop_of(&[
                [0.0, 0.0, 0.0],
                [4.0, 0.0, 0.0],
                [4.0, 2.0, 0.0],
                [0.0, 2.0, 0.0],
            ]),
            holes: vec![],
            direction: [0.0, 0.0, 0.3],
        };
        let hole = Body::Extrusion {
            outer: loop_of(&[
                [1.0, 0.0, -1.0],
                [2.0, 0.0, -1.0],
                [2.0, 2.0, -1.0],
                [1.0, 2.0, -1.0],
            ]),
            holes: vec![],
            direction: [0.0, 0.0, 2.0],
        };
        let body = Body::Difference {
            from: Box::new(slab),
            minus: vec![hole],
        };
        // Wholly over the hole: nothing of the surface.
        assert_eq!(top_range(&body, &square(1.2, 0.5, 1.8, 1.5)).unwrap(), None);
        // Half over it: the level top.
        let r = top_range(&body, &square(0.5, 0.5, 1.5, 1.5))
            .unwrap()
            .unwrap();
        assert!(
            (r[0] - 0.3).abs() < 1e-12 && (r[1] - 0.3).abs() < 1e-12,
            "{r:?}"
        );
    }

    #[test]
    fn a_surface_that_is_not_flat_faces_is_refused_by_name() {
        let body = Body::SpiralStep {
            center: [0.0, 0.0],
            inner: 0.2,
            outer: 1.0,
            start: 0.0,
            angle: 30.0,
            top: 0.2,
            bottom: [0.0, 0.1],
        };
        let e = top_range(&body, &square(0.0, 0.0, 1.0, 1.0)).unwrap_err();
        assert!(e.contains("not made of flat faces"), "{e}");
    }
}
