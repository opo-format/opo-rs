//! Where an object stands in a face of a pitched roof (proposal 0061): the frame of the face
//! (its eaves direction, the way up the slope and the normal) at the point `up` metres up the
//! slope and `along` metres along the eaves.
//!
//! The frame comes from the roof's own `top_surface` (the polygons of its slopes) and its
//! `boundary`, so it cannot disagree with the roof as drawn.

use serde_json::{Map, Value as Json};

use crate::{Error, Evaluated};

/// Which face of a roof an object is in (proposal 0061 §2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RoofFace {
    /// The face of the edge `n` of the boundary (from 1): edge `n` runs from point `n` to
    /// point `n + 1`.
    Edge(usize),
    /// The face over a point in plan.
    At([f64; 2]),
    /// Both given: the edge must carry the slope over the point, else the object is refused.
    Both(usize, [f64; 2]),
}

/// The frame of a face at a point: where an object in the face has its origin and axes.
#[derive(Debug, Clone, PartialEq)]
pub struct RoofFrame {
    /// The origin: the point of the top surface (x, y, z).
    pub origin: [f64; 3],
    /// Horizontal, along the eaves.
    pub x: [f64; 3],
    /// Up the slope, in the face.
    pub y: [f64; 3],
    /// Out of the face, up and outwards.
    pub z: [f64; 3],
    /// The angle of the face, degrees.
    pub slope_angle: f64,
    /// Total thickness of the roof square to the slope, metres.
    pub thickness: f64,
    /// The edge of the boundary the face belongs to (from 1).
    pub edge: usize,
    /// The polygon of the face in its own coordinates (along the eaves from the start of the
    /// edge, up the slope), and for each of its sides how it is limited.
    pub face: Vec<[f64; 2]>,
    /// For each side of `face`, which kind of edge it is (`"eaves"`, `"ridge"`, `"hip or
    /// valley"`).
    pub sides: Vec<&'static str>,
    /// Straight up instead of square to the slope (chimneys, pipes): the axes are then the
    /// world's, and only the origin is in the face.
    pub vertical: bool,
    /// Where the origin lies on the face: along the eaves from the start of the edge, and up
    /// the slope.
    pub pos: [f64; 2],
    /// The direction of the edge, along which `pos[0]` is measured (it may be the opposite of
    /// `x`).
    pub edge_dir: [f64; 3],
    /// The object is drawn as for a wall (`host.frame: "wall"`): its x is its width, its y its
    /// depth through the roof, outwards, and its z up the slope. Its x then runs the other way
    /// along the eaves, so the object is turned, not mirrored.
    pub wall_axes: bool,
}

impl RoofFrame {
    /// The same frame for an object drawn with the axes of a wall object (`host.frame:
    /// "wall"`): x its width, y its depth outwards, z up the slope.
    #[must_use]
    pub fn with_wall_axes(mut self) -> Self {
        self.wall_axes = true;
        self
    }

    /// The values the face gives an object placed in it (proposal 0061 §3), for the inputs of
    /// the object that read them with `from:`.
    pub fn provides(&self) -> Map<String, Json> {
        let mut m = Map::new();
        m.insert("slope_angle".into(), Json::from(self.slope_angle));
        m.insert("slope_normal".into(), Json::from(self.z.to_vec()));
        m.insert("slope_up".into(), Json::from(self.y.to_vec()));
        m.insert("slope_along".into(), Json::from(self.x.to_vec()));
        m.insert("top_at".into(), Json::from(self.origin.to_vec()));
        // Straight up, the thickness of the roof over a point is the vertical one.
        let t = if self.vertical {
            self.thickness / self.slope_angle.to_radians().cos()
        } else {
            self.thickness
        };
        m.insert("thickness".into(), Json::from(t));
        m.insert("curved".into(), Json::from(false));
        // What an object drawn for a wall reads: the depth of the roof round its origin on the
        // top surface (outwards is positive) and the slope.
        m.insert("pitch".into(), Json::from(self.slope_angle));
        m.insert("y_min".into(), Json::from(-self.thickness));
        m.insert("y_max".into(), Json::from(0.0));
        // How far the face goes up and down the slope from the origin, along the slope (to the
        // ridge, hip or valley, and to the eaves).
        let (down, up) = self.run_limits();
        m.insert("run_up".into(), Json::from(up));
        m.insert("run_down".into(), Json::from(down));
        // In the object's own coordinates its origin is on the top surface (a roof window
        // stands square to the slope): the top is 0 and the underside one thickness below.
        // A vertical object stands in the world's z: these two are then the roof's own heights
        // at its place.
        let (top, bottom) = if self.vertical {
            (self.origin[2], self.origin[2] - t)
        } else {
            (0.0, -self.thickness)
        };
        m.insert("top".into(), Json::from(top));
        m.insert("bottom".into(), Json::from(bottom));
        m
    }

    /// The distances from the origin, along the slope, down to the lower and up to the upper
    /// limit of the face on the line up the slope through the origin: `(down, up)`, both
    /// zero or more.
    fn run_limits(&self) -> (f64, f64) {
        let (s0, t0) = (self.pos[0], self.pos[1]);
        let mut lo = 0.0_f64;
        let mut hi = 0.0_f64;
        let n = self.face.len();
        for i in 0..n {
            let a = self.face[i];
            let b = self.face[(i + 1) % n];
            if (a[0] - s0) * (b[0] - s0) > 0.0 || (a[0] - b[0]).abs() < 1e-12 {
                continue;
            }
            let t = a[1] + (b[1] - a[1]) * (s0 - a[0]) / (b[0] - a[0]);
            lo = lo.max(t0 - t);
            hi = hi.max(t - t0);
        }
        (lo, hi)
    }

    /// The face coordinates (along the eaves from the start of the edge, up the slope) of the
    /// point of the face under or over a world point `w` (it is moved straight down or up on
    /// to the face).
    pub fn face_coords(&self, w: [f64; 3]) -> [f64; 2] {
        let d = sub(w, self.origin);
        let lam = -dot(d, self.z) / self.z[2];
        let d = [d[0], d[1], d[2] + lam];
        [
            self.pos[0] + dot(d, self.edge_dir),
            self.pos[1] + dot(d, self.y),
        ]
    }

    /// The matrix (3 rows of rotation and translation) taking a point of the object, turned
    /// by `angle` degrees about its z, to the world.
    pub fn matrix(&self, angle: f64) -> [[f64; 4]; 3] {
        let (s, c) = angle.to_radians().sin_cos();
        let (x, y, z) = if self.vertical {
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
        } else if self.wall_axes {
            // x against the eaves direction, y out of the face, z up the slope: a turn.
            ([-self.x[0], -self.x[1], -self.x[2]], self.z, self.y)
        } else {
            (self.x, self.y, self.z)
        };
        // Columns of the world: object x' = x c + y s, y' = -x s + y c (turn about z).
        let ax: [f64; 3] = std::array::from_fn(|i| x[i] * c + y[i] * s);
        let ay: [f64; 3] = std::array::from_fn(|i| -x[i] * s + y[i] * c);
        // A vertical object reads its heights from the roof (`top`, `bottom`, in the world), so
        // only its plan position is moved.
        let o = if self.vertical {
            [self.origin[0], self.origin[1], 0.0]
        } else {
            self.origin
        };
        std::array::from_fn(|i| [ax[i], ay[i], z[i], o[i]])
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}

fn numbers(v: &Json) -> Option<Vec<f64>> {
    v.as_array()?.iter().map(Json::as_f64).collect()
}

/// The boundary points of the roof, in plan.
fn boundary(roof: &Evaluated<'_>) -> Result<Vec<[f64; 2]>, Error> {
    let b = roof.value("boundary")?;
    let rows = b
        .as_array()
        .ok_or_else(|| Error("the roof has no boundary".into()))?;
    let flat: Vec<f64> = rows
        .iter()
        .flat_map(|r| numbers(r).unwrap_or_else(|| r.as_f64().into_iter().collect()))
        .collect();
    Ok(flat.chunks_exact(2).map(|p| [p[0], p[1]]).collect())
}

/// The polygons of the roof's slopes (x, y, z points).
fn slopes(roof: &Evaluated<'_>) -> Result<Vec<Vec<[f64; 3]>>, Error> {
    let top = roof.value("top_surface")?;
    let rows = top
        .as_array()
        .ok_or_else(|| Error("the roof has no top surface to place an object in".into()))?;
    Ok(rows
        .iter()
        .filter_map(numbers)
        .map(|f| f.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect())
        .collect())
}

fn inside(poly: &[[f64; 3]], p: [f64; 2]) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            c = !c;
        }
    }
    c
}

/// The distance of `p` from the segment `a`-`b` in plan, and whether it falls between the
/// ends.
fn on_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2], tol: f64) -> bool {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    if l2 <= 0.0 {
        return false;
    }
    let t = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2;
    let (qx, qy) = (a[0] + t * dx, a[1] + t * dy);
    t >= -tol && t <= 1.0 + tol && (p[0] - qx).hypot(p[1] - qy) <= tol
}

/// The frame of a face of `roof` at `up` metres up the slope and `along` metres along the
/// eaves (proposal 0061). `vertical` gives the frame of an object that stands straight up.
pub fn roof_frame(
    roof: &Evaluated<'_>,
    face: RoofFace,
    up: f64,
    along: f64,
    vertical: bool,
) -> Result<RoofFrame, Error> {
    const TOL: f64 = 1e-3;
    let b = boundary(roof)?;
    let polys = slopes(roof)?;
    let n = b.len();
    if n < 3 {
        return Err(Error("the roof has no boundary".into()));
    }
    let edge_ends = |e: usize| (b[(e - 1) % n], b[e % n]);
    // The slope that has an eaves edge on boundary edge `e`.
    let by_edge = |e: usize| -> Option<usize> {
        let (p, q) = edge_ends(e);
        polys.iter().position(|poly| {
            let m = poly.len();
            (0..m).any(|k| {
                let (u, v) = (poly[k], poly[(k + 1) % m]);
                (u[2] - v[2]).abs() < TOL
                    && on_segment([u[0], u[1]], p, q, TOL)
                    && on_segment([v[0], v[1]], p, q, TOL)
                    && (u[0] - v[0]).hypot(u[1] - v[1]) > TOL
            })
        })
    };
    let by_point = |pt: [f64; 2]| polys.iter().position(|poly| inside(poly, pt));
    let refuse_cone = |what: String| {
        Error(format!(
            "{what}; objects are placed in plane faces only (the face may be a cone, or the point lies on a ridge or outside the roof)"
        ))
    };
    let (edge, slope) = match face {
        RoofFace::Edge(e) => {
            if e == 0 || e > n {
                return Err(Error(format!(
                    "the roof has no edge {e}; it has {n} edges, numbered from 1"
                )));
            }
            let s =
                by_edge(e).ok_or_else(|| refuse_cone(format!("edge {e} has no plane slope")))?;
            (e, s)
        }
        RoofFace::At(pt) => {
            let s = by_point(pt).ok_or_else(|| {
                refuse_cone(format!("no plane face lies over ({}, {})", pt[0], pt[1]))
            })?;
            let e = (1..=n).find(|&e| by_edge(e) == Some(s)).ok_or_else(|| {
                refuse_cone(format!(
                    "the face over ({}, {}) has no eaves edge on the boundary",
                    pt[0], pt[1]
                ))
            })?;
            (e, s)
        }
        RoofFace::Both(e, pt) => {
            if e == 0 || e > n {
                return Err(Error(format!(
                    "the roof has no edge {e}; it has {n} edges, numbered from 1"
                )));
            }
            let s_pt = by_point(pt).ok_or_else(|| {
                refuse_cone(format!("no plane face lies over ({}, {})", pt[0], pt[1]))
            })?;
            let s_edge = by_edge(e);
            if s_edge != Some(s_pt) {
                return Err(Error(format!(
                    "face {e} is not the slope over ({}, {}); the edges may have been renumbered",
                    pt[0], pt[1]
                )));
            }
            (e, s_pt)
        }
    };
    let poly = &polys[slope];
    let (p, q) = edge_ends(edge);
    let a_len = (q[0] - p[0]).hypot(q[1] - p[1]);
    let a = unit([q[0] - p[0], q[1] - p[1], 0.0]);
    // The normal of the face (Newell), pointing up.
    let mut nv = [0.0; 3];
    for k in 0..poly.len() {
        let (u, v) = (poly[k], poly[(k + 1) % poly.len()]);
        nv[0] += (u[1] - v[1]) * (u[2] + v[2]);
        nv[1] += (u[2] - v[2]) * (u[0] + v[0]);
        nv[2] += (u[0] - v[0]) * (u[1] + v[1]);
    }
    let mut nrm = unit(nv);
    if nrm[2] < 0.0 {
        nrm = [-nrm[0], -nrm[1], -nrm[2]];
    }
    // y runs up the slope: perpendicular to the eaves, in the face, rising.
    let mut y = unit(cross(nrm, a));
    let mut x = a;
    if y[2] < 0.0 {
        y = [-y[0], -y[1], -y[2]];
        x = [-a[0], -a[1], -a[2]];
    }
    // Eaves z: that of the eaves edge of this face on the boundary edge.
    let m = poly.len();
    let eaves = (0..m)
        .map(|k| (poly[k], poly[(k + 1) % m]))
        .find(|(u, v)| {
            (u[2] - v[2]).abs() < TOL
                && on_segment([u[0], u[1]], p, q, TOL)
                && on_segment([v[0], v[1]], p, q, TOL)
        })
        .map(|(u, _)| u[2])
        .unwrap_or(poly[0][2]);
    let a0 = [p[0], p[1], eaves];
    let origin = [
        a0[0] + a[0] * along + y[0] * up,
        a0[1] + a[1] * along + y[1] * up,
        a0[2] + a[2] * along + y[2] * up,
    ];
    // The face in its own coordinates (s along the edge from its start, t up the slope).
    let (s_hat, t_hat) = (a, y);
    let face_poly: Vec<[f64; 2]> = poly
        .iter()
        .map(|&v| {
            let d = sub(v, a0);
            [dot(d, s_hat), dot(d, t_hat)]
        })
        .collect();
    let zmax = poly.iter().map(|v| v[2]).fold(f64::MIN, f64::max);
    let sides = (0..m)
        .map(|k| {
            let (u, v) = (poly[k], poly[(k + 1) % m]);
            if (u[2] - v[2]).abs() < TOL && (u[2] - eaves).abs() < TOL {
                "eaves"
            } else if (u[2] - v[2]).abs() < TOL && (u[2] - zmax).abs() < TOL {
                "ridge"
            } else {
                "hip or valley"
            }
        })
        .collect();
    let thickness = roof
        .value("total_thickness")
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let slope_angle = nrm[2].clamp(-1.0, 1.0).acos().to_degrees();
    let _ = a_len;
    Ok(RoofFrame {
        origin,
        x,
        y,
        z: nrm,
        slope_angle,
        thickness,
        edge,
        face: face_poly,
        sides,
        vertical,
        pos: [along, up],
        edge_dir: a,
        wall_axes: false,
    })
}
