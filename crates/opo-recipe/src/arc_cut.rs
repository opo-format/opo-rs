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

/// A loop as its corners, or as a circle (centre and radius in space).
type RawLoop = (Option<Vec<V3>>, Option<(V3, f64)>);

/// A loop of the profile in (radius, along the axis): straight edges, or one circle.
enum Shape {
    Poly(Vec<P2>, f64),
    Circle { c: P2, r: f64 },
}

/// The circle a loop of arcs makes (centre and radius in space), if it is one.
fn circle_of(l: &Loop) -> Option<(V3, f64)> {
    let mut pts = Vec::new();
    for c in &l.0 {
        if c.degree != 2 {
            return None;
        }
        let (t0, t1) = (c.knots[0], c.knots[c.knots.len() - 1]);
        for k in 0..=8 {
            pts.push(c.point_at(t0 + (t1 - t0) * k as f64 / 8.0));
        }
    }
    let (a, b, d) = (pts[0], pts[pts.len() / 3], pts[2 * pts.len() / 3]);
    // Circumcentre of three points.
    let (u, v) = (sub(b, a), sub(d, a));
    let w = cross(u, v);
    let w2 = dot(w, w);
    if w2 < 1e-24 {
        return None;
    }
    let off = scale(
        add3(scale(cross(w, u), dot(v, v)), scale(cross(v, w), dot(u, u))),
        1.0 / (2.0 * w2),
    );
    let c = add3(a, off);
    let r = dot(off, off).sqrt();
    pts.iter()
        .all(|p| {
            let q = sub(*p, c);
            dot(q, w).abs() < 1e-9 * w2.sqrt() && (dot(q, q).sqrt() - r).abs() < 1e-9 * r.max(1.0)
        })
        .then_some((c, r))
}
fn add3(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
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

/// The moment about the axis of the part of a circle (centre `cc` in radius and along the
/// axis, radius `r`) inside a convex cutter given by its half-planes `a·radius + b·along <= k`:
/// exact when the cutter has one plane that cuts the circle (the others contain it or miss it).
fn circle_in_prism(
    cc: P2,
    r: f64,
    planes: impl Iterator<Item = (f64, f64, f64)>,
) -> Result<f64, String> {
    let mut cutting = None;
    for (a, b, k) in planes {
        let h = a.hypot(b);
        if h < 1e-12 {
            if k < 0.0 {
                return Ok(0.0);
            }
            continue;
        }
        // The signed distance from the centre to the plane, positive on the cutter side.
        let s = (k - a * cc[0] - b * cc[1]) / h;
        if s >= r {
            continue;
        }
        if s <= -r {
            return Ok(0.0);
        }
        if cutting.replace((a / h, s)).is_some() {
            return Err(
                "a cutter with more than one plane across a round profile has no exact result"
                    .into(),
            );
        }
    }
    Ok(match cutting {
        None => cc[0] * std::f64::consts::PI * r * r,
        Some((mr, s)) => {
            let area = r * r * (-s / r).acos() + s * (r * r - s * s).sqrt();
            cc[0] * area - mr * (2.0 / 3.0) * (r * r - s * s).powf(1.5)
        }
    })
}

/// The volume of the revolution `from` less the union of the prisms `minus` (which must not
/// overlap each other), or why it cannot be given.
pub(crate) fn revolution_minus_volume(from: &Body, minus: &[Body]) -> Result<f64, String> {
    let cutters = minus
        .iter()
        .map(prism_planes)
        .collect::<Result<Vec<_>, _>>()?;
    revolution_minus_planes(from, cutters)
}

/// The planes (unit outward normal and offset: a point is inside where `n · p <= k` for every
/// plane) of a convex piece.
fn convex_planes(c: &crate::convex::Convex) -> Vec<(V3, f64)> {
    c.faces()
        .iter()
        .filter_map(|f| {
            let mut n = [0.0; 3];
            for i in 0..f.len() {
                let (a, b) = (f[i], f[(i + 1) % f.len()]);
                n[0] += (a[1] - b[1]) * (a[2] + b[2]);
                n[1] += (a[2] - b[2]) * (a[0] + b[0]);
                n[2] += (a[0] - b[0]) * (a[1] + b[1]);
            }
            let l = dot(n, n).sqrt();
            (l > 1e-12 && !f.is_empty()).then(|| {
                let n = scale(n, 1.0 / l);
                (n, dot(n, f[0]))
            })
        })
        .collect()
}

/// The volume the revolution `rev` shares with the convex pieces `pieces` (which must not
/// overlap each other): the volume of `rev` less what is left of it outside each piece.
pub(crate) fn revolution_inside_volume(
    rev: &Body,
    pieces: &[crate::convex::Convex],
) -> Result<f64, String> {
    let whole = revolution_minus_planes(rev, Vec::new())?;
    let mut inside = 0.0;
    for p in pieces {
        let planes = convex_planes(p);
        if planes.len() < 4 {
            continue;
        }
        inside += whole - revolution_minus_planes(rev, vec![planes])?;
    }
    Ok(inside)
}

fn revolution_minus_planes(from: &Body, cutters: Vec<Vec<(V3, f64)>>) -> Result<f64, String> {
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
    let (c, ax) = (*center, unit(*axis));
    // Each loop as its corners, or as a circle (centre and radius in space).
    let raw: Vec<RawLoop> = std::iter::once(outer)
        .chain(holes)
        .map(|l| match corners(l) {
            Some(p) => Ok((Some(p), None)),
            None => circle_of(l).map(|cr| (None, Some(cr))).ok_or_else(curved),
        })
        .collect::<Result<_, _>>()?;
    // The radial direction: the in-plane direction away from the axis.
    let mut er = None;
    let mut far = 0.0;
    for p in raw
        .iter()
        .flat_map(|(p, c)| p.iter().flatten().copied().chain(c.map(|c| c.0)))
    {
        let d = sub(p, c);
        let perp = sub(d, scale(ax, dot(d, ax)));
        let r = dot(perp, perp).sqrt();
        if r > far {
            far = r;
            er = Some(scale(perp, 1.0 / r));
        }
    }
    let er = er.ok_or("the profile lies on the axis")?;
    let e2 = cross(ax, er);
    let place = |p: &V3| -> Result<P2, String> {
        let d = sub(*p, c);
        let perp = sub(d, scale(ax, dot(d, ax)));
        if dot(perp, e2).abs() > 1e-9 || dot(d, er) < -1e-9 {
            return Err("the profile is not in one plane through the axis".to_string());
        }
        Ok([dot(d, er).max(0.0), dot(d, ax)])
    };
    let flat: Vec<Shape> = raw
        .iter()
        .map(|(p, circ)| match (p, circ) {
            (Some(p), _) => {
                let poly = p.iter().map(&place).collect::<Result<Vec<P2>, String>>()?;
                let sign = area2(&poly).signum();
                Ok(Shape::Poly(poly, sign))
            }
            (_, Some((cc, r))) => Ok(Shape::Circle {
                c: place(cc)?,
                r: *r,
            }),
            _ => Err(curved()),
        })
        .collect::<Result<_, String>>()?;
    // A plane in the slice at turn `t`: (a, b, c) with a·radius + b·along <= c.
    let in_slice = |(n, k): &(V3, f64), t: f64| {
        let a = dot(*n, er) * t.cos() + dot(*n, e2) * t.sin();
        (a, dot(*n, ax), k - dot(*n, c))
    };
    let slice = |t: f64| -> Result<f64, String> {
        let mut total = 0.0;
        for (i, shape) in flat.iter().enumerate() {
            let m = match shape {
                Shape::Poly(poly, sign) => {
                    let mut m = sign * moment(poly);
                    for planes in &cutters {
                        let mut part = poly.clone();
                        for pl in planes {
                            if part.len() < 3 {
                                break;
                            }
                            part = clip(&part, in_slice(pl, t));
                        }
                        if part.len() >= 3 {
                            m -= sign * moment(&part);
                        }
                    }
                    m
                }
                Shape::Circle { c: cc, r } => {
                    let mut m = cc[0] * std::f64::consts::PI * r * r;
                    for planes in &cutters {
                        m -= circle_in_prism(*cc, *r, planes.iter().map(|p| in_slice(p, t)))?;
                    }
                    m
                }
            };
            total += if i == 0 { m } else { -m };
        }
        Ok(total)
    };
    let (t0, t1) = {
        let a = angle.to_radians();
        (a.min(0.0), a.max(0.0))
    };
    // Turns where a plane of a cutter passes a corner of the profile.
    let mut cuts = vec![t0, t1];
    for poly in flat.iter().filter_map(|s| match s {
        Shape::Poly(p, _) => Some(p),
        _ => None,
    }) {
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
    // Turns where an edge of a cutter (two of its planes) crosses an edge of the profile: there
    // the corners of the cut part change, and so does the formula of the moment. A point of the
    // profile edge `p0 + s (p1 - p0)` lies on both planes where `s` from the one equals `s` from
    // the other; that is a short trigonometric sum of the turn, whose roots are found by
    // bisection on a fine sampling.
    for poly in flat.iter().filter_map(|s| match s {
        Shape::Poly(p, _) => Some(p),
        _ => None,
    }) {
        for planes in &cutters {
            for (ia, pa) in planes.iter().enumerate() {
                for pb in &planes[ia + 1..] {
                    for e in 0..poly.len() {
                        let (p0, p1) = (poly[e], poly[(e + 1) % poly.len()]);
                        let (dr, dz) = (p1[0] - p0[0], p1[1] - p0[1]);
                        let g = |t: f64| {
                            let (aa, ba, ka) = in_slice(pa, t);
                            let (ab, bb, kb) = in_slice(pb, t);
                            (ka - aa * p0[0] - ba * p0[1]) * (ab * dr + bb * dz)
                                - (kb - ab * p0[0] - bb * p0[1]) * (aa * dr + ba * dz)
                        };
                        let steps = 720;
                        let dt = (t1 - t0) / steps as f64;
                        let mut prev = g(t0);
                        for i in 0..steps {
                            let (mut lo, mut hi) = (t0 + dt * i as f64, t0 + dt * (i + 1) as f64);
                            let next = g(hi);
                            let (glo, ghi) = (prev, next);
                            prev = next;
                            if glo == 0.0 || glo.signum() == ghi.signum() {
                                continue;
                            }
                            for _ in 0..80 {
                                let mid = (lo + hi) / 2.0;
                                if g(mid).signum() == glo.signum() {
                                    lo = mid;
                                } else {
                                    hi = mid;
                                }
                            }
                            cuts.push((lo + hi) / 2.0);
                        }
                    }
                }
            }
        }
    }
    // Turns where a plane of a cutter touches a circle of the profile (the distance from the
    // centre to the line equals the radius): found by bisection on a fine sampling.
    for (cc, r) in flat.iter().filter_map(|s| match s {
        Shape::Circle { c, r } => Some((*c, *r)),
        _ => None,
    }) {
        for planes in &cutters {
            for pl in planes {
                for sgn in [-1.0, 1.0] {
                    let g = |t: f64| {
                        let (a, b, k) = in_slice(pl, t);
                        let h = a.hypot(b);
                        if h < 1e-12 {
                            return 1.0;
                        }
                        (k - a * cc[0] - b * cc[1]) / h + sgn * r
                    };
                    let steps = 720;
                    let dt = (t1 - t0) / steps as f64;
                    for i in 0..steps {
                        let (mut lo, mut hi) = (t0 + dt * i as f64, t0 + dt * (i + 1) as f64);
                        let (glo, ghi) = (g(lo), g(hi));
                        if glo == 0.0 || glo.signum() == ghi.signum() {
                            continue;
                        }
                        for _ in 0..80 {
                            let mid = (lo + hi) / 2.0;
                            if g(mid).signum() == glo.signum() {
                                lo = mid;
                            } else {
                                hi = mid;
                            }
                        }
                        cuts.push((lo + hi) / 2.0);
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
                .map(|(x, wt)| slice(mid + x * half).map(|y| wt * half * y))
                .sum::<Result<f64, String>>()?;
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
        let up = if n[2].abs() > 0.999 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let u = unit(cross(n, up));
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

    /// A quarter of a round section (radius 0.1) about radius 4, as a circle or as an
    /// `n`-gon with the same area, so the two can be compared.
    fn round(n: Option<usize>) -> Body {
        let outer = match n {
            None => Loop(vec![crate::exact::NurbsCurve::arc(
                [0.0, 0.0],
                0.1,
                0.0,
                std::f64::consts::TAU,
                0.0,
            )])
            .mapped(&|p| [4.0 + p[0], 0.0, p[1]]),
            Some(n) => {
                // Same area as the circle: the polygon's circumradius is larger.
                let rr = 0.1
                    * (std::f64::consts::TAU
                        / (n as f64 * (std::f64::consts::TAU / n as f64).sin()))
                    .sqrt();
                let pts: Vec<V3> = (0..n)
                    .map(|k| {
                        let a = std::f64::consts::TAU * k as f64 / n as f64;
                        [4.0 + rr * a.cos(), 0.0, rr * a.sin()]
                    })
                    .collect();
                Loop::polygon(&pts)
            }
        };
        Body::Revolution {
            outer,
            holes: vec![],
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise: 0.0,
        }
    }

    #[test]
    fn a_round_section_is_the_theorem_of_pappus() {
        let v = revolution_minus_volume(&round(None), &[]).unwrap();
        let want = std::f64::consts::PI * 0.01 * 4.0 * std::f64::consts::FRAC_PI_2;
        assert!((v - want).abs() < 1e-9, "{v} vs {want}");
    }

    #[test]
    fn a_round_section_cut_square_through_the_axis_is_halved() {
        let s = 0.5_f64.sqrt();
        let cut = slab([0.0, 0.0, 0.0], [-s, s, 0.0]);
        let v = revolution_minus_volume(&round(None), &[cut]).unwrap();
        let want = std::f64::consts::PI * 0.01 * 4.0 * std::f64::consts::FRAC_PI_4;
        assert!((v - want).abs() < 1e-9, "{v} vs {want}");
    }

    #[test]
    fn a_round_section_cut_by_a_tilted_plane_matches_a_fine_polygon() {
        // The plane through (0.5, 3.9, 0.02) tilted off the radial plane: the section is
        // cut across, tangent to nothing, so the round and the 300-gon agree.
        let n = unit([-0.6, 0.3, 0.7]);
        let cut = slab([3.0, 2.6, 0.02], n);
        let round_v = revolution_minus_volume(&round(None), &[cut]).unwrap();
        let cut = slab([3.0, 2.6, 0.02], n);
        let poly_v = revolution_minus_volume(&round(Some(300)), &[cut]).unwrap();
        assert!((round_v - poly_v).abs() < 2e-7, "{round_v} vs {poly_v}");
        let full = std::f64::consts::PI * 0.01 * 4.0 * std::f64::consts::FRAC_PI_2;
        assert!(
            round_v < full - 1e-4,
            "the plane must cut something: {round_v}"
        );
    }

    #[test]
    fn a_plane_that_touches_the_round_section_is_found_exactly() {
        // A level plane z = 0.05 cuts the whole section; z = 0.1 only touches it.
        let top = slab([0.0, 0.0, 0.1], [0.0, 0.0, 1.0]);
        let v = revolution_minus_volume(&round(None), &[top]).unwrap();
        let full = std::f64::consts::PI * 0.01 * 4.0 * std::f64::consts::FRAC_PI_2;
        assert!((v - full).abs() < 1e-9, "{v}");
        let low = slab([0.0, 0.0, 0.05], [0.0, 0.0, 1.0]);
        let round_v = revolution_minus_volume(&round(None), &[low]).unwrap();
        let low = slab([0.0, 0.0, 0.05], [0.0, 0.0, 1.0]);
        let poly_v = revolution_minus_volume(&round(Some(300)), &[low]).unwrap();
        assert!((round_v - poly_v).abs() < 2e-7, "{round_v} vs {poly_v}");
    }
}
