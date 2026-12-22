//! A wall's footprint and side areas and its layers' volumes, measured on its solid as
//! proposal 0021 defines them.
//!
//! - The footprint is the solid seen from above: the gross one is the wall's plan after its
//!   joins, the net one takes away the plan of each opening that runs through the whole
//!   thickness and the whole height.
//! - The side areas are the solid cut by its middle surface, the surface halfway through its
//!   thickness, which follows the wall's kinks: the gross one is the part of that surface
//!   inside the wall's plan, under its top (line) and over its bottom (line); the net one takes
//!   away the openings and the niches that reach the middle surface.
//! - The layers' volumes are each layer's plan, as the joins leave it, times the height, less
//!   what each opening and niche takes from that layer.
//!
//! A quantity that cannot be measured exactly is `None`, never an approximation (proposal
//! 0021, §4): a wall along an arc that joins another wall or has openings, a wall under a top
//! face, openings that cross a bend of the path or that could add up to the full height, and,
//! for the layers, joins that differ with the height, top and bottom lines, arched openings and
//! layers that wrap.

use opo_engine::{Body, Profile, SceneWall};
use opo_recipe::top_line::TopLine;

/// What [`measure`] found; `None` where it cannot be exact.
#[derive(Debug, Default)]
pub(crate) struct WallQuantities {
    pub gross_footprint: Option<f64>,
    pub net_footprint: Option<f64>,
    pub gross_side: Option<f64>,
    pub net_side: Option<f64>,
    /// Gross and net volume of each layer, front to back.
    pub layers: Option<Vec<[f64; 2]>>,
}

/// Lengths closer than this are the same (m).
const EPS: f64 = 1e-9;

/// Measure a wall of a scene; `gross` is its solid before the openings are cut.
pub(crate) fn measure(sw: &SceneWall, gross: &Body) -> WallQuantities {
    match &sw.section {
        Some(_) => straight(sw, gross).unwrap_or_default(),
        None => arc(sw, gross),
    }
}

/// A wall along an arc: its ends are square to the arc when it joins no other wall, so its
/// side area is its volume over its thickness (the area of an annulus sector is its thickness
/// times its middle arc). Without openings, net is gross.
fn arc(sw: &SceneWall, gross: &Body) -> WallQuantities {
    let t = sw.gross.thickness;
    let mut q = WallQuantities {
        gross_footprint: footprint(gross),
        ..WallQuantities::default()
    };
    if sw.gross.own_ends && t > 0.0 {
        q.gross_side = Some(gross.volume() / t);
    }
    if !matches!(sw.body, Body::Difference { .. }) {
        q.net_footprint = q.gross_footprint;
        q.net_side = q.gross_side;
    }
    q
}

/// The plan area of a solid made of vertical extrusions, exact for lines and arcs.
fn footprint(body: &Body) -> Option<f64> {
    match body {
        Body::Extrusion {
            outer,
            holes,
            direction,
        } if direction[0].abs() < 1e-12 && direction[1].abs() < 1e-12 => {
            let flat = |l: &opo_engine::Loop| l.vector_area()[2].abs();
            Some(flat(outer) - holes.iter().map(flat).sum::<f64>())
        }
        _ => None,
    }
}

/// The wall's path as legs: start point, unit direction and distance of the start along the
/// path.
struct Leg {
    from: [f64; 2],
    dir: [f64; 2],
    start: f64,
    length: f64,
}

impl Leg {
    /// The point at distance `s` along the path (on this leg's line) and offset `o` to the left.
    fn at(&self, s: f64, o: f64) -> [f64; 2] {
        let u = s - self.start;
        [
            self.from[0] + self.dir[0] * u - self.dir[1] * o,
            self.from[1] + self.dir[1] * u + self.dir[0] * o,
        ]
    }

    /// The distance along the path of the foot of `p` on this leg's line.
    fn distance(&self, p: [f64; 2]) -> f64 {
        self.start + (p[0] - self.from[0]) * self.dir[0] + (p[1] - self.from[1]) * self.dir[1]
    }
}

fn legs(path: &[[f64; 2]]) -> Option<Vec<Leg>> {
    let mut out = Vec::new();
    let mut start = 0.0;
    for w in path.windows(2) {
        let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
        let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if l < EPS {
            continue;
        }
        out.push(Leg {
            from: w[0],
            dir: [d[0] / l, d[1] / l],
            start,
            length: l,
        });
        start += l;
    }
    (!out.is_empty()).then_some(out)
}

/// The middle line of each leg at offset `m` from the path, as a segment: from the joint with
/// the previous leg's middle line to the joint with the next one's, run far out at the free
/// ends (the plan decides where it stops).
fn middle(legs: &[Leg], m: f64, far: f64) -> Vec<([f64; 2], [f64; 2])> {
    let n = legs.len();
    let joint = |i: usize| -> [f64; 2] {
        // Where the middle lines of legs i - 1 and i meet.
        let (a, b) = (&legs[i - 1], &legs[i]);
        let pa = a.at(b.start, m);
        let pb = b.at(b.start, m);
        let den = a.dir[0] * b.dir[1] - a.dir[1] * b.dir[0];
        if den.abs() < 1e-12 {
            return pb;
        }
        let w = [pb[0] - pa[0], pb[1] - pa[1]];
        let u = (w[0] * b.dir[1] - w[1] * b.dir[0]) / den;
        [pa[0] + a.dir[0] * u, pa[1] + a.dir[1] * u]
    };
    (0..n)
        .map(|i| {
            let l = &legs[i];
            let from = if i == 0 {
                l.at(l.start - far, m)
            } else {
                joint(i)
            };
            let to = if i + 1 == n {
                l.at(l.start + l.length + far, m)
            } else {
                joint(i + 1)
            };
            (from, to)
        })
        .collect()
}

/// A plan as rings: outer rings counter-clockwise, holes clockwise, none overlapping.
type Rings = Vec<Vec<[f64; 2]>>;

/// The rings of a plan, without boolean operations (they would round the points): an area,
/// or a union of areas that do not overlap, of straight edges. `None` for anything else.
fn rings(p: &Profile) -> Option<Rings> {
    let ring = |l: &opo_engine::Loop, ccw: bool| -> Option<Vec<[f64; 2]>> {
        let mut pts = Vec::new();
        for c in &l.0 {
            if c.degree != 1 || c.points.len() != 2 {
                return None;
            }
            pts.push([c.points[0][0], c.points[0][1]]);
        }
        if (signed_area(&pts) > 0.0) != ccw {
            pts.reverse();
        }
        Some(pts)
    };
    match p {
        Profile::Area { outer, holes } => {
            let mut out = vec![ring(outer, true)?];
            for h in holes {
                out.push(ring(h, false)?);
            }
            Some(out)
        }
        Profile::Union { of } => {
            let mut out = Vec::new();
            for q in of {
                out.extend(rings(q)?);
            }
            Some(out)
        }
        Profile::Difference { .. } => None,
    }
}

fn signed_area(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % n]);
            a[0] * b[1] - a[1] * b[0]
        })
        .sum::<f64>()
        / 2.0
}

/// The signed area of rings (holes count negative).
fn area(rings: &Rings) -> f64 {
    rings.iter().map(|r| signed_area(r)).sum()
}

/// `subject` clipped by the convex polygon `clip` (counter-clockwise), Sutherland–Hodgman:
/// the area of the result is exact for any simple subject.
fn clip_convex(subject: &[[f64; 2]], clip: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out = subject.to_vec();
    let n = clip.len();
    for i in 0..n {
        if out.is_empty() {
            break;
        }
        let (a, b) = (clip[i], clip[(i + 1) % n]);
        let side = |p: [f64; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        let input = std::mem::take(&mut out);
        for j in 0..input.len() {
            let (p, q) = (input[j], input[(j + 1) % input.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if (sp >= 0.0) != (sq >= 0.0) {
                let t = sp / (sp - sq);
                out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        }
    }
    out
}

/// The area of rings inside a convex polygon (counter-clockwise).
fn area_in(rings: &Rings, clip: &[[f64; 2]]) -> f64 {
    rings
        .iter()
        .map(|r| signed_area(&clip_convex(r, clip)))
        .sum()
}

/// Whether `p` lies inside the rings (even–odd).
fn inside(p: [f64; 2], rings: &Rings) -> bool {
    let mut odd = false;
    for r in rings {
        let n = r.len();
        for i in 0..n {
            let (a, b) = (r[i], r[(i + 1) % n]);
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if p[0] < x {
                    odd = !odd;
                }
            }
        }
    }
    odd
}

/// The parts of the segment `a`–`b` inside the rings, as parameters `[t0, t1]` in 0..1.
fn clip(a: [f64; 2], b: [f64; 2], rings: &Rings) -> Vec<[f64; 2]> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let mut ts = vec![0.0, 1.0];
    for r in rings {
        let n = r.len();
        for i in 0..n {
            let (p, q) = (r[i], r[(i + 1) % n]);
            let e = [q[0] - p[0], q[1] - p[1]];
            let den = d[0] * e[1] - d[1] * e[0];
            if den.abs() < 1e-15 {
                continue;
            }
            let f = [p[0] - a[0], p[1] - a[1]];
            let t = (f[0] * e[1] - f[1] * e[0]) / den;
            let u = (f[0] * d[1] - f[1] * d[0]) / den;
            if (-1e-12..=1.0 + 1e-12).contains(&u) && (0.0..=1.0).contains(&t) {
                ts.push(t);
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    let mut out: Vec<[f64; 2]> = Vec::new();
    for w in ts.windows(2) {
        if w[1] - w[0] < 1e-15 {
            continue;
        }
        let t = 0.5 * (w[0] + w[1]);
        if inside([a[0] + d[0] * t, a[1] + d[1] * t], rings) {
            match out.last_mut() {
                Some(l) if (l[1] - w[0]).abs() < 1e-15 => l[1] = w[1],
                _ => out.push([w[0], w[1]]),
            }
        }
    }
    out
}

fn rect(x: [f64; 2], y: [f64; 2]) -> Vec<[f64; 2]> {
    let (x0, x1) = (x[0].min(x[1]), x[0].max(x[1]));
    let (y0, y1) = (y[0].min(y[1]), y[0].max(y[1]));
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// The wall's height range at distance `s`: its bottom (line) and top (line).
struct Heights {
    base: f64,
    top: f64,
    top_line: Option<TopLine>,
    bottom_line: Option<TopLine>,
}

impl Heights {
    fn line(points: &[[f64; 2]]) -> Option<TopLine> {
        (points.len() >= 2).then(|| TopLine {
            points: points.to_vec(),
        })
    }

    /// The wall between `s0` and `s1` in the (distance, height) plane, counter-clockwise.
    fn band(&self, s0: f64, s1: f64) -> Vec<[f64; 2]> {
        let mut pts: Vec<[f64; 2]> = match &self.bottom_line {
            Some(b) => b
                .top_between(s0, s1)
                .into_iter()
                .map(|p| [p[0], self.base + p[1]])
                .collect(),
            None => vec![[s0, self.base], [s1, self.base]],
        };
        match &self.top_line {
            Some(t) => pts.extend(
                t.top_between(s0, s1)
                    .into_iter()
                    .rev()
                    .map(|p| [p[0], self.base + p[1]]),
            ),
            None => pts.extend([[s1, self.top], [s0, self.top]]),
        }
        pts
    }

    /// The lowest and highest the bottom and the top are between `a` and `b`:
    /// `[[bottom min, bottom max], [top min, top max]]`.
    fn range(&self, a: f64, b: f64) -> [[f64; 2]; 2] {
        let bottom = match &self.bottom_line {
            Some(l) => [
                self.base + l.min_between(a, b),
                self.base + l.max_between(a, b),
            ],
            None => [self.base; 2],
        };
        let top = match &self.top_line {
            Some(l) => [
                self.base + l.min_between(a, b),
                self.base + l.max_between(a, b),
            ],
            None => [self.top; 2],
        };
        [bottom, top]
    }
}

/// The leg a void lies on, if it does not cross a bend.
fn leg_of(legs: &[Leg], range: [f64; 2]) -> Option<usize> {
    let n = legs.len();
    (0..n).find(|&i| {
        let first = if i == 0 {
            f64::NEG_INFINITY
        } else {
            legs[i].start
        };
        let last = if i + 1 == n {
            f64::INFINITY
        } else {
            legs[i].start + legs[i].length
        };
        range[0] >= first - EPS && range[1] <= last + EPS
    })
}

/// The void's plan on its leg, across the offsets it takes (all the wall for one that runs
/// through), counter-clockwise.
fn void_plan(leg: &Leg, range: [f64; 2], across: [f64; 2]) -> Vec<[f64; 2]> {
    let mut p = vec![
        leg.at(range[0], across[0]),
        leg.at(range[1], across[0]),
        leg.at(range[1], across[1]),
        leg.at(range[0], across[1]),
    ];
    if signed_area(&p) < 0.0 {
        p.reverse();
    }
    p
}

/// Whether a void is its box `range` × `z` (no outline, or an outline that fills the box).
fn is_box(range: [f64; 2], v: &opo_recipe::wrap::SectionVoid) -> bool {
    match v.outline.as_slice() {
        [] => true,
        [o] => {
            let boxed = (range[1] - range[0]) * (v.z[1] - v.z[0]);
            let within = o.iter().all(|p| {
                p[0] >= range[0] - EPS
                    && p[0] <= range[1] + EPS
                    && p[1] >= v.z[0] - EPS
                    && p[1] <= v.z[1] + EPS
            });
            within && (signed_area(o).abs() - boxed).abs() <= 1e-9 * boxed.max(1.0)
        }
        _ => false,
    }
}

fn overlap(a: [f64; 2], b: [f64; 2]) -> bool {
    a[0] < b[1] - EPS && b[0] < a[1] - EPS
}

/// Whether any two of the ranges overlap.
fn any_overlap(ranges: &[[f64; 2]]) -> bool {
    ranges
        .iter()
        .enumerate()
        .any(|(i, a)| ranges[i + 1..].iter().any(|b| overlap(*a, *b)))
}

/// A wall along straight legs, with its section and its plan before openings.
fn straight(sw: &SceneWall, gross_body: &Body) -> Option<WallQuantities> {
    let s = sw.section.as_ref()?;
    let t = s.thickness;
    if t <= 0.0 {
        return None;
    }
    let legs = legs(&s.path)?;
    let pieces: Vec<([f64; 2], Rings)> = sw
        .gross
        .pieces
        .iter()
        .map(|(z, p)| Some((*z, rings(p)?)))
        .collect::<Option<_>>()?;
    if pieces.is_empty() {
        return None;
    }
    let heights = Heights {
        base: s.heights[0],
        top: s.heights[1],
        top_line: Heights::line(&s.top_line),
        bottom_line: Heights::line(&s.bottom_line),
    };
    let lined = heights.top_line.is_some() || heights.bottom_line.is_some();
    // The net solid is the gross one less one cutter for each of the section's voids.
    let cutters = match &sw.body {
        Body::Difference { minus, .. } => minus.len(),
        _ => 0,
    };
    let voids_known = cutters == s.voids.len();
    let through = |across: Option<[f64; 2]>| across.is_none();
    let mut q = WallQuantities::default();

    // Footprint: the plan; with height ranges whose plans differ, their union (not measured).
    let one_plan = pieces.len() == 1;
    if one_plan {
        q.gross_footprint = Some(area(&pieces[0].1));
    }
    // Less the openings through the whole thickness and height.
    q.net_footprint = (|| {
        let gross = q.gross_footprint?;
        if !voids_known {
            return None;
        }
        let voids: Vec<_> = s.voids.iter().filter(|(_, v)| through(v.across)).collect();
        if voids.is_empty() {
            return Some(gross);
        }
        if s.face.is_some() {
            return None;
        }
        let mut full = Vec::new();
        let mut partial = Vec::new();
        for (range, v) in &voids {
            let [bottom, top] = heights.range(range[0], range[1]);
            if v.z[0] > bottom[1] + EPS || v.z[1] < top[0] - EPS {
                partial.push(*range);
            } else if v.z[0] <= bottom[0] + EPS && v.z[1] >= top[1] - EPS && is_box(*range, v) {
                full.push(*range);
            } else {
                return None;
            }
        }
        // Openings above each other could leave nothing between them; overlapping ones would
        // be taken away twice.
        if any_overlap(&partial) || any_overlap(&full) {
            return None;
        }
        let mut net = gross;
        for range in full {
            let leg = &legs[leg_of(&legs, range)?];
            net -= area_in(
                &pieces[0].1,
                &void_plan(leg, range, [s.left + 1.0, s.left - t - 1.0]),
            );
        }
        Some(net)
    })();

    // Side areas: the middle surface inside the plan, under the top and over the bottom, less
    // the voids that reach it.
    if s.face.is_none() {
        let m = s.left - t / 2.0;
        let far = 1e2 + legs.iter().map(|l| l.length).sum::<f64>();
        let reaches = |across: Option<[f64; 2]>| match across {
            None => true,
            Some(c) => c[0].min(c[1]) < m - EPS && c[0].max(c[1]) > m + EPS,
        };
        let cutting: Vec<_> = s.voids.iter().filter(|(_, v)| reaches(v.across)).collect();
        // Voids that overlap on the middle surface would be taken away twice.
        let apart = cutting.iter().enumerate().all(|(i, (r, v))| {
            cutting[i + 1..]
                .iter()
                .all(|(r2, v2)| !overlap(*r, *r2) || !overlap(v.z, v2.z))
        });
        let mut gross = 0.0;
        let mut net = (voids_known && apart).then_some(0.0);
        for (i, (a, b)) in middle(&legs, m, far).into_iter().enumerate() {
            let leg = &legs[i];
            let on_leg: Option<Vec<_>> = cutting
                .iter()
                .map(|(r, v)| Some((leg_of(&legs, *r)? == i).then_some((*r, v))))
                .collect();
            let on_leg: Option<Vec<_>> = on_leg.map(|v| v.into_iter().flatten().collect());
            for (z, plan) in &pieces {
                for [t0, t1] in clip(a, b, plan) {
                    let p = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                    let (s0, s1) = (leg.distance(p(t0)), leg.distance(p(t1)));
                    let (s0, s1) = (s0.min(s1), s0.max(s1));
                    let region = clip_convex(&heights.band(s0, s1), &rect([s0, s1], *z));
                    let whole = signed_area(&region);
                    gross += whole;
                    net = net.and_then(|n| {
                        let mut left = whole;
                        for (r, v) in on_leg.as_ref()? {
                            if is_box(*r, v) {
                                left -= signed_area(&clip_convex(&region, &rect(*r, v.z)));
                            } else if lined {
                                return None;
                            } else {
                                // The region is a rectangle here: clip the outline by it.
                                for o in &v.outline {
                                    let mut o = o.clone();
                                    if signed_area(&o) < 0.0 {
                                        o.reverse();
                                    }
                                    left -= signed_area(&clip_convex(&o, &region));
                                }
                            }
                        }
                        Some(n + left)
                    });
                }
            }
        }
        q.gross_side = Some(gross);
        q.net_side = net;
    }

    // Each layer's volumes: only for a wall of one plan with a flat top and bottom whose
    // layers do not wrap.
    q.layers = (|| {
        if lined || s.face.is_some() || !one_plan || !voids_known {
            return None;
        }
        if s.layers.iter().any(|(l, _)| l.wrap.at_ends())
            || (!s.voids.is_empty() && s.layers.iter().any(|(l, _)| l.wrap.at_openings()))
        {
            return None;
        }
        let [lo, hi] = pieces[0].0;
        let plans: Vec<Rings> = sw
            .gross
            .layers
            .iter()
            .map(|(p, _)| match p {
                Profile::Union { of } if of.is_empty() => Some(Vec::new()),
                _ => rings(p),
            })
            .collect::<Option<_>>()?;
        if plans.len() != s.layers.len() {
            return None;
        }
        let ranges: Vec<_> = s.voids.iter().map(|(r, _)| *r).collect();
        if any_overlap(&ranges) {
            return None;
        }
        let mut out: Vec<[f64; 2]> = plans
            .iter()
            .map(|p| {
                let v = area(p) * (hi - lo);
                [v, v]
            })
            .collect();
        for (range, v) in &s.voids {
            if !is_box(*range, v) {
                return None;
            }
            let dz = v.z[1].min(hi) - v.z[0].max(lo);
            if dz <= 0.0 {
                continue;
            }
            let leg = &legs[leg_of(&legs, *range)?];
            let across = v.across.unwrap_or([s.left + 1.0, s.left - t - 1.0]);
            let cut = void_plan(leg, *range, across);
            for (k, p) in plans.iter().enumerate() {
                out[k][1] -= area_in(p, &cut) * dz;
            }
        }
        // The layers make up the solids, or the plans are not what the solids are made of.
        let g: f64 = out.iter().map(|v| v[0]).sum();
        let n: f64 = out.iter().map(|v| v[1]).sum();
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
        (close(g, gross_body.volume()) && close(n, sw.body.volume())).then_some(out)
    })();
    Some(q)
}
