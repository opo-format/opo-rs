//! Exact geometry (decision 0022, decision 0029): what recipe operations mean, as NURBS
//! curves and solids built from them, for applications that build shapes with their own
//! geometry engine. No meshes.
//!
//! - A curve is a clamped NURBS curve: a line is degree 1 with two control points; an arc is
//!   rational degree 2 in spans of at most a quarter turn, its parameter the angle turned, as
//!   Rhino and Curva make them.
//! - A region is a [`Profile`]: areas bounded by loops of curves, and unions and differences
//!   of them, in its plane's (u, v) coordinates.
//! - A solid is a [`Body`]: extrusions of a loop (with hole loops) along a vector, and unions
//!   and differences of bodies. This maps one to one onto IFC's extruded area solids and
//!   boolean results, and onto any B-rep modeller.

use geo::{MultiPolygon, Polygon};
use serde::{Deserialize, Serialize};

use crate::geometry::Plane;

/// A clamped NURBS curve in 3D (2D curves have z = 0 in their plane's coordinates).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NurbsCurve {
    /// Degree.
    pub degree: usize,
    /// Knots: `points.len() + degree + 1` of them, the ends repeated `degree + 1` times.
    pub knots: Vec<f64>,
    /// Control points.
    pub points: Vec<[f64; 3]>,
    /// One weight per control point (all 1 for lines).
    pub weights: Vec<f64>,
}

impl NurbsCurve {
    /// A straight line from `a` to `b`, its parameter the distance along it.
    pub fn line(a: [f64; 3], b: [f64; 3]) -> NurbsCurve {
        let len = dist(a, b);
        NurbsCurve {
            degree: 1,
            knots: vec![0.0, 0.0, len, len],
            points: vec![a, b],
            weights: vec![1.0, 1.0],
        }
    }

    /// An arc in the plane z = `z`, centre `c`, radius `r`, from angle `start` turning by
    /// `sweep` (radians, positive counter-clockwise).
    pub fn arc(c: [f64; 2], r: f64, start: f64, sweep: f64, z: f64) -> NurbsCurve {
        let quarter = std::f64::consts::FRAC_PI_2;
        let spans = ((sweep.abs() / quarter) - 1e-9).ceil().max(1.0) as usize;
        let step = sweep / spans as f64;
        let w = (step / 2.0).cos();
        let at = |t: f64, k: f64| [c[0] + k * t.cos(), c[1] + k * t.sin(), z];
        let mut points = vec![at(start, r)];
        let mut weights = vec![1.0];
        let mut knots = vec![0.0; 3];
        for i in 0..spans {
            let a = start + step * i as f64;
            points.push(at(a + step / 2.0, r / w));
            weights.push(w);
            points.push(at(a + step, r));
            weights.push(1.0);
            let t = step.abs() * (i + 1) as f64;
            if i + 1 < spans {
                knots.extend([t, t]);
            } else {
                knots.extend([t, t, t]);
            }
        }
        NurbsCurve {
            degree: 2,
            knots,
            points,
            weights,
        }
    }

    /// The curve with every control point mapped by an affine map (exact for NURBS).
    pub fn mapped(&self, f: &impl Fn([f64; 3]) -> [f64; 3]) -> NurbsCurve {
        NurbsCurve {
            points: self.points.iter().map(|p| f(*p)).collect(),
            ..self.clone()
        }
    }

    /// The same curve run the other way.
    pub fn reversed(&self) -> NurbsCurve {
        let end = *self.knots.last().unwrap_or(&0.0);
        let start = *self.knots.first().unwrap_or(&0.0);
        NurbsCurve {
            degree: self.degree,
            knots: self.knots.iter().rev().map(|k| start + end - k).collect(),
            points: self.points.iter().rev().copied().collect(),
            weights: self.weights.iter().rev().copied().collect(),
        }
    }

    /// The point at parameter `t` (de Boor on homogeneous points).
    pub fn point_at(&self, t: f64) -> [f64; 3] {
        let p = self.degree;
        let n = self.points.len();
        let t = t.clamp(self.knots[p], self.knots[n]);
        let mut k = p;
        while k + 1 < n && self.knots[k + 1] <= t {
            k += 1;
        }
        let mut d: Vec<[f64; 4]> = (0..=p)
            .map(|j| {
                let q = self.points[k - p + j];
                let w = self.weights[k - p + j];
                [q[0] * w, q[1] * w, q[2] * w, w]
            })
            .collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = k - p + j;
                let den = self.knots[i + p - r + 1] - self.knots[i];
                let a = if den.abs() < 1e-15 {
                    0.0
                } else {
                    (t - self.knots[i]) / den
                };
                let prev = d[j - 1];
                for (x, q) in d[j].iter_mut().zip(prev) {
                    *x = (1.0 - a) * q + a * *x;
                }
            }
        }
        let h = d[p];
        [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
    }

    /// First and last point.
    pub fn ends(&self) -> ([f64; 3], [f64; 3]) {
        (
            self.point_at(self.knots[self.degree]),
            self.point_at(self.knots[self.points.len()]),
        )
    }
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Gauss–Legendre nodes and weights on [-1, 1] (10 points; each pair is used at ±node).
const GAUSS: [(f64, f64); 5] = [
    (0.148_874_338_981_631_2, 0.295_524_224_714_752_9),
    (0.433_395_394_129_247_2, 0.269_266_719_309_996_35),
    (0.679_409_568_299_024_4, 0.219_086_362_515_982_04),
    (0.865_063_366_688_984_5, 0.149_451_349_150_580_6),
    (0.973_906_528_517_171_7, 0.066_671_344_308_688_14),
];

/// A closed loop of curves, each starting where the one before ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loop(pub Vec<NurbsCurve>);

impl Loop {
    /// The summed length of the curves (for a closed loop, its perimeter).
    pub fn open_length(&self) -> f64 {
        self.0
            .iter()
            .map(|c| {
                opo_feel::curve::Piece::Spline(opo_feel::curve::Spline {
                    degree: c.degree,
                    knots: c.knots.clone(),
                    hom: c
                        .points
                        .iter()
                        .zip(&c.weights)
                        .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w])
                        .collect(),
                })
                .length()
            })
            .sum()
    }

    /// The loop through polygon corners (a closing corner equal to the first is ignored).
    pub fn polygon(points: &[[f64; 3]]) -> Loop {
        let mut pts = points.to_vec();
        if pts.len() > 1 && dist(pts[0], pts[pts.len() - 1]) < 1e-12 {
            pts.pop();
        }
        let n = pts.len();
        Loop(
            (0..n)
                .map(|i| NurbsCurve::line(pts[i], pts[(i + 1) % n]))
                .filter(|c| c.knots[3] > 1e-12)
                .collect(),
        )
    }

    /// A full circle in the plane z = `z`, counter-clockwise from angle 0 (four quarter spans
    /// as one curve, nine control points).
    pub fn circle(c: [f64; 2], r: f64, z: f64) -> Loop {
        Loop(vec![NurbsCurve::arc(c, r, 0.0, std::f64::consts::TAU, z)])
    }

    /// The vector area of the loop, `½ ∮ p × dp`: for a flat loop its length is the area and
    /// it points along the normal the loop turns counter-clockwise about. Exact for lines and
    /// arcs, and integrated (10-point Gauss–Legendre on every knot span) for splines.
    pub fn vector_area(&self) -> [f64; 3] {
        let mut total = [0.0; 3];
        for c in &self.0 {
            let s = opo_feel::curve::Spline {
                degree: c.degree,
                knots: c.knots.clone(),
                hom: c
                    .points
                    .iter()
                    .zip(&c.weights)
                    .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w])
                    .collect(),
            };
            let t = s.half_cross_integral();
            for k in 0..3 {
                total[k] += t[k];
            }
        }
        total
    }

    /// `∬ r dA` over the area inside the loop, `r` the distance from the axis through `center`
    /// along `axis` (the loop lies in a plane through the axis; the result is the area times
    /// the distance of its centroid from the axis). Green's theorem, `∮ ½ r² dh`, integrated
    /// with 10-point Gauss–Legendre on every knot span of every curve: exact for lines and
    /// to rounding for arcs. Always positive.
    pub fn revolved_moment(&self, center: [f64; 3], axis: [f64; 3]) -> f64 {
        let n = self.vector_area();
        // In-plane unit vector square to the axis: the radial direction.
        let er = {
            let c = [
                n[1] * axis[2] - n[2] * axis[1],
                n[2] * axis[0] - n[0] * axis[2],
                n[0] * axis[1] - n[1] * axis[0],
            ];
            let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            [c[0] / l, c[1] / l, c[2] / l]
        };
        let dotp = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let mut total = 0.0;
        for c in &self.0 {
            let s = opo_feel::curve::Spline {
                degree: c.degree,
                knots: c.knots.clone(),
                hom: c
                    .points
                    .iter()
                    .zip(&c.weights)
                    .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w])
                    .collect(),
            };
            for (lo, hi) in s.spans() {
                let (m, h) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
                for (x, w) in GAUSS {
                    for sign in [-1.0, 1.0] {
                        let t = m + sign * x * h;
                        let p = s.point(t);
                        let r = dotp([p[0] - center[0], p[1] - center[1], p[2] - center[2]], er);
                        total += w * h * 0.5 * r * r * dotp(s.derivative(t), axis);
                    }
                }
            }
        }
        total.abs()
    }

    /// The smallest and largest distance of the loop's control points along `axis` from
    /// `center` (the curve lies within their hull).
    pub fn extent_along(&self, center: [f64; 3], axis: [f64; 3]) -> (f64, f64) {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for p in self.0.iter().flat_map(|c| &c.points) {
            let h = (p[0] - center[0]) * axis[0]
                + (p[1] - center[1]) * axis[1]
                + (p[2] - center[2]) * axis[2];
            lo = lo.min(h);
            hi = hi.max(h);
        }
        (lo, hi)
    }

    /// The loop with every control point mapped.
    pub fn mapped(&self, f: &impl Fn([f64; 3]) -> [f64; 3]) -> Loop {
        Loop(self.0.iter().map(|c| c.mapped(f)).collect())
    }

    /// The loop run the other way.
    pub fn reversed(&self) -> Loop {
        Loop(self.0.iter().rev().map(NurbsCurve::reversed).collect())
    }

    /// The loop as a polygon: lines keep their corners, every other curve is cut into
    /// `per_curve` chords (its end points are corners). For measuring and display only; the
    /// exact loop stays the loop.
    pub fn faceted(&self, per_curve: usize) -> Loop {
        let mut pts: Vec<[f64; 3]> = Vec::new();
        for c in &self.0 {
            if c.degree == 1 && c.points.len() == 2 {
                pts.push(c.points[0]);
                continue;
            }
            let (t0, t1) = (c.knots[c.degree], c.knots[c.points.len()]);
            for k in 0..per_curve.max(2) {
                pts.push(c.point_at(t0 + (t1 - t0) * k as f64 / per_curve.max(2) as f64));
            }
        }
        Loop::polygon(&pts)
    }
}

/// A region in its plane's (u, v) coordinates (z = 0).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Profile {
    /// The area inside `outer` (counter-clockwise) and outside every hole (clockwise).
    Area {
        /// Outer boundary.
        outer: Loop,
        /// Holes.
        holes: Vec<Loop>,
    },
    /// The union of profiles.
    Union {
        /// The profiles.
        of: Vec<Profile>,
    },
    /// `from` minus every profile in `minus`.
    Difference {
        /// The profile cut from.
        from: Box<Profile>,
        /// The profiles cut away.
        minus: Vec<Profile>,
    },
}

impl Profile {
    /// The exact profile of polygons (whose edges are straight, so exact as they are).
    pub fn polygons(shape: &MultiPolygon<f64>) -> Profile {
        // Points closer than a micrometre to the one before are dropped: polygon operations leave
        // such specks, and edges of a few nanometres make some kernels fail to mesh the solid.
        let ring = |ls: &geo::LineString<f64>| -> Vec<[f64; 3]> {
            let mut pts: Vec<[f64; 3]> = Vec::new();
            for c in ls.coords() {
                let q = [c.x, c.y, 0.0];
                if pts
                    .last()
                    .is_none_or(|l| (l[0] - q[0]).hypot(l[1] - q[1]) > 1e-6)
                {
                    pts.push(q);
                }
            }
            // The ring's last point is its first: keep it closed.
            if pts.len() > 1 {
                let first = pts[0];
                let n = pts.len();
                if (pts[n - 1][0] - first[0]).hypot(pts[n - 1][1] - first[1]) <= 1e-6 {
                    pts[n - 1] = first;
                } else {
                    pts.push(first);
                }
            }
            pts
        };
        let area = |p: &Polygon<f64>| {
            use geo::orient::{Direction, Orient};
            let p = p.orient(Direction::Default);
            Profile::Area {
                outer: Loop::polygon(&ring(p.exterior())),
                holes: p
                    .interiors()
                    .iter()
                    .map(|r| Loop::polygon(&ring(r)))
                    .collect(),
            }
        };
        match shape.0.as_slice() {
            [one] => area(one),
            many => Profile::Union {
                of: many.iter().map(area).collect(),
            },
        }
    }

    /// As [`Profile::polygons`], but where three or more edges in a row lie on one circle about
    /// one of the `centres`, they are one arc of it again, not many short lines. Polygon work on
    /// arcs (tessellated finely) leaves thousands of lines, which is slow to build and makes
    /// some kernels fail or hang; the arc is what the wall is.
    pub fn polygons_on_arcs(shape: &MultiPolygon<f64>, centres: &[[f64; 2]]) -> Profile {
        use std::f64::consts::{PI, TAU};
        // The mesh of an arc is off it by up to its sag (10 µm), more at the points where
        // polygon work cut it.
        const ON: f64 = 2.5e-5;
        let wrap = |x: f64| (x + PI).rem_euclid(TAU) - PI;
        let loop_of = |ls: &geo::LineString<f64>| -> Loop {
            let mut pts: Vec<[f64; 2]> = Vec::new();
            for c in ls.coords() {
                let q = [c.x, c.y];
                if pts
                    .last()
                    .is_none_or(|l| (l[0] - q[0]).hypot(l[1] - q[1]) > 1e-6)
                {
                    pts.push(q);
                }
            }
            if pts.len() > 1
                && (pts[0][0] - pts[pts.len() - 1][0]).hypot(pts[0][1] - pts[pts.len() - 1][1])
                    <= 1e-6
            {
                pts.pop();
            }
            let n = pts.len();
            let line =
                |a: [f64; 2], b: [f64; 2]| NurbsCurve::line([a[0], a[1], 0.0], [b[0], b[1], 0.0]);
            if n < 3 {
                return Loop(Vec::new());
            }
            let rad = |q: [f64; 2], k: usize| (q[0] - centres[k][0]).hypot(q[1] - centres[k][1]);
            // The centre that edge i (from point i to the next) is on a circle about, if any.
            let label: Vec<Option<usize>> = (0..n)
                .map(|i| {
                    (0..centres.len()).find(|&k| {
                        (rad(pts[i], k) - rad(pts[(i + 1) % n], k)).abs() < ON
                            && rad(pts[i], k) > 1e-3
                    })
                })
                .collect();
            // Edges i and j are on one circle if they share the centre and the radius.
            let same = |i: usize, j: usize| match (label[i], label[j]) {
                (Some(k), Some(l)) => k == l && (rad(pts[i], k) - rad(pts[j], k)).abs() < ON,
                (None, None) => true,
                _ => false,
            };
            let turn = |k: usize, from: [f64; 2], to: [f64; 2]| {
                let c = centres[k];
                wrap((to[1] - c[1]).atan2(to[0] - c[0]) - (from[1] - c[1]).atan2(from[0] - c[0]))
            };
            // Start where the circle changes, so that no run is split by the ring's start.
            let Some(start) = (0..n).find(|&i| !same(i, (i + n - 1) % n)) else {
                if let Some(k) = label[0] {
                    let c = centres[k];
                    let sweep: f64 = (0..n).map(|i| turn(k, pts[i], pts[(i + 1) % n])).sum();
                    // A ring on one circle that does not go all the way round is a sliver.
                    if sweep.abs() < TAU - 1e-3 {
                        return Loop((0..n).map(|i| line(pts[i], pts[(i + 1) % n])).collect());
                    }
                    let a0 = (pts[0][1] - c[1]).atan2(pts[0][0] - c[0]);
                    let full = if sweep >= 0.0 { TAU } else { -TAU };
                    return Loop(vec![NurbsCurve::arc(c, rad(pts[0], k), a0, full, 0.0)]);
                }
                return Loop((0..n).map(|i| line(pts[i], pts[(i + 1) % n])).collect());
            };
            let mut runs: Vec<(usize, usize)> = Vec::new();
            let mut i = 0;
            while i < n {
                let a = (start + i) % n;
                let mut len = 1;
                while i + len < n && same(a, (start + i + len) % n) {
                    len += 1;
                }
                runs.push((a, len));
                i += len;
            }
            // The points of an arc are put on one circle (the widest of them), ends included,
            // so that the arc and the lines next to it meet exactly.
            let mut radii = vec![0.0; runs.len()];
            for (ri, &(a, len)) in runs.iter().enumerate() {
                if let (Some(k), true) = (label[a], len >= 3) {
                    let c = centres[k];
                    let r = (0..=len)
                        .map(|j| rad(pts[(a + j) % n], k))
                        .fold(0.0, f64::max);
                    for j in 0..=len {
                        let q = &mut pts[(a + j) % n];
                        let d = rad(*q, k);
                        *q = [c[0] + (q[0] - c[0]) * r / d, c[1] + (q[1] - c[1]) * r / d];
                    }
                    radii[ri] = r;
                }
            }
            let mut curves = Vec::new();
            for (ri, &(a, len)) in runs.iter().enumerate() {
                match label[a] {
                    Some(k) if len >= 3 => {
                        let c = centres[k];
                        let sweep: f64 = (0..len)
                            .map(|j| turn(k, pts[(a + j) % n], pts[(a + j + 1) % n]))
                            .sum();
                        let a0 = (pts[a][1] - c[1]).atan2(pts[a][0] - c[0]);
                        curves.push(NurbsCurve::arc(c, radii[ri], a0, sweep, 0.0));
                    }
                    _ => {
                        for j in 0..len {
                            curves.push(line(pts[(a + j) % n], pts[(a + j + 1) % n]));
                        }
                    }
                }
            }
            Loop(curves)
        };
        let area = |p: &Polygon<f64>| {
            use geo::orient::{Direction, Orient};
            let p = p.orient(Direction::Default);
            Profile::Area {
                outer: loop_of(p.exterior()),
                // Holes of a square millimetre or less are specks that polygon work leaves
                // (some twenty on a joined round wall): not drawn, not built.
                holes: p
                    .interiors()
                    .iter()
                    .filter(|h| {
                        use geo::Area;
                        Polygon::new((*h).clone(), Vec::new()).unsigned_area() > 1e-6
                    })
                    .map(&loop_of)
                    .collect(),
            }
        };
        match shape.0.as_slice() {
            [one] => area(one),
            many => Profile::Union {
                of: many.iter().map(area).collect(),
            },
        }
    }

    /// The profile as polygons, if all its edges are straight lines; `None` if a curve is not.
    pub fn to_polygons(&self) -> Option<MultiPolygon<f64>> {
        use geo::BooleanOps;
        let ring = |l: &Loop| -> Option<geo::LineString<f64>> {
            let mut pts: Vec<(f64, f64)> = Vec::new();
            for c in &l.0 {
                if c.degree != 1 || c.points.len() != 2 {
                    return None;
                }
                pts.push((c.points[0][0], c.points[0][1]));
            }
            pts.push(*pts.first()?);
            Some(geo::LineString::from(pts))
        };
        match self {
            Profile::Area { outer, holes } => {
                let h = holes.iter().map(ring).collect::<Option<Vec<_>>>()?;
                Some(MultiPolygon(vec![Polygon::new(ring(outer)?, h)]))
            }
            Profile::Union { of } => {
                let mut all = MultiPolygon::<f64>(Vec::new());
                for p in of {
                    all = all.union(&p.to_polygons()?);
                }
                Some(all)
            }
            Profile::Difference { from, minus } => {
                let mut all = from.to_polygons()?;
                for p in minus {
                    all = all.difference(&p.to_polygons()?);
                }
                Some(all)
            }
        }
    }

    /// The profile with every curve cut into `per_curve` chords (see [`Loop::faceted`]), for
    /// measuring and display only.
    pub fn faceted(&self, per_curve: usize) -> Profile {
        match self {
            Profile::Area { outer, holes } => Profile::Area {
                outer: outer.faceted(per_curve),
                holes: holes.iter().map(|h| h.faceted(per_curve)).collect(),
            },
            Profile::Union { of } => Profile::Union {
                of: of.iter().map(|p| p.faceted(per_curve)).collect(),
            },
            Profile::Difference { from, minus } => Profile::Difference {
                from: Box::new(from.faceted(per_curve)),
                minus: minus.iter().map(|p| p.faceted(per_curve)).collect(),
            },
        }
    }

    /// The area of `of` that lies outside every profile of `covered`, in the plane (m²).
    /// Curves are measured as 64 chords each, so the figure is good to about 1e-4 of an arc's
    /// area; for checks and warnings, not for quantities.
    pub fn uncovered_area(of: &[Profile], covered: &[Profile]) -> f64 {
        use geo::{Area, BooleanOps};
        let all = |ps: &[Profile]| {
            let mut m = MultiPolygon::<f64>(Vec::new());
            for p in ps {
                if let Some(q) = p.faceted(64).to_polygons() {
                    m = m.union(&q);
                }
            }
            m
        };
        all(of).difference(&all(covered)).unsigned_area()
    }

    /// The area of the profile in its plane: the outer loop less the holes; a union adds its
    /// profiles (which must not overlap) and a difference takes away profiles that lie inside.
    pub fn area(&self) -> f64 {
        match self {
            Profile::Area { outer, holes } => {
                let a = |l: &Loop| {
                    let v = l.vector_area();
                    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
                };
                a(outer) - holes.iter().map(a).sum::<f64>()
            }
            Profile::Union { of } => of.iter().map(Profile::area).sum(),
            Profile::Difference { from, minus } => {
                from.area() - minus.iter().map(Profile::area).sum::<f64>()
            }
        }
    }

    /// The profile with every control point mapped by an affine map of the plane; a map that
    /// mirrors reverses the loops so outer boundaries stay counter-clockwise.
    pub fn mapped(&self, f: &impl Fn([f64; 3]) -> [f64; 3]) -> Profile {
        let o = f([0.0, 0.0, 0.0]);
        let (x, y) = (f([1.0, 0.0, 0.0]), f([0.0, 1.0, 0.0]));
        let mirrored = (x[0] - o[0]) * (y[1] - o[1]) - (x[1] - o[1]) * (y[0] - o[0]) < 0.0;
        let lp = |l: &Loop| {
            let m = l.mapped(f);
            if mirrored { m.reversed() } else { m }
        };
        match self {
            Profile::Area { outer, holes } => Profile::Area {
                outer: lp(outer),
                holes: holes.iter().map(lp).collect(),
            },
            Profile::Union { of } => Profile::Union {
                of: of.iter().map(|p| p.mapped(f)).collect(),
            },
            Profile::Difference { from, minus } => Profile::Difference {
                from: Box::new(from.mapped(f)),
                minus: minus.iter().map(|p| p.mapped(f)).collect(),
            },
        }
    }

    /// The solid made by placing this profile in `plane` at distance `lo` along its normal
    /// and pulling it to `hi`.
    pub fn extruded(&self, plane: Plane, lo: f64, hi: f64) -> Option<Body> {
        let place = |p: [f64; 3]| plane.to_3d(p[0], p[1], lo).ok();
        // Check the plane can place points (a profile-plane region cannot).
        place([0.0, 0.0, 0.0])?;
        let f = |p: [f64; 3]| place(p).unwrap_or([0.0; 3]);
        let o = f([0.0, 0.0, 0.0]);
        let n = plane.to_3d(0.0, 0.0, hi).ok()?;
        Some(self.pulled(&f, [n[0] - o[0], n[1] - o[1], n[2] - o[2]]))
    }

    /// The solid made by placing this profile with `place` (its u and v axes and `direction`
    /// right-handed) and pulling it along `direction`.
    pub fn pulled(&self, place: &impl Fn([f64; 3]) -> [f64; 3], direction: [f64; 3]) -> Body {
        match self {
            Profile::Area { outer, holes } => Body::Extrusion {
                outer: outer.mapped(place),
                holes: holes.iter().map(|h| h.mapped(place)).collect(),
                direction,
            },
            Profile::Union { of } => Body::Union {
                of: of.iter().map(|p| p.pulled(place, direction)).collect(),
            },
            Profile::Difference { from, minus } => Body::Difference {
                from: Box::new(from.pulled(place, direction)),
                minus: minus.iter().map(|p| p.pulled(place, direction)).collect(),
            },
        }
    }
}

impl Profile {
    /// The solid made by placing this profile with `place` and turning it about the axis
    /// through `center` along `axis` (unit) by `angle` degrees, rising `rise` metres along the
    /// axis over the whole turn (proposal 0015). `None` when the profile is not in a plane
    /// through the axis, or lies on both sides of it, or is a difference of profiles.
    pub fn revolved(
        &self,
        place: &impl Fn([f64; 3]) -> [f64; 3],
        center: [f64; 3],
        axis: [f64; 3],
        angle: f64,
        rise: f64,
    ) -> Option<Body> {
        match self {
            Profile::Area { outer, holes } => {
                let (outer, holes) = (outer.mapped(place), holes.iter().map(|h| h.mapped(place)));
                let n = outer.vector_area();
                let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                // The plane contains the axis: its normal is square to the axis, and the
                // centre lies in it.
                let o = *outer.0.first()?.points.first()?;
                let along = (n[0] * axis[0] + n[1] * axis[1] + n[2] * axis[2]) / nl;
                let off = (n[0] * (o[0] - center[0])
                    + n[1] * (o[1] - center[1])
                    + n[2] * (o[2] - center[2]))
                    / nl;
                if nl < 1e-12 || along.abs() > 1e-9 || off.abs() > 1e-9 {
                    return None;
                }
                // One side of the axis only.
                let er = [
                    n[1] * axis[2] - n[2] * axis[1],
                    n[2] * axis[0] - n[0] * axis[2],
                    n[0] * axis[1] - n[1] * axis[0],
                ];
                let el = (er[0] * er[0] + er[1] * er[1] + er[2] * er[2]).sqrt();
                let er = [er[0] / el, er[1] / el, er[2] / el];
                let (lo, hi) = outer.extent_along(center, er);
                if lo * hi < -1e-12 {
                    return None;
                }
                Some(Body::Revolution {
                    outer,
                    holes: holes.collect(),
                    center,
                    axis,
                    angle,
                    rise,
                })
            }
            Profile::Union { of } => Some(Body::Union {
                of: of
                    .iter()
                    .map(|p| p.revolved(place, center, axis, angle, rise))
                    .collect::<Option<_>>()?,
            }),
            Profile::Difference { .. } => None,
        }
    }
}

/// A flat face of a polyhedron (proposal 0060): an outer loop, counter-clockwise seen from
/// outside the solid, and zero or more inner loops (holes), clockwise seen from outside, all in
/// the plane of the face and inside the outer loop. Loops have no closing point; metres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PolyFace {
    /// The outer loop, at least three points.
    pub outer: Vec<[f64; 3]>,
    /// The inner loops (holes), each at least three points. They may touch each other, or the
    /// outer loop, at a point.
    pub inner: Vec<Vec<[f64; 3]>>,
}

impl PolyFace {
    /// A face with no hole.
    pub fn new(outer: Vec<[f64; 3]>) -> PolyFace {
        PolyFace {
            outer,
            inner: Vec::new(),
        }
    }

    /// The same face with a hole.
    #[must_use]
    pub fn with_inner(mut self, inner: Vec<[f64; 3]>) -> PolyFace {
        self.inner.push(inner);
        self
    }

    /// Every loop of the face, the outer one first.
    pub fn loops(&self) -> impl Iterator<Item = &Vec<[f64; 3]>> {
        std::iter::once(&self.outer).chain(self.inner.iter())
    }

    /// The area vector of the face (its outward normal times its area): the outer loop's
    /// minus the holes' (they run the other way round, so they add negatively).
    pub fn area_vector(&self) -> [f64; 3] {
        let mut a = area_vector(&self.outer);
        for h in &self.inner {
            let b = area_vector(h);
            for k in 0..3 {
                a[k] += b[k];
            }
        }
        a
    }
}

/// A solid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Body {
    /// The flat area inside `outer` and outside the holes, pulled along `direction` (its
    /// length is the distance).
    Extrusion {
        /// Outer boundary (flat).
        outer: Loop,
        /// Holes, in the same plane.
        holes: Vec<Loop>,
        /// The extrusion vector.
        direction: [f64; 3],
    },
    /// A flat area (as for an extrusion) turned about an axis, and moved along it in
    /// proportion to the turn (proposal 0015): a revolution, or with `rise` a screw motion.
    /// The loops lie in a plane through the axis.
    Revolution {
        /// Outer boundary (flat).
        outer: Loop,
        /// Holes, in the same plane.
        holes: Vec<Loop>,
        /// A point on the axis.
        center: [f64; 3],
        /// The direction of the axis (a unit vector); the turn is counter-clockwise about it.
        axis: [f64; 3],
        /// The angle turned, in degrees (negative: clockwise).
        angle: f64,
        /// The distance moved along `axis` over the whole angle, in metres.
        rise: f64,
    },
    /// A loft body (proposal 0027): closed sections of the same number of points, point *i* of
    /// each joined to point *i* of the next by a ruled (bilinear) surface, the first and last
    /// sections capped. The sections run counter-clockwise seen along the loft, so that the
    /// faces built by [`loft_faces`] look outwards.
    Loft {
        /// The sections (at least two, each of at least three points, the same number in each).
        sections: Vec<Vec<[f64; 3]>>,
    },
    /// A flat surface with no thickness (proposal 0033): the area inside `outer` and outside the
    /// holes. The loops lie in one plane; `outer` turns counter-clockwise about the face's
    /// normal (right-hand rule), the holes clockwise. It has no volume.
    Face {
        /// Outer boundary (flat).
        outer: Loop,
        /// Holes, in the same plane.
        holes: Vec<Loop>,
    },
    /// A closed solid of flat faces (proposal 0060), as the engine hands it over when the
    /// evaluation option `flat_solids` is `closed`: only the engine makes one, an author cannot
    /// type faces. Every face has an outer loop and may have inner loops (holes).
    FlatSolid {
        /// The faces, in metres.
        faces: Vec<PolyFace>,
    },
    /// A closed solid of flat faces (proposal 0060): each face is a loop of points, counter-clockwise
    /// seen from outside. Build it with [`polyhedron_check`], which refuses what is not closed,
    /// flat or outward. Deprecated: the step `polyhedron(faces)` that makes it is deprecated
    /// (use the evaluation option `flat_solids: closed`, which gives [`Body::FlatSolid`]); it stays
    /// as released in 0.6.0 and may be removed in a later release.
    Polyhedron {
        /// The faces: loops of at least three points, in metres.
        faces: Vec<Vec<[f64; 3]>>,
    },
    /// A spiral step (proposal 0063): the sector of a ring about a vertical axis, with a flat top
    /// and an underside that rises evenly with the angle (a helicoid). Build it with
    /// [`spiral_step_check`].
    SpiralStep {
        /// The axis of the ring: `[x, y]`.
        center: [f64; 2],
        /// The inner radius, in metres.
        inner: f64,
        /// The outer radius, in metres.
        outer: f64,
        /// The direction of the first radial edge, degrees counter-clockwise from +x.
        start: f64,
        /// The sweep from the first radial edge to the second, in degrees (negative: clockwise).
        angle: f64,
        /// The height of the flat top.
        top: f64,
        /// The height of the underside at the first and at the second radial edge.
        bottom: [f64; 2],
    },
    /// The union of bodies.
    Union {
        /// The bodies.
        of: Vec<Body>,
    },
    /// `from` minus every body in `minus`.
    Difference {
        /// The body cut from.
        from: Box<Body>,
        /// The bodies cut away.
        minus: Vec<Body>,
    },
}

impl Body {
    /// The volume of the solid, exactly: an extrusion is the area of its loops times the
    /// distance along their normal. A union adds its bodies (they must not overlap); a
    /// difference takes away bodies that lie inside the one cut from.
    pub fn volume(&self) -> f64 {
        match self {
            Body::Extrusion {
                outer,
                holes,
                direction,
            } => {
                let along = |l: &Loop| {
                    let a = l.vector_area();
                    (a[0] * direction[0] + a[1] * direction[1] + a[2] * direction[2]).abs()
                };
                along(outer) - holes.iter().map(along).sum::<f64>()
            }
            Body::Revolution {
                outer,
                holes,
                center,
                axis,
                angle,
                ..
            } => {
                let m = |l: &Loop| l.revolved_moment(*center, *axis);
                angle.to_radians().abs() * (m(outer) - holes.iter().map(m).sum::<f64>())
            }
            Body::Loft { sections } => loft_volume(sections),
            Body::FlatSolid { faces } => flat_solid_volume(faces),
            Body::Polyhedron { faces } => polyhedron_volume(faces),
            Body::SpiralStep {
                inner,
                outer,
                angle,
                top,
                bottom,
                ..
            } => {
                (outer * outer - inner * inner) / 2.0
                    * angle.to_radians().abs()
                    * (top - (bottom[0] + bottom[1]) / 2.0)
            }
            // A face has no volume (proposal 0033).
            Body::Face { .. } => 0.0,
            // Space shared by members is counted once. Where that cannot be measured (curved
            // members that may overlap) the sum is all there is: `try_volume` says so.
            Body::Union { of } => {
                union_volume(of).unwrap_or_else(|| of.iter().map(Body::volume).sum())
            }
            // Not measurable exactly (curved edges): the straight-edged body with 512 chords
            // to a curve, within a few parts in a million, else the plain difference.
            Body::Difference { from, minus } => {
                self.try_volume().map(|m| m.value).unwrap_or_else(|why| {
                    if std::env::var_os("OPO_VOLUME_REPORT").is_some() {
                        eprintln!("opo: volume not measured exactly: {why}");
                    }
                    // For a caller that has nowhere to say "not measured" (use `try_volume` where
                    // there is): the plain difference, kept between nothing and the body cut from
                    // (cutters that share space are counted twice there), never a negative volume.
                    let whole = from.volume();
                    (whole - minus.iter().map(Body::volume).sum::<f64>()).clamp(0.0, whole.max(0.0))
                })
            }
        }
    }

    /// The volume and how well it is known: [`Body::exact_volume`] where that can be done (no
    /// tolerance), else the straight-edged form with 512, then 128, then 48 chords to a curve,
    /// each within a fixed number of cutting steps (so the answer is the same on every machine),
    /// with the tolerance of the chords. `Err` with the reason when none could be measured: the
    /// volume is then *not measured*, and a quantity list must leave it empty (opo-rs#385).
    pub fn try_volume(&self) -> Result<MeasuredVolume, String> {
        if let Body::Union { .. } = self {
            // Round tubes that cross at right angles: measured, the space they share counted
            // once (opo-rs#441).
            if let Some(m) = self.tube_volume() {
                return Ok(m);
            }
            // Straight-edged members that share space are counted once; curved members keep
            // their plain sum, as before (what they share is not measured: opo-rs#441).
            return Ok(MeasuredVolume {
                value: self.volume(),
                tolerance: 0.0,
            });
        }
        let Body::Difference { .. } = self else {
            return Ok(MeasuredVolume {
                value: self.volume(),
                tolerance: 0.0,
            });
        };
        let why = match self.exact_volume() {
            Ok(value) => {
                return Ok(MeasuredVolume {
                    value,
                    tolerance: 0.0,
                });
            }
            Err(why) => why,
        };
        // Round tubes crossing at right angles, one cut from another (a tee and its bore).
        if let Some(m) = self.tube_volume() {
            return Ok(m);
        }
        // A board of curved outline cut by an upright ring (a casing scribed to a curved wall):
        // measured by slices, in milliseconds.
        if let Some(m) = crate::board_ring::board_in_ring_volume(self) {
            return Ok(m);
        }
        // Relative errors of straight chords for a curve (about (pi / n)^2 / 6 of a circle's
        // area, rounded up).
        for (chords, tolerance) in [(512, 1e-5), (128, 2e-4), (48, 2e-3)] {
            if let Some(value) =
                with_work_limit(WORK_PER_FORM, || self.faceted(chords).exact_volume())
            {
                return Ok(MeasuredVolume { value, tolerance });
            }
        }
        Err(why)
    }

    /// The volume of round tubes that cross at right angles (a union of cylinders, or one such
    /// union less others), with the tolerance of the integral that measures it; `None` for any
    /// other body.
    pub fn tube_volume(&self) -> Option<MeasuredVolume> {
        match self {
            Body::Difference { from, minus } => {
                let minus: Vec<&Body> = minus.iter().collect();
                crate::tube_cut::volume(from, &minus)
            }
            Body::Union { .. } | Body::Extrusion { .. } => crate::tube_cut::volume(self, &[]),
            _ => None,
        }
    }

    /// Whether this is a face (a surface with no volume, proposal 0033) or a union of faces
    /// only.
    pub fn is_face(&self) -> bool {
        match self {
            Body::Face { .. } => true,
            Body::Union { of } => !of.is_empty() && of.iter().all(Body::is_face),
            _ => false,
        }
    }

    /// The area of a face: the outer loop less the holes, exactly (arcs stay arcs); a union
    /// of faces adds them. `None` for a body that is not a face.
    pub fn face_area(&self) -> Option<f64> {
        match self {
            Body::Face { outer, holes } => {
                let a = |l: &Loop| {
                    let v = l.vector_area();
                    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
                };
                Some(a(outer) - holes.iter().map(a).sum::<f64>())
            }
            Body::Union { of } if self.is_face() => of.iter().map(Body::face_area).sum(),
            _ => None,
        }
    }

    /// The unit normal of a face by the right-hand rule on its outline; `None` for a body
    /// that is not one face.
    pub fn face_normal(&self) -> Option<[f64; 3]> {
        let Body::Face { outer, .. } = self else {
            return None;
        };
        let v = outer.vector_area();
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        (l > 0.0).then(|| [v[0] / l, v[1] / l, v[2] / l])
    }

    /// The area of the whole surface of a single extrusion, exactly: both caps and the sides
    /// (the side of a straight edge is the parallelogram of the edge and the direction; a
    /// curved edge is measured only when the direction is square to the loop's plane). `None`
    /// for every other body, whose faces may touch or overlap.
    pub fn surface_area(&self) -> Option<f64> {
        let Body::Extrusion {
            outer,
            holes,
            direction: d,
        } = self
        else {
            return None;
        };
        let n = outer.vector_area();
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let norm = |a: [f64; 3]| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        let square = norm(cross(n, *d)) <= 1e-9 * norm(n).max(1e-300) * norm(*d);
        let mut sides = 0.0;
        for l in std::iter::once(outer).chain(holes) {
            for c in &l.0 {
                if c.degree == 1 {
                    for w in c.points.windows(2) {
                        let e = [w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2]];
                        sides += norm(cross(e, *d));
                    }
                } else if square {
                    sides += Loop(vec![c.clone()]).open_length() * norm(*d);
                } else {
                    return None;
                }
            }
        }
        let flat = |l: &Loop| norm(l.vector_area());
        let cap = flat(outer) - holes.iter().map(flat).sum::<f64>();
        Some(2.0 * cap + sides)
    }

    /// The body with every curved edge replaced by chords (`per_curve` to a curve): a body of
    /// straight faces that approximates it, for display and for tests of its measure.
    pub fn faceted(&self, per_curve: usize) -> Body {
        match self {
            Body::Extrusion {
                outer,
                holes,
                direction,
            } => Body::Extrusion {
                outer: outer.faceted(per_curve),
                holes: holes.iter().map(|h| h.faceted(per_curve)).collect(),
                direction: *direction,
            },
            Body::Face { outer, holes } => Body::Face {
                outer: outer.faceted(per_curve),
                holes: holes.iter().map(|h| h.faceted(per_curve)).collect(),
            },
            // A revolution has curved faces, not only curved edges: it stays as it is, except a
            // full turn of a rectangle about an upright axis (a ring or a round post), which is
            // the same solid as a round extrusion.
            Body::Revolution { .. } => self
                .upright_ring()
                .map_or_else(|| self.clone(), |b| b.faceted(per_curve)),
            Body::Loft { .. }
            | Body::FlatSolid { .. }
            | Body::Polyhedron { .. }
            | Body::SpiralStep { .. } => self.clone(),
            Body::Union { of } => Body::Union {
                of: of.iter().map(|b| b.faceted(per_curve)).collect(),
            },
            Body::Difference { from, minus } => Body::Difference {
                from: Box::new(from.faceted(per_curve)),
                minus: minus.iter().map(|b| b.faceted(per_curve)).collect(),
            },
        }
    }

    /// A full turn of an axis-aligned rectangle about an upright axis (a ring, or a round post
    /// when the rectangle touches the axis), as the round extrusion or the difference of two it
    /// is. `None` for any other revolution.
    fn upright_ring(&self) -> Option<Body> {
        let (c, r0, r1, z0, z1) = self.upright_ring_dims()?;
        let tiny = 1e-9;
        let post = |r: f64| Body::Extrusion {
            outer: Loop::circle(c, r, z0),
            holes: Vec::new(),
            direction: [0.0, 0.0, z1 - z0],
        };
        Some(if r0 < tiny {
            post(r1)
        } else {
            Body::Difference {
                from: Box::new(post(r1)),
                minus: vec![post(r0)],
            }
        })
    }

    /// The centre, inner and outer radius and the bottom and top of an upright ring (see
    /// [`Body::upright_ring`]); `None` for any other body.
    pub(crate) fn upright_ring_dims(&self) -> Option<([f64; 2], f64, f64, f64, f64)> {
        let Body::Revolution {
            outer,
            holes,
            center,
            axis,
            angle,
            rise,
        } = self
        else {
            return None;
        };
        let tiny = 1e-9;
        if !holes.is_empty()
            || rise.abs() > tiny
            || (angle.abs() - 360.0).abs() > tiny
            || axis[0].abs() > tiny
            || axis[1].abs() > tiny
            || axis[2].abs() < 1.0 - tiny
        {
            return None;
        }
        let mut pts = Vec::new();
        for c in &outer.0 {
            if c.degree != 1 {
                return None;
            }
            pts.extend(c.points.iter().copied());
        }
        // The rectangle lies in a plane through the axis, along x or along y.
        let along_x = pts.iter().all(|p| (p[1] - center[1]).abs() < tiny);
        let along_y = pts.iter().all(|p| (p[0] - center[0]).abs() < tiny);
        if pts.len() < 4 || !(along_x || along_y) {
            return None;
        }
        let radius = |p: &[f64; 3]| {
            if along_x {
                p[0] - center[0]
            } else {
                p[1] - center[1]
            }
        };
        let (mut r0, mut r1) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut z0, mut z1) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in &pts {
            r0 = r0.min(radius(p));
            r1 = r1.max(radius(p));
            z0 = z0.min(p[2]);
            z1 = z1.max(p[2]);
        }
        // Every point is a corner of the box.
        let corner = |r: f64, z: f64| {
            pts.iter()
                .any(|p| (radius(p) - r).abs() < tiny && (p[2] - z).abs() < tiny)
        };
        if r0 < -tiny
            || r1 - r0 < tiny
            || z1 - z0 < tiny
            || !(corner(r0, z0) && corner(r0, z1) && corner(r1, z0) && corner(r1, z1))
            || !pts.iter().all(|p| {
                ((radius(p) - r0).abs() < tiny || (radius(p) - r1).abs() < tiny)
                    && ((p[2] - z0).abs() < tiny || (p[2] - z1).abs() < tiny)
            })
        {
            return None;
        }
        Some(([center[0], center[1]], r0, r1, z0, z1))
    }

    /// The volume of the solid, exactly, or why the engine cannot give it (proposal 0017).
    ///
    /// A difference of straight-edged extrusions is measured exactly, whatever the cutters
    /// do: the part of the cutter inside the body is found, not assumed. A cutter with curved
    /// edges is measured when it passes right through a body that is one extrusion of
    /// straight edges: it takes out its cross-section square to its direction times the
    /// thickness of the body square to its faces over the cosine between the two (a hole of
    /// area *A* cut straight down through a slab of thickness *t* sloped at *α* takes out
    /// *A·t/cos α*). Cutters may share space: a curved one takes out only what the straight ones
    /// left, by the share of its faceted form still in the body.
    /// Any other pair is refused with the reason.
    pub fn exact_volume(&self) -> Result<f64, String> {
        let Body::Difference { from, minus } = self else {
            return Ok(self.volume());
        };
        // A difference cut from a difference is the first one with the cutters of both.
        if let Body::Difference {
            from: inner,
            minus: first,
        } = &**from
        {
            let mut all = first.clone();
            all.extend(minus.iter().cloned());
            return Body::Difference {
                from: inner.clone(),
                minus: all,
            }
            .exact_volume();
        }
        if matches!(**from, Body::Revolution { .. }) {
            return crate::arc_cut::revolution_minus_volume(from, minus);
        }
        // A roof or slab of flat faces (falls_solid) is cut up into convex pieces exactly.
        let flat = match &**from {
            Body::FlatSolid { faces } => crate::convex::from_flat_solid(faces),
            _ => None,
        };
        let Some(pieces) = crate::convex::from_body(from).or(flat) else {
            return curved_prism_minus_boxes(from, minus)
                .or_else(|| crate::surface_cut::volume(from, minus))
                .ok_or_else(|| {
                    "the body cut from has curved edges or is itself a difference".to_string()
                });
        };
        let mut left = pieces.clone();
        let mut curved = Vec::new();
        // A cutter that is a union is its members: a straight member is cut exactly and a
        // curved one passes through, instead of the whole union being cut as 512 slices a curve.
        let mut cutters: Vec<&Body> = Vec::new();
        let mut stack: Vec<&Body> = minus.iter().rev().collect();
        while let Some(m) = stack.pop() {
            match m {
                Body::Union { of } => stack.extend(of.iter().rev()),
                _ => cutters.push(m),
            }
        }
        let mut groups: Vec<Vec<crate::convex::Convex>> = Vec::new();
        for m in cutters {
            match convex_pieces(m) {
                Some(cutter) => groups.push(cutter),
                None => curved.push(m),
            }
        }
        // Cutters that share no space (the slices of one cutter never do) take out the sum of
        // what each takes: nothing is cut into fragments, so a curved opening faceted into
        // hundreds of slices stays quick.
        // A curved cutter whose box meets that of a straight cutter or of another curved one may
        // share space with it: that goes the slower way below, which counts the shared space once.
        let curved_boxes: Vec<Option<([f64; 3], [f64; 3])>> =
            curved.iter().map(|m| crate::chord::bounds(m)).collect();
        let curved_apart = curved_boxes.iter().enumerate().all(|(i, a)| {
            let Some((lo, hi)) = a else { return false };
            let own = [*lo, *hi];
            groups
                .iter()
                .flatten()
                .all(|c| boxes_apart(&own, &c.bounds()))
                && curved_boxes
                    .iter()
                    .skip(i + 1)
                    .all(|b| b.is_some_and(|(lo2, hi2)| boxes_apart(&own, &[lo2, hi2])))
        });
        for (i, a) in curved_boxes.iter().enumerate() {
            for b in curved_boxes.iter().skip(i + 1) {
                if let (Some((lo, hi)), Some((lo2, hi2))) = (a, b) {
                    if !boxes_apart(&[*lo, *hi], &[*lo2, *hi2]) {
                        return Err(
                            "two cutters with curved edges that may share space are not measured exactly"
                                .to_string(),
                        );
                    }
                }
            }
        }
        if cutters_are_disjoint(&groups) && curved_apart {
            let mut v: f64 = pieces.iter().map(crate::convex::Convex::volume).sum();
            for c in groups.iter().flatten() {
                let cb = c.bounds();
                for p in &pieces {
                    if boxes_apart(&p.bounds(), &cb) {
                        continue;
                    }
                    if let Some(m) = p.meet(c) {
                        v -= m.volume();
                    }
                }
            }
            for m in curved {
                v -= curved_cut_volume(from, &pieces, m)?;
            }
            return Ok(v);
        }
        for c in groups.iter().flatten() {
            // Pieces that do not reach this slice are kept as they are.
            let cb = c.bounds();
            let mut next = Vec::with_capacity(left.len() + 8);
            for p in left {
                if boxes_apart(&p.bounds(), &cb) {
                    next.push(p);
                } else if spend_work() {
                    next.extend(p.minus(c));
                } else {
                    return Err("measuring took too many steps".to_string());
                }
            }
            left = next;
        }
        let mut v: f64 = left.iter().map(crate::convex::Convex::volume).sum();
        // The cutters cut the body into `left`, so a curved cutter that meets one of them takes
        // out only what is still there: its whole volume (taken right through the body, which
        // is checked) less what the others already took from its faceted form.
        for m in curved {
            // A wedge of a cone takes out exactly what is still there: its share of the pieces
            // the straight cutters left, which are convex and do not overlap.
            if matches!(m, Body::Revolution { .. }) {
                v -= crate::arc_cut::revolution_inside_volume(m, &left)?;
                continue;
            }
            let whole = curved_cut_volume(from, &pieces, m)?;
            let Some(parts) = crate::convex::from_body(&m.faceted(96)) else {
                return Err("a cutter with curved edges is measured only in one extrusion".into());
            };
            let meets = |held: &[crate::convex::Convex]| -> f64 {
                let mut sum = 0.0;
                for c in &parts {
                    let cb = c.bounds();
                    for p in held {
                        if boxes_apart(&p.bounds(), &cb) {
                            continue;
                        }
                        if let Some(x) = p.meet(c) {
                            sum += x.volume();
                        }
                    }
                }
                sum
            };
            let all = meets(&pieces);
            let kept = meets(&left);
            // What the straight cutters took out of the faceted form is taken off the whole: the
            // two agree wherever the straight edges lie inside the circle, and differ by a
            // sliver only where they cross it.
            v -= (whole - (all - kept)).max(0.0);
        }
        Ok(v)
    }

    /// The body with every control point mapped by an affine map of space. A map that mirrors
    /// reverses the loops, so they keep their turn about the extrusion direction. Directions
    /// are mapped as `f(d) − f(0)`, which can round; use [`Body::transformed`] when the map is
    /// known as a matrix.
    pub fn mapped(&self, f: &impl Fn([f64; 3]) -> [f64; 3]) -> Body {
        let o = f([0.0; 3]);
        let v = |d: [f64; 3]| {
            let q = f(d);
            [q[0] - o[0], q[1] - o[1], q[2] - o[2]]
        };
        self.mapped_with(f, &v)
    }

    /// The body moved by an affine map given as a matrix of three rows `[a, b, c, t]`: a point
    /// `p` goes to `a·p + t` (one row per coordinate). Extrusion directions are mapped by the
    /// linear part alone, so a move adds no rounding to them (opo-rs#73). A map that mirrors
    /// reverses the loops, as in [`Body::mapped`].
    pub fn transformed(&self, m: &[[f64; 4]; 3]) -> Body {
        let lin = |r: &[f64; 4], p: [f64; 3]| r[0] * p[0] + r[1] * p[1] + r[2] * p[2];
        let f = |p: [f64; 3]| {
            [
                lin(&m[0], p) + m[0][3],
                lin(&m[1], p) + m[1][3],
                lin(&m[2], p) + m[2][3],
            ]
        };
        let v = |d: [f64; 3]| [lin(&m[0], d), lin(&m[1], d), lin(&m[2], d)];
        self.mapped_with(&f, &v)
    }

    /// The body with points mapped by `f` and directions by `v`, the linear part of `f`.
    fn mapped_with(
        &self,
        f: &impl Fn([f64; 3]) -> [f64; 3],
        v: &impl Fn([f64; 3]) -> [f64; 3],
    ) -> Body {
        match self {
            Body::Extrusion {
                outer,
                holes,
                direction,
            } => {
                let (a, b, c) = (v([1.0, 0.0, 0.0]), v([0.0, 1.0, 0.0]), v([0.0, 0.0, 1.0]));
                let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
                    + c[0] * (a[1] * b[2] - a[2] * b[1]);
                let lp = |l: &Loop| {
                    let m = l.mapped(f);
                    if det < 0.0 { m.reversed() } else { m }
                };
                Body::Extrusion {
                    outer: lp(outer),
                    holes: holes.iter().map(lp).collect(),
                    direction: v(*direction),
                }
            }
            Body::Revolution {
                outer,
                holes,
                center,
                axis,
                angle,
                rise,
            } => {
                let (a, b, c) = (v([1.0, 0.0, 0.0]), v([0.0, 1.0, 0.0]), v([0.0, 0.0, 1.0]));
                let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
                    + c[0] * (a[1] * b[2] - a[2] * b[1]);
                let lp = |l: &Loop| {
                    let m = l.mapped(f);
                    if det < 0.0 { m.reversed() } else { m }
                };
                let axis = v(*axis);
                let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
                let unit = [axis[0] / len, axis[1] / len, axis[2] / len];
                // A mirror turns the other way about the mapped axis.
                Body::Revolution {
                    outer: lp(outer),
                    holes: holes.iter().map(lp).collect(),
                    center: f(*center),
                    axis: unit,
                    angle: if det < 0.0 { -*angle } else { *angle },
                    rise: *rise * len,
                }
            }
            Body::Face { outer, holes } => {
                let (a, b, c) = (v([1.0, 0.0, 0.0]), v([0.0, 1.0, 0.0]), v([0.0, 0.0, 1.0]));
                let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
                    + c[0] * (a[1] * b[2] - a[2] * b[1]);
                // A mirror reverses the loops, so the normal is the mirrored normal.
                let lp = |l: &Loop| {
                    let m = l.mapped(f);
                    if det < 0.0 { m.reversed() } else { m }
                };
                Body::Face {
                    outer: lp(outer),
                    holes: holes.iter().map(lp).collect(),
                }
            }
            Body::Loft { sections } => {
                let (a, b, c) = (v([1.0, 0.0, 0.0]), v([0.0, 1.0, 0.0]), v([0.0, 0.0, 1.0]));
                let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
                    + c[0] * (a[1] * b[2] - a[2] * b[1]);
                // A mirror reverses every section, so they keep running counter-clockwise
                // seen along the loft.
                Body::Loft {
                    sections: sections
                        .iter()
                        .map(|r| {
                            let mut m: Vec<[f64; 3]> = r.iter().map(|p| f(*p)).collect();
                            if det < 0.0 {
                                m.reverse();
                            }
                            m
                        })
                        .collect(),
                }
            }
            Body::FlatSolid { faces } => {
                let (a, b, c) = (v([1.0, 0.0, 0.0]), v([0.0, 1.0, 0.0]), v([0.0, 0.0, 1.0]));
                let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
                    + c[0] * (a[1] * b[2] - a[2] * b[1]);
                // A mirror reverses every loop, so the faces keep looking outwards.
                let map = |r: &Vec<[f64; 3]>| {
                    let mut m: Vec<[f64; 3]> = r.iter().map(|p| f(*p)).collect();
                    if det < 0.0 {
                        m.reverse();
                    }
                    m
                };
                Body::FlatSolid {
                    faces: faces
                        .iter()
                        .map(|face| PolyFace {
                            outer: map(&face.outer),
                            inner: face.inner.iter().map(&map).collect(),
                        })
                        .collect(),
                }
            }
            Body::Polyhedron { faces } => {
                let (a, b, c) = (v([1.0, 0.0, 0.0]), v([0.0, 1.0, 0.0]), v([0.0, 0.0, 1.0]));
                let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
                    + c[0] * (a[1] * b[2] - a[2] * b[1]);
                // A mirror reverses every loop, so the faces keep looking outwards.
                Body::Polyhedron {
                    faces: faces
                        .iter()
                        .map(|r| {
                            let mut m: Vec<[f64; 3]> = r.iter().map(|p| f(*p)).collect();
                            if det < 0.0 {
                                m.reverse();
                            }
                            m
                        })
                        .collect(),
                }
            }
            Body::SpiralStep {
                center,
                inner,
                outer,
                start,
                angle,
                top,
                bottom,
            } => {
                // The map keeps the vertical (a move, a turn about a vertical axis, a mirror in
                // a vertical plane); anything else is refused before it gets here.
                let o = f([center[0], center[1], 0.0]);
                let (ex, ey) = (v([1.0, 0.0, 0.0]), v([0.0, 1.0, 0.0]));
                let phi = ex[1].atan2(ex[0]).to_degrees();
                let det = ex[0] * ey[1] - ex[1] * ey[0];
                let (start, angle) = if det < 0.0 {
                    (phi - start, -angle)
                } else {
                    (start + phi, *angle)
                };
                Body::SpiralStep {
                    center: [o[0], o[1]],
                    inner: *inner,
                    outer: *outer,
                    start,
                    angle,
                    top: top + o[2],
                    bottom: [bottom[0] + o[2], bottom[1] + o[2]],
                }
            }
            Body::Union { of } => Body::Union {
                of: of.iter().map(|b| b.mapped_with(f, v)).collect(),
            },
            Body::Difference { from, minus } => Body::Difference {
                from: Box::new(from.mapped_with(f, v)),
                minus: minus.iter().map(|b| b.mapped_with(f, v)).collect(),
            },
        }
    }

    /// A box between two corners.
    pub fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Body {
        Body::Extrusion {
            outer: Loop::polygon(&[
                [lo[0], lo[1], lo[2]],
                [hi[0], lo[1], lo[2]],
                [hi[0], hi[1], lo[2]],
                [lo[0], hi[1], lo[2]],
            ]),
            holes: Vec::new(),
            direction: [0.0, 0.0, hi[2] - lo[2]],
        }
    }

    /// A round bar from `s` to `e` of radius `r`: a circle square to the axis at `s`, pulled
    /// to `e`.
    pub fn cylinder(s: [f64; 3], e: [f64; 3], r: f64) -> Option<Body> {
        let d = [e[0] - s[0], e[1] - s[1], e[2] - s[2]];
        let len = dist(s, e);
        if len < 1e-12 {
            return None;
        }
        let k = [d[0] / len, d[1] / len, d[2] / len];
        let helper = if k[2].abs() < 0.9 {
            [0.0, 0.0, 1.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let u = cross(helper, k);
        let ul = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
        let u = [u[0] / ul, u[1] / ul, u[2] / ul];
        let v = cross(k, u);
        let f = |p: [f64; 3]| {
            [
                s[0] + p[0] * u[0] + p[1] * v[0],
                s[1] + p[0] * u[1] + p[1] * v[1],
                s[2] + p[0] * u[2] + p[1] * v[2],
            ]
        };
        Some(Body::Extrusion {
            outer: Loop::circle([0.0, 0.0], r, 0.0).mapped(&f),
            holes: Vec::new(),
            direction: d,
        })
    }
}

/// A right circular cylinder as `opo exact` writes a round bar: its circle, the direction it is
/// pulled along (and so its length), and its radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cylinder {
    /// The centre of the circle the bar starts from.
    pub center: [f64; 3],
    /// The direction the circle is pulled along: the axis, with the length of the bar.
    pub axis: [f64; 3],
    /// The radius.
    pub radius: f64,
}

impl Cylinder {
    /// The corners of a regular polygon of `n` sides round the circle at its start, counter-
    /// clockwise about the axis: inscribed (corners on the circle), or circumscribed (the
    /// sides touch the circle, so the polygon holds the whole circle).
    pub fn ring(&self, n: usize, circumscribed: bool) -> Vec<[f64; 3]> {
        let len = |a: [f64; 3]| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        let k = {
            let l = len(self.axis);
            [self.axis[0] / l, self.axis[1] / l, self.axis[2] / l]
        };
        let helper = if k[2].abs() < 0.9 {
            [0.0, 0.0, 1.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let e1 = cross(helper, k);
        let l1 = len(e1);
        let e1 = [e1[0] / l1, e1[1] / l1, e1[2] / l1];
        let e2 = cross(k, e1);
        let step = std::f64::consts::TAU / n as f64;
        let (r, phase) = if circumscribed {
            (self.radius / (step / 2.0).cos(), step / 2.0)
        } else {
            (self.radius, 0.0)
        };
        (0..n)
            .map(|i| {
                let t = phase + step * i as f64;
                let (c, s) = (r * t.cos(), r * t.sin());
                [
                    self.center[0] + c * e1[0] + s * e2[0],
                    self.center[1] + c * e1[1] + s * e2[1],
                    self.center[2] + c * e1[2] + s * e2[2],
                ]
            })
            .collect()
    }

    /// The area of the circle.
    pub fn area(&self) -> f64 {
        std::f64::consts::PI * self.radius * self.radius
    }
}

/// The right circular cylinder an extrusion is (a loop that is one circle, a curve or arcs end
/// to end, pulled along its axis), or why it is not one.
pub fn right_cylinder(
    outer: &Loop,
    holes: &[Loop],
    direction: &[f64; 3],
) -> Result<Cylinder, String> {
    const NOT: &str = "only a right circular cylinder (a circle pulled along its axis) is supported \
                       as a solid with curved edges in a list";
    type V = [f64; 3];
    let sub = |a: V, b: V| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: V, b: V| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let len = |a: V| dot(a, a).sqrt();
    let scale = |a: V, k: f64| [a[0] * k, a[1] * k, a[2] * k];
    let add = |a: V, b: V| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    if !holes.is_empty() {
        return Err(format!("a round solid with holes is not supported: {NOT}"));
    }
    if outer.0.is_empty()
        || outer.0.iter().any(|c| {
            c.points.iter().flatten().any(|x| !x.is_finite())
                || c.weights.len() != c.points.len()
                || c.degree == 0
                || c.points.len() <= c.degree
                || c.knots.len() != c.points.len() + c.degree + 1
        })
    {
        return Err("the outline has a curve that is not well formed".into());
    }
    let per = (96 / outer.0.len()).max(8);
    let mut pts: Vec<V> = Vec::new();
    for c in &outer.0 {
        let (t0, t1) = (c.knots[c.degree], c.knots[c.points.len()]);
        for k in 0..per {
            pts.push(c.point_at(t0 + (t1 - t0) * k as f64 / per as f64));
        }
    }
    for (i, c) in outer.0.iter().enumerate() {
        let next = &outer.0[(i + 1) % outer.0.len()];
        let end = c.point_at(c.knots[c.points.len()]);
        let gap = len(sub(end, next.point_at(next.knots[next.degree])));
        if gap > 1e-6 {
            return Err(format!(
                "the outline is not closed: curve {} ends {gap:.6} m from where curve {} starts",
                i + 1,
                (i + 1) % outer.0.len() + 1
            ));
        }
    }
    // The circle through three points, and every other point on it.
    let (a, b, c) = (pts[0], pts[pts.len() / 3], pts[2 * pts.len() / 3]);
    let (ab, ac) = (sub(b, a), sub(c, a));
    let n = cross(ab, ac);
    let nn = dot(n, n);
    if nn < 1e-18 {
        return Err(format!("the outline is not a circle: {NOT}"));
    }
    let center = add(
        a,
        scale(
            add(
                scale(cross(n, ab), -dot(ac, ac)),
                scale(cross(n, ac), dot(ab, ab)),
            ),
            -1.0 / (2.0 * nn),
        ),
    );
    let r = len(sub(a, center));
    let unit = scale(n, 1.0 / nn.sqrt());
    if r < 1e-9
        || pts.iter().any(|p| {
            (len(sub(*p, center)) - r).abs() > 1e-9 * r.max(1.0)
                || dot(sub(*p, center), unit).abs() > 1e-7
        })
    {
        return Err(format!("the outline is not a circle: {NOT}"));
    }
    let along = dot(*direction, unit);
    let across = len(sub(*direction, scale(unit, along)));
    if along.abs() < 1e-9 || across > 1e-9 * len(*direction).max(1e-9) {
        return Err(format!(
            "the solid is not a right cylinder (its direction is not square to the circle): {NOT}"
        ));
    }
    Ok(Cylinder {
        center,
        axis: *direction,
        radius: r,
    })
}

/// The volume a right circular cylinder takes out of a solid made of the convex `pieces` (that
/// do not overlap each other), exactly: the area of its circle times the length of its axis
/// inside the solid, which is right when the length of a line parallel to the axis inside the
/// solid changes in a straight line across the circle (it enters and leaves through one plane
/// each, the ends of the bar included). That is checked on the polygon that holds the circle:
/// the volume of the bar's polygon inside the solid must be its area times that length, else the
/// cylinder is refused. The bar need not pass right through: a blind hole is measured too.
pub fn cylinder_inside_volume(
    pieces: &[crate::convex::Convex],
    cylinder: &Cylinder,
) -> Result<f64, String> {
    let ring = cylinder.ring(96, true);
    let Some(prism) = crate::convex::Convex::polygon_prism(&ring, cylinder.axis) else {
        return Err("the round solid has no volume".into());
    };
    let inside: f64 = pieces
        .iter()
        .filter_map(|p| p.meet(&prism))
        .map(|m| m.volume())
        .sum();
    let axis_len =
        (cylinder.axis[0].powi(2) + cylinder.axis[1].powi(2) + cylinder.axis[2].powi(2)).sqrt();
    // The ranges of the axis inside the pieces, joined: the axis may run along a face two
    // pieces share (the diagonal of a triangulated floor), and then both claim it.
    let mut ranges: Vec<[f64; 2]> = pieces
        .iter()
        .filter_map(|p| p.chord(cylinder.center, cylinder.axis))
        .collect();
    ranges.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut length = 0.0;
    let mut reach = f64::NEG_INFINITY;
    for [a, b] in ranges {
        let a = a.max(reach);
        if b > a {
            length += (b - a) * axis_len;
        }
        reach = reach.max(b);
    }
    // The area of the polygon: n r_c^2 sin(2 pi / n) / 2.
    let n = ring.len() as f64;
    let rc = cylinder.radius / (std::f64::consts::PI / n).cos();
    let poly_area = n * rc * rc * (std::f64::consts::TAU / n).sin() / 2.0;
    let want = poly_area * length;
    if (inside - want).abs() > 1e-9 * want.abs().max(1e-3) {
        return Err(
            "a round solid is measured exactly only where the length of the bar inside the body \
             changes in a straight line across its circle (it must not meet an edge of the body, \
             of an opening or of another cutter within its width)"
                .into(),
        );
    }
    Ok(cylinder.area() * length)
}

/// The volume a cutter with curved edges takes out of `from` (one extrusion of straight
/// edges, `pieces` its convex parts) when it passes right through it: see
/// [`Body::exact_volume`]. Refused when the cutter is not a plain extrusion or does not pass
/// through.
fn through_volume(
    from: &Body,
    pieces: &[crate::convex::Convex],
    cutter: &Body,
) -> Result<f64, String> {
    let (
        Body::Extrusion {
            direction: da,
            outer: fo,
            ..
        },
        Body::Extrusion { direction: db, .. },
    ) = (from, cutter)
    else {
        return Err("a cutter with curved edges is measured only in one extrusion".into());
    };
    let n = fo.vector_area();
    let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    let dl = (db[0] * db[0] + db[1] * db[1] + db[2] * db[2]).sqrt();
    if nl < 1e-12 || dl < 1e-12 {
        return Err("a body or cutter without a face".into());
    }
    let n = [n[0] / nl, n[1] / nl, n[2] / nl];
    // The pairs of parallel faces the cutter may pass through: the caps (thickness along the
    // extrusion), then each pair of parallel straight side faces (a wall's two faces, which an
    // arched opening goes through).
    let mut faces: Vec<(f64, f64)> = Vec::new();
    let cos_cap = (db[0] * n[0] + db[1] * n[1] + db[2] * n[2]).abs() / dl;
    if cos_cap >= 1e-9 {
        faces.push(((da[0] * n[0] + da[1] * n[1] + da[2] * n[2]).abs(), cos_cap));
    }
    let edges: Vec<([f64; 3], [f64; 3])> =
        fo.0.iter()
            .filter(|c| c.degree == 1 && c.points.len() == 2)
            .map(|c| (c.points[0], c.points[1]))
            .collect();
    let unit = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        (l > 1e-12).then(|| [v[0] / l, v[1] / l, v[2] / l])
    };
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    for (i, (a0, a1)) in edges.iter().enumerate() {
        let Some(e) = unit([a1[0] - a0[0], a1[1] - a0[1], a1[2] - a0[2]]) else {
            continue;
        };
        let Some(m) = unit(cross(e, *da)) else {
            continue;
        };
        for (b0, b1) in edges.iter().skip(i + 1) {
            let Some(f) = unit([b1[0] - b0[0], b1[1] - b0[1], b1[2] - b0[2]]) else {
                continue;
            };
            let c = cross(e, f);
            if c[0] * c[0] + c[1] * c[1] + c[2] * c[2] > 1e-18 {
                continue;
            }
            let w =
                ((b0[0] - a0[0]) * m[0] + (b0[1] - a0[1]) * m[1] + (b0[2] - a0[2]) * m[2]).abs();
            let cos = (db[0] * m[0] + db[1] * m[1] + db[2] * m[2]).abs() / dl;
            if w > 1e-9
                && cos >= 1e-9
                && !faces.iter().any(|(t, c2)| (t / c2 - w / cos).abs() < 1e-12)
            {
                faces.push((w, cos));
            }
        }
    }
    if faces.is_empty() {
        return Err("the cutter runs along the faces of the body".into());
    }
    // The faceted cutter must lose exactly what passing through takes: then it does.
    let faceted = cutter.faceted(48);
    let Some(parts) = crate::convex::from_body(&faceted) else {
        return Err("a cutter with curved edges is measured only in one extrusion".into());
    };
    let inside: f64 = pieces
        .iter()
        .map(|p| {
            parts
                .iter()
                .filter_map(|c| p.meet(c))
                .map(|m| m.volume())
                .sum::<f64>()
        })
        .sum();
    // Per unit of length along the cutter: its volume over its length is the cross-section
    // square to its direction.
    for (t, cos) in faces {
        let through = |b: &Body| b.volume() / dl * t / cos;
        let want = through(&faceted);
        if (inside - want).abs() <= 1e-9 * want.abs().max(1.0) {
            return Ok(through(cutter));
        }
    }
    Err("a cutter with curved edges does not pass right through the body".into())
}

/// [`through_volume`], and for a right circular cylinder that does not pass through the caps of
/// the body (a pipe through a wall's faces, a blind hole) [`cylinder_inside_volume`].
fn through_or_cylinder(
    from: &Body,
    pieces: &[crate::convex::Convex],
    cutter: &Body,
) -> Result<f64, String> {
    // A body of several extrusions (a wall in parts): the cutter goes through each part it
    // meets, and the parts it does not meet take nothing.
    if let Body::Union { of } = from {
        let faceted = cutter.faceted(48);
        let Some(parts) = crate::convex::from_body(&faceted) else {
            return Err("a cutter with curved edges is measured only in one extrusion".into());
        };
        let mut total = 0.0;
        for member in of {
            let Some(mp) = crate::convex::from_body(member) else {
                return Err(
                    "a body of several parts is measured only in extrusions of straight edges"
                        .into(),
                );
            };
            let meets = mp.iter().any(|p| {
                parts
                    .iter()
                    .any(|c| !boxes_apart(&p.bounds(), &c.bounds()) && p.meet(c).is_some())
            });
            if meets {
                total += through_or_cylinder(member, &mp, cutter)?;
            }
        }
        return Ok(total);
    }
    through_volume(from, pieces, cutter).or_else(|why| {
        let Body::Extrusion {
            outer,
            holes,
            direction,
        } = cutter
        else {
            return Err(why);
        };
        match right_cylinder(outer, holes, direction) {
            Ok(c) => cylinder_inside_volume(pieces, &c),
            Err(_) => Err(why),
        }
    })
}

/// The cutting steps allowed to each chord form in [`Body::try_volume`].
const WORK_PER_FORM: u64 = 300_000;

/// A volume with how well it is known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasuredVolume {
    /// The volume, in cubic metres.
    pub value: f64,
    /// The relative error it may have: 0 for an exact volume, else that of the straight chords
    /// the curves were measured with.
    pub tolerance: f64,
}

thread_local! {
    /// How many cutting steps are left to the measuring started by [`with_work_limit`], if one
    /// is running. Counted in steps, not seconds, so the answer is the same on every machine.
    static WORK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Count one cutting step against the limit of [`with_work_limit`]; `false` once it is spent.
fn spend_work() -> bool {
    WORK.with(|w| match w.get() {
        None => true,
        Some(0) => false,
        Some(n) => {
            w.set(Some(n - 1));
            true
        }
    })
}

/// Whether the limit of [`with_work_limit`] has been spent.
fn out_of_work() -> bool {
    WORK.with(|w| w.get() == Some(0))
}

/// Run `measure` with at most `steps` cutting steps: `Some(volume)` if it finished inside the
/// limit and measured, `None` if it was refused or the steps ran out.
fn with_work_limit(steps: u64, measure: impl FnOnce() -> Result<f64, String>) -> Option<f64> {
    let before = WORK.with(|w| w.get());
    WORK.with(|w| w.set(Some(before.map_or(steps, |b| b.min(steps)))));
    let result = measure();
    let spent = out_of_work();
    WORK.with(|w| w.set(before));
    if spent {
        return None;
    }
    result.ok()
}

/// The convex pieces of a body of straight edges, a difference included: the pieces of what it
/// is cut from, each cut by every piece of every cutter. `None` when any part has curved
/// edges or is not a plain extrusion (see [`crate::convex::from_body`]).
fn convex_pieces(body: &Body) -> Option<Vec<crate::convex::Convex>> {
    match body {
        Body::Difference { from, minus } => {
            let mut left = convex_pieces(from)?;
            for m in minus {
                for c in convex_pieces(m)? {
                    let cb = c.bounds();
                    let mut next = Vec::with_capacity(left.len() + 4);
                    for p in left {
                        if boxes_apart(&p.bounds(), &cb) {
                            next.push(p);
                        } else if spend_work() {
                            next.extend(p.minus(&c));
                        } else {
                            return None;
                        }
                    }
                    left = next;
                }
            }
            Some(left)
        }
        Body::Union { of } => {
            let mut all = Vec::new();
            for b in of {
                all.extend(convex_pieces(b)?);
            }
            Some(all)
        }
        other => crate::convex::from_body(other),
    }
}

/// The members of a union, nested unions opened and faces (no volume) left out.
fn union_members<'a>(of: &'a [Body], out: &mut Vec<&'a Body>) {
    for b in of {
        match b {
            Body::Union { of } => union_members(of, out),
            b if b.is_face() => {}
            b => out.push(b),
        }
    }
}

/// The convex pieces of a union's member: those of a straight-edged body, or the hull of a loft
/// whose faces are flat and whose solid is convex (its volume is the hull's).
fn member_pieces(body: &Body) -> Option<Vec<crate::convex::Convex>> {
    if let Some(p) = convex_pieces(body) {
        return Some(p);
    }
    if let Body::Loft { sections } = body {
        let points: Vec<[f64; 3]> = sections.iter().flatten().copied().collect();
        let hull = crate::convex::Convex::hull(&points)?;
        let own = loft_volume(sections);
        return ((hull.volume() - own).abs() <= 1e-9 * own.abs().max(1.0)).then(|| vec![hull]);
    }
    None
}

/// The volume of a union with the space its members share counted once (see
/// [`union_shares`]); `None` where that cannot be measured.
fn union_volume(of: &[Body]) -> Option<f64> {
    let mut members = Vec::new();
    union_members(of, &mut members);
    Some(union_shares(&members)?.iter().sum())
}

/// What each body adds to the union of the bodies before it, in order: the space two of them
/// share belongs to the first. Their sum is the volume of the union. The sum of the volumes
/// where their boxes are apart, else the sum of the pieces of each less what the bodies before
/// it take. `None` where bodies that may share space cannot be cut into straight-edged pieces,
/// or the cutting would take more than a fixed number of steps.
pub fn union_shares(members: &[&Body]) -> Option<Vec<f64>> {
    // Round tubes crossing at right angles, each cut by the same bore (a tee).
    if let Some(s) = crate::tube_cut::shares(members) {
        return Some(s);
    }
    let boxes: Vec<Option<[[f64; 3]; 2]>> = members
        .iter()
        .map(|m| crate::chord::bounds(m).map(|(lo, hi)| [lo, hi]))
        .collect();
    let apart = |i: usize, j: usize| match (&boxes[i], &boxes[j]) {
        (Some(a), Some(b)) => boxes_apart(a, b),
        _ => false,
    };
    let touching: Vec<bool> = (0..members.len())
        .map(|i| (0..members.len()).any(|j| j != i && !apart(i, j)))
        .collect();
    let mut shares = Vec::with_capacity(members.len());
    let mut earlier: Vec<crate::convex::Convex> = Vec::new();
    let mut steps = 200_000_usize;
    for (i, m) in members.iter().enumerate() {
        if !touching[i] {
            shares.push(m.volume());
            continue;
        }
        let mut fresh = member_pieces(m)?;
        for old in &earlier {
            let ob = old.bounds();
            let mut next = Vec::with_capacity(fresh.len());
            for p in fresh {
                if boxes_apart(&p.bounds(), &ob) {
                    next.push(p);
                } else {
                    steps = steps.checked_sub(1)?;
                    next.extend(p.minus(old));
                }
            }
            fresh = next;
        }
        shares.push(fresh.iter().map(crate::convex::Convex::volume).sum::<f64>());
        earlier.extend(fresh);
    }
    Some(shares)
}

/// Whether two boxes `[lowest, highest]` do not share volume.
fn boxes_apart(a: &[[f64; 3]; 2], b: &[[f64; 3]; 2]) -> bool {
    (0..3).any(|i| a[0][i] >= b[1][i] - 1e-9 || b[0][i] >= a[1][i] - 1e-9)
}

/// Whether the groups of convex pieces share no volume with each other (the pieces of one
/// group come from one extrusion and never do).
fn cutters_are_disjoint(groups: &[Vec<crate::convex::Convex>]) -> bool {
    for (i, a) in groups.iter().enumerate() {
        for b in &groups[i + 1..] {
            for x in a {
                let xb = x.bounds();
                for y in b {
                    if boxes_apart(&xb, &y.bounds()) {
                        continue;
                    }
                    if x.meet(y).is_some_and(|m| m.volume() > 1e-12) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// A face of a loft body (proposal 0027), looking outwards.
#[derive(Debug, Clone, PartialEq)]
pub enum LoftFace {
    /// A cap: a flat loop of points, counter-clockwise seen from outside.
    Cap(Vec<[f64; 3]>),
    /// A side face: the bilinear patch through four corners, in loop order
    /// `[p00, p10, p11, p01]` (point *i* and *i* + 1 of one section, then point *i* + 1 and
    /// *i* of the next), counter-clockwise seen from outside. `planar` is whether the corners
    /// are coplanar to 1e-9 m (a patch that collapses to a line or a point is planar).
    Patch {
        /// The corners.
        corners: [[f64; 3]; 4],
        /// Whether the four corners lie in one plane.
        planar: bool,
    },
}

fn v_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn v_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn v_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The area vector of a closed loop of points (half the Newell vector): square to its plane,
/// its length the area, pointing so the loop runs counter-clockwise seen from its tip.
pub fn area_vector(r: &[[f64; 3]]) -> [f64; 3] {
    let mut n = [0.0; 3];
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    [n[0] / 2.0, n[1] / 2.0, n[2] / 2.0]
}

/// Whether a loop of points lies in one plane, to `tol` metres.
pub fn is_flat(r: &[[f64; 3]], tol: f64) -> bool {
    let n = area_vector(r);
    let len = v_dot(n, n).sqrt();
    if len < 1e-18 {
        // No area: flat if all points lie on one line.
        let Some(&p0) = r.first() else { return true };
        let Some(&q) = r.iter().max_by(|a, b| {
            let (da, db) = (v_sub(**a, p0), v_sub(**b, p0));
            v_dot(da, da).total_cmp(&v_dot(db, db))
        }) else {
            return true;
        };
        let d = v_sub(q, p0);
        let dl = v_dot(d, d).sqrt();
        if dl < tol {
            return true;
        }
        return r.iter().all(|p| {
            let c = v_cross(d, v_sub(*p, p0));
            v_dot(c, c).sqrt() / dl <= tol
        });
    }
    let u = [n[0] / len, n[1] / len, n[2] / len];
    r.iter().all(|p| v_dot(v_sub(*p, r[0]), u).abs() <= tol)
}

/// The faces of a loft body: the two caps, and one patch for each pair of neighbouring
/// sections and each pair of points. The sections must run counter-clockwise seen along the
/// loft (as in [`Body::Loft`]).
pub fn loft_faces(sections: &[Vec<[f64; 3]>]) -> Vec<LoftFace> {
    let mut faces = Vec::new();
    let (Some(first), Some(last)) = (sections.first(), sections.last()) else {
        return faces;
    };
    faces.push(LoftFace::Cap(first.iter().rev().copied().collect()));
    faces.push(LoftFace::Cap(last.clone()));
    for w in sections.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        let m = a.len();
        for i in 0..m {
            let j = (i + 1) % m;
            let corners = [a[i], a[j], b[j], b[i]];
            faces.push(LoftFace::Patch {
                corners,
                planar: is_flat(&corners, 1e-9),
            });
        }
    }
    faces
}

/// Checks the numbers of a spiral step (proposal 0063) and returns it. Refused, naming the
/// reason: a number that is not finite; `inner` not above 0 or not below `outer`; an `angle`
/// of 0 or of more than 360 degrees; a `top` that is not above both heights of the underside
/// by at least 1e-9 m.
pub fn spiral_step_check(
    center: [f64; 2],
    inner: f64,
    outer: f64,
    start: f64,
    angle: f64,
    top: f64,
    bottom: [f64; 2],
) -> Result<Body, String> {
    let all = [
        center[0], center[1], inner, outer, start, angle, top, bottom[0], bottom[1],
    ];
    if all.iter().any(|x| !x.is_finite()) {
        return Err("a number is not finite".into());
    }
    if inner <= 0.0 || inner >= outer {
        return Err(format!(
            "the radii need 0 < inner < outer, got inner {inner} and outer {outer}"
        ));
    }
    if angle == 0.0 || angle.abs() > 360.0 {
        return Err(format!(
            "the angle must be above 0 and at most 360 degrees (either way), got {angle}"
        ));
    }
    if top - bottom[0] < 1e-9 || top - bottom[1] < 1e-9 {
        return Err(format!(
            "the top ({top}) must be above both heights of the underside ({} and {})",
            bottom[0], bottom[1]
        ));
    }
    Ok(Body::SpiralStep {
        center,
        inner,
        outer,
        start,
        angle,
        top,
        bottom,
    })
}

/// A point of a spiral step: at radius `r`, a share `f` (0 to 1) of the way round, and height
/// `z`.
pub fn spiral_step_point(b: &Body, r: f64, f: f64, z: f64) -> Option<[f64; 3]> {
    let Body::SpiralStep {
        center,
        start,
        angle,
        ..
    } = b
    else {
        return None;
    };
    let a = (start + angle * f).to_radians();
    Some([center[0] + r * a.cos(), center[1] + r * a.sin(), z])
}

impl Body {
    /// Whether the body is or holds a spiral step (proposal 0063), which only a move, a turn
    /// about a vertical axis and a mirror in a vertical plane may carry.
    pub fn has_spiral_step(&self) -> bool {
        match self {
            Body::SpiralStep { .. } => true,
            Body::Union { of } => of.iter().any(Body::has_spiral_step),
            Body::Difference { from, minus } => {
                from.has_spiral_step() || minus.iter().any(Body::has_spiral_step)
            }
            _ => false,
        }
    }
}

/// Whether an affine map keeps the vertical: up stays up, and horizontal lengths stay as they
/// are (a move, a turn about a vertical axis, a mirror in a vertical plane).
pub fn keeps_vertical(f: &impl Fn([f64; 3]) -> [f64; 3]) -> bool {
    let o = f([0.0; 3]);
    let d = |p: [f64; 3]| {
        let q = f(p);
        [q[0] - o[0], q[1] - o[1], q[2] - o[2]]
    };
    let (ex, ey, ez) = (d([1.0, 0.0, 0.0]), d([0.0, 1.0, 0.0]), d([0.0, 0.0, 1.0]));
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    near(ez[0], 0.0)
        && near(ez[1], 0.0)
        && near(ez[2], 1.0)
        && near(ex[2], 0.0)
        && near(ey[2], 0.0)
        && near(ex[0].hypot(ex[1]), 1.0)
        && near(ey[0].hypot(ey[1]), 1.0)
        && near(ex[0] * ey[0] + ex[1] * ey[1], 0.0)
}

/// The volume of a polyhedron, exactly (proposal 0060): by the divergence theorem, a third of
/// the sum over the faces of the area vector of the face (outer loop minus the holes) dotted
/// with one of its points. Faces that look outwards give a positive volume.
pub fn flat_solid_volume(faces: &[PolyFace]) -> f64 {
    faces
        .iter()
        .filter_map(|f| f.outer.first().map(|&p| v_dot(p, f.area_vector())))
        .sum::<f64>()
        / 3.0
}

/// The volume of a polyhedron, exactly (proposal 0060): by the divergence theorem, a third of
/// the sum over the faces of the area vector of the face dotted with one of its points. Faces
/// that look outwards give a positive volume.
pub fn polyhedron_volume(faces: &[Vec<[f64; 3]>]) -> f64 {
    faces
        .iter()
        .filter_map(|r| r.first().map(|&p| v_dot(p, area_vector(r))))
        .sum::<f64>()
        / 3.0
}

/// Checks the faces of a polyhedron (proposal 0060) and returns them with a closing point
/// equal to the first dropped. The reason names the face (from 1) it is about. Refused: a loop
/// of fewer than three distinct points (closer than 1e-9 m are one point) or with no area; a
/// face that is not flat to 1e-9 m; an open shell, or an edge used twice the same way or by
/// three faces (every directed edge needs its reverse in exactly one other face); a volume
/// that is not above 1e-12 m3 (faces that look inwards).
pub fn polyhedron_check(faces: &[Vec<[f64; 3]>]) -> Result<Vec<Vec<[f64; 3]>>, String> {
    const TOL: f64 = 1e-9;
    if faces.len() < 4 {
        return Err(format!(
            "a closed solid has at least 4 faces, got {}",
            faces.len()
        ));
    }
    let same = |a: [f64; 3], b: [f64; 3]| dist(a, b) < TOL;
    let mut out: Vec<Vec<[f64; 3]>> = Vec::new();
    for (i, f) in faces.iter().enumerate() {
        let mut r = f.clone();
        if r.len() > 1 && same(r[0], r[r.len() - 1]) {
            r.pop();
        }
        for a in 0..r.len() {
            for b in a + 1..r.len() {
                if same(r[a], r[b]) {
                    return Err(format!(
                        "face {}: points {} and {} are the same point",
                        i + 1,
                        a + 1,
                        b + 1
                    ));
                }
            }
        }
        if r.len() < 3 {
            return Err(format!(
                "face {}: a loop needs at least 3 distinct points, got {}",
                i + 1,
                r.len()
            ));
        }
        let n = area_vector(&r);
        if v_dot(n, n).sqrt() < 1e-12 {
            return Err(format!("face {}: the points are on a line, no area", i + 1));
        }
        if !is_flat(&r, TOL) {
            return Err(format!(
                "face {}: not flat (a point is more than 1e-9 m off its plane)",
                i + 1
            ));
        }
        out.push(r);
    }
    // Weld the points: the index of the first point within TOL.
    let mut verts: Vec<[f64; 3]> = Vec::new();
    let mut id = |p: [f64; 3]| -> usize {
        match verts.iter().position(|&q| same(p, q)) {
            Some(k) => k,
            None => {
                verts.push(p);
                verts.len() - 1
            }
        }
    };
    let mut edges: std::collections::BTreeMap<(usize, usize), (usize, usize)> =
        std::collections::BTreeMap::new();
    for (i, r) in out.iter().enumerate() {
        let ids: Vec<usize> = r.iter().map(|&p| id(p)).collect();
        for k in 0..ids.len() {
            let e = (ids[k], ids[(k + 1) % ids.len()]);
            if let Some((other, _)) = edges.insert(e, (i, k)) {
                return Err(format!(
                    "faces {} and {} run the same way along an edge (a face is doubled or looks inwards)",
                    other + 1,
                    i + 1
                ));
            }
        }
    }
    for (&(a, b), &(i, k)) in &edges {
        if !edges.contains_key(&(b, a)) {
            return Err(format!(
                "the shell is open: edge {} of face {} has no face on its other side",
                k + 1,
                i + 1
            ));
        }
    }
    let volume = polyhedron_volume(&out);
    if volume < -1e-12 {
        return Err(
            "the faces look inwards: counter-clockwise seen from outside is required (volume would be negative)"
                .into(),
        );
    }
    if volume <= 1e-12 {
        return Err("the solid has no volume".into());
    }
    Ok(out)
}

/// The volume of a loft body, exactly (proposal 0027): by the divergence theorem, a third of
/// the sum over the faces of the integral of `p · n dA`. A flat cap gives its area vector
/// dotted with one of its points; a bilinear patch with corners `p00`, `p10`, `p01` and `p11`
/// gives `p00·(a×b) + ½ p00·(a×c) + ½ p00·(c×b) − ¼ (a×b)·c` for `a = p10 − p00`,
/// `b = p01 − p00` and `c = p11 − p10 − p01 + p00`.
pub fn loft_volume(sections: &[Vec<[f64; 3]>]) -> f64 {
    let mut three_v = 0.0;
    for face in loft_faces(sections) {
        match face {
            LoftFace::Cap(r) => {
                if let Some(&p) = r.first() {
                    three_v += v_dot(p, area_vector(&r));
                }
            }
            LoftFace::Patch { corners, .. } => {
                let [p00, p10, p11, p01] = corners;
                let a = v_sub(p10, p00);
                let b = v_sub(p01, p00);
                let c = v_sub(v_sub(p11, p10), v_sub(p01, p00));
                let ab = v_cross(a, b);
                three_v += v_dot(p00, ab)
                    + 0.5 * v_dot(p00, v_cross(a, c))
                    + 0.5 * v_dot(p00, v_cross(c, b))
                    - 0.25 * v_dot(ab, c);
            }
        }
    }
    three_v / 3.0
}

/// The exact meaning of a geometry value.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Exact {
    /// A region in a plane.
    Profile {
        /// Plane.
        #[serde(serialize_with = "plane_name")]
        plane: Plane,
        /// The region.
        profile: Profile,
    },
    /// Open curves in a plane (z = 0 in plane coordinates).
    Curves {
        /// Plane.
        #[serde(serialize_with = "plane_name")]
        plane: Plane,
        /// The curves.
        curves: Vec<NurbsCurve>,
    },
    /// A solid.
    Body {
        /// The solid.
        body: Body,
    },
}

fn plane_name<S: serde::Serializer>(p: &Plane, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(match p {
        Plane::Xy => "xy",
        Plane::Xz => "xz",
        Plane::Yz => "yz",
        Plane::Profile => "profile",
    })
}

/// The volume of an upright extrusion with curved edges (a wall along lines and arcs) less
/// cutters that are upright boxes (its openings), or `None` where the body or a cutter is
/// something else (proposal 0026). A cutter is an upright box when its volume is the area of
/// its plan outline times its height. The volume taken out is the area its plan outline shares
/// with the body's plan, times the height they share; the straight sides of an opening meet
/// the body's outline at points, so the arcs are cut into 8192 chords for that, which keeps
/// the error below 1e-8 m³ for walls of a few metres. Cutters are taken not to overlap.
fn curved_prism_minus_boxes(from: &Body, minus: &[Body]) -> Option<f64> {
    use geo::{Area, BooleanOps, ConvexHull, LineString, MultiPoint, Polygon};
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
    let facets = outer.faceted(8192);
    let plan = Polygon::new(
        LineString::from(
            facets
                .0
                .iter()
                .map(|c| (c.points[0][0], c.points[0][1]))
                .collect::<Vec<_>>(),
        ),
        Vec::new(),
    );
    let mut taken = 0.0;
    for m in minus {
        // The pieces of one cutter together: an upright box has the volume of its plan outline
        // times its height.
        let pieces = crate::convex::from_body(m)?;
        let pts: Vec<(f64, f64)> = pieces
            .iter()
            .flat_map(|c| c.points().map(|p| (p[0], p[1])))
            .collect();
        let hull = MultiPoint::from(pts).convex_hull();
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in pieces.iter().flat_map(|c| c.points()) {
            lo = lo.min(p[2]);
            hi = hi.max(p[2]);
        }
        let volume: f64 = pieces.iter().map(crate::convex::Convex::volume).sum();
        if (volume - hull.unsigned_area() * (hi - lo)).abs() > 1e-9 {
            return None;
        }
        let z = (hi.min(z1) - lo.max(z0)).max(0.0);
        taken += plan.intersection(&hull).unsigned_area() * z;
    }
    Some(from.volume() - taken)
}

/// The volume a curved cutter takes out of a body made of convex `pieces`: a revolution (a cone
/// wedge, say) shares with each piece what the theorem of Pappus and the piece's planes give;
/// any other curved cutter must pass right through, as in [`through_volume`].
fn curved_cut_volume(
    from: &Body,
    pieces: &[crate::convex::Convex],
    cutter: &Body,
) -> Result<f64, String> {
    if matches!(cutter, Body::Revolution { .. }) {
        return crate::arc_cut::revolution_inside_volume(cutter, pieces);
    }
    through_or_cylinder(from, pieces, cutter)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed solid of flat faces: the wedge 4 x 2 m in plan, 1 m thick at x = 0 and 1.2 m at
    /// x = 4 (a roof that falls 0.05 along x), as a `FlatSolid`.
    fn falling_slab() -> Body {
        let p = |x: f64, y: f64, z: f64| [x, y, z];
        let (h0, h1) = (1.0, 1.2);
        Body::FlatSolid {
            faces: vec![
                PolyFace::new(vec![
                    p(0.0, 0.0, 0.0),
                    p(0.0, 2.0, 0.0),
                    p(4.0, 2.0, 0.0),
                    p(4.0, 0.0, 0.0),
                ]),
                PolyFace::new(vec![
                    p(0.0, 0.0, h0),
                    p(4.0, 0.0, h1),
                    p(4.0, 2.0, h1),
                    p(0.0, 2.0, h0),
                ]),
                PolyFace::new(vec![
                    p(0.0, 0.0, 0.0),
                    p(4.0, 0.0, 0.0),
                    p(4.0, 0.0, h1),
                    p(0.0, 0.0, h0),
                ]),
                PolyFace::new(vec![
                    p(4.0, 0.0, 0.0),
                    p(4.0, 2.0, 0.0),
                    p(4.0, 2.0, h1),
                    p(4.0, 0.0, h1),
                ]),
                PolyFace::new(vec![
                    p(4.0, 2.0, 0.0),
                    p(0.0, 2.0, 0.0),
                    p(0.0, 2.0, h0),
                    p(4.0, 2.0, h1),
                ]),
                PolyFace::new(vec![
                    p(0.0, 2.0, 0.0),
                    p(0.0, 0.0, 0.0),
                    p(0.0, 0.0, h0),
                    p(0.0, 2.0, h0),
                ]),
            ],
        }
    }

    #[test]
    fn a_flat_solid_cut_by_a_box_loses_only_what_the_box_shares_with_it() {
        // Whole: 8 m2 x 1.1 m (mean height) = 8.8 m3. A box 1 x 1 m in plan from z = 1.1 up to
        // 3 m, at x from 1 to 2 (the top there is 1.05 to 1.1): it shares the part of the solid
        // above 1.1 - nothing, since the top is at most 1.1 there: the volume is unchanged.
        let slab = falling_slab();
        assert!((slab.volume() - 8.8).abs() < 1e-9);
        let high = Body::cuboid([1.0, 0.5, 1.1], [2.0, 1.5, 3.0]);
        let cut = Body::Difference {
            from: Box::new(slab.clone()),
            minus: vec![high],
        };
        assert!((cut.volume() - 8.8).abs() < 1e-9, "{}", cut.volume());
        // A box through it, 1 x 1 m in plan at x from 1 to 2: the solid there is 1.05 to 1.1 high
        // on average 1.075 over the 1 m of x: 1.075 m3 taken.
        let through = Body::cuboid([1.0, 0.5, -1.0], [2.0, 1.5, 3.0]);
        let cut = Body::Difference {
            from: Box::new(slab),
            minus: vec![through],
        };
        assert!(
            (cut.volume() - (8.8 - 1.075)).abs() < 1e-9,
            "{}",
            cut.volume()
        );
    }

    #[test]
    fn the_surface_of_an_extrusion_is_its_caps_and_sides() {
        let b = Body::cuboid([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]);
        assert!((b.surface_area().unwrap() - 2.0 * (2.0 + 3.0 + 6.0)).abs() < 1e-9);
        // A round pipe: radius 0.5, hole radius 0.25, 2 m long.
        let pipe = Body::Extrusion {
            outer: Loop::circle([0.0, 0.0], 0.5, 0.0),
            holes: vec![Loop::circle([0.0, 0.0], 0.25, 0.0)],
            direction: [0.0, 0.0, 2.0],
        };
        let pi = std::f64::consts::PI;
        let want = 2.0 * pi * (0.25 - 0.0625) + 2.0 * pi * (0.5 + 0.25) * 2.0;
        assert!((pipe.surface_area().unwrap() - want).abs() < 1e-6);
        // A slanted extrusion with curved edges, and a union, are not measured.
        let slanted = Body::Extrusion {
            outer: Loop::circle([0.0, 0.0], 0.5, 0.0),
            holes: vec![],
            direction: [1.0, 0.0, 2.0],
        };
        assert!(slanted.surface_area().is_none());
        assert!(Body::Union { of: vec![b] }.surface_area().is_none());
    }

    #[test]
    fn a_cutter_with_a_hole_in_it_takes_out_only_what_it_holds() {
        // A cutter 4 long with a hole through it from 0.5 to 1.0, and a board 2 long inside
        // its span: the board is left where the hole is (opo-rs#384).
        let cube = |x0: f64, x1: f64| Body::Extrusion {
            outer: Loop::polygon(&[
                [x0, 0.0, 0.0],
                [x1, 0.0, 0.0],
                [x1, 1.0, 0.0],
                [x0, 1.0, 0.0],
            ]),
            holes: Vec::new(),
            direction: [0.0, 0.0, 1.0],
        };
        let cutter = Body::Difference {
            from: Box::new(cube(-1.0, 3.0)),
            minus: vec![cube(0.5, 1.0)],
        };
        let out = Body::Difference {
            from: Box::new(cube(0.0, 2.0)),
            minus: vec![cutter],
        };
        assert!((out.exact_volume().unwrap() - 0.5).abs() < 1e-9);
        assert!((out.volume() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_board_cut_by_a_round_ring_loses_only_what_is_in_the_ring() {
        // A 1.2 x 0.3 x 0.05 m board across a ring of radius 2.9 to 3.2 (a curved wall): by a
        // fine grid the board loses the part inside the ring.
        let board = Body::cuboid([2.4, -0.15, 0.0], [3.6, 0.15, 0.05]);
        let ring = Body::Difference {
            from: Box::new(Body::Extrusion {
                outer: Loop::circle([0.0, 0.0], 3.2, -0.5),
                holes: vec![],
                direction: [0.0, 0.0, 1.0],
            }),
            minus: vec![Body::Extrusion {
                outer: Loop::circle([0.0, 0.0], 2.9, -0.6),
                holes: vec![],
                direction: [0.0, 0.0, 1.2],
            }],
        };
        let n = 3000;
        let (dx, dy) = (1.2 / n as f64, 0.3 / n as f64);
        let mut inside = 0.0;
        for i in 0..n {
            for j in 0..n {
                let (x, y) = (2.4 + (i as f64 + 0.5) * dx, -0.15 + (j as f64 + 0.5) * dy);
                let d = (x * x + y * y).sqrt();
                if (2.9..=3.2).contains(&d) {
                    inside += dx * dy;
                }
            }
        }
        let want = 1.2 * 0.3 * 0.05 - inside * 0.05;
        let v = Body::Difference {
            from: Box::new(board),
            minus: vec![ring],
        }
        .volume();
        assert!((v - want).abs() < 2e-6, "got {v}, want {want}");
    }

    #[test]
    fn a_round_hole_over_the_crossing_of_two_slots_loses_only_what_is_left() {
        // A 6 x 4 x 0.015 m tile layer with two 3 mm slots crossing at (3, 2), and a round
        // hole of radius 0.1 m over the crossing. The joints hold no tile, so the hole takes
        // out the circle less the two strips (each a circle segment band) added back once.
        let tile = Body::cuboid([0.0, 0.0, 0.0], [6.0, 4.0, 0.015]);
        let slot_x = Body::cuboid([-0.1, 1.9985, -0.1], [6.1, 2.0015, 0.2]);
        let slot_y = Body::cuboid([2.9985, -0.1, -0.1], [3.0015, 4.1, 0.2]);
        let hole = Body::Extrusion {
            outer: Loop::circle([3.0, 2.0], 0.1, -0.05),
            holes: vec![],
            direction: [0.0, 0.0, 0.1],
        };
        let cut = Body::Difference {
            from: Box::new(Body::Difference {
                from: Box::new(tile),
                minus: vec![slot_x, slot_y],
            }),
            minus: vec![hole],
        };
        let (r, h) = (0.1_f64, 0.0015_f64);
        let band = 2.0 * (h * (r * r - h * h).sqrt() + r * r * (h / r).asin());
        let area = std::f64::consts::PI * r * r - (2.0 * band - 4.0 * h * h);
        let slots = 6.0 * 0.003 * 0.015 + 4.0 * 0.003 * 0.015 - 0.003 * 0.003 * 0.015;
        let want = 6.0 * 4.0 * 0.015 - slots - area * 0.015;
        let v = cut.exact_volume().unwrap();
        assert!((v - want).abs() < 1e-8, "{v} {want}");
    }

    #[test]
    fn a_wall_with_a_round_and_a_square_opening_is_measured_quickly() {
        // A 12 x 0.3 x 3 m wall; a round opening (radius 0.5, axis across the wall) and a
        // square one beside it, as one cutter. Faceted into hundreds of slices, cutting the
        // wall by each in turn took seconds; the volume is the sum, in well under one.
        let wall = Body::cuboid([0.0, 0.0, 0.0], [12.0, 0.3, 3.0]);
        let round = Body::Extrusion {
            outer: Loop::circle([6.0, 1.5], 0.5, -0.1),
            holes: vec![],
            direction: [0.0, 0.0, 0.5],
        }
        // (x, y, z) to (x, z, y): the axis runs across the wall.
        .mapped(&|p| [p[0], p[2], p[1]]);
        let square = Body::cuboid([8.0, -0.1, 0.5], [9.0, 0.4, 2.0]);
        let cut = Body::Difference {
            from: Box::new(wall),
            minus: vec![Body::Union {
                of: vec![round, square],
            }],
        };
        let want = 12.0 * 0.3 * 3.0 - std::f64::consts::PI * 0.25 * 0.3 - 1.0 * 0.3 * 1.5;
        let start = std::time::Instant::now();
        let v = cut.volume();
        assert!(start.elapsed().as_secs_f64() < 1.0, "{:?}", start.elapsed());
        assert!((v - want).abs() < 1e-5 * want, "{v} {want}");
    }

    /// A unit cube as a loft body: the square at z = 0 and at z = 1, counter-clockwise
    /// seen along the loft.
    fn cube_loft() -> Body {
        let sq = |z: f64| vec![[0.0, 0.0, z], [1.0, 0.0, z], [1.0, 1.0, z], [0.0, 1.0, z]];
        Body::Loft {
            sections: vec![sq(0.0), sq(1.0)],
        }
    }

    #[test]
    fn a_loft_body_of_a_cube_has_volume_one_and_survives_a_mirror() {
        let cube = cube_loft();
        assert!((cube.volume() - 1.0).abs() < 1e-12);
        let mirror = [
            [-1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        // Moved and mirrored, the volume is still positive (the sections are reversed).
        let m = cube.transformed(&mirror);
        assert!((m.volume() - 1.0).abs() < 1e-12, "{}", m.volume());
        let m = cube.mapped(&|p| [-p[0], p[1], p[2]]);
        assert!((m.volume() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_twisted_loft_volume_matches_numerical_integration() {
        // A square at z = 0 and the same square turned by 25 degrees about its centre and
        // lifted by 1: the four side faces are twisted. The slice at parameter t is the
        // polygon of the blended corners (a quadratic area), so Simpson's rule is exact.
        let square = |turn: f64, z: f64| -> Vec<[f64; 3]> {
            let (s, c) = turn.to_radians().sin_cos();
            [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]
                .iter()
                .map(|p| [p[0] * c - p[1] * s, p[0] * s + p[1] * c, z])
                .collect()
        };
        let (a, b) = (square(0.0, 0.0), square(25.0, 1.0));
        let slice = |t: f64| {
            let ring: Vec<[f64; 3]> = a
                .iter()
                .zip(&b)
                .map(|(p, q)| [p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1]), 0.0])
                .collect();
            area_vector(&ring)[2]
        };
        let want = (slice(0.0) + 4.0 * slice(0.5) + slice(1.0)) / 6.0;
        let body = Body::Loft {
            sections: vec![a, b],
        };
        assert!(
            (body.volume() - want).abs() < 1e-12,
            "{} vs {want}",
            body.volume()
        );
        assert!(want < 1.0 && want > 0.9, "{want}");
    }

    #[test]
    fn a_transformed_body_keeps_its_direction_exact() {
        // opo-rs#73: a rotation about z plus a far move leaves (0, 0, h) untouched.
        let b = Body::cuboid([0.0, 0.0, 0.0], [1.0, 0.2, 2.1]);
        let (s, c) = 0.7_f64.sin_cos();
        let m = [
            [c, -s, 0.0, 1234.567],
            [s, c, 0.0, -89.01],
            [0.0, 0.0, 1.0, 3.3],
        ];
        let Body::Extrusion { direction, .. } = b.transformed(&m) else {
            panic!("an extrusion")
        };
        assert_eq!(direction, [0.0, 0.0, 2.1]);
        // The same map as a closure gives the same points.
        let f = |p: [f64; 3]| {
            [
                c * p[0] - s * p[1] + 1234.567,
                s * p[0] + c * p[1] - 89.01,
                p[2] + 3.3,
            ]
        };
        let (Body::Extrusion { outer: a, .. }, Body::Extrusion { outer: b2, .. }) =
            (b.transformed(&m), b.mapped(&f))
        else {
            panic!("extrusions")
        };
        assert_eq!(a, b2);
        // A mirror reverses the loop, as mapped does.
        let mirror = [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        assert!(turn(&b) > 0.0 && turn(&b.transformed(&mirror)) > 0.0);
    }

    /// Twice the signed area of an extrusion's outer loop in plan, from its corners.
    fn turn(b: &Body) -> f64 {
        let Body::Extrusion { outer, .. } = b else {
            panic!("an extrusion")
        };
        let p: Vec<_> = outer.0.iter().map(|c| c.points[0]).collect();
        (0..p.len())
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum()
    }

    #[test]
    fn a_mirrored_body_keeps_its_loops_turning_the_same_way() {
        let b = Body::cuboid([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]);
        assert!(turn(&b) > 0.0);
        let m = b.mapped(&|p| [-p[0], p[1], p[2]]);
        assert!(turn(&m) > 0.0, "mirrored, the loop is reversed");
        let r = b.mapped(&|p| [-p[0], -p[1], p[2]]);
        assert!(turn(&r) > 0.0, "a half turn is not a mirror");
    }

    #[test]
    fn an_arc_lies_on_its_circle() {
        for sweep in [
            0.3,
            std::f64::consts::FRAC_PI_2,
            2.0,
            -2.5,
            std::f64::consts::TAU,
        ] {
            let a = NurbsCurve::arc([1.0, 2.0], 0.5, 0.4, sweep, 0.0);
            assert_eq!(a.knots.len(), a.points.len() + 3);
            let end = *a.knots.last().unwrap();
            assert!((end - sweep.abs()).abs() < 1e-12);
            for k in 0..=20 {
                let p = a.point_at(end * k as f64 / 20.0);
                let r = ((p[0] - 1.0).powi(2) + (p[1] - 2.0).powi(2)).sqrt();
                assert!((r - 0.5).abs() < 1e-12, "sweep {sweep}: r {r}");
            }
            let (_, e) = a.ends();
            let t = 0.4 + sweep;
            assert!((e[0] - (1.0 + 0.5 * t.cos())).abs() < 1e-12);
        }
        assert_eq!(Loop::circle([0.0, 0.0], 1.0, 0.0).0[0].points.len(), 9);
    }

    #[test]
    fn a_reversed_curve_runs_back() {
        let a = NurbsCurve::arc([0.0, 0.0], 1.0, 0.0, 1.0, 0.0);
        let (s, e) = a.ends();
        let (rs, re) = a.reversed().ends();
        assert!(dist(s, re) < 1e-12 && dist(e, rs) < 1e-12);
    }

    #[test]
    fn a_mirrored_profile_keeps_its_outer_loop_counter_clockwise() {
        let p = Profile::Area {
            outer: Loop::polygon(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]),
            holes: vec![],
        };
        let Profile::Area { outer, .. } = p.mapped(&|q| [-q[0], q[1], q[2]]) else {
            panic!()
        };
        let pts: Vec<_> = outer.0.iter().map(|c| c.points[0]).collect();
        let area: f64 = (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum();
        assert!(area > 0.0);
    }

    #[test]
    fn a_profile_extruded_in_the_xz_plane_goes_along_y() {
        let p = Profile::polygons(&MultiPolygon(vec![Polygon::new(
            vec![(0.0, 0.0), (1.0, 0.0), (1.0, 2.0), (0.0, 2.0)].into(),
            vec![],
        )]));
        let Some(Body::Extrusion {
            outer, direction, ..
        }) = p.extruded(Plane::Xz, 0.1, 0.3)
        else {
            panic!()
        };
        assert!((direction[1] - 0.2).abs() < 1e-12 && direction[0] == 0.0);
        assert!(outer.0.iter().all(|c| (c.points[0][1] - 0.1).abs() < 1e-12));
        let c = Body::cylinder([0.0; 3], [0.0, 0.0, 2.0], 0.1).unwrap();
        let Body::Extrusion { outer, .. } = c else {
            panic!()
        };
        assert!(outer.0[0].points.iter().all(|p| p[2].abs() < 1e-12));
    }

    #[test]
    fn the_profile_of_polygons_drops_points_a_few_nanometres_apart() {
        // Polygon operations leave such points; edges that short make some kernels (IfcOpenShell)
        // fail to mesh the solid.
        let shape = MultiPolygon(vec![Polygon::new(
            geo::LineString::from(vec![
                (0.0, 0.0),
                (1.0, 0.0),
                (1.0 + 4e-9, 1e-9),
                (1.0, 1.0),
                (0.0, 1.0),
                (0.0, 0.0),
            ]),
            vec![],
        )]);
        let Profile::Area { outer, .. } = Profile::polygons(&shape) else {
            panic!("one area");
        };
        assert_eq!(outer.0.len(), 4);
        for c in &outer.0 {
            let (a, b) = (c.points[0], c.points[1]);
            assert!((a[0] - b[0]).hypot(a[1] - b[1]) > 1e-6);
        }
    }
}

#[cfg(test)]
mod cone_wedge_tests {
    use super::*;

    /// A wall cut by the wedge of a cone: the volume is the wall less the grid-measured wedge.
    #[test]
    fn a_box_cut_by_a_cone_wedge_is_exact() {
        let wall = Body::cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        // Space above the cone z = 1 − r/2, a quarter turn from +x to +y.
        let pts = [
            [0.0, 0.0, 1.0],
            [2.0, 0.0, 0.0],
            [2.0, 0.0, 3.0],
            [0.0, 0.0, 3.0],
        ];
        let wedge = Body::Revolution {
            outer: Loop::polygon(&pts),
            holes: vec![],
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise: 0.0,
        };
        let cut = Body::Difference {
            from: Box::new(wall),
            minus: vec![wedge],
        };
        let got = cut.exact_volume().unwrap();
        // Midpoint grid of the removed height max(0, z − (1 − r/2)) over the unit square.
        let n = 2000;
        let mut removed = 0.0;
        for i in 0..n {
            for j in 0..n {
                let (x, y) = ((i as f64 + 0.5) / n as f64, (j as f64 + 0.5) / n as f64);
                let top = 1.0 - (x * x + y * y).sqrt() / 2.0;
                removed += (1.0 - top).clamp(0.0, 1.0);
            }
        }
        removed /= (n * n) as f64;
        assert!(
            (got - (1.0 - removed)).abs() < 1e-5,
            "{got} vs {}",
            1.0 - removed
        );
    }

    /// A cone wedge and a straight cutter that share space: the space is taken once, exactly.
    #[test]
    fn a_cone_wedge_that_shares_space_with_a_straight_cutter_is_exact() {
        let wedge = |h: f64| Body::Revolution {
            outer: Loop::polygon(&[
                [0.0, 0.0, 1.0],
                [2.0, 0.0, 0.0],
                [2.0, 0.0, h],
                [0.0, 0.0, h],
            ]),
            holes: vec![],
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise: 0.0,
        };
        // A body 2 high with everything above 0.8 cut off, and the cone cut too.
        let both = Body::Difference {
            from: Box::new(Body::cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 2.0])),
            minus: vec![Body::cuboid([-1.0, -1.0, 0.8], [3.0, 3.0, 2.0]), wedge(3.0)],
        };
        // The same, with the body 0.8 high to begin with.
        let low = Body::Difference {
            from: Box::new(Body::cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 0.8])),
            minus: vec![wedge(3.0)],
        };
        let (a, b) = (both.exact_volume().unwrap(), low.exact_volume().unwrap());
        assert!((a - b).abs() < 1e-9, "{a} vs {b}");
        assert!(a < 0.8 - 1e-3);
    }

    /// The six faces of a box of `dx` x `dy` x `dz` from the origin, outward.
    fn cube_faces(dx: f64, dy: f64, dz: f64) -> Vec<Vec<[f64; 3]>> {
        let p = |x: f64, y: f64, z: f64| [x * dx, y * dy, z * dz];
        vec![
            vec![p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)], // bottom
            vec![p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)], // top
            vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)], // y = 0
            vec![p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)], // x = 1
            vec![p(1., 1., 0.), p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.)], // y = 1
            vec![p(0., 1., 0.), p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.)], // x = 0
        ]
    }

    #[test]
    fn a_unit_cube_polyhedron_has_volume_one() {
        let f = polyhedron_check(&cube_faces(1.0, 1.0, 1.0)).unwrap();
        assert!((Body::Polyhedron { faces: f }.volume() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_triangular_prism_has_volume_twelve() {
        // Triangle with legs 3 and 4 (area 6), 2 m high.
        let (a, b, c) = ([0., 0.], [3., 0.], [0., 4.]);
        let at = |p: [f64; 2], z: f64| [p[0], p[1], z];
        let faces = vec![
            vec![at(a, 0.), at(c, 0.), at(b, 0.)],
            vec![at(a, 2.), at(b, 2.), at(c, 2.)],
            vec![at(a, 0.), at(b, 0.), at(b, 2.), at(a, 2.)],
            vec![at(b, 0.), at(c, 0.), at(c, 2.), at(b, 2.)],
            vec![at(c, 0.), at(a, 0.), at(a, 2.), at(c, 2.)],
        ];
        let f = polyhedron_check(&faces).unwrap();
        assert!((Body::Polyhedron { faces: f }.volume() - 12.0).abs() < 1e-12);
    }

    #[test]
    fn a_square_pyramid_has_volume_four() {
        let apex = [1., 1., 3.];
        let faces = vec![
            vec![[0., 0., 0.], [0., 2., 0.], [2., 2., 0.], [2., 0., 0.]],
            vec![[0., 0., 0.], [2., 0., 0.], apex],
            vec![[2., 0., 0.], [2., 2., 0.], apex],
            vec![[2., 2., 0.], [0., 2., 0.], apex],
            vec![[0., 2., 0.], [0., 0., 0.], apex],
        ];
        let f = polyhedron_check(&faces).unwrap();
        assert!((Body::Polyhedron { faces: f }.volume() - 4.0).abs() < 1e-12);
    }

    #[test]
    fn a_polyhedron_that_is_open_looks_inwards_or_is_bent_is_refused() {
        let cube = cube_faces(1.0, 1.0, 1.0);
        // An open shell: no top.
        let mut open = cube.clone();
        open.remove(1);
        let e = polyhedron_check(&open).unwrap_err();
        assert!(e.contains("open") || e.contains("at least 4"), "{e}");
        let mut open = cube.clone();
        open.remove(1);
        open.push(vec![[5., 5., 5.], [6., 5., 5.], [5., 6., 5.]]);
        assert!(polyhedron_check(&open).unwrap_err().contains("open"));
        // Every face reversed: inward.
        let inward: Vec<Vec<[f64; 3]>> = cube
            .iter()
            .map(|f| f.iter().rev().copied().collect())
            .collect();
        assert!(polyhedron_check(&inward).unwrap_err().contains("inwards"));
        // One face reversed: two faces run the same way along an edge.
        let mut one = cube.clone();
        one[1].reverse();
        assert!(polyhedron_check(&one).unwrap_err().contains("same way"));
        // A face doubled.
        let mut twice = cube.clone();
        twice.push(cube[0].clone());
        assert!(polyhedron_check(&twice).is_err());
        // A bent face.
        let mut bent = cube.clone();
        bent[1][2][2] += 1e-6;
        assert!(polyhedron_check(&bent).unwrap_err().contains("not flat"));
        // A loop of two points, and one on a line.
        let mut two = cube.clone();
        two[0] = vec![[0., 0., 0.], [1., 0., 0.]];
        assert!(polyhedron_check(&two).unwrap_err().contains("face 1"));
        let mut line = cube;
        line[0] = vec![[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]];
        assert!(polyhedron_check(&line).unwrap_err().contains("line"));
    }

    #[test]
    fn a_closing_point_is_dropped_and_a_mirror_keeps_the_faces_outward() {
        let mut faces = cube_faces(1.0, 2.0, 3.0);
        let first = faces[0][0];
        faces[0].push(first);
        let f = polyhedron_check(&faces).unwrap();
        assert_eq!(f[0].len(), 4);
        let body = Body::Polyhedron { faces: f };
        assert!((body.volume() - 6.0).abs() < 1e-12);
        let m = body.mapped_with(&|p| [-p[0], p[1], p[2]], &|v| [-v[0], v[1], v[2]]);
        let Body::Polyhedron { faces } = &m else {
            panic!()
        };
        assert!((m.volume() - 6.0).abs() < 1e-12);
        assert!(polyhedron_check(faces).is_ok());
    }

    fn example_step() -> Body {
        spiral_step_check([0.0, 0.0], 0.05, 0.8, 0.0, 24.0, 0.34, [0.02, 0.19]).unwrap()
    }

    #[test]
    fn a_spiral_step_has_the_volume_of_proposal_0063() {
        let v = example_step().volume();
        assert!((v - 0.031377).abs() < 1e-6, "{v}");
        // A quarter of a thick ring, flat underside: (r2^2 - r1^2) / 2 * pi/2 * thickness.
        let flat = spiral_step_check([1.0, 2.0], 0.5, 1.5, 10.0, 90.0, 1.0, [0.5, 0.5]).unwrap();
        let want = (1.5f64 * 1.5 - 0.25) / 2.0 * std::f64::consts::FRAC_PI_2 * 0.5;
        assert!((flat.volume() - want).abs() < 1e-12);
    }

    #[test]
    fn a_spiral_step_is_refused_when_its_numbers_do_not_make_a_solid() {
        let ok = |inner, outer, angle, top, b: [f64; 2]| {
            spiral_step_check([0.0, 0.0], inner, outer, 0.0, angle, top, b)
        };
        assert!(ok(0.05, 0.8, 24.0, 0.34, [0.02, 0.19]).is_ok());
        assert!(
            ok(0.8, 0.8, 24.0, 0.34, [0.02, 0.19])
                .unwrap_err()
                .contains("radii")
        );
        assert!(ok(0.0, 0.8, 24.0, 0.34, [0.02, 0.19]).is_err());
        assert!(
            ok(0.05, 0.8, 0.0, 0.34, [0.02, 0.19])
                .unwrap_err()
                .contains("angle")
        );
        assert!(ok(0.05, 0.8, 361.0, 0.34, [0.02, 0.19]).is_err());
        assert!(
            ok(0.05, 0.8, 24.0, 0.34, [0.02, 0.34])
                .unwrap_err()
                .contains("top")
        );
        assert!(ok(0.05, 0.8, 24.0, 0.34, [0.5, 0.1]).is_err());
        assert!(ok(0.05, f64::NAN, 24.0, 0.34, [0.02, 0.19]).is_err());
    }

    #[test]
    fn a_spiral_step_moves_turns_and_mirrors_exactly() {
        let b = example_step();
        let v = b.volume();
        let moved = b.mapped(&|p| [p[0] + 1.0, p[1] + 2.0, p[2] + 3.0]);
        let Body::SpiralStep {
            center,
            top,
            bottom,
            ..
        } = &moved
        else {
            panic!()
        };
        assert_eq!(*center, [1.0, 2.0]);
        assert!((top - 3.34).abs() < 1e-12 && (bottom[0] - 3.02).abs() < 1e-12);
        assert!((moved.volume() - v).abs() < 1e-12);
        // A quarter turn about the origin.
        let turned = b.mapped(&|p| [-p[1], p[0], p[2]]);
        let Body::SpiralStep { start, angle, .. } = &turned else {
            panic!()
        };
        assert!((start - 90.0).abs() < 1e-9 && (angle - 24.0).abs() < 1e-12);
        // A mirror across x = 0: the first edge at 0 degrees goes to 180, the sweep reverses.
        let mirrored = b.mapped(&|p| [-p[0], p[1], p[2]]);
        let Body::SpiralStep { start, angle, .. } = &mirrored else {
            panic!()
        };
        assert!((start - 180.0).abs() < 1e-9 && (angle + 24.0).abs() < 1e-12);
        assert!((mirrored.volume() - v).abs() < 1e-12);
        // The sweep ends where it should: the second edge at 24 degrees goes to 156.
        let p = spiral_step_point(&mirrored, 1.0, 1.0, 0.0).unwrap();
        assert!((p[0] + 24f64.to_radians().cos()).abs() < 1e-12);
        assert!((p[1] - 24f64.to_radians().sin()).abs() < 1e-12);
    }

    #[test]
    fn only_maps_that_keep_the_vertical_may_carry_a_spiral_step() {
        assert!(keeps_vertical(&|p: [f64; 3]| [
            p[0] + 1.0,
            p[1],
            p[2] + 2.0
        ]));
        assert!(keeps_vertical(&|p: [f64; 3]| [-p[1], p[0], p[2]]));
        assert!(keeps_vertical(&|p: [f64; 3]| [p[0], -p[1], p[2]]));
        assert!(!keeps_vertical(&|p: [f64; 3]| [p[0], -p[2], p[1]]));
        assert!(!keeps_vertical(&|p: [f64; 3]| [p[0], p[1], -p[2]]));
    }
}
