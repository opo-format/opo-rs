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
        let Ok(Value::List(items)) = ev.eval("top_line") else {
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
            .ok_or("the top line is not a list of points [distance, height]")?;
        if plan.path.len() != 2 || plan.curve.is_some() {
            return Err("the top line is for a wall with a straight path (one segment); the wall keeps its flat top".into());
        }
        if points.windows(2).any(|w| w[1][0] < w[0][0]) {
            return Err("the points of the top line must follow along the wall; the wall keeps its flat top".into());
        }
        Ok(Some(TopLine { points }))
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
