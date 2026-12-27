//! Two walls that meet at a corner, for an object hosted in both (proposal 0072).
//!
//! The object is evaluated in the frame of wall 1: its origin is the **zero point** (where the
//! finished faces on the side the object faces meet), `x` runs along wall 1 away from the
//! corner, `y` points to the side the object faces and `z` is up. Wall 2 lies in the object's
//! frame at the angle [`Corner::angle`].

use serde_json::{Map, Value as Json, json};

use crate::Error;
use crate::joins::WallPlan;

/// The corner of two walls, in plan.
#[derive(Debug, Clone, PartialEq)]
pub struct Corner {
    /// The zero point: where the two finished faces on the facing side meet.
    pub origin: [f64; 2],
    /// Unit vector along wall 1 away from the corner: the object's `x`.
    pub x: [f64; 2],
    /// Unit vector along wall 2 away from the corner.
    pub x2: [f64; 2],
    /// The angle between the walls on the side the object does **not** face, in degrees: below
    /// 180 an outside corner (it points towards the object), above 180 an inside corner.
    pub angle: f64,
    /// The meeting point of the two paths.
    pub meeting: [f64; 2],
    /// Distance along wall 1's path from its start to the corner.
    pub at: f64,
    /// The same for wall 2.
    pub at2: f64,
    /// Offset from the path of wall 1's facing face, to the side the object faces.
    pub face: f64,
    /// The same for wall 2, to the side the object faces.
    pub face2: f64,
}

/// The length of a path in plan.
pub fn length(path: &[[f64; 2]]) -> f64 {
    path.windows(2)
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .sum()
}

/// Where a wall's path ends at `p`: `(distance of the corner from the path's start, unit vector
/// along the wall away from the corner)`, or `None` when `p` is not an end of the path.
fn end_at(plan: &WallPlan, p: [f64; 2]) -> Option<(f64, [f64; 2])> {
    let near = |a: [f64; 2]| (a[0] - p[0]).hypot(a[1] - p[1]) < 1e-6;
    let path = &plan.path;
    let unit = |a: [f64; 2], b: [f64; 2]| {
        let l = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-12);
        [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
    };
    if path.len() >= 2 && near(path[0]) {
        Some((0.0, unit(path[0], path[1])))
    } else if path.len() >= 2 && near(path[path.len() - 1]) {
        let n = path.len();
        Some((length(path), unit(path[n - 1], path[n - 2])))
    } else {
        None
    }
}

/// The corner of wall `a` (wall 1) and wall `b` (wall 2). `facing_back` says that the object
/// faces the back of wall 1 (its `exterior` is `back`); otherwise it faces the front. `others`
/// are the other walls of the scene: one that has the meeting point on its path makes a T or
/// a third wall there. Refused, with a message, where the walls do not meet at the end of both
/// paths, are curved, meet at an angle outside 30 to 150 or 210 to 330 degrees, or the facing
/// side of wall 1 is not to the left of the ray along it away from the corner (swap `wall`
/// and `wall2`).
pub fn find(
    a: &WallPlan,
    b: &WallPlan,
    facing_back: bool,
    others: &[&WallPlan],
) -> Result<Corner, Error> {
    let refuse = |m: &str| Err(Error::Op(format!("a corner object: {m}")));
    if a.curve.is_some() || b.curve.is_some() {
        return refuse("a wall along an arc cannot take part in a corner (proposal 0072)");
    }
    if a.path.len() < 2 || b.path.len() < 2 {
        return refuse("a wall has no path");
    }
    // The meeting point: an end of wall 1's path that is an end of wall 2's.
    let ends = |p: &WallPlan| [p.path[0], p.path[p.path.len() - 1]];
    let mut found = None;
    for pa in ends(a) {
        if let (Some(x), Some(y)) = (end_at(a, pa), end_at(b, pa)) {
            found = Some((pa, x, y));
            break;
        }
    }
    let Some((meeting, (at, x), (at2, x2))) = found else {
        return refuse("the two walls do not meet at the end of both paths");
    };
    // A third wall at the point, or a wall passing through it, is a T or a cross.
    for o in others {
        let near = |q: [f64; 2]| (q[0] - meeting[0]).hypot(q[1] - meeting[1]) < 1e-6;
        let on_path = o.path.windows(2).any(|s| {
            let (d, l) = (
                [s[1][0] - s[0][0], s[1][1] - s[0][1]],
                (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]).max(1e-12),
            );
            let t = ((meeting[0] - s[0][0]) * d[0] + (meeting[1] - s[0][1]) * d[1]) / (l * l);
            let q = [s[0][0] + d[0] * t, s[0][1] + d[1] * t];
            (q[0] - meeting[0]).hypot(q[1] - meeting[1]) < 1e-6 && (0.0..=1.0).contains(&t)
        });
        if o.path.iter().copied().any(near) || on_path {
            return refuse("a third wall meets at this corner (a T-join or a cross)");
        }
    }
    // The side the object faces: to the left of the ray along wall 1 away from the corner.
    // Wall 1's own front is to the left of its direction of travel, which is `x` when the
    // corner is at its start and `-x` when it is at its end.
    let at_start = at < 1e-9;
    let front_is_left_of_x = at_start;
    let facing_left_of_x = front_is_left_of_x != facing_back;
    if !facing_left_of_x {
        return refuse(
            "the object faces the right of the first wall seen from the corner: name the walls the other way round (swap `wall` and `wall2`)",
        );
    }
    let cross = x[0] * x2[1] - x[1] * x2[0];
    let dot = x[0] * x2[0] + x[1] * x2[1];
    // Angle from x to x2 counter-clockwise, 0..360: the sector on the facing side (left of x).
    let mut sector = cross.atan2(dot).to_degrees();
    if sector <= 0.0 {
        sector += 360.0;
    }
    let angle = 360.0 - sector;
    if !((30.0..=150.0).contains(&angle) || (210.0..=330.0).contains(&angle)) {
        return refuse(&format!(
            "the walls meet at {angle:.0} degrees; a corner object needs 30 to 150 (outside corner) or 210 to 330 (inside corner)"
        ));
    }
    // Offsets of the facing faces from each path, towards the facing side.
    let off = |p: &WallPlan, left_of_travel: bool| {
        if left_of_travel {
            p.left
        } else {
            p.thickness - p.left
        }
    };
    // Wall 1: facing side is left of x. Travel is x at a start, -x at an end.
    let face = off(a, at_start);
    // Wall 2: the facing side lies on the right of x2 (the wedge is clockwise of x2). Travel
    // along wall 2 is x2 at its start, -x2 at its end: right of x2 is left of travel at an end.
    let b_start = at2 < 1e-9;
    let face2 = off(b, !b_start);
    // Facing normals.
    let n1 = [-x[1], x[0]];
    let n2 = [x2[1], -x2[0]];
    // Solve p = meeting + s * n1 ... p.n1 = face, p.n2 = face2 (relative to the meeting).
    let det = n1[0] * n2[1] - n1[1] * n2[0];
    if det.abs() < 1e-9 {
        return refuse("the walls are parallel");
    }
    let origin = [
        meeting[0] + (face * n2[1] - face2 * n1[1]) / det,
        meeting[1] + (n1[0] * face2 - n2[0] * face) / det,
    ];
    Ok(Corner {
        origin,
        x,
        x2,
        angle,
        meeting,
        at,
        at2,
        face,
        face2,
    })
}

/// The host map for an object at the corner (proposal 0072), from the values the two walls
/// provide ([`crate::host::provides`]): wall 1's values seen from the side the object faces
/// and measured from the facing face (which is at `y = 0`), with `host2` (the same for wall 2)
/// and `corner` (`angle` in degrees, below 180 an outside corner) inside it. `facing_back` as
/// for [`find`].
pub fn hosts(
    h1: &Map<String, Json>,
    h2: &Map<String, Json>,
    corner: &Corner,
    facing_back: bool,
) -> Map<String, Json> {
    let from_face = |h: &Map<String, Json>, back: bool| {
        let mut v = if back {
            crate::host::swapped(h)
        } else {
            h.clone()
        };
        let g = |v: &Map<String, Json>, k: &str| v.get(k).and_then(Json::as_f64);
        let ff = g(&v, "face_front").unwrap_or(0.0);
        let (fb, cf, cb, ymax, ymin) = (
            g(&v, "face_back"),
            g(&v, "core_front"),
            g(&v, "core_back"),
            g(&v, "y_max"),
            g(&v, "y_min"),
        );
        let mut put = |k: &str, x: f64| {
            v.insert(k.into(), Json::from(x));
        };
        put("face_front", 0.0);
        put("face_back", fb.map_or(0.0, |x| x + ff));
        if let Some(x) = cf {
            put("core_front", x - ff);
        }
        if let Some(x) = cb {
            put("core_back", x + ff);
        }
        if let Some(x) = ymax {
            put("y_max", x - ff);
        }
        if let Some(x) = ymin {
            put("y_min", x - ff);
        }
        v
    };
    let mut host = from_face(h1, facing_back);
    // Wall 2 faces the right of its direction of travel when the corner is at its start.
    let host2 = from_face(h2, corner.at2 < 1e-9);
    host.insert("host2".into(), Json::Object(host2));
    host.insert(
        "corner".into(),
        json!({
            "angle": corner.angle,
            "origin": corner.origin,
            "x": corner.x,
            "x2": corner.x2,
        }),
    );
    host
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(path: Vec<[f64; 2]>, left: f64, thickness: f64) -> WallPlan {
        WallPlan {
            path,
            left,
            thickness,
            layers: Vec::new(),
            bottom: 0.0,
            top: 3.0,
            curve: None,
            top_line: None,
        }
    }

    #[test]
    fn a_square_outside_corner_has_its_zero_point_where_the_outer_faces_meet() {
        // Wall 1 from the corner (0,0) going east (corner at its start, travel = x), 0.2 m
        // thick, centred on its path. Facing its front (left, north).
        let a = plan(vec![[0.0, 0.0], [5.0, 0.0]], 0.1, 0.2);
        // Wall 2 comes in from the north to the corner: its end is at (0,0).
        let b = plan(vec![[0.0, 4.0], [0.0, 0.0]], 0.1, 0.2);
        let c = find(&a, &b, false, &[]).unwrap();
        // Walls meet: x east, x2 north; the sector on the left of x (north-west) is 270 - no:
        // x to x2 counter-clockwise is 90, so the facing wedge is 90 and the angle is 270.
        assert!((c.angle - 270.0).abs() < 1e-9, "{}", c.angle);
        // Facing north and (for wall 2) east: the inner faces meet at (0.1, 0.1).
        assert!((c.origin[0] - 0.1).abs() < 1e-9 && (c.origin[1] - 0.1).abs() < 1e-9);
    }

    #[test]
    fn an_outside_corner_is_below_180_and_refusals_name_the_reason() {
        let a = plan(vec![[0.0, 0.0], [5.0, 0.0]], 0.1, 0.2);
        // Wall 2 leaves to the south: the wedge on the north side of wall 1 is 270.
        let b = plan(vec![[0.0, 0.0], [0.0, -4.0]], 0.1, 0.2);
        let c = find(&a, &b, false, &[]).unwrap();
        assert!((c.angle - 90.0).abs() < 1e-9, "{}", c.angle);
        // The outer faces: north face of wall 1 (y = 0.1) and the west side of wall 2? Wall 2
        // (travel south from its start) has its left to the east, so its west face is its
        // right: x = -0.1 ... the wedge lies clockwise of x2 = south, i.e. to the west.
        assert!((c.origin[0] + 0.1).abs() < 1e-9 && (c.origin[1] - 0.1).abs() < 1e-9);
        // Walls that do not meet.
        let far = plan(vec![[9.0, 9.0], [9.0, 3.0]], 0.1, 0.2);
        assert!(find(&a, &far, false, &[]).is_err());
        // A third wall at the corner.
        let t = plan(vec![[-3.0, 0.0], [0.0, 0.0]], 0.1, 0.2);
        assert!(find(&a, &b, false, &[&t]).is_err());
        // Facing the other side of wall 1: the object faces the wrong way round.
        assert!(find(&a, &b, true, &[]).is_err());
        // 20 degrees.
        let thin = plan(vec![[0.0, 0.0], [4.0, 1.4]], 0.1, 0.2);
        assert!(find(&a, &thin, false, &[]).is_err());
    }
}
