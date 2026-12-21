//! The top line of a wall (proposal 0019): points `[distance, height]` along a straight wall
//! path, joined by straight lines. Heights are measured from the wall's base. Two points at one
//! distance make a step; beyond the first and last point the line continues level.

use crate::joins::WallPlan;
use opo_feel::Value;

/// A wall's top line: distances along the path and heights above the wall's base.
#[derive(Debug, Clone, PartialEq)]
pub struct TopLine {
    /// The points `[distance, height]`, distances not decreasing.
    pub points: Vec<[f64; 2]>,
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(x) => Some(*x),
        _ => None,
    }
}

impl TopLine {
    /// Read the top line of a wall from its evaluation, by the name `top_line`.
    ///
    /// `Ok(None)`: the wall has none (no such name, or an empty list), so its top is the flat
    /// `top`. `Err(note)`: it has one the engine cannot use, so it keeps its flat top, and the
    /// note says why (a bent path, or distances that run backwards).
    pub fn from_evaluation(
        ev: &crate::run::Evaluation,
        plan: &WallPlan,
    ) -> Result<Option<TopLine>, String> {
        Self::read(ev, plan, "top_line", "top", "top")
    }

    /// Read the bottom line of a wall (proposal 0024), by the name `bottom_line`: the same as
    /// the top line, for the underside. `Err(note)`: the wall keeps its flat bottom.
    pub fn bottom_from_evaluation(
        ev: &crate::run::Evaluation,
        plan: &WallPlan,
    ) -> Result<Option<TopLine>, String> {
        Self::read(ev, plan, "bottom_line", "bottom line", "bottom")
    }

    fn read(
        ev: &crate::run::Evaluation,
        plan: &WallPlan,
        name: &str,
        what: &str,
        flat: &str,
    ) -> Result<Option<TopLine>, String> {
        let Ok(Value::List(items)) = ev.eval(name) else {
            return Ok(None);
        };
        if items.len() < 2 {
            return Ok(None);
        }
        let points = items
            .iter()
            .map(|p| match p {
                Value::List(c) if c.len() >= 2 => Some([num(&c[0])?, num(&c[1])?]),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| format!("the {what} is not a list of points [distance, height]"))?;
        if plan.path.len() != 2 || plan.curve.is_some() {
            return Err(format!(
                "the {what} is for a wall with a straight path (one segment); the wall keeps its flat {flat}"
            ));
        }
        if points.windows(2).any(|w| w[1][0] < w[0][0]) {
            return Err(format!(
                "the points of the {what} must follow along the wall; the wall keeps its flat {flat}"
            ));
        }
        Ok(Some(TopLine { points }))
    }

    /// The lowest point of the line.
    pub fn min(&self) -> f64 {
        self.points.iter().map(|p| p[1]).fold(f64::MAX, f64::min)
    }

    /// A line level at `height`.
    pub fn flat(height: f64) -> TopLine {
        TopLine {
            points: vec![[0.0, height], [1.0, height]],
        }
    }

    /// Whether `self`, as a bottom line, lies above `top` anywhere (proposal 0024): compared at
    /// every point of both lines, taking the lowest side of a step of the top and the highest of
    /// the bottom.
    pub fn rises_above(&self, top: &TopLine) -> bool {
        let at = |s: f64| {
            (
                self.at_left(s).max(self.at_right(s)),
                top.at_left(s).min(top.at_right(s)),
            )
        };
        self.points.iter().chain(&top.points).any(|p| {
            let (b, t) = at(p[0]);
            b > t + 1e-9
        })
    }

    /// The highest point of the line.
    pub fn max(&self) -> f64 {
        self.points.iter().map(|p| p[1]).fold(f64::MIN, f64::max)
    }

    /// The height at a distance, from the right of a step (level beyond both ends).
    pub fn at_right(&self, s: f64) -> f64 {
        let first = self.points[0];
        let last = self.points[self.points.len() - 1];
        if s < first[0] {
            return first[1];
        }
        for w in self.points.windows(2) {
            if w[0][0] <= s && s < w[1][0] {
                return w[0][1] + (w[1][1] - w[0][1]) * (s - w[0][0]) / (w[1][0] - w[0][0]);
            }
        }
        last[1]
    }

    /// The height at a distance, from the left of a step.
    pub fn at_left(&self, s: f64) -> f64 {
        let first = self.points[0];
        let last = self.points[self.points.len() - 1];
        if s <= first[0] {
            return first[1];
        }
        for w in self.points.windows(2) {
            if w[0][0] < s && s <= w[1][0] {
                return w[0][1] + (w[1][1] - w[0][1]) * (s - w[0][0]) / (w[1][0] - w[0][0]);
            }
        }
        last[1]
    }

    /// The lowest the line is anywhere between two distances.
    pub fn min_between(&self, a: f64, b: f64) -> f64 {
        let (a, b) = (a.min(b), a.max(b));
        let mut m = self.at_right(a).min(self.at_left(b));
        for p in &self.points {
            if p[0] > a && p[0] < b {
                m = m.min(p[1]);
            }
        }
        m
    }

    /// The highest the line is anywhere between two distances.
    pub fn max_between(&self, a: f64, b: f64) -> f64 {
        let (a, b) = (a.min(b), a.max(b));
        let mut m = self.at_right(a).max(self.at_left(a));
        m = m.max(self.at_right(b)).max(self.at_left(b));
        for p in &self.points {
            if p[0] > a && p[0] < b {
                m = m.max(p[1]);
            }
        }
        m
    }

    /// The outline of the wall in elevation between distances `s0` and `s1`: points
    /// `[distance, height]` (heights from the base) of the top, from left to right, with the
    /// steps inside; the caller closes it down to the base.
    pub fn top_between(&self, s0: f64, s1: f64) -> Vec<[f64; 2]> {
        let mut out = vec![[s0, self.at_right(s0)]];
        for p in &self.points {
            if p[0] > s0 && p[0] < s1 {
                out.push(*p);
            }
        }
        out.push([s1, self.at_left(s1)]);
        out
    }

    /// The distances, within `[s0, s1]`, where the line is above `level` (above the base):
    /// intervals in order.
    pub fn above(&self, level: f64, s0: f64, s1: f64) -> Vec<[f64; 2]> {
        let top = self.top_between(s0, s1);
        let mut out: Vec<[f64; 2]> = Vec::new();
        let mut push = |a: f64, b: f64| {
            if b - a <= 1e-12 {
                return;
            }
            match out.last_mut() {
                Some(l) if (a - l[1]).abs() < 1e-12 => l[1] = b,
                _ => out.push([a, b]),
            }
        };
        for w in top.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (ha, hb) = (a[1] - level, b[1] - level);
            if b[0] <= a[0] {
                continue;
            }
            if ha > 0.0 && hb > 0.0 {
                push(a[0], b[0]);
            } else if ha > 0.0 {
                push(a[0], a[0] + (b[0] - a[0]) * ha / (ha - hb));
            } else if hb > 0.0 {
                push(a[0] + (b[0] - a[0]) * (-ha) / (hb - ha), b[0]);
            }
        }
        out
    }
}

/// The plane that cuts the top of a wall with a straight path (proposal 0024): its height
/// above the wall's base on the path at distance 0, and its slopes in degrees along the path
/// (positive rises with the distance) and across it (positive rises towards the left).
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// Height above the wall's base, on the path at distance 0.
    pub height: f64,
    /// Slope along the path, degrees.
    pub slope_along: f64,
    /// Slope across the path, degrees; positive rises towards the left.
    pub slope_across: f64,
}

impl Face {
    /// Read the face of a wall from its evaluation, by the name `top_face`: `Ok(None)` when
    /// there is none (null), `Err(note)` when the engine cannot use it (a bent path, or a
    /// slope of 80 degrees or more); the wall then keeps its flat top.
    pub fn from_evaluation(
        ev: &crate::run::Evaluation,
        plan: &WallPlan,
    ) -> Result<Option<Face>, String> {
        let Ok(Value::Context(c)) = ev.eval("top_face") else {
            return Ok(None);
        };
        let get = |k: &str| c.get(k).and_then(num).unwrap_or(0.0);
        let face = Face {
            height: get("height"),
            slope_along: get("slope_along"),
            slope_across: get("slope_across"),
        };
        if plan.path.len() != 2 || plan.curve.is_some() {
            return Err("the top face is for a wall with a straight path (one segment); the wall keeps its flat top".into());
        }
        if face.slope_along.abs() >= 80.0 || face.slope_across.abs() >= 80.0 {
            return Err("the slopes of the top face must be less than 80 degrees; the wall keeps its flat top".into());
        }
        Ok(Some(face))
    }

    /// Height above the wall's base at distance `s` along the path and `n` across it (positive
    /// to the left).
    pub fn at(&self, s: f64, n: f64) -> f64 {
        self.height
            + s * self.slope_along.to_radians().tan()
            + n * self.slope_across.to_radians().tan()
    }
}

/// Keep the part of an elevation polygon with `lo <= z <= hi` (Sutherland–Hodgman on a polygon
/// of points `[distance, z]`).
pub fn clip_heights(poly: &[[f64; 2]], lo: f64, hi: f64) -> Vec<[f64; 2]> {
    let clip = |pts: Vec<[f64; 2]>, keep: &dyn Fn(f64) -> bool, at: f64| {
        let mut out = Vec::new();
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let (ka, kb) = (keep(a[1]), keep(b[1]));
            if ka {
                out.push(a);
            }
            if ka != kb {
                let t = (at - a[1]) / (b[1] - a[1]);
                out.push([a[0] + (b[0] - a[0]) * t, at]);
            }
        }
        out.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12);
        out
    };
    let p = clip(poly.to_vec(), &|z| z >= lo, lo);
    clip(p, &|z| z <= hi, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gable() -> TopLine {
        TopLine {
            points: vec![[0.0, 3.0], [3.0, 4.5], [6.0, 3.0]],
        }
    }

    #[test]
    fn heights_and_steps() {
        let g = gable();
        assert!((g.at_right(1.5) - 3.75).abs() < 1e-12);
        assert!((g.at_right(-1.0) - 3.0).abs() < 1e-12);
        assert!((g.at_left(9.0) - 3.0).abs() < 1e-12);
        assert!((g.max() - 4.5).abs() < 1e-12);
        let s = TopLine {
            points: vec![[0.0, 2.0], [2.0, 2.0], [2.0, 3.0], [4.0, 3.0]],
        };
        assert!((s.at_left(2.0) - 2.0).abs() < 1e-12);
        assert!((s.at_right(2.0) - 3.0).abs() < 1e-12);
        assert!((s.min_between(1.0, 3.0) - 2.0).abs() < 1e-12);
    }

    #[test]
    fn a_bottom_line_above_the_top_is_found() {
        let top = TopLine::flat(3.0);
        let up = |h: f64| TopLine {
            points: vec![[0.0, 0.0], [6.0, h]],
        };
        assert!(!up(1.0).rises_above(&top));
        assert!(!up(3.0).rises_above(&top));
        assert!(up(3.5).rises_above(&top));
        assert!((up(1.0).min() - 0.0).abs() < 1e-12);
    }

    #[test]
    fn a_face_is_a_plane() {
        let f = Face {
            height: 3.0,
            slope_along: 45.0,
            slope_across: 30.0,
        };
        assert!((f.at(0.0, 0.0) - 3.0).abs() < 1e-12);
        assert!((f.at(4.0, 0.0) - 7.0).abs() < 1e-12);
        assert!((f.at(0.0, 0.1) - (3.0 + 0.1 * 30f64.to_radians().tan())).abs() < 1e-12);
    }

    #[test]
    fn above_a_level() {
        let g = gable();
        let a = g.above(3.75, 0.0, 6.0);
        assert_eq!(a.len(), 1);
        assert!((a[0][0] - 1.5).abs() < 1e-12 && (a[0][1] - 4.5).abs() < 1e-12);
        assert_eq!(g.above(2.0, -1.0, 7.0), vec![[-1.0, 7.0]]);
        assert!(g.above(5.0, 0.0, 6.0).is_empty());
    }

    #[test]
    fn clipping_keeps_the_band() {
        let p = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let c = clip_heights(&p, 1.0, 3.0);
        let area: f64 = (0..c.len())
            .map(|i| c[i][0] * c[(i + 1) % c.len()][1] - c[(i + 1) % c.len()][0] * c[i][1])
            .sum::<f64>()
            / 2.0;
        assert!((area.abs() - 8.0).abs() < 1e-12);
    }
}
