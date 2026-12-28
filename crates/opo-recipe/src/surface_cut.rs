//! A curved upright prism cut above and below by a plane or a cone (stage 3d of proposal 0041):
//! one cell of a roof over arcs. The cell is the plan outline (lines, arcs, conic splines)
//! pulled up between two surfaces that follow the roof: the top is a plane or a cone about an
//! upright axis, and the underside is the same surface lowered. Both cutters are bodies the
//! format already has (a prism along the plane's normal, a revolution of a trapezoid about the
//! axis), so the result stays a [`Body::Difference`] and goes to IFC as one.
//!
//! The volume is given in closed form from the moments of the plan outline: the area times the
//! height at the centroid for a plane, and the first moment about the axis for a cone.
//! The outline is cut into chords per curve to take those moments, at two resolutions (8192
//! and 4096), and the error that goes with the square of the chord is taken out.

use std::collections::HashMap;

use geo::orient::{Direction, Orient};
use geo::{BooleanOps, Contains, Coord, LineString, MultiPolygon, Point, Polygon};

use crate::exact::Body;
use crate::geometry::Solid;

type V3 = [f64; 3];

/// A cut surface: the height over each plan point.
#[derive(Debug, Clone, Copy)]
enum Surface {
    /// `h0 + gx x + gy y`.
    Plane { h0: f64, gx: f64, gy: f64 },
    /// `za + slope · r`, `r` the distance to `c`, for `r` up to `rmax`.
    Cone {
        c: [f64; 2],
        za: f64,
        slope: f64,
        rmax: f64,
    },
}

impl Surface {
    fn height(&self, x: f64, y: f64) -> f64 {
        match *self {
            Surface::Plane { h0, gx, gy } => h0 + gx * x + gy * y,
            Surface::Cone { c, za, slope, .. } => za + slope * (x - c[0]).hypot(y - c[1]),
        }
    }
}

/// What is left of the prism: its plan outline (counter-clockwise), its heights, and the
/// surfaces that cut it from above and from below.
struct Cell {
    /// The plan: its polygons (outer ring counter-clockwise, holes clockwise).
    region: MultiPolygon<f64>,
    /// Every ring of the region, without the closing point.
    plan: Vec<Vec<[f64; 2]>>,
    z0: f64,
    z1: f64,
    top: Option<Surface>,
    bottom: Option<Surface>,
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The corners of a loop of straight edges.
fn corners(l: &crate::exact::Loop) -> Option<Vec<V3>> {
    l.0.iter()
        .map(|c| (c.degree == 1 && c.points.len() == 2).then(|| c.points[0]))
        .collect()
}

/// The surface a cutter makes and whether the cutter lies above it (else below).
fn surface_of(cutter: &Body) -> Option<(Surface, bool)> {
    match cutter {
        Body::Extrusion {
            outer,
            holes,
            direction,
        } if holes.is_empty() => {
            let p = corners(outer)?;
            if p.len() < 3 {
                return None;
            }
            // The plane's normal, from the first corner with a turn.
            let mut n = [0.0; 3];
            for i in 1..p.len() - 1 {
                let c = cross(sub(p[i], p[0]), sub(p[i + 1], p[0]));
                for k in 0..3 {
                    n[k] += c[k];
                }
            }
            let l = dot(n, n).sqrt();
            if l < 1e-12 || (n[2] / l).abs() < 1e-6 {
                // An upright section pushed along a sloping direction (the cutter of a wall's top
                // face): the plane runs through its lower edge and the direction. The section is
                // a rectangle: its two lowest corners are that edge and the other two lie above.
                let mut by_height = p.clone();
                by_height
                    .sort_by(|a, b| a[2].partial_cmp(&b[2]).unwrap_or(std::cmp::Ordering::Equal));
                let edge = sub(by_height[1], by_height[0]);
                let mut n = cross(edge, *direction);
                let l = dot(n, n).sqrt();
                if p.len() != 4
                    || l < 1e-12
                    || (n[2] / l).abs() < 1e-6
                    || by_height[2][2] - by_height[1][2] < 1e-6
                    || (by_height[1][2] - by_height[0][2]).abs() > 1e-9 && dot(edge, edge) < 1e-18
                {
                    return None;
                }
                n = [n[0] / l, n[1] / l, n[2] / l];
                let up = n[2].signum();
                let n = [n[0] * up, n[1] * up, n[2] * up];
                // The upper corners must be above the plane: the cutter lies above it.
                if dot(n, sub(by_height[2], by_height[0])) < 1e-6
                    || dot(n, sub(by_height[3], by_height[0])) < 1e-6
                {
                    return None;
                }
                let gx = -n[0] / n[2];
                let gy = -n[1] / n[2];
                let h0 = by_height[0][2] - gx * by_height[0][0] - gy * by_height[0][1];
                return Some((Surface::Plane { h0, gx, gy }, true));
            }
            let up = n[2].signum();
            let n = [n[0] / l * up, n[1] / l * up, n[2] / l * up];
            if p.iter().any(|q| dot(n, sub(*q, p[0])).abs() > 1e-9) {
                return None;
            }
            let gx = -n[0] / n[2];
            let gy = -n[1] / n[2];
            let h0 = p[0][2] - gx * p[0][0] - gy * p[0][1];
            Some((Surface::Plane { h0, gx, gy }, dot(*direction, n) > 0.0))
        }
        Body::Revolution {
            outer,
            holes,
            center,
            axis,
            angle,
            rise,
        } if holes.is_empty()
            && rise.abs() < 1e-12
            && (angle.abs() - 360.0).abs() < 1e-9
            && axis[0].abs() < 1e-9
            && axis[1].abs() < 1e-9 =>
        {
            let p = corners(outer)?;
            if p.len() != 4 {
                return None;
            }
            let rz: Vec<[f64; 2]> = p
                .iter()
                .map(|q| [(q[0] - center[0]).hypot(q[1] - center[1]), q[2]])
                .collect();
            // The sloped edge is the one that changes both radius and height.
            let sloped: Vec<usize> = (0..4)
                .filter(|&i| {
                    let (a, b) = (rz[i], rz[(i + 1) % 4]);
                    (a[0] - b[0]).abs() > 1e-9 && (a[1] - b[1]).abs() > 1e-9
                })
                .collect();
            let [i] = sloped[..] else {
                return None;
            };
            let (a, b) = (rz[i], rz[(i + 1) % 4]);
            let slope = (b[1] - a[1]) / (b[0] - a[0]);
            let za = a[1] - slope * a[0];
            let rmin = rz.iter().map(|q| q[0]).fold(f64::INFINITY, f64::min);
            let rmax = rz.iter().map(|q| q[0]).fold(0.0, f64::max);
            if rmin > 1e-9 {
                return None;
            }
            let other = rz[(i + 2) % 4];
            let above = other[1] > za + slope * other[0];
            Some((
                Surface::Cone {
                    c: [center[0], center[1]],
                    za,
                    slope,
                    rmax,
                },
                above,
            ))
        }
        _ => None,
    }
}

/// The plan outline of a cutter that is an upright prism through the whole height of the body
/// (a hole), or `None`.
fn hole_of(cutter: &Body, z0: f64, z1: f64) -> Option<Vec<[f64; 2]>> {
    let Body::Extrusion {
        outer,
        holes,
        direction,
    } = cutter
    else {
        return None;
    };
    if !holes.is_empty() || direction[0].abs() > 1e-9 || direction[1].abs() > 1e-9 {
        return None;
    }
    let p = corners(outer)?;
    let zb = p.first()?[2];
    if p.len() < 3 || p.iter().any(|q| (q[2] - zb).abs() > 1e-9) {
        return None;
    }
    let (lo, hi) = (zb.min(zb + direction[2]), zb.max(zb + direction[2]));
    (lo <= z0 + 1e-9 && hi >= z1 - 1e-9).then(|| p.iter().map(|q| [q[0], q[1]]).collect())
}

fn ring_of(pts: &[[f64; 2]]) -> LineString<f64> {
    LineString::new(pts.iter().map(|p| Coord { x: p[0], y: p[1] }).collect())
}

/// The cell a difference makes, or `None` where it is not one (the body cut from is not an
/// upright prism, a cutter is not a plane or a cone, there are several cutters on one side, or a
/// surface leaves the prism over part of the plan).
fn analyse(from: &Body, minus: &[Body], chords: usize) -> Option<Cell> {
    let Body::Extrusion {
        outer,
        holes,
        direction,
    } = from
    else {
        return None;
    };
    if !holes.is_empty() || direction[0].abs() > 1e-12 || direction[1].abs() > 1e-12 {
        return None;
    }
    let base = outer.0.first()?.points.first()?[2];
    if outer
        .0
        .iter()
        .flat_map(|c| &c.points)
        .any(|p| (p[2] - base).abs() > 1e-9)
    {
        return None;
    }
    let (z0, z1) = (base.min(base + direction[2]), base.max(base + direction[2]));
    let outline: Vec<[f64; 2]> = outer
        .faceted(chords)
        .0
        .iter()
        .map(|c| [c.points[0][0], c.points[0][1]])
        .collect();
    if signed_area(&outline).abs() < 1e-12 {
        return None;
    }
    let mut region = MultiPolygon::new(vec![Polygon::new(ring_of(&outline), Vec::new())]);
    let (mut top, mut bottom) = (None, None);
    for m in minus {
        // A prism through the whole height is a hole (checked first: a flat surface at or
        // below the bottom would take everything).
        if let Some(h) = hole_of(m, z0, z1) {
            region = region.difference(&Polygon::new(ring_of(&h), Vec::new()));
        } else {
            let (s, above) = surface_of(m)?;
            let slot = if above { &mut top } else { &mut bottom };
            if slot.replace(s).is_some() {
                return None;
            }
        }
    }
    let region = region.orient(Direction::Default);
    if region.0.is_empty() {
        return None;
    }
    let ring_pts = |l: &LineString<f64>| -> Vec<[f64; 2]> {
        let mut v: Vec<[f64; 2]> = l.coords().map(|c| [c.x, c.y]).collect();
        if v.len() > 1 && v.first() == v.last() {
            v.pop();
        }
        v
    };
    let plan: Vec<Vec<[f64; 2]>> = region
        .0
        .iter()
        .flat_map(|p| {
            std::iter::once(ring_pts(p.exterior())).chain(p.interiors().iter().map(ring_pts))
        })
        .collect();
    let cell = Cell {
        region,
        plan,
        z0,
        z1,
        top,
        bottom,
    };
    cell.inside().then_some(cell)
}

impl Cell {
    /// Whether the surfaces stay between the prism's ends (and the top above the bottom) over
    /// the whole plan, so that the volume is a plain integral. Planes and cones are extreme on
    /// the outline or at the apex.
    fn inside(&self) -> bool {
        let eps = 1e-9;
        let mut probes: Vec<[f64; 2]> = self.plan.iter().flatten().copied().collect();
        for s in [self.top, self.bottom].into_iter().flatten() {
            if let Surface::Cone { c, rmax, .. } = s {
                let far = probes
                    .iter()
                    .map(|p| (p[0] - c[0]).hypot(p[1] - c[1]))
                    .fold(0.0, f64::max);
                if far > rmax + eps {
                    return false;
                }
                if self.region.contains(&Point::new(c[0], c[1])) {
                    probes.push(c);
                }
            }
        }
        probes.iter().all(|p| {
            let t = self.top.map_or(self.z1, |s| s.height(p[0], p[1]));
            let b = self.bottom.map_or(self.z0, |s| s.height(p[0], p[1]));
            t <= self.z1 + eps && b >= self.z0 - eps && t >= b - eps
        })
    }
}

fn signed_area(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1])
        .sum::<f64>()
        / 2.0
}

/// The integral of `surface` over the plan, given the moments of the plan.
struct Moments {
    area: f64,
    mx: f64,
    my: f64,
}

fn moments(rings: &[Vec<[f64; 2]>]) -> Moments {
    let (mut a, mut mx, mut my) = (0.0, 0.0, 0.0);
    for p in rings {
        let n = p.len();
        for i in 0..n {
            let (q, r) = (p[i], p[(i + 1) % n]);
            let w = q[0] * r[1] - r[0] * q[1];
            a += w;
            mx += (q[0] + r[0]) * w;
            my += (q[1] + r[1]) * w;
        }
    }
    Moments {
        area: a / 2.0,
        mx: mx / 6.0,
        my: my / 6.0,
    }
}

/// `∫ r dA` about `c`, by the divergence theorem: the flux of `(r/3)(p − c)` out of the plan
/// (outer rings counter-clockwise, holes clockwise, so holes take theirs away).
fn radial_moment(rings: &[Vec<[f64; 2]>], c: [f64; 2]) -> f64 {
    let mut s = 0.0;
    for p in rings {
        let n = p.len();
        for i in 0..n {
            let (q, r) = (p[i], p[(i + 1) % n]);
            let m = [(q[0] + r[0]) / 2.0 - c[0], (q[1] + r[1]) / 2.0 - c[1]];
            s += m[0].hypot(m[1]) / 3.0 * (m[0] * (r[1] - q[1]) - m[1] * (r[0] - q[0]));
        }
    }
    s
}

fn integral(s: Surface, plan: &[Vec<[f64; 2]>], m: &Moments) -> f64 {
    match s {
        Surface::Plane { h0, gx, gy } => h0 * m.area + gx * m.mx + gy * m.my,
        Surface::Cone { c, za, slope, .. } => za * m.area + slope * radial_moment(plan, c),
    }
}

/// The volume of the prism `from` less the cutters `minus`, or `None` where they do not make a
/// cell (see [`analyse`]).
pub(crate) fn volume(from: &Body, minus: &[Body]) -> Option<f64> {
    // The outline is chords, whose area falls short of the curve's by an amount that goes with
    // the square of the chord length: two resolutions, then the error term is taken out.
    let at = |chords: usize| -> Option<f64> {
        let cell = analyse(from, minus, chords)?;
        let m = moments(&cell.plan);
        let top = cell
            .top
            .map_or(cell.z1 * m.area, |s| integral(s, &cell.plan, &m));
        let bottom = cell
            .bottom
            .map_or(cell.z0 * m.area, |s| integral(s, &cell.plan, &m));
        Some(top - bottom)
    };
    Some((4.0 * at(8192)? - at(4096)?) / 3.0)
}

/// The cell as a closed mesh for display: the plan cut into triangles, each split into
/// `n × n` (cones are curved), lifted to the surfaces; the sides follow the outline.
pub(crate) fn mesh(from: &Body, minus: &[Body]) -> Option<Solid> {
    let cell = analyse(from, minus, 256)?;
    let curved = [cell.top, cell.bottom]
        .into_iter()
        .flatten()
        .any(|s| matches!(s, Surface::Cone { .. }));
    let n: usize = if curved { 8 } else { 1 };
    let mut points: Vec<V3> = Vec::new();
    let mut index: HashMap<(i64, i64), usize> = HashMap::new();
    // The vertices at a plan point: the one on the underside, the one on the top.
    let mut at = |x: f64, y: f64| -> (usize, usize) {
        let key = ((x * 1e8).round() as i64, (y * 1e8).round() as i64);
        if let Some(&i) = index.get(&key) {
            return (i, i + 1);
        }
        let i = points.len();
        index.insert(key, i);
        points.push([x, y, cell.bottom.map_or(cell.z0, |s| s.height(x, y))]);
        points.push([x, y, cell.top.map_or(cell.z1, |s| s.height(x, y))]);
        (i, i + 1)
    };
    let mut faces: Vec<[usize; 3]> = Vec::new();
    let tris: Vec<crate::mesh::Triangulated> = cell
        .region
        .0
        .iter()
        .map(|p| crate::mesh::triangulate(p).ok())
        .collect::<Option<_>>()?;
    for (t, &[a, b, c]) in tris.iter().flat_map(|t| t.tris.iter().map(move |x| (t, x))) {
        let (a, b, c) = (t.verts[a], t.verts[b], t.verts[c]);
        let lerp = |i: usize, j: usize| -> [f64; 2] {
            // The point `i` steps along `a → b` and `j` along `a → c`, in a grid of n.
            let u = i as f64 / n as f64;
            let v = j as f64 / n as f64;
            [
                a[0] + (b[0] - a[0]) * u + (c[0] - a[0]) * v,
                a[1] + (b[1] - a[1]) * u + (c[1] - a[1]) * v,
            ]
        };
        for i in 0..n {
            for j in 0..n - i {
                let mut tri = |p: [usize; 2], q: [usize; 2], r: [usize; 2]| {
                    let (p, q, r) = (lerp(p[0], p[1]), lerp(q[0], q[1]), lerp(r[0], r[1]));
                    let (p, q, r) = (at(p[0], p[1]), at(q[0], q[1]), at(r[0], r[1]));
                    faces.push([p.1, q.1, r.1]);
                    faces.push([p.0, r.0, q.0]);
                };
                tri([i, j], [i + 1, j], [i, j + 1]);
                if i + j + 1 < n {
                    tri([i + 1, j], [i + 1, j + 1], [i, j + 1]);
                }
            }
        }
    }
    // The sides along the outline, each edge in `n` steps, as the triangles above split it.
    for t in &tris {
        let mut start = 0;
        for &m in &t.rings {
            let ring = &t.verts[start..start + m];
            for i in 0..ring.len() {
                let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                for k in 0..n {
                    let f = |s: f64| [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s];
                    let (p, q) = (f(k as f64 / n as f64), f((k + 1) as f64 / n as f64));
                    let (p, q) = (at(p[0], p[1]), at(q[0], q[1]));
                    faces.push([p.0, q.0, q.1]);
                    faces.push([p.0, q.1, p.1]);
                }
            }
            start += m;
        }
    }
    Some(Solid::new(points, faces))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exact::{Body, Loop};

    fn square(side: f64) -> Loop {
        Loop::polygon(&[
            [0.0, 0.0, 0.0],
            [side, 0.0, 0.0],
            [side, side, 0.0],
            [0.0, side, 0.0],
        ])
    }

    /// A hole through the cell takes its plan area times the height there.
    #[test]
    fn a_hole_through_the_cell_takes_the_height_under_it() {
        let from = Body::Extrusion {
            outer: square(2.0),
            holes: Vec::new(),
            direction: [0.0, 0.0, 4.0],
        };
        let z = |x: f64| 1.0 + 0.5 * x;
        let plane = Body::Extrusion {
            outer: Loop::polygon(&[
                [-9.0, -9.0, z(-9.0)],
                [9.0, -9.0, z(9.0)],
                [9.0, 9.0, z(9.0)],
                [-9.0, 9.0, z(-9.0)],
            ]),
            holes: Vec::new(),
            direction: [0.0, 0.0, 5.0],
        };
        let hole = Body::Extrusion {
            outer: Loop::polygon(&[
                [0.5, 0.5, -1.0],
                [1.5, 0.5, -1.0],
                [1.5, 1.5, -1.0],
                [0.5, 1.5, -1.0],
            ]),
            holes: Vec::new(),
            direction: [0.0, 0.0, 9.0],
        };
        let minus = [plane, hole];
        let v = volume(&from, &minus).unwrap();
        // 4 m2 at the centroid height 1.5, less 1 m2 at the height 1.5 over the hole.
        assert!((v - 4.5).abs() < 1e-9, "{v}");
        let m = mesh(&from, &minus).unwrap();
        let mv: f64 = m
            .faces
            .iter()
            .map(|f| {
                let (a, b, c) = (m.points[f[0]], m.points[f[1]], m.points[f[2]]);
                (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
                    / 6.0
            })
            .sum();
        assert!((mv - 4.5).abs() < 1e-9, "mesh {mv}");
    }

    /// A cone cutter above a round prism: the volume equals the exact one, and the mesh
    /// (a closed solid) has it too.
    #[test]
    fn a_cone_takes_the_first_moment_about_its_axis() {
        // A prism over the disc of radius 2 about (5, 5), 0..6 high; a cone about the same axis
        // from z = 4 at the axis falling 0.5 per metre of radius cuts it from above.
        let circle =
            crate::exact::NurbsCurve::arc([5.0, 5.0], 2.0, 0.0, std::f64::consts::TAU, 0.0);
        let from = Body::Extrusion {
            outer: Loop(vec![circle]),
            holes: Vec::new(),
            direction: [0.0, 0.0, 6.0],
        };
        let r = 9.0;
        let cutter = Body::Revolution {
            outer: Loop::polygon(&[
                [5.0, 5.0, 4.0],
                [5.0 + r, 5.0, 4.0 - 0.5 * r],
                [5.0 + r, 5.0, 9.0],
                [5.0, 5.0, 9.0],
            ]),
            holes: Vec::new(),
            center: [5.0, 5.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            angle: 360.0,
            rise: 0.0,
        };
        let v = volume(&from, std::slice::from_ref(&cutter)).unwrap();
        // The solid under the cone over the disc: the cylinder under z = 4 less the cone's drop:
        // pi r^2 * 4 - 0.5 * (2 pi r^3 / 3).
        let want =
            std::f64::consts::PI * 4.0 * 4.0 - 0.5 * (2.0 * std::f64::consts::PI * 8.0 / 3.0);
        assert!((v - want).abs() < 1e-6, "{v} {want}");
        let m = mesh(&from, &[cutter]).unwrap();
        let mv: f64 = m
            .faces
            .iter()
            .map(|f| {
                let (a, b, c) = (m.points[f[0]], m.points[f[1]], m.points[f[2]]);
                (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
                    / 6.0
            })
            .sum();
        assert!((mv - want).abs() < 0.003 * want, "mesh {mv} exact {want}");
    }

    /// A prism 0..4 high on a 2 x 2 square, its top cut by a plane rising 0.5 per metre in x.
    #[test]
    fn a_sloped_plane_takes_the_height_at_the_centroid() {
        let from = Body::Extrusion {
            outer: square(2.0),
            holes: Vec::new(),
            direction: [0.0, 0.0, 4.0],
        };
        // Cutter: a big square on the plane z = 1 + 0.5 x, pulled up.
        let big = 10.0;
        let z = |x: f64| 1.0 + 0.5 * x;
        let cutter = Body::Extrusion {
            outer: Loop::polygon(&[
                [-big, -big, z(-big)],
                [big, -big, z(big)],
                [big, big, z(big)],
                [-big, big, z(-big)],
            ]),
            holes: Vec::new(),
            direction: [0.0, 0.0, 5.0],
        };
        let v = volume(&from, &[cutter]).unwrap();
        // Area 4, centroid x = 1: height 1.5.
        assert!((v - 4.0 * 1.5).abs() < 1e-9, "{v}");
        let m = mesh(&from, &[]).unwrap();
        assert!(m.points.len() >= 8);
    }

    /// The cutter of a wall's top face: an upright section pushed along a sloping direction.
    #[test]
    fn an_upright_section_pushed_up_a_slope_cuts_along_its_plane() {
        let from = Body::Extrusion {
            outer: square(2.0),
            holes: Vec::new(),
            direction: [0.0, 0.0, 9.0],
        };
        let cutter = Body::Extrusion {
            outer: Loop::polygon(&[
                [-10.0, -10.0, 0.0],
                [10.0, -10.0, 0.0],
                [10.0, -10.0, 20.0],
                [-10.0, -10.0, 20.0],
            ]),
            holes: Vec::new(),
            direction: [0.0, 30.0, 15.0],
        };
        // The plane is z = 0.5 (y + 10); the square's centroid is at y = 1: height 5.5.
        let v = volume(&from, &[cutter]).unwrap();
        assert!((v - 4.0 * 5.5).abs() < 1e-9, "{v}");
    }
}
