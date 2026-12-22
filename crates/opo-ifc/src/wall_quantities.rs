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
//! Openings and niches are boxes along the path, up and across the wall; where they overlap,
//! the space they take together counts once.
//!
//! A quantity that cannot be measured exactly is `None`, never an approximation (proposal
//! 0021, §4): a wall along an arc that joins another wall or has openings, side areas under a
//! top face, net values with a void across a bend of the path or an arched void that overlaps
//! another, and, for the layers, joins that differ with the height, top and bottom lines,
//! arched voids and layers that wrap.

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

/// Intervals merged where they overlap or touch, in order.
fn merged(mut xs: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    xs.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<[f64; 2]> = Vec::new();
    for x in xs {
        match out.last_mut() {
            Some(l) if x[0] <= l[1] + EPS => l[1] = l[1].max(x[1]),
            _ => out.push(x),
        }
    }
    out
}

/// The parts of `[lo, hi]` that the intervals cover.
fn covered(xs: &[[f64; 2]], lo: f64, hi: f64) -> bool {
    let mut at = lo;
    for x in merged(xs.to_vec()) {
        if x[0] > at + EPS {
            return false;
        }
        at = at.max(x[1]);
    }
    at >= hi - EPS
}

/// Where two interval sets overlap.
fn intersect(a: &[[f64; 2]], b: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for x in a {
        for y in b {
            let (lo, hi) = (x[0].max(y[0]), x[1].min(y[1]));
            if hi > lo + EPS {
                out.push([lo, hi]);
            }
        }
    }
    out
}

/// A void as a box: along the path, up, and across (offsets from the path).
#[derive(Clone, Copy)]
struct Box3 {
    along: [f64; 2],
    z: [f64; 2],
    across: [f64; 2],
}

/// The space the boxes take, as cells that do not overlap: a range along the path, a range up
/// and the offsets the boxes cover there (merged).
struct Cell {
    along: [f64; 2],
    z: [f64; 2],
    across: Vec<[f64; 2]>,
}

fn cells(boxes: &[Box3]) -> Vec<Cell> {
    let mut xs: Vec<f64> = boxes.iter().flat_map(|b| b.along).collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() <= EPS);
    let mut out = Vec::new();
    for w in xs.windows(2) {
        let along = [w[0], w[1]];
        let here: Vec<_> = boxes
            .iter()
            .filter(|b| b.along[0] <= along[0] + EPS && b.along[1] >= along[1] - EPS)
            .collect();
        let mut zs: Vec<f64> = here.iter().flat_map(|b| b.z).collect();
        zs.sort_by(f64::total_cmp);
        zs.dedup_by(|a, b| (*a - *b).abs() <= EPS);
        for v in zs.windows(2) {
            let z = [v[0], v[1]];
            let across: Vec<_> = here
                .iter()
                .filter(|b| b.z[0] <= z[0] + EPS && b.z[1] >= z[1] - EPS)
                .map(|b| b.across)
                .collect();
            if !across.is_empty() {
                out.push(Cell {
                    along,
                    z,
                    across: merged(across),
                });
            }
        }
    }
    out
}

/// The offsets (across the wall) where the cells of one range along the path take the wall's
/// whole height `[lo, hi]`: the offsets every cell from `lo` to `hi` covers.
fn through_offsets(slab: &[&Cell], lo: f64, hi: f64) -> Vec<[f64; 2]> {
    let zs: Vec<_> = slab.iter().map(|c| c.z).collect();
    if !covered(&zs, lo, hi) {
        return Vec::new();
    }
    let mut out = vec![[f64::NEG_INFINITY, f64::INFINITY]];
    for c in slab {
        if c.z[1] > lo + EPS && c.z[0] < hi - EPS {
            out = intersect(&out, &c.across);
        }
    }
    out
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
    let m = s.left - t / 2.0;
    // The net solid is the gross one less one cutter for each of the section's voids.
    let cutters = match &sw.body {
        Body::Difference { minus, .. } => minus.len(),
        _ => 0,
    };
    let voids_known = cutters == s.voids.len();
    // The voids on each leg: boxes, and outlines that are not boxes (arches). A void across a
    // bend is not measured.
    let mut boxes: Vec<Vec<Box3>> = vec![Vec::new(); legs.len()];
    let mut shaped: Vec<Vec<usize>> = vec![Vec::new(); legs.len()];
    let mut placed = true;
    for (k, (range, v)) in s.voids.iter().enumerate() {
        let Some(i) = leg_of(&legs, *range) else {
            placed = false;
            continue;
        };
        if is_box(*range, v) {
            let across = v.across.unwrap_or([s.left - t - 1.0, s.left + 1.0]);
            boxes[i].push(Box3 {
                along: *range,
                z: v.z,
                across: [across[0].min(across[1]), across[0].max(across[1])],
            });
        } else {
            shaped[i].push(k);
        }
    }
    let cells: Vec<Vec<Cell>> = boxes.iter().map(|b| cells(b)).collect();
    // A shaped void that overlaps another void is not measured.
    let shaped_apart = s.voids.iter().enumerate().all(|(k, (r, v))| {
        is_box(*r, v)
            || s.voids
                .iter()
                .enumerate()
                .all(|(j, (r2, v2))| j == k || !overlap(*r, *r2) || !overlap(v.z, v2.z))
    });
    let net_ok = voids_known && placed && shaped_apart;
    let mut q = WallQuantities::default();

    // Footprint: the plan; with height ranges whose plans differ, their union (not measured).
    let one_plan = pieces.len() == 1;
    if one_plan {
        q.gross_footprint = Some(area(&pieces[0].1));
    }
    // Less the plan where voids take the whole height.
    q.net_footprint = (|| {
        let gross = q.gross_footprint?;
        if s.voids.is_empty() {
            return Some(gross);
        }
        if !net_ok || s.face.is_some() {
            return None;
        }
        // A shaped void could reach the whole height only where its box does.
        for k in shaped.iter().flatten() {
            let (r, v) = &s.voids[*k];
            let [bottom, top] = heights.range(r[0], r[1]);
            if v.across.is_none() && v.z[0] <= bottom[1] + EPS && v.z[1] >= top[0] - EPS {
                return None;
            }
        }
        let mut net = gross;
        for (i, leg_cells) in cells.iter().enumerate() {
            let mut slabs: Vec<[f64; 2]> = leg_cells.iter().map(|c| c.along).collect();
            slabs.dedup_by(|a, b| (a[0] - b[0]).abs() <= EPS && (a[1] - b[1]).abs() <= EPS);
            for along in slabs {
                let slab: Vec<&Cell> = leg_cells
                    .iter()
                    .filter(|c| (c.along[0] - along[0]).abs() <= EPS)
                    .collect();
                let [bottom, top] = heights.range(along[0], along[1]);
                // Sure: the whole height wherever the wall is highest and lowest; possible:
                // where it is lowest and highest. They must agree.
                let sure = through_offsets(&slab, bottom[0], top[1]);
                let possible = through_offsets(&slab, bottom[1], top[0]);
                let width = |x: &[[f64; 2]]| x.iter().map(|y| y[1] - y[0]).sum::<f64>();
                if (width(&sure) - width(&possible)).abs() > EPS {
                    return None;
                }
                if sure.is_empty() {
                    continue;
                }
                if !one_plan {
                    return None;
                }
                for o in sure {
                    net -= area_in(&pieces[0].1, &void_plan(&legs[i], along, o));
                }
            }
        }
        Some(net)
    })();

    // Side areas: the middle surface inside the plan, under the top and over the bottom, less
    // the voids that reach it.
    if s.face.is_none() {
        let far = 1e2 + legs.iter().map(|l| l.length).sum::<f64>();
        let reaches = |across: &[[f64; 2]]| across.iter().any(|c| c[0] < m - EPS && c[1] > m + EPS);
        let mut gross = 0.0;
        let mut net = net_ok.then_some(0.0);
        for (i, (a, b)) in middle(&legs, m, far).into_iter().enumerate() {
            let leg = &legs[i];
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
                        for c in cells[i].iter().filter(|c| reaches(&c.across)) {
                            left -= signed_area(&clip_convex(&region, &rect(c.along, c.z)));
                        }
                        for k in &shaped[i] {
                            let (_, v) = &s.voids[*k];
                            let reaches_m = match v.across {
                                None => true,
                                Some(c) => reaches(&[[c[0].min(c[1]), c[0].max(c[1])]]),
                            };
                            if !reaches_m {
                                continue;
                            }
                            if lined {
                                return None;
                            }
                            // The region is a rectangle here: clip the outline by it.
                            for o in &v.outline {
                                let mut o = o.clone();
                                if signed_area(&o) < 0.0 {
                                    o.reverse();
                                }
                                left -= signed_area(&clip_convex(&o, &region));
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
        if lined || s.face.is_some() || !one_plan || !net_ok {
            return None;
        }
        if s.layers.iter().any(|(l, _)| l.wrap.at_ends())
            || (!s.voids.is_empty() && s.layers.iter().any(|(l, _)| l.wrap.at_openings()))
            || shaped.iter().any(|k| !k.is_empty())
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
        let mut out: Vec<[f64; 2]> = plans
            .iter()
            .map(|p| {
                let v = area(p) * (hi - lo);
                [v, v]
            })
            .collect();
        for (i, leg_cells) in cells.iter().enumerate() {
            for c in leg_cells {
                let dz = c.z[1].min(hi) - c.z[0].max(lo);
                if dz <= 0.0 {
                    continue;
                }
                for o in &c.across {
                    let cut = void_plan(&legs[i], c.along, *o);
                    for (k, p) in plans.iter().enumerate() {
                        out[k][1] -= area_in(p, &cut) * dz;
                    }
                }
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
