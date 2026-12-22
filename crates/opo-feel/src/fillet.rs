//! Rounded corners on paths (proposal 0026).
//!
//! A wall path of straight lines may carry a `corner_radius`. At a vertex with a radius above
//! zero the corner is cut by the tangent arc of that radius (a fillet). The tangent points lie
//! at `r · tan(φ / 2)` from the vertex along each line, where φ is the angle the path turns.
//! A radius that does not fit (the tangent length is more than half of either line that meets
//! at the vertex) is reduced to the largest that does, and [`Rounding::notes`] says so.
//!
//! [`Rounding`] also keeps where the drawn vertices are, so a hosted object placed by a
//! distance from a vertex keeps its place when the radius changes ([`Rounding::place`]).

use std::f64::consts::PI;

use crate::curve::{Arc, P, Piece};

/// One rounded corner.
#[derive(Debug, Clone, PartialEq)]
pub struct Corner {
    /// Index of the drawn vertex (the start of the path is vertex 0).
    pub vertex: usize,
    /// The radius asked for.
    pub asked: f64,
    /// The radius used: `asked`, or less where it did not fit.
    pub radius: f64,
    /// Distance from the vertex to each tangent point, along the drawn lines.
    pub tangent: f64,
    /// Length of the arc.
    pub arc: f64,
}

/// What rounding did to a path: enough to place objects by distances measured on the drawn
/// path.
#[derive(Debug, Clone, PartialEq)]
pub struct Rounding {
    /// Distance of every drawn vertex from the start of the drawn path (a closed path has one
    /// vertex for each line; the last line ends at the first vertex).
    pub vertices: Vec<f64>,
    /// Length of the drawn path (a closed path: the perimeter).
    pub drawn_length: f64,
    /// The corners with a radius above zero, in order.
    pub corners: Vec<Corner>,
    /// Whether the path is closed.
    pub closed: bool,
    /// The drawn distance at which the rounded path starts: 0, or for a closed path rounded at
    /// its first vertex, the tangent point after that vertex.
    origin: f64,
}

impl Rounding {
    /// The distance along the rounded path of the point at drawn distance `s` along the drawn
    /// path (from the start of the drawn path). A point in the stretch of a corner (between its
    /// tangent points) is mapped in proportion to the arc; before and after, distances shift by
    /// what the corners before it took off.
    pub fn place(&self, s: f64) -> f64 {
        let len = self.drawn_length;
        let s = if self.closed {
            (s - self.origin).rem_euclid(len)
        } else {
            s
        };
        let mut zones: Vec<(f64, f64, f64)> = self
            .corners
            .iter()
            .map(|c| {
                let v = self.vertices[c.vertex];
                let v = if self.closed {
                    (v - self.origin).rem_euclid(len)
                } else {
                    v
                };
                // A vertex at the origin of a closed path sits at the very end.
                let v = if self.closed && v < 1e-12 { len } else { v };
                (v - c.tangent, 2.0 * c.tangent, c.arc)
            })
            .collect();
        zones.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut shift = 0.0;
        for (start, drawn, arc) in zones {
            if s <= start {
                break;
            }
            if s >= start + drawn {
                shift += drawn - arc;
            } else {
                return start - shift + (s - start) / drawn * arc;
            }
        }
        s - shift
    }

    /// Notes on corners whose radius was reduced, naming the vertex.
    pub fn notes(&self) -> Vec<String> {
        self.corners
            .iter()
            .filter(|c| c.radius < c.asked - 1e-9)
            .map(|c| {
                format!(
                    "the corner radius {} m at vertex {} does not fit between its two lines; \
                     the engine used {} m",
                    c.asked, c.vertex, c.radius
                )
            })
            .collect()
    }
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], 0.0]
}

fn len(a: P) -> f64 {
    (a[0] * a[0] + a[1] * a[1]).sqrt()
}

/// Round the corners of the path through `points` (plan, `[x, y, 0]`). `radii` has one number
/// for each inner vertex of an open path, or for each vertex of a closed one. Returns the pieces
/// (lines and arcs) and what was done.
pub fn round(points: &[P], closed: bool, radii: &[f64]) -> Result<(Vec<Piece>, Rounding), String> {
    let n = points.len();
    let corners_n = if closed { n } else { n.saturating_sub(2) };
    if radii.len() != corners_n {
        return Err(format!(
            "`corner_radius` needs one number for each {} vertex ({corners_n}), not {}",
            if closed { "" } else { "inner" },
            radii.len()
        ));
    }
    if radii.iter().any(|r| !r.is_finite() || *r < 0.0) {
        return Err("`corner_radius` must be numbers from 0".into());
    }
    let lines = if closed { n } else { n - 1 };
    let seg = |k: usize| (points[k % n], points[(k + 1) % n]);
    let lengths: Vec<f64> = (0..lines)
        .map(|k| {
            let (a, b) = seg(k);
            len(sub(b, a))
        })
        .collect();
    let mut vertices = vec![0.0];
    for l in &lengths {
        vertices.push(vertices[vertices.len() - 1] + l);
    }
    let drawn_length = vertices[lines];
    if closed {
        vertices.pop();
    }
    // The corner at each vertex: (tangent length, radius, turn, left?, asked).
    struct Fit {
        t: f64,
        r: f64,
        phi: f64,
        left: bool,
        asked: f64,
    }
    let mut fits: Vec<Option<Fit>> = (0..n).map(|_| None).collect();
    for v in 0..n {
        let first = if closed { 0 } else { 1 };
        if !closed && (v < first || v + 1 >= n) {
            continue;
        }
        let asked = radii[if closed { v } else { v - 1 }];
        if asked <= 0.0 {
            continue;
        }
        let (prev, next) = (if v == 0 { n - 1 } else { v - 1 }, (v + 1) % n);
        let d1 = sub(points[v], points[prev]);
        let d2 = sub(points[next], points[v]);
        let (l1, l2) = (len(d1), len(d2));
        let (u1, u2) = ([d1[0] / l1, d1[1] / l1], [d2[0] / l2, d2[1] / l2]);
        let cross = u1[0] * u2[1] - u1[1] * u2[0];
        let dot = u1[0] * u2[0] + u1[1] * u2[1];
        let phi = cross.abs().atan2(dot);
        if phi < 1e-9 {
            continue;
        }
        if phi > PI - 1e-6 {
            return Err(format!(
                "vertex {v}: the path turns back on itself, so a corner cannot be rounded"
            ));
        }
        let mut r = asked;
        let mut t = r * (phi / 2.0).tan();
        let room = l1.min(l2) / 2.0;
        if t > room {
            t = room;
            r = t / (phi / 2.0).tan();
        }
        fits[v] = Some(Fit {
            t,
            r,
            phi,
            left: cross > 0.0,
            asked,
        });
    }
    // Pieces: for each line, from the end of the arc before it to the start of the arc after.
    let along = |a: P, b: P, d: f64| {
        let l = len(sub(b, a));
        [
            a[0] + (b[0] - a[0]) * d / l,
            a[1] + (b[1] - a[1]) * d / l,
            0.0,
        ]
    };
    let tangent_in = |v: usize| fits[v % n].as_ref().map_or(0.0, |f| f.t);
    let mut pieces = Vec::new();
    let arc_at = |v: usize| -> Option<Piece> {
        let f = fits[v].as_ref()?;
        let prev = if v == 0 { n - 1 } else { v - 1 };
        let t1 = along(points[v], points[prev], f.t);
        let d1 = sub(points[v], points[prev]);
        let l1 = len(d1);
        let u1 = [d1[0] / l1, d1[1] / l1];
        let sign = if f.left { 1.0 } else { -1.0 };
        let normal = [-u1[1] * sign, u1[0] * sign];
        let c = [t1[0] + normal[0] * f.r, t1[1] + normal[1] * f.r, 0.0];
        let e1 = [(t1[0] - c[0]) / f.r, (t1[1] - c[1]) / f.r, 0.0];
        let e2 = if f.left {
            [-e1[1], e1[0], 0.0]
        } else {
            [e1[1], -e1[0], 0.0]
        };
        Some(Piece::Arc(Arc {
            c,
            e1,
            e2,
            r: f.r,
            sweep: f.phi,
        }))
    };
    let push_line = |pieces: &mut Vec<Piece>, a: P, b: P| {
        if len(sub(b, a)) > 1e-9 {
            pieces.push(Piece::Line { a, b });
        }
    };
    for k in 0..lines {
        let (a, b) = seg(k);
        let from = along(a, b, tangent_in(k));
        let end_v = (k + 1) % n;
        let to = if closed || k + 1 < lines {
            along(b, a, tangent_in(end_v))
        } else {
            b
        };
        // An open path starts at its first point; a closed one at the first vertex's far
        // tangent point.
        let from = if !closed && k == 0 { a } else { from };
        push_line(&mut pieces, from, to);
        if let Some(arc) = arc_at(end_v) {
            pieces.push(arc);
        }
    }
    let corners: Vec<Corner> = (0..n)
        .filter_map(|v| {
            fits[v].as_ref().map(|f| Corner {
                vertex: v,
                asked: f.asked,
                radius: f.r,
                tangent: f.t,
                arc: f.r * f.phi,
            })
        })
        .collect();
    let origin = if closed { tangent_in(0) } else { 0.0 };
    Ok((
        pieces,
        Rounding {
            vertices,
            drawn_length,
            corners,
            closed,
            origin,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(r: f64) -> (Vec<Piece>, Rounding) {
        round(
            &[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0]],
            false,
            &[r],
        )
        .unwrap()
    }

    fn length(p: &[Piece]) -> f64 {
        p.iter().map(Piece::length).sum()
    }

    #[test]
    fn the_issue_case_has_the_length_of_the_proposal() {
        let (pieces, r) = l(1.0);
        assert!((length(&pieces) - (8.0 + PI / 2.0)).abs() < 1e-12);
        assert_eq!(pieces.len(), 3);
        assert!(matches!(pieces[1], Piece::Arc(_)));
        assert!((r.corners[0].tangent - 1.0).abs() < 1e-12);
        // Where each piece ends, the next starts, with the same direction.
        for w in pieces.windows(2) {
            let (a, b) = (w[0].end(), w[1].start());
            assert!(len(sub(a, b)) < 1e-12);
        }
    }

    #[test]
    fn a_radius_of_zero_is_the_drawn_corner() {
        let (pieces, r) = l(0.0);
        assert_eq!(pieces.len(), 2);
        assert!(r.corners.is_empty());
        assert_eq!(r.place(7.0), 7.0);
    }

    #[test]
    fn a_radius_that_does_not_fit_is_reduced() {
        let (pieces, r) = l(10.0);
        let c = &r.corners[0];
        assert!((c.radius - 2.5).abs() < 1e-12 && (c.tangent - 2.5).abs() < 1e-12);
        assert!((length(&pieces) - (5.0 + 5.0 - 5.0 + 2.5 * PI / 2.0)).abs() < 1e-12);
        assert!(r.notes()[0].contains("vertex 1"));
        assert!(l(1.0).1.notes().is_empty());
    }

    #[test]
    fn two_corners_on_a_short_line_do_not_overlap() {
        let pts = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 1.0, 0.0],
            [8.0, 1.0, 0.0],
        ];
        let (pieces, r) = round(&pts, false, &[3.0, 3.0]).unwrap();
        assert!(r.corners.iter().all(|c| (c.tangent - 0.5).abs() < 1e-12));
        // The short line between the arcs has no length left.
        assert_eq!(pieces.len(), 4);
        assert_eq!(
            pieces.iter().filter(|p| matches!(p, Piece::Arc(_))).count(),
            2
        );
        for w in pieces.windows(2) {
            assert!(len(sub(w[0].end(), w[1].start())) < 1e-12);
        }
    }

    #[test]
    fn distances_from_the_start_and_past_the_corner_keep_their_place() {
        let (_, r) = l(1.0);
        // Before the arc: unchanged.
        assert_eq!(r.place(2.0), 2.0);
        // The drawn vertex is 5 m from the start: it is the middle of the arc, 4 + π/4.
        assert!((r.place(5.0) - (4.0 + PI / 4.0)).abs() < 1e-12);
        // 1.5 m past the vertex: the arc took off 2 − π/2.
        assert!((r.place(6.5) - (6.5 - (2.0 - PI / 2.0))).abs() < 1e-12);
    }

    #[test]
    fn a_closed_path_rounds_every_vertex() {
        let sq = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 4.0, 0.0],
            [0.0, 4.0, 0.0],
        ];
        let (pieces, r) = round(&sq, true, &[0.5; 4]).unwrap();
        assert_eq!(
            pieces.iter().filter(|p| matches!(p, Piece::Arc(_))).count(),
            4
        );
        assert!((length(&pieces) - (16.0 - 4.0 * (1.0 - PI / 4.0))).abs() < 1e-12);
        assert!(len(sub(pieces[0].start(), pieces[pieces.len() - 1].end())) < 1e-12);
        // The path starts 0.5 m after the first vertex.
        assert!((pieces[0].start()[0] - 0.5).abs() < 1e-12);
        assert!((r.place(0.5)).abs() < 1e-12);
        // The second vertex is the middle of its arc: 3 m of path, then half the arc.
        assert!((r.place(4.0) - (3.0 + PI / 8.0)).abs() < 1e-9);
    }

    #[test]
    fn wrong_counts_and_u_turns_are_refused() {
        let pts = [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0]];
        assert!(round(&pts, false, &[1.0, 1.0]).is_err());
        assert!(round(&pts, false, &[-1.0]).is_err());
        let back = [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [0.0, 0.0, 0.0]];
        assert!(
            round(&back, false, &[1.0])
                .unwrap_err()
                .contains("turns back")
        );
    }
}
