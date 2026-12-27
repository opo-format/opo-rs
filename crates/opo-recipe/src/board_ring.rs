//! The volume of a board of curved outline cut by an upright ring: the casing of an arched or
//! round head fitted to a wall along an arc (opo-rs#385, #436).
//!
//! The board is a flat profile in a vertical plane carried along a horizontal direction square
//! to it (a straight extrusion), less extrusions of the same direction that run clean through
//! it (the opening the casing frames). The ring has an upright axis and covers the board's
//! height. The ring takes out of each vertical slice of the board only what lies in it, and
//! that depends on the slice's place across the board, not on its height, so the volume is
//! `∫ w(s) (t − L(s)) ds` over the board's width: `w` the height of the profile at `s` and
//! `L` the thickness of the board that lies in the ring there, which is a closed form. The
//! curves of the profile are taken as chords (as `faceted` does), so the result has the
//! tolerance of 512 chords to a curve.

use crate::exact::{Body, Loop, MeasuredVolume};

/// Chords to a curve of the profile.
const CHORDS: usize = 512;
/// The relative error of the result: that of the chords and of the slicing together.
const TOLERANCE: f64 = 5e-5;
/// Sub-cells of two Gauss points between two vertices of the profile.
const SPLIT: usize = 4;

/// The volume of `body` if it is a board cut by an upright ring as described above.
pub(crate) fn board_in_ring_volume(body: &Body) -> Option<MeasuredVolume> {
    let Body::Difference { from, minus } = body else {
        return None;
    };
    let [ring] = minus.as_slice() else {
        return None;
    };
    let (c, r0, r1, rz0, rz1) = ring.upright_ring_dims()?;
    let (outer, cutters): (&Body, &[Body]) = match &**from {
        Body::Difference { from, minus } => (from, minus),
        other => (other, &[]),
    };
    let Body::Extrusion {
        outer: loop0,
        holes: loops,
        direction,
    } = outer
    else {
        return None;
    };
    let len = (direction[0] * direction[0] + direction[1] * direction[1]).sqrt();
    if direction[2].abs() > 1e-9 || len < 1e-9 {
        return None;
    }
    let dhat = [direction[0] / len, direction[1] / len];
    let e = [-dhat[1], dhat[0]];
    let first = *loop0.0.first()?.points.first()?;
    let origin = [first[0], first[1]];
    // The profile in the plane's (s, z).
    let polygon = |l: &Loop, plane_offset: &mut f64| -> Option<Vec<[f64; 2]>> {
        let pts: Vec<[f64; 3]> = l.faceted(CHORDS).0.iter().map(|c| c.points[0]).collect();
        let mut out = Vec::with_capacity(pts.len());
        let mut offset = None;
        for p in &pts {
            let (dx, dy) = (p[0] - origin[0], p[1] - origin[1]);
            let n = dx * dhat[0] + dy * dhat[1];
            if *offset.get_or_insert(n) - n > 1e-7 || n - offset.unwrap_or(n) > 1e-7 {
                return None;
            }
            out.push([dx * e[0] + dy * e[1], p[2]]);
        }
        *plane_offset = offset?;
        (out.len() >= 3).then_some(out)
    };
    let mut off = 0.0;
    let outline = polygon(loop0, &mut off)?;
    if off.abs() > 1e-7 {
        return None;
    }
    let mut holes: Vec<Vec<[f64; 2]>> = Vec::new();
    for l in loops {
        holes.push(polygon(l, &mut 0.0)?);
    }
    for h in cutters {
        let Body::Extrusion {
            outer,
            holes: none,
            direction: dh,
        } = h
        else {
            return None;
        };
        let along = dh[0] * dhat[0] + dh[1] * dhat[1];
        let across = dh[0] * e[0] + dh[1] * e[1];
        if !none.is_empty() || dh[2].abs() > 1e-9 || across.abs() > 1e-9 * along.abs().max(1.0) {
            return None;
        }
        let mut start = 0.0;
        holes.push(polygon(outer, &mut start)?);
        // It runs through the board: its range along the direction holds the board's.
        let (lo, hi) = (start.min(start + along), start.max(start + along));
        if lo > 1e-9 || hi < len - 1e-9 {
            return None;
        }
    }
    let zs = outline.iter().map(|p| p[1]);
    let (zlo, zhi) = zs.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), z| {
        (a.min(z), b.max(z))
    });
    if rz0 > zlo + 1e-9 || rz1 < zhi - 1e-9 {
        return None;
    }
    // Vertices of the profiles cut the width into cells over which the height is straight.
    let mut cuts: Vec<f64> = outline
        .iter()
        .chain(holes.iter().flatten())
        .map(|p| p[0])
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    let (smin, smax) = outline
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
            (a.min(p[0]), b.max(p[0]))
        });
    cuts.retain(|s| *s >= smin && *s <= smax);
    if cuts.len() < 2 || cuts.len() > 20_000 {
        return None;
    }
    let u = [origin[0] - c[0], origin[1] - c[1]];
    let (u_e, u_d) = (u[0] * e[0] + u[1] * e[1], u[0] * dhat[0] + u[1] * dhat[1]);
    let overlap = |a: f64, b: f64, x: f64, y: f64| (b.min(y) - a.max(x)).max(0.0);
    let kept = |s: f64| -> f64 {
        let mut iv = intervals(&outline, s);
        for h in &holes {
            let cut = intervals(h, s);
            iv = iv
                .iter()
                .flat_map(|&(a, b)| {
                    let mut left = vec![(a, b)];
                    for &(x, y) in &cut {
                        left = left
                            .iter()
                            .flat_map(|&(p, q)| {
                                let mut parts = Vec::new();
                                if x > p {
                                    parts.push((p, x.min(q)));
                                }
                                if y < q {
                                    parts.push((y.max(p), q));
                                }
                                parts
                            })
                            .collect();
                    }
                    left
                })
                .collect();
        }
        let height: f64 = iv.iter().map(|&(a, b)| b - a).sum();
        // The thickness of the board that lies in the ring at this place.
        let m = (u_e + s) * (u_e + s);
        let in_ring = if r1 * r1 <= m {
            0.0
        } else {
            let (rho0, rho1) = ((r0 * r0 - m).max(0.0).sqrt(), (r1 * r1 - m).sqrt());
            let (v0, v1) = (u_d, u_d + len);
            overlap(v0, v1, rho0, rho1) + overlap(v0, v1, -rho1, -rho0)
        };
        height * (len - in_ring)
    };
    let g = 0.5 / 3.0_f64.sqrt();
    let mut volume = 0.0;
    for w in cuts.windows(2) {
        let h = (w[1] - w[0]) / SPLIT as f64;
        for k in 0..SPLIT {
            let mid = w[0] + (k as f64 + 0.5) * h;
            volume += h * 0.5 * (kept(mid - g * h) + kept(mid + g * h));
        }
    }
    Some(MeasuredVolume {
        value: volume,
        tolerance: TOLERANCE,
    })
}

/// The heights at which a vertical line at `s` is inside a polygon, as sorted `(from, to)`.
fn intervals(poly: &[[f64; 2]], s: f64) -> Vec<(f64, f64)> {
    let mut zs: Vec<f64> = Vec::new();
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let (lo, hi) = (a[0].min(b[0]), a[0].max(b[0]));
        if lo <= s && s < hi {
            zs.push(a[1] + (b[1] - a[1]) * (s - a[0]) / (b[0] - a[0]));
        }
    }
    zs.sort_by(f64::total_cmp);
    zs.chunks_exact(2).map(|p| (p[0], p[1])).collect()
}
