//! The exact volume of a revolution less prisms with plane faces (proposal 0025): the solid
//! of a member that ends on an arc and is cut by a plane (a half-space cutter). decision 0029.
//!
//! The revolution of a profile made of straight edges is sliced by the planes through its
//! axis. A slice at turn `t` is the profile itself; a plane of the cutter meets it in a line,
//! so the part of the profile inside the cutter is the profile clipped by half-planes. The
//! volume is the integral over `t` of the first moment of the kept slice about the axis. The
//! moment changes form only where the line crosses a corner of the profile; those turns are
//! found exactly and the integral is taken between them, where the moment is smooth.

use crate::exact::{Body, Loop};

type V3 = [f64; 3];
type P2 = [f64; 2];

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
fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn unit(a: V3) -> V3 {
    let n = dot(a, a).sqrt();
    scale(a, 1.0 / n)
}

/// The corners of a loop of straight edges.
fn corners(l: &Loop) -> Option<Vec<V3>> {
    l.0.iter()
        .map(|c| (c.degree == 1 && c.points.len() == 2).then(|| c.points[0]))
        .collect()
}

/// The faces of a convex prism square to its base: `n·x <= c` for each, `n` a unit vector.
fn prism_planes(b: &Body) -> Result<Vec<(V3, f64)>, String> {
    let Body::Extrusion {
        outer,
        holes,
        direction,
    } = b
    else {
        return Err("a cutter of a revolution must be a prism".into());
    };
    let pts = corners(outer).ok_or("a cutter with curved edges has no exact result here")?;
    let area = outer.vector_area();
    if !holes.is_empty() || dot(area, area) < 1e-24 || pts.len() < 3 {
        return Err("a cutter of a revolution must be a prism of one convex face".into());
    }
    let nrm = unit(area);
    let d = *direction;
    let along = dot(nrm, d);
    let oblique = sub(d, scale(nrm, along));
    if dot(oblique, oblique) > 1e-18 * dot(d, d).max(1.0) {
        return Err("a cutter of a revolution must be square to its base".into());
    }
    let mut planes = Vec::new();
    for i in 0..pts.len() {
        let (a, b, c) = (pts[i], pts[(i + 1) % pts.len()], pts[(i + 2) % pts.len()]);
        if dot(cross(sub(b, a), sub(c, b)), nrm) < -1e-12 {
            return Err("a cutter of a revolution must be convex".into());
        }
        let n = unit(cross(sub(b, a), nrm));
        planes.push((n, dot(n, a)));
    }
    let (lo, hi) = {
        let p = dot(nrm, pts[0]);
        (p.min(p + along), p.max(p + along))
    };
    planes.push((nrm, hi));
    planes.push((scale(nrm, -1.0), -lo));
    Ok(planes)
}

/// Clip a polygon to the half-plane `a·x + b·y <= c`.
fn clip(poly: &[P2], (a, b, c): (f64, f64, f64)) -> Vec<P2> {
    let f = |p: P2| a * p[0] + b * p[1] - c;
    let mut out = Vec::with_capacity(poly.len() + 2);
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        let (fp, fq) = (f(p), f(q));
        if fp <= 0.0 {
            out.push(p);
        }
        if (fp < 0.0 && fq > 0.0) || (fp > 0.0 && fq < 0.0) {
            let t = fp / (fp - fq);
            out.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
        }
    }
    out
}

/// The signed first moment about the axis of a polygon in (radius, along the axis): the
/// integral of the radius over its area, positive for a polygon turning counter-clockwise.
fn moment(poly: &[P2]) -> f64 {
    (0..poly.len())
        .map(|i| {
            let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
            (q[1] - p[1]) * (p[0] * p[0] + p[0] * q[0] + q[0] * q[0]) / 6.0
        })
        .sum()
}

fn area2(poly: &[P2]) -> f64 {
    (0..poly.len())
        .map(|i| {
            let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
            p[0] * q[1] - q[0] * p[1]
        })
        .sum()
}

/// Gauss-Legendre nodes and weights on [-1, 1].
fn gauss(n: usize) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            let mut x = (std::f64::consts::PI * (i as f64 + 0.75) / (n as f64 + 0.5)).cos();
            let mut dp = 1.0;
            for _ in 0..100 {
                let (mut p0, mut p1) = (1.0, x);
                for k in 2..=n {
                    let kf = k as f64;
                    (p0, p1) = (p1, ((2.0 * kf - 1.0) * x * p1 - (kf - 1.0) * p0) / kf);
                }
                dp = n as f64 * (x * p1 - p0) / (x * x - 1.0);
                let dx = p1 / dp;
                x -= dx;
                if dx.abs() < 1e-15 {
                    break;
                }
            }
            (x, 2.0 / ((1.0 - x * x) * dp * dp))
        })
        .collect()
}

/// The volume of the revolution `from` less the union of the prisms `minus` (which must not
/// overlap each other), or why it cannot be given.
pub(crate) fn revolution_minus_volume(from: &Body, minus: &[Body]) -> Result<f64, String> {
    let Body::Revolution {
        outer,
        holes,
        center,
        axis,
        angle,
        rise,
    } = from
    else {
        return Err("not a revolution".into());
    };
    if rise.abs() > 1e-12 {
        return Err("a revolution with rise has no exact result with a cutter".into());
    }
    let curved = || "a profile with curved edges has no exact result with a cutter".to_string();
    let loops: Vec<Vec<V3>> = std::iter::once(outer)
        .chain(holes)
        .map(|l| corners(l).ok_or_else(curved))
        .collect::<Result<_, _>>()?;
    let (c, ax) = (*center, unit(*axis));
    // The radial direction: the in-plane direction away from the axis.
    let mut er = None;
    let mut far = 0.0;
    for p in loops.iter().flatten() {
        let d = sub(*p, c);
        let perp = sub(d, scale(ax, dot(d, ax)));
        let r = dot(perp, perp).sqrt();
        if r > far {
            far = r;
            er = Some(scale(perp, 1.0 / r));
        }
    }
    let er = er.ok_or("the profile lies on the axis")?;
    let e2 = cross(ax, er);
    let flat: Vec<Vec<P2>> = loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|p| {
                    let d = sub(*p, c);
                    let perp = sub(d, scale(ax, dot(d, ax)));
                    if dot(perp, e2).abs() > 1e-9 || dot(d, er) < -1e-9 {
                        return Err("the profile is not in one plane through the axis".to_string());
                    }
                    Ok([dot(d, er).max(0.0), dot(d, ax)])
                })
                .collect::<Result<Vec<P2>, String>>()
        })
        .collect::<Result<_, _>>()?;
    let sign: Vec<f64> = flat.iter().map(|p| area2(p).signum()).collect();
    let mut cutters: Vec<Vec<(V3, f64)>> = Vec::new();
    for m in minus {
        cutters.push(prism_planes(m)?);
    }
    // A plane in the slice at turn `t`: (a, b, c) with a·radius + b·along <= c.
    let in_slice = |(n, k): &(V3, f64), t: f64| {
        let a = dot(*n, er) * t.cos() + dot(*n, e2) * t.sin();
        (a, dot(*n, ax), k - dot(*n, c))
    };
    let slice = |t: f64| -> f64 {
        let mut total = 0.0;
        for (i, poly) in flat.iter().enumerate() {
            let mut m = sign[i] * moment(poly);
            for planes in &cutters {
                let mut part = poly.clone();
                for pl in planes {
                    if part.len() < 3 {
                        break;
                    }
                    part = clip(&part, in_slice(pl, t));
                }
                if part.len() >= 3 {
                    m -= sign[i] * moment(&part);
                }
            }
            total += if i == 0 { m } else { -m };
        }
        total
    };
    let (t0, t1) = {
        let a = angle.to_radians();
        (a.min(0.0), a.max(0.0))
    };
    // Turns where a plane of a cutter passes a corner of the profile.
    let mut cuts = vec![t0, t1];
    for poly in &flat {
        for p in poly {
            for planes in &cutters {
                for (n, k) in planes {
                    let (a, b) = (p[0] * dot(*n, er), p[0] * dot(*n, e2));
                    let rhs = k - dot(*n, c) - p[1] * dot(*n, ax);
                    let r = a.hypot(b);
                    if r < 1e-12 || rhs.abs() > r {
                        continue;
                    }
                    let (phi, w) = (b.atan2(a), (rhs / r).acos());
                    for root in [phi + w, phi - w] {
                        let mut t = t0 + (root - t0).rem_euclid(std::f64::consts::TAU);
                        while t <= t1 {
                            if t > t0 && t < t1 {
                                cuts.push(t);
                            }
                            t += std::f64::consts::TAU;
                        }
                    }
                }
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    let nodes = gauss(10);
    let mut v = 0.0;
    for w in cuts.windows(2) {
        let panels = 6;
        let h = (w[1] - w[0]) / panels as f64;
        for k in 0..panels {
            let (lo, hi) = (w[0] + h * k as f64, w[0] + h * (k + 1) as f64);
            let (mid, half) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
            v += nodes
                .iter()
                .map(|(x, wt)| wt * half * slice(mid + x * half))
                .sum::<f64>();
        }
    }
    Ok(v.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter ring of a 0.2 by 0.4 section about radius 4, cut by a plane.
    fn quarter() -> Body {
        let pts = [
            [3.9, 0.0, -0.2],
            [4.1, 0.0, -0.2],
            [4.1, 0.0, 0.2],
            [3.9, 0.0, 0.2],
        ];
        Body::Revolution {
            outer: Loop::polygon(&pts),
            holes: vec![],
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise: 0.0,
        }
    }

    fn slab(at: V3, n: V3) -> Body {
        let u = unit(cross(n, [0.0, 0.0, 1.0]));
        let v = cross(n, u);
        let at = |a: f64, b: f64| {
            [
                at[0] + 20.0 * (a * u[0] + b * v[0]),
                at[1] + 20.0 * (a * u[1] + b * v[1]),
                at[2] + 20.0 * (a * u[2] + b * v[2]),
            ]
        };
        let corners = [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)];
        let mut outer = Loop::polygon(&corners);
        if dot(outer.vector_area(), n) < 0.0 {
            outer = outer.reversed();
        }
        Body::Extrusion {
            outer,
            holes: vec![],
            direction: scale(n, 20.0),
        }
    }

    #[test]
    fn no_cutter_gives_the_revolution() {
        let v = revolution_minus_volume(&quarter(), &[]).unwrap();
        assert!(
            (v - 0.08 * 4.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-9,
            "{v}"
        );
    }

    #[test]
    fn planes_through_the_radial_lines_change_nothing_for_a_symmetric_section() {
        // The quarter continued 20 degrees each way, cut at each end by a plane tilted 45
        // degrees about the radial line: what is cut off equals what is added.
        let a = 20f64.to_radians();
        let at = |r: f64, z: f64| [r * (-a).cos(), r * (-a).sin(), z];
        let pts = [at(3.9, -0.2), at(4.1, -0.2), at(4.1, 0.2), at(3.9, 0.2)];
        let long = Body::Revolution {
            outer: Loop::polygon(&pts),
            holes: vec![],
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 130.0,
            rise: 0.0,
        };
        let s = 0.5_f64.sqrt();
        let end = slab([0.0, 4.0, 0.0], [-s, 0.0, s]);
        let start = slab([4.0, 0.0, 0.0], [0.0, -s, s]);
        let v = revolution_minus_volume(&long, &[start, end]).unwrap();
        let want = 0.08 * 4.0 * std::f64::consts::FRAC_PI_2;
        assert!((v - want).abs() < 1e-9, "{v} vs {want}");
    }

    #[test]
    fn a_square_cut_takes_the_part_beyond_the_end() {
        // Halve the quarter: the plane y = x through the axis keeps the half nearer y = 0.
        let s = 0.5_f64.sqrt();
        let cut = slab([0.0, 0.0, 0.0], [-s, s, 0.0]);
        let v = revolution_minus_volume(&quarter(), &[cut]).unwrap();
        assert!(
            (v - 0.08 * 4.0 * std::f64::consts::FRAC_PI_4).abs() < 1e-9,
            "{v}"
        );
    }
}
