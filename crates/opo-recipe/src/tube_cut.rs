//! The volume of round tubes that cross at right angles, and of one cut from another: a pipe
//! tee with its bore, a round duct tee, a cross, an elbow made of two straight runs.
//!
//! The solids are right circular cylinders. They fall in two families: those along one
//! direction, all on the one axis (a run and its bore), and those along a direction square to
//! the first, all on their own one axis (a branch and its bore). The two axes may meet or pass
//! each other. A cylinder is a rectangle in every plane square to the third direction, so the
//! area of the union of some of them, less the area of the union of others, is the area of
//! rectangles that the sweep in [`area`] gives exactly. The volume is that area integrated over
//! the height. The integrand is smooth between the heights where an edge of one rectangle meets
//! that of another, and those heights are found in closed form ([`breaks`]); across each piece
//! the integral is taken with the tanh-sinh rule, which is accurate to 15 digits for the
//! square-root ends a cylinder has. The answer is the same on every machine: no clock, no
//! random numbers.
//!
//! Nothing here makes a mesh. The result is the volume of the exact solids, known to the
//! tolerance that [`MeasuredVolume`] reports (the difference between two steps of the rule).

use crate::exact::{Body, MeasuredVolume, right_cylinder};

/// One cylinder in the frame of the crossing tubes.
#[derive(Debug, Clone, Copy)]
struct Tube {
    /// 0: along the first direction `x` (so it spans `x` from `lo` to `hi`, and lies at `y =
    /// at` and `z = z0`); 1: along the second direction `y` (it spans `y`, and lies at `x = at`).
    family: usize,
    /// Where its axis lies in the other horizontal direction.
    at: f64,
    /// Where its axis lies in the third direction, `z`.
    z0: f64,
    /// Its extent along its own axis.
    lo: f64,
    hi: f64,
    /// Its radius.
    r: f64,
}

impl Tube {
    /// Half the width of the cylinder at height `z`, `None` where it has none.
    fn half(&self, z: f64) -> Option<f64> {
        let d = z - self.z0;
        let h2 = (self.r - d.abs()) * (self.r + d.abs());
        (h2 > 0.0).then(|| h2.sqrt())
    }

    /// The rectangle `[x0, x1, y0, y1]` the cylinder has at height `z`.
    fn rect(&self, z: f64) -> Option<[f64; 4]> {
        let w = self.half(z)?;
        Some(if self.family == 0 {
            [self.lo, self.hi, self.at - w, self.at + w]
        } else {
            [self.at - w, self.at + w, self.lo, self.hi]
        })
    }
}

type V = [f64; 3];

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The cylinders a body is made of (a cylinder, or a union of such), `None` for any other.
fn cylinders(body: &Body, out: &mut Vec<crate::exact::Cylinder>) -> Option<()> {
    match body {
        Body::Extrusion {
            outer,
            holes,
            direction,
        } => {
            out.push(right_cylinder(outer, holes, direction).ok()?);
            Some(())
        }
        Body::Union { of } => of.iter().try_for_each(|b| cylinders(b, out)),
        _ => None,
    }
}

/// Put the cylinders into the frame of the first direction found: `None` unless every one is
/// along that direction or along one square to it, and those along one direction share an axis.
fn frame(all: &[crate::exact::Cylinder]) -> Option<Vec<Tube>> {
    let unit = |a: V| {
        let l = dot(a, a).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let e1 = unit(all.first()?.axis);
    let mut e2: Option<V> = None;
    for c in all {
        let k = unit(c.axis);
        let along = dot(k, e1);
        if (along.abs() - 1.0).abs() < 1e-9 {
            continue;
        }
        if along.abs() > 1e-9 {
            return None;
        }
        match e2 {
            None => e2 = Some(k),
            Some(e) => {
                if (dot(k, e).abs() - 1.0).abs() > 1e-9 {
                    return None;
                }
            }
        }
    }
    // With one direction only, any square to it will do.
    let e2 = e2.unwrap_or_else(|| {
        let h = if e1[2].abs() < 0.9 {
            [0.0, 0.0, 1.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        unit(cross(h, e1))
    });
    let e3 = cross(e1, e2);
    let mut tubes: Vec<Tube> = Vec::new();
    for c in all {
        if !(c.radius.is_finite() && c.radius > 0.0) {
            return None;
        }
        let k = unit(c.axis);
        let len = dot(c.axis, c.axis).sqrt();
        let (x, y, z) = (dot(c.center, e1), dot(c.center, e2), dot(c.center, e3));
        let t = if (dot(k, e1).abs() - 1.0).abs() < 1e-9 {
            let s = dot(k, e1) * len;
            Tube {
                family: 0,
                at: y,
                z0: z,
                lo: x.min(x + s),
                hi: x.max(x + s),
                r: c.radius,
            }
        } else {
            let s = dot(k, e2) * len;
            Tube {
                family: 1,
                at: x,
                z0: z,
                lo: y.min(y + s),
                hi: y.max(y + s),
                r: c.radius,
            }
        };
        // The cylinders of one direction lie on one axis.
        if let Some(o) = tubes.iter().find(|o| o.family == t.family) {
            let scale = 1.0 + o.at.abs().max(o.z0.abs());
            if (o.at - t.at).abs() > 1e-9 * scale || (o.z0 - t.z0).abs() > 1e-9 * scale {
                return None;
            }
        }
        tubes.push(t);
    }
    Some(tubes)
}

/// The area of the union of axis-aligned rectangles `[x0, x1, y0, y1]`.
fn area(rects: &[[f64; 4]]) -> f64 {
    if rects.is_empty() {
        return 0.0;
    }
    let mut xs: Vec<f64> = rects.iter().flat_map(|r| [r[0], r[1]]).collect();
    xs.sort_by(f64::total_cmp);
    let mut total = 0.0;
    for w in xs.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b <= a {
            continue;
        }
        let mid = (a + b) / 2.0;
        let mut spans: Vec<(f64, f64)> = rects
            .iter()
            .filter(|r| r[0] <= mid && mid <= r[1])
            .map(|r| (r[2], r[3]))
            .collect();
        spans.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut covered = 0.0;
        let mut end = f64::NEG_INFINITY;
        for (s, e) in spans {
            let s = s.max(end);
            if e > s {
                covered += e - s;
            }
            end = end.max(e);
        }
        total += covered * (b - a);
    }
    total
}

/// The area at height `z` of what the `from` tubes fill and the `minus` tubes do not.
fn section(from: &[Tube], minus: &[Tube], z: f64) -> f64 {
    let rects = |t: &[Tube]| t.iter().filter_map(|t| t.rect(z)).collect::<Vec<_>>();
    let (a, b) = (rects(from), rects(minus));
    let mut both = a;
    both.extend(b.iter().copied());
    area(&both) - area(&b)
}

/// The heights where the area's formula changes: the top and bottom of every cylinder, and where
/// the half width of one meets the distance from its axis to an end of a cylinder of the other
/// family. Between two of them the area is a smooth function of the height.
fn breaks(tubes: &[Tube]) -> Vec<f64> {
    let mut z = Vec::new();
    for t in tubes {
        z.push(t.z0 - t.r);
        z.push(t.z0 + t.r);
        // Where this tube's edge (at `at` ± half) meets an end of a tube of the other family:
        // the end lies at `lo` or `hi` along this tube's cross direction.
        for o in tubes.iter().filter(|o| o.family != t.family) {
            for end in [o.lo, o.hi] {
                let d = (end - t.at).abs();
                if d < t.r {
                    let s = (t.r * t.r - d * d).sqrt();
                    z.push(t.z0 - s);
                    z.push(t.z0 + s);
                }
            }
        }
    }
    z.sort_by(f64::total_cmp);
    z.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    z
}

/// The tanh-sinh rule over `[a, b]` with step `h`: the integral of `f`, which may have square-
/// root ends there.
fn tanh_sinh(f: &impl Fn(f64) -> f64, a: f64, b: f64, h: f64) -> f64 {
    let (mid, half) = ((a + b) / 2.0, (b - a) / 2.0);
    let pi2 = std::f64::consts::FRAC_PI_2;
    let mut sum = f(mid) * pi2;
    let mut k = 1;
    loop {
        let t = k as f64 * h;
        let u = pi2 * t.sinh();
        let c = u.cosh();
        let w = pi2 * t.cosh() / (c * c);
        if w < 1e-18 || t > 6.5 {
            break;
        }
        // The distance of the points from their end, found without losing the digits a
        // subtraction from 1 would.
        let dist = half * 2.0 / (1.0 + (2.0 * u).exp());
        sum += w * (f(a + dist) + f(b - dist));
        k += 1;
    }
    sum * h * half
}

/// The volume of what `from` fills and `minus` does not, and how well it is known, or `None`
/// where the bodies are not cylinders that cross at right angles on two axes.
pub fn volume(from: &Body, minus: &[&Body]) -> Option<MeasuredVolume> {
    let mut a = Vec::new();
    cylinders(from, &mut a)?;
    let mut b = Vec::new();
    for m in minus {
        cylinders(m, &mut b)?;
    }
    let na = a.len();
    a.extend(b);
    let tubes = frame(&a)?;
    let (from_t, minus_t) = tubes.split_at(na);
    let marks = breaks(&tubes);
    let f = |z: f64| section(from_t, minus_t, z);
    let pieces = |h: f64| -> f64 {
        marks
            .windows(2)
            .filter(|w| w[1] - w[0] > 1e-12)
            .map(|w| tanh_sinh(&f, w[0], w[1], h))
            .sum()
    };
    let coarse = pieces(1.0 / 8.0);
    let fine = pieces(1.0 / 16.0);
    let value = fine.max(0.0);
    let scale = value.abs().max(1e-30);
    // The relative difference between the two steps, with a floor for rounding and a margin.
    let tolerance = (10.0 * (fine - coarse).abs() / scale).max(1e-12);
    Some(MeasuredVolume { value, tolerance })
}

/// What each body adds to the union of the bodies before it, when they are round tubes
/// crossing at right angles, either plain or each cut by the same bodies (the two bars of a tee
/// cut by its bore, one part of an object): the space two of them share belongs to the first.
/// Their sum is the volume of the union. `None` for any other bodies.
pub fn shares(members: &[&Body]) -> Option<Vec<f64>> {
    if members.len() < 2 {
        return None;
    }
    let minus: &[Body] = match members[0] {
        Body::Difference { minus, .. } => minus,
        _ => &[],
    };
    let mut froms: Vec<Body> = Vec::new();
    for m in members {
        match m {
            Body::Difference { from, minus: mm } if mm.as_slice() == minus => {
                froms.push((**from).clone());
            }
            Body::Difference { .. } => return None,
            plain if minus.is_empty() => froms.push((*plain).clone()),
            _ => return None,
        }
    }
    let cutters: Vec<&Body> = minus.iter().collect();
    let mut out = Vec::with_capacity(members.len());
    let mut before = 0.0;
    for i in 0..froms.len() {
        let upto = Body::Union {
            of: froms[..=i].to_vec(),
        };
        let v = volume(&upto, &cutters)?.value;
        out.push(v - before);
        before = v;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cyl(s: V, e: V, r: f64) -> Body {
        Body::cylinder(s, e, r).expect("a cylinder")
    }

    #[test]
    fn two_equal_tubes_crossing_share_sixteen_thirds_of_a_cube() {
        // The Steinmetz solid: the crossing of two equal round bars of radius r is 16 r^3 / 3.
        let r = 0.1;
        let a = cyl([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], r);
        let b = cyl([0.0, -1.0, 0.0], [0.0, 1.0, 0.0], r);
        let union = Body::Union {
            of: vec![a.clone(), b.clone()],
        };
        let each = std::f64::consts::PI * r * r * 2.0;
        let m = volume(&union, &[]).expect("measured");
        let want = 2.0 * each - 16.0 * r * r * r / 3.0;
        assert!((m.value - want).abs() < 1e-12 * want, "{} {want}", m.value);
        assert!(m.tolerance < 1e-9, "{}", m.tolerance);
    }

    #[test]
    fn a_bore_cut_from_a_tee_takes_its_own_volume_out() {
        // A run of radius 0.05 and a branch of radius 0.03 on its middle, bored 0.005 less in
        // radius. The wall is the outer union less the bore union.
        let run = cyl([0.0, 0.0, 0.0], [0.4, 0.0, 0.0], 0.05);
        let branch = cyl([0.2, 0.0, 0.0], [0.2, 0.3, 0.0], 0.03);
        let outer = Body::Union {
            of: vec![run, branch],
        };
        let bore = Body::Union {
            of: vec![
                cyl([-0.01, 0.0, 0.0], [0.41, 0.0, 0.0], 0.045),
                cyl([0.2, 0.0, 0.0], [0.2, 0.31, 0.0], 0.025),
            ],
        };
        let m = volume(&outer, &[&bore]).expect("measured");
        // By hand: the crossing of a branch (from its axis outwards) with the run it stands on is
        // the integral over the height of 2 w_b w_r, w being the half width of each at that
        // height; the wall is the outer union less the bore union, and the bore's ends stand
        // 0.01 m clear of the outer.
        let crossing = |big: f64, small: f64| {
            let n = 4000;
            (0..n)
                .map(|i| {
                    let t = (i as f64 + 0.5) * std::f64::consts::PI / n as f64
                        - std::f64::consts::FRAC_PI_2;
                    let z = small * t.sin();
                    2.0 * (small * small - z * z).sqrt()
                        * (big * big - z * z).sqrt()
                        * small
                        * t.cos()
                })
                .sum::<f64>()
                * std::f64::consts::PI
                / n as f64
        };
        let pi = std::f64::consts::PI;
        let v_outer = pi * 0.05 * 0.05 * 0.4 + pi * 0.03 * 0.03 * 0.3 - crossing(0.05, 0.03);
        let v_bore = pi * 0.045 * 0.045 * 0.42 + pi * 0.025 * 0.025 * 0.31 - crossing(0.045, 0.025);
        let bore_beyond = 2.0 * pi * 0.045 * 0.045 * 0.01 + pi * 0.025 * 0.025 * 0.01;
        let want = v_outer - v_bore + bore_beyond;
        assert!(
            (m.value - want).abs() < 1e-9 * want,
            "{} against {want}",
            m.value
        );
        assert!(m.tolerance < 1e-9, "{}", m.tolerance);
    }

    /// The volume of the union of two crossing tubes by the plain integral of the product of the
    /// two widths over the height, at a million steps: an answer that shares nothing with the
    /// sweep or the breaks above. `x_len` and `y_len` are the lengths of the two tubes from
    /// their crossing on both sides.
    fn two_tubes_by_midpoints(big: f64, small: f64, drop: f64, x_len: f64, y_len: f64) -> f64 {
        let pi = std::f64::consts::PI;
        let n = 1_000_000;
        let (z0, z1) = (-big.max(small + drop), big.max(small + drop));
        let dz = (z1 - z0) / n as f64;
        let both: f64 = (0..n)
            .map(|i| {
                let z = z0 + (i as f64 + 0.5) * dz;
                let wx = (big * big - z * z).max(0.0).sqrt();
                let wy = (small * small - (z - drop) * (z - drop)).max(0.0).sqrt();
                // Where both are there, the crossing: 2 wx by 2 wy.
                if wx > 0.0 && wy > 0.0 {
                    4.0 * wx.min(y_len / 2.0) * wy.min(x_len / 2.0) * dz
                } else {
                    0.0
                }
            })
            .sum();
        pi * big * big * x_len + pi * small * small * y_len - both
    }

    #[test]
    fn tubes_of_different_size_whose_axes_pass_each_other_are_measured() {
        // A run of radius 0.06 along x and a branch of radius 0.025 along y whose axis passes
        // 0.02 m above it, both long enough to cross wholly.
        let a = cyl([-0.5, 0.0, 0.0], [0.5, 0.0, 0.0], 0.06);
        let b = cyl([0.0, -0.5, 0.02], [0.0, 0.5, 0.02], 0.025);
        let u = Body::Union { of: vec![a, b] };
        let m = volume(&u, &[]).expect("measured");
        let want = two_tubes_by_midpoints(0.06, 0.025, 0.02, 1.0, 1.0);
        assert!((m.value - want).abs() < 1e-8 * want, "{} {want}", m.value);
    }

    #[test]
    fn a_branch_wider_than_its_run_is_measured_too() {
        let a = cyl([-0.5, 0.0, 0.0], [0.5, 0.0, 0.0], 0.02);
        let b = cyl([0.0, -0.5, 0.0], [0.0, 0.5, 0.0], 0.05);
        let u = Body::Union { of: vec![a, b] };
        let m = volume(&u, &[]).expect("measured");
        let want = two_tubes_by_midpoints(0.02, 0.05, 0.0, 1.0, 1.0);
        assert!((m.value - want).abs() < 1e-8 * want, "{} {want}", m.value);
    }

    #[test]
    fn the_frame_of_a_turned_tee_gives_the_same_volume() {
        // The same tee with its run along y and its branch along -x (a quarter turn).
        let upright = |s: V, e: V, r: f64| cyl(s, e, r);
        let flat = Body::Union {
            of: vec![
                upright([0.0, 0.0, 0.0], [0.4, 0.0, 0.0], 0.05),
                upright([0.2, 0.0, 0.0], [0.2, 0.3, 0.0], 0.03),
            ],
        };
        let turned = Body::Union {
            of: vec![
                upright([0.0, 0.0, 0.0], [0.0, 0.4, 0.0], 0.05),
                upright([0.0, 0.2, 0.0], [-0.3, 0.2, 0.0], 0.03),
            ],
        };
        let (a, b) = (
            volume(&flat, &[]).unwrap().value,
            volume(&turned, &[]).unwrap().value,
        );
        assert!((a - b).abs() < 1e-12 * a, "{a} {b}");
    }

    #[test]
    fn the_two_bars_of_a_cut_tee_add_up_to_its_volume() {
        // As the engine holds them after `difference(a: [run, branch], b: bore)`: each bar cut by
        // the bore on its own. Their shares add up to the wall of the whole tee.
        let run = cyl([0.0, 0.0, 0.0], [0.4, 0.0, 0.0], 0.05);
        let branch = cyl([0.2, 0.0, 0.0], [0.2, 0.3, 0.0], 0.03);
        let bore = Body::Union {
            of: vec![
                cyl([-0.01, 0.0, 0.0], [0.41, 0.0, 0.0], 0.045),
                cyl([0.2, 0.0, 0.0], [0.2, 0.31, 0.0], 0.025),
            ],
        };
        let cut = |from: &Body| Body::Difference {
            from: Box::new(from.clone()),
            minus: vec![bore.clone()],
        };
        let (a, b) = (cut(&run), cut(&branch));
        let s = shares(&[&a, &b]).expect("tubes");
        let whole = volume(
            &Body::Union {
                of: vec![run.clone(), branch.clone()],
            },
            &[&bore],
        )
        .unwrap()
        .value;
        assert!((s[0] + s[1] - whole).abs() < 1e-12 * whole, "{s:?} {whole}");
        // The plain sum counts the wall they share twice.
        assert!(a.volume() + b.volume() > whole * 1.001);
        assert!(s[1] < b.volume());
    }

    #[test]
    fn a_cut_that_leaves_nothing_is_zero() {
        let a = cyl([0.0, 0.0, 0.0], [0.4, 0.0, 0.0], 0.05);
        let b = cyl([-0.1, 0.0, 0.0], [0.5, 0.0, 0.0], 0.06);
        let m = volume(&a, &[&b]).unwrap();
        assert!(m.value.abs() < 1e-15, "{}", m.value);
    }

    #[test]
    fn tubes_that_are_not_square_to_each_other_are_refused() {
        let a = cyl([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.1);
        let b = cyl([0.5, 0.0, 0.0], [1.0, 1.0, 0.0], 0.1);
        let u = Body::Union { of: vec![a, b] };
        assert!(volume(&u, &[]).is_none());
    }

    #[test]
    fn two_runs_that_do_not_share_an_axis_are_refused() {
        let a = cyl([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.1);
        let b = cyl([0.0, 0.5, 0.0], [1.0, 0.5, 0.0], 0.1);
        let u = Body::Union { of: vec![a, b] };
        assert!(volume(&u, &[]).is_none());
    }
}
