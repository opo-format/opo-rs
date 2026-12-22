//! A disc cut by straight-edged areas, with its boundary exact: arcs of the circle and pieces
//! of the straight edges (a pedestal mark cut by the edge of a floor, opo-rs#266).

use crate::exact::{Loop, NurbsCurve, Profile};

const EPS: f64 = 1e-9;

type P = [f64; 2];

/// The rings of the boundary of `disc − cut`, each a loop of lines and arcs with the region on
/// its left (an outer boundary counter-clockwise, a hole clockwise). `None` when the inputs are
/// not a full circle and straight-edged areas, or when an edge touches the circle without
/// crossing it (the polygon result stays the only form then).
pub(crate) fn disc_minus_polygons(disc: &Profile, cut: &[Profile]) -> Option<Vec<Loop>> {
    let (centre, radius) = circle_of(disc)?;
    // The cutting areas as rings with their inside on the left, and the edges.
    let mut rings: Vec<Vec<P>> = Vec::new();
    for c in cut {
        rings.extend(area_rings(c)?);
    }
    let mut edges: Vec<(P, P)> = Vec::new();
    for r in &rings {
        for i in 0..r.len() {
            edges.push((r[i], r[(i + 1) % r.len()]));
        }
    }
    let inside_cut = |p: P| rings.iter().filter(|r| winds(r, p)).count() % 2 == 1;
    // Where the circle crosses each edge.
    let mut angles: Vec<f64> = Vec::new();
    let mut pieces: Vec<(P, P, Option<NurbsCurve>)> = Vec::new(); // start, end, arc
    let mut cuts_of_edge: Vec<Vec<f64>> = Vec::new();
    for &(a, b) in &edges {
        let ts = line_circle(a, b, centre, radius)?;
        for &t in &ts {
            let p = at(a, b, t);
            angles.push((p[1] - centre[1]).atan2(p[0] - centre[0]));
        }
        cuts_of_edge.push(ts);
    }
    // Edge pieces inside the disc bound the result, run the other way round.
    for (&(a, b), ts) in edges.iter().zip(&cuts_of_edge) {
        let mut ts = ts.clone();
        ts.insert(0, 0.0);
        ts.push(1.0);
        for w in ts.windows(2) {
            if w[1] - w[0] < EPS {
                continue;
            }
            let (p, q) = (at(a, b, w[0]), at(a, b, w[1]));
            let mid = at(a, b, (w[0] + w[1]) / 2.0);
            if dist(mid, centre) < radius - EPS {
                pieces.push((q, p, None));
            }
        }
    }
    // Arcs of the circle outside the cut.
    angles.sort_by(f64::total_cmp);
    angles.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    let tau = std::f64::consts::TAU;
    let mut whole = false;
    if angles.is_empty() {
        let p = [centre[0] + radius, centre[1]];
        if inside_cut(p) {
            // The circle lies inside the cut: nothing is left.
            return Some(Vec::new());
        }
        whole = true;
    } else {
        for i in 0..angles.len() {
            let (a0, a1) = (
                angles[i],
                if i + 1 < angles.len() {
                    angles[i + 1]
                } else {
                    angles[0] + tau
                },
            );
            let mid = (a0 + a1) / 2.0;
            let m = [
                centre[0] + radius * mid.cos(),
                centre[1] + radius * mid.sin(),
            ];
            if inside_cut(m) {
                continue;
            }
            let arc = NurbsCurve::arc(centre, radius, a0, a1 - a0, 0.0);
            let (s, e) = arc.ends();
            pieces.push(([s[0], s[1]], [e[0], e[1]], Some(arc)));
        }
    }
    let mut out = Vec::new();
    if whole {
        out.push(Loop::circle(centre, radius, 0.0));
    }
    // Chain the pieces into rings.
    let mut used = vec![false; pieces.len()];
    for first in 0..pieces.len() {
        if used[first] {
            continue;
        }
        let mut ring = Vec::new();
        let start = pieces[first].0;
        let mut k = first;
        loop {
            used[k] = true;
            let (s, e, arc) = &pieces[k];
            ring.push(match arc {
                Some(a) => a.clone(),
                None => NurbsCurve::line([s[0], s[1], 0.0], [e[0], e[1], 0.0]),
            });
            if dist(*e, start) < 1e-7 {
                break;
            }
            let next = (0..pieces.len()).find(|&j| !used[j] && dist(pieces[j].0, *e) < 1e-7)?;
            k = next;
        }
        out.push(Loop(ring));
    }
    Some(out)
}

/// Centre and radius of a profile that is one full circle.
fn circle_of(p: &Profile) -> Option<(P, f64)> {
    let Profile::Area { outer, holes } = p else {
        return None;
    };
    if !holes.is_empty() || outer.0.len() != 1 {
        return None;
    }
    let c = &outer.0[0];
    if c.degree != 2 || c.points.len() != 9 {
        return None;
    }
    let (a, b) = (c.points[0], c.points[4]);
    let centre = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let r = dist([a[0], a[1]], [b[0], b[1]]) / 2.0;
    // Counter-clockwise, on the circle, from the angle 0.
    for k in [0, 2, 4, 6] {
        let q = c.points[k];
        if (dist([q[0], q[1]], centre) - r).abs() > 1e-9 * r.max(1.0) {
            return None;
        }
    }
    let first = c.points[0];
    if (first[1] - centre[1]).abs() > 1e-9 * r.max(1.0) || first[0] < centre[0] {
        return None;
    }
    let second = c.points[2];
    if second[1] < centre[1] {
        return None;
    }
    Some((centre, r))
}

/// The rings of a straight-edged area, each with its inside on the left.
fn area_rings(p: &Profile) -> Option<Vec<Vec<P>>> {
    match p {
        Profile::Area { outer, holes } => {
            let mut v = Vec::new();
            for (i, l) in std::iter::once(outer).chain(holes).enumerate() {
                if l.0.iter().any(|c| c.degree != 1 || c.points.len() != 2) {
                    return None;
                }
                let mut pts: Vec<P> =
                    l.0.iter()
                        .map(|c| [c.points[0][0], c.points[0][1]])
                        .collect();
                let area: f64 = (0..pts.len())
                    .map(|k| {
                        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
                        a[0] * b[1] - b[0] * a[1]
                    })
                    .sum();
                // An outer ring counter-clockwise, a hole clockwise.
                if (i == 0) == (area < 0.0) {
                    pts.reverse();
                }
                v.push(pts);
            }
            Some(v)
        }
        _ => None,
    }
}

/// Whether the ring (any direction) winds round the point: an even-odd crossing test.
fn winds(ring: &[P], p: P) -> bool {
    let mut inside = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if x > p[0] {
                inside = !inside;
            }
        }
    }
    inside
}

/// The parameters in (0, 1) where the segment crosses the circle; `None` if it only touches
/// it, or an end lies on it (the case this does not handle exactly).
fn line_circle(a: P, b: P, c: P, r: f64) -> Option<Vec<f64>> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let f = [a[0] - c[0], a[1] - c[1]];
    let qa = d[0] * d[0] + d[1] * d[1];
    let qb = 2.0 * (f[0] * d[0] + f[1] * d[1]);
    let qc = f[0] * f[0] + f[1] * f[1] - r * r;
    let disc = qb * qb - 4.0 * qa * qc;
    let scale = (qb * qb).max(4.0 * qa * qc.abs()).max(1e-30);
    if disc < -1e-12 * scale {
        return Some(Vec::new());
    }
    if disc.abs() <= 1e-12 * scale {
        // Tangent: only fine when the touching point is outside the segment.
        let t = -qb / (2.0 * qa);
        return if t > -EPS && t < 1.0 + EPS {
            None
        } else {
            Some(Vec::new())
        };
    }
    let s = disc.sqrt();
    let mut out = Vec::new();
    for t in [(-qb - s) / (2.0 * qa), (-qb + s) / (2.0 * qa)] {
        if t.abs() < EPS || (t - 1.0).abs() < EPS {
            return None;
        }
        if t > 0.0 && t < 1.0 {
            out.push(t);
        }
    }
    Some(out)
}

fn at(a: P, b: P, t: f64) -> P {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn dist(a: P, b: P) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, s: f64) -> Profile {
        Profile::Area {
            outer: Loop::polygon(&[
                [x, y, 0.0],
                [x + s, y, 0.0],
                [x + s, y + s, 0.0],
                [x, y + s, 0.0],
            ]),
            holes: Vec::new(),
        }
    }

    fn disc() -> Profile {
        Profile::Area {
            outer: Loop::circle([0.0, 0.0], 1.0, 0.0),
            holes: Vec::new(),
        }
    }

    fn area(rings: &[Loop]) -> f64 {
        rings.iter().map(|l| l.vector_area()[2]).sum()
    }

    #[test]
    fn a_disc_with_a_quarter_taken_away() {
        // The quarter x > 0, y > 0.
        let rings = disc_minus_polygons(&disc(), &[square(0.0, 0.0, 5.0)]).unwrap();
        assert_eq!(rings.len(), 1);
        let pi = std::f64::consts::PI;
        assert!((area(&rings) - 0.75 * pi).abs() < 1e-9, "{}", area(&rings));
        // Two lines and three quarter-arcs' worth of arc.
        assert_eq!(rings[0].0.iter().filter(|c| c.degree == 1).count(), 2);
    }

    #[test]
    fn a_disc_halved_by_an_edge_and_one_cut_clear() {
        let half = square(-5.0, 0.0, 5.0); // x in -5..0 is not the half: use a wide strip
        let strip = Profile::Area {
            outer: Loop::polygon(&[
                [-5.0, 0.0, 0.0],
                [5.0, 0.0, 0.0],
                [5.0, 5.0, 0.0],
                [-5.0, 5.0, 0.0],
            ]),
            holes: Vec::new(),
        };
        let _ = half;
        let rings = disc_minus_polygons(&disc(), &[strip]).unwrap();
        assert!((area(&rings) - std::f64::consts::PI / 2.0).abs() < 1e-9);
        // Far away, or covering it: whole disc, or nothing.
        let far = disc_minus_polygons(&disc(), &[square(10.0, 10.0, 1.0)]).unwrap();
        assert!((area(&far) - std::f64::consts::PI).abs() < 1e-9);
        let covered = disc_minus_polygons(&disc(), &[square(-5.0, -5.0, 10.0)]).unwrap();
        assert!(covered.is_empty());
    }

    #[test]
    fn a_hole_inside_the_disc_is_a_clockwise_ring() {
        let rings = disc_minus_polygons(&disc(), &[square(-0.25, -0.25, 0.5)]).unwrap();
        assert_eq!(rings.len(), 2);
        assert!((area(&rings) - (std::f64::consts::PI - 0.25)).abs() < 1e-9);
    }
}
