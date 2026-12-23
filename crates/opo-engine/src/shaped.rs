//! Walls whose top or underside is not flat (a top line, a bottom line, a top face), in the
//! cuts between elements (proposal 0011).
//!
//! Such a wall is cut against the other elements as the solid it is, not as a prism to its flat
//! height (proposals 0019 and 0024): each layer's solids are trimmed to the wall's top line,
//! bottom line and top face before the cuts, so a wall under a roof shares no space with it.

use opo_recipe::convex::Convex;
use opo_recipe::joins::WallPlan;
use opo_recipe::top_line::{Face, TopLine};

/// A distance far beyond any wall, for the stretches before and after a top line.
const FAR: f64 = 1.0e6;

/// The shape of a straight wall that is not a flat prism.
pub(crate) struct WallShape<'a> {
    pub plan: &'a WallPlan,
    pub line: Option<&'a TopLine>,
    pub under: Option<&'a TopLine>,
    pub face: Option<&'a Face>,
    /// Height of the wall's base, and of its flat top.
    pub base: f64,
    pub top: f64,
}

impl WallShape<'_> {
    /// Whether the wall's top or underside is not flat, on a straight path.
    pub fn is_shaped(&self) -> bool {
        self.plan.path.len() == 2
            && (self.line.is_some() || self.under.is_some() || self.face.is_some())
    }

    fn frame(&self) -> ([f64; 2], [f64; 2], [f64; 2]) {
        let p0 = self.plan.path[0];
        let u = opo_recipe::joins::point_at(&self.plan.path, 0.0).1;
        (p0, u, [-u[1], u[0]])
    }

    /// The distances along the path where a line bends or steps, with the ends of the stretches
    /// between them.
    fn stretches(&self) -> Vec<(f64, f64)> {
        let mut cuts: Vec<f64> = Vec::new();
        for l in [self.line, self.under].into_iter().flatten() {
            cuts.extend(l.points.iter().map(|p| p[0]));
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        let mut edges = vec![-FAR];
        edges.extend(cuts);
        edges.push(FAR);
        edges
            .windows(2)
            .map(|w| (w[0], w[1]))
            .filter(|(a, b)| b - a > 1e-9)
            .collect()
    }

    /// The part of one convex solid that lies inside the wall's own shape.
    pub fn trim(&self, solid: &Convex) -> Vec<Convex> {
        self.trim_to(solid, true)
    }

    /// The part of a solid that the wall's list adds (proposal 0058) that lies under the wall's
    /// top line and top face and over its bottom line. Where the wall has no such line the
    /// solid is not cut at the flat top or base of the wall, as it is not on a wall of flat
    /// shape (a post may stand on the top of a wall).
    pub fn trim_added(&self, solid: &Convex) -> Vec<Convex> {
        self.trim_to(solid, false)
    }

    fn trim_to(&self, solid: &Convex, flat: bool) -> Vec<Convex> {
        let (p0, u, n) = self.frame();
        let up = u[0] * p0[0] + u[1] * p0[1];
        let np = n[0] * p0[0] + n[1] * p0[1];
        // The top face, one plane over the whole wall.
        let mut whole = Some(solid.clone());
        if let Some(f) = self.face {
            let (ta, tb) = (
                f.slope_along.to_radians().tan(),
                f.slope_across.to_radians().tan(),
            );
            let normal = [-ta * u[0] - tb * n[0], -ta * u[1] - tb * n[1], 1.0];
            let c = self.base + f.height - ta * up - tb * np;
            whole = whole.and_then(|s| s.clipped(normal, c));
        }
        let Some(whole) = whole else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (s0, s1) in self.stretches() {
            let mut piece = Some(whole.clone());
            if s0 > -FAR {
                piece = piece.and_then(|p| p.clipped([-u[0], -u[1], 0.0], -s0 - up));
            }
            if s1 < FAR {
                piece = piece.and_then(|p| p.clipped([u[0], u[1], 0.0], s1 + up));
            }
            // The top: the line, else the wall's flat top.
            piece = match self.line {
                Some(l) => {
                    let (ha, _, k) = rise(l, s0, s1);
                    let a = if s0 > -FAR { s0 } else { s1 };
                    piece.and_then(|p| {
                        p.clipped([-k * u[0], -k * u[1], 1.0], self.base + ha - k * (a + up))
                    })
                }
                None if flat => piece.and_then(|p| p.clipped([0.0, 0.0, 1.0], self.top)),
                None => piece,
            };
            // The underside: the line, else the wall's base.
            piece = match self.under {
                Some(l) => {
                    let (ha, _, k) = rise(l, s0, s1);
                    let a = if s0 > -FAR { s0 } else { s1 };
                    piece.and_then(|p| {
                        p.clipped([k * u[0], k * u[1], -1.0], -self.base - ha + k * (a + up))
                    })
                }
                None if flat => piece.and_then(|p| p.clipped([0.0, 0.0, -1.0], -self.base)),
                None => piece,
            };
            out.extend(piece);
        }
        out
    }
}

/// A line over the stretch `s0` to `s1`: its height at the start, at the end, and the rise per
/// metre. Before its first point and after its last it is level.
fn rise(line: &TopLine, s0: f64, s1: f64) -> (f64, f64, f64) {
    if s0 <= -FAR {
        let h = line.at_left(s1);
        return (h, h, 0.0);
    }
    if s1 >= FAR {
        let h = line.at_right(s0);
        return (h, h, 0.0);
    }
    let (ha, hb) = (line.at_right(s0), line.at_left(s1));
    (ha, hb, (hb - ha) / (s1 - s0))
}
