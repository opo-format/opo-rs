//! Validity of drawn inputs that are curve values (proposal 0012 §2): arcs that are straight,
//! loops that cross or touch themselves, holes that leave the boundary or come within 1 mm of
//! it or of each other. Every error names the slot.
//!
//! Curves are checked as chains of chords no more than [`SAG`] from the true curve, so two
//! curves that touch (tangent included) have chords closer than [`TOUCH`].

use opo_feel::Value;
use opo_feel::curve::Curve;
use opo_model::{Slot, SlotType};
use serde_json::Value as Json;

use crate::Error;

/// Largest distance of a chord from its curve in these checks, metres.
const SAG: f64 = 1e-5;
/// Chords of different parts of a curve closer than this touch (twice the sag, with a margin).
const TOUCH: f64 = 4e-5;
/// Smallest clearance between a hole and the boundary or another hole, metres.
const CLEARANCE: f64 = 1e-3;

type P2 = [f64; 2];

fn dist_point_segment(p: P2, a: P2, b: P2) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 < 1e-300 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    };
    ((p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)).sqrt()
}

fn orient(a: P2, b: P2, c: P2) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// The side of a line a point is on: -1, 0 (on the line, to within a micrometre over a metre) or 1.
/// Two holes that share an edge are collinear there; without the tolerance the rounding of
/// their corners decides whether they "cross".
fn side(o: f64) -> f64 {
    if o.abs() < 1e-12 { 0.0 } else { o.signum() }
}

fn segments_cross(a: P2, b: P2, c: P2, d: P2) -> bool {
    side(orient(a, b, c)) * side(orient(a, b, d)) < 0.0
        && side(orient(c, d, a)) * side(orient(c, d, b)) < 0.0
}

/// The distance between two segments (0 if they cross).
fn dist_segments(a: P2, b: P2, c: P2, d: P2) -> f64 {
    if segments_cross(a, b, c, d) {
        return 0.0;
    }
    dist_point_segment(a, c, d)
        .min(dist_point_segment(b, c, d))
        .min(dist_point_segment(c, a, b))
        .min(dist_point_segment(d, a, b))
}

fn bbox(a: P2, b: P2, pad: f64) -> (P2, P2) {
    (
        [a[0].min(b[0]) - pad, a[1].min(b[1]) - pad],
        [a[0].max(b[0]) + pad, a[1].max(b[1]) + pad],
    )
}

fn overlap(p: (P2, P2), q: (P2, P2)) -> bool {
    p.0[0] <= q.1[0] && q.0[0] <= p.1[0] && p.0[1] <= q.1[1] && q.0[1] <= p.1[1]
}

/// A closed chain of chords, without the closing duplicate.
fn ring(c: &Curve) -> Vec<P2> {
    let mut pts: Vec<P2> = c.polyline(SAG).iter().map(|p| [p[0], p[1]]).collect();
    if pts.len() > 1 {
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        if (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9 {
            pts.pop();
        }
    }
    pts
}

/// Whether a chain of chords (closed if `closed`) crosses or touches itself away from the
/// chords that share a corner.
fn crosses_itself(pts: &[P2], closed: bool) -> bool {
    let n = pts.len();
    let m = if closed { n } else { n.saturating_sub(1) };
    let seg = |i: usize| (pts[i], pts[(i + 1) % n]);
    let boxes: Vec<_> = (0..m)
        .map(|i| {
            let (a, b) = seg(i);
            bbox(a, b, TOUCH)
        })
        .collect();
    for i in 0..m {
        for j in i + 2..m {
            if closed && i == 0 && j == m - 1 {
                continue;
            }
            if !overlap(boxes[i], boxes[j]) {
                continue;
            }
            let ((a, b), (c, d)) = (seg(i), seg(j));
            if dist_segments(a, b, c, d) < TOUCH {
                return true;
            }
        }
    }
    false
}

fn point_in_ring(p: P2, r: &[P2]) -> bool {
    let mut inside = false;
    let n = r.len();
    for i in 0..n {
        let (a, b) = (r[i], r[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

/// The smallest distance between two closed rings.
fn ring_distance(a: &[P2], b: &[P2]) -> f64 {
    let mut best = f64::INFINITY;
    for i in 0..a.len() {
        let (p, q) = (a[i], a[(i + 1) % a.len()]);
        let bp = bbox(p, q, best.min(1.0));
        for j in 0..b.len() {
            let (c, d) = (b[j], b[(j + 1) % b.len()]);
            if overlap(bp, bbox(c, d, 0.0)) || best > 1.0 {
                best = best.min(dist_segments(p, q, c, d));
            }
        }
    }
    best
}

/// Whether the insides of two closed rings share area: an edge of one passes through an edge
/// of the other, or the area they have in common is more than a sliver. Rings that only touch,
/// in a point or along an edge, do not overlap.
fn rings_overlap(a: &[P2], b: &[P2]) -> bool {
    use geo::{Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon};
    for i in 0..a.len() {
        let (p, q) = (a[i], a[(i + 1) % a.len()]);
        for j in 0..b.len() {
            let (c, d) = (b[j], b[(j + 1) % b.len()]);
            if segments_cross(p, q, c, d) {
                return true;
            }
        }
    }
    let poly = |r: &[P2]| {
        MultiPolygon(vec![Polygon::new(
            LineString::new(r.iter().map(|p| Coord { x: p[0], y: p[1] }).collect()),
            Vec::new(),
        )])
    };
    poly(a).intersection(&poly(b)).unsigned_area() > 1e-9
}

fn curve(slot: &str, v: &Json, closed: bool) -> Result<Curve, Error> {
    Curve::from_value(&Value::from_json(v), closed)
        .map_err(|e| Error::Op(format!("slot {slot}: {e}")))
}

/// Whether a slot's value, where it is not a plain point list, is a drawn curve value to check.
fn is_curve_value(v: &Json) -> bool {
    v.is_object()
}

/// Check the drawn value of one slot, and the holes of a loop list against the slot named by
/// its `inside` rule. Plain point lists are checked by the older rules in `run.rs`.
pub(crate) fn check(
    slot: &Slot,
    value: &Json,
    lookup: &dyn Fn(&str) -> Option<Json>,
) -> Result<(), Error> {
    let name = &slot.name;
    let must_close = slot.rules.as_ref().and_then(|r| r.closed) == Some(true);
    let no_crossing = slot.rules.as_ref().and_then(|r| r.non_self_intersecting) == Some(true);
    match slot.kind {
        SlotType::CurveLoopList => {
            let Json::Array(items) = value else {
                return Ok(());
            };
            let mut rings = Vec::new();
            for (i, h) in items.iter().enumerate() {
                let label = format!("{name} {}", i + 1);
                let c = curve(&label, h, true)?;
                loop_checks(&label, h, &c)?;
                rings.push(ring(&c));
            }
            if let Some(outer_name) = slot.rules.as_ref().and_then(|r| r.inside.clone()) {
                let Some(outer) = lookup(&outer_name).filter(|o| !o.is_null()) else {
                    return Ok(());
                };
                let oc = curve(&outer_name, &outer, true)?;
                let or = ring(&oc);
                for (i, r) in rings.iter().enumerate() {
                    if !r.iter().all(|p| point_in_ring(*p, &or)) {
                        return Err(Error::Op(format!(
                            "slot {name}: hole {} is not inside {outer_name}",
                            i + 1
                        )));
                    }
                    if ring_distance(r, &or) < CLEARANCE {
                        return Err(Error::Op(format!(
                            "slot {name}: hole {} touches {outer_name} or is within 1 mm of it",
                            i + 1
                        )));
                    }
                }
                // Holes may touch each other (in a point or along an edge, proposal 0050), but
                // not overlap, and not come closer than 1 mm without touching.
                for i in 0..rings.len() {
                    for j in i + 1..rings.len() {
                        if rings_overlap(&rings[i], &rings[j]) {
                            return Err(Error::Op(format!(
                                "slot {name}: holes {} and {} overlap",
                                i + 1,
                                j + 1
                            )));
                        }
                        let gap = ring_distance(&rings[i], &rings[j]);
                        if (TOUCH..CLEARANCE).contains(&gap) {
                            return Err(Error::Op(format!(
                                "slot {name}: holes {} and {} are within 1 mm of each other without touching",
                                i + 1,
                                j + 1
                            )));
                        }
                    }
                }
            }
            Ok(())
        }
        SlotType::CurveLoop | SlotType::Polygon if is_curve_value(value) => {
            let c = curve(name, value, true)?;
            if slot.kind == SlotType::Polygon && !c.straight() {
                return Err(Error::Op(format!(
                    "slot {name}: type polygon takes straight segments only; use curve_loop"
                )));
            }
            loop_checks(name, value, &c)
        }
        SlotType::PolygonList => {
            if let Json::Array(items) = value {
                for h in items.iter().filter(|h| is_curve_value(h)) {
                    let c = curve(name, h, true)?;
                    if !c.straight() {
                        return Err(Error::Op(format!(
                            "slot {name}: type polygon_list takes straight segments only; use curve_loop_list"
                        )));
                    }
                }
            }
            Ok(())
        }
        SlotType::Curve
        | SlotType::Curve3
        | SlotType::Path
        | SlotType::Polyline
        | SlotType::Polyline3
            if is_curve_value(value) =>
        {
            let c = curve(name, value, must_close)?;
            if matches!(slot.kind, SlotType::Polyline | SlotType::Polyline3) && !c.straight() {
                return Err(Error::Op(format!(
                    "slot {name}: type {} takes straight segments only; use {}",
                    if slot.kind == SlotType::Polyline {
                        "polyline"
                    } else {
                        "polyline3"
                    },
                    if slot.kind == SlotType::Polyline {
                        "curve"
                    } else {
                        "curve3"
                    },
                )));
            }
            if must_close && !c.closed {
                return Err(Error::Op(format!("slot {name} must be closed")));
            }
            if no_crossing && c.plan && crosses_itself(&ring(&c), c.closed) {
                return Err(Error::Op(format!("slot {name} crosses itself")));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The checks of a closed loop: closed, flat, no crossing or touching.
fn loop_checks(label: &str, value: &Json, c: &Curve) -> Result<(), Error> {
    if let Some(Json::Bool(false)) = value.get("closed") {
        return Err(Error::Op(format!("slot {label} must be closed")));
    }
    if !c.plan {
        return Err(Error::Op(format!(
            "slot {label} is flat: use [x, y] points"
        )));
    }
    if crosses_itself(&ring(c), true) {
        return Err(Error::Op(format!("slot {label} crosses itself")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn slot(kind: SlotType, rules: Json) -> Slot {
        serde_json::from_value(json!({
            "name": "boundary", "type": serde_json::to_value(kind).unwrap(), "default": null, "rules": rules
        }))
        .unwrap()
    }

    fn none(_: &str) -> Option<Json> {
        None
    }

    fn square_with_arc() -> Json {
        json!({"start": [0, 0], "segments": [
            {"line": {"to": [5, 0]}},
            {"arc": {"through": [5.707107, 0.292893], "to": [6, 1]}},
            {"line": {"to": [6, 4]}},
            {"line": {"to": [0, 4]}}], "closed": true})
    }

    #[test]
    fn a_good_loop_passes() {
        let s = slot(
            SlotType::CurveLoop,
            json!({"closed": true, "non_self_intersecting": true}),
        );
        assert!(check(&s, &square_with_arc(), &none).is_ok());
        let circle = json!({"circle": {"centre": [0, 0], "radius": 2}});
        assert!(check(&s, &circle, &none).is_ok());
    }

    #[test]
    fn a_loop_that_crosses_itself_through_an_arc_is_refused() {
        // The arc runs from one side of the diagonal to the other.
        let bow = json!({"start": [0, 0], "segments": [
            {"line": {"to": [4, 4]}},
            {"line": {"to": [4, 0]}},
            {"arc": {"through": [1, 0.5], "to": [0, 4]}}], "closed": true});
        let s = slot(SlotType::CurveLoop, json!({"closed": true}));
        let e = check(&s, &bow, &none).unwrap_err();
        assert!(e.to_string().contains("boundary crosses itself"), "{e}");
    }

    #[test]
    fn a_loop_that_touches_itself_tangentially_is_refused() {
        // Two lobes meeting at one point.
        let lobes = json!({"start": [0, 0], "segments": [
            {"arc": {"through": [1, 1], "to": [2, 0]}},
            {"arc": {"through": [3, -1], "to": [4, 0]}},
            {"arc": {"through": [3, 1], "to": [2, 0]}},
            {"arc": {"through": [1, -1], "to": [0, 0]}}], "closed": true});
        let s = slot(SlotType::CurveLoop, json!({}));
        let e = check(&s, &lobes, &none).unwrap_err();
        assert!(e.to_string().contains("crosses itself"), "{e}");
    }

    #[test]
    fn an_arc_with_its_middle_point_on_the_chord_is_refused() {
        let flat = json!({"start": [0, 0], "segments": [
            {"arc": {"through": [1, 0], "to": [2, 0]}}, {"line": {"to": [2, 2]}}], "closed": true});
        let s = slot(SlotType::CurveLoop, json!({}));
        let e = check(&s, &flat, &none).unwrap_err();
        assert!(e.to_string().starts_with("slot boundary: segment 1"), "{e}");
    }

    #[test]
    fn holes_must_clear_the_boundary_and_each_other() {
        let boundary = json!([[0, 0], [6, 0], [6, 4], [0, 4]]);
        let lookup = |n: &str| (n == "boundary").then(|| boundary.clone());
        let mut s = slot(SlotType::CurveLoopList, json!({"inside": "boundary"}));
        s.name = "holes".into();
        let ok = json!([{"circle": {"centre": [3, 2], "radius": 0.5}}]);
        assert!(check(&s, &ok, &lookup).is_ok());
        // Touching the boundary (1 mm or less away).
        let touching = json!([{"circle": {"centre": [0.5, 2], "radius": 0.4995}}]);
        let e = check(&s, &touching, &lookup).unwrap_err();
        assert!(
            e.to_string()
                .contains("slot holes: hole 1 touches boundary"),
            "{e}"
        );
        // Outside.
        let outside = json!([{"circle": {"centre": [9, 2], "radius": 0.5}}]);
        let e = check(&s, &outside, &lookup).unwrap_err();
        assert!(e.to_string().contains("not inside boundary"), "{e}");
        // Two holes that overlap.
        let two = json!([
            {"circle": {"centre": [2, 2], "radius": 0.5}},
            {"circle": {"centre": [2.6, 2], "radius": 0.5}}]);
        let e = check(&s, &two, &lookup).unwrap_err();
        assert!(e.to_string().contains("holes 1 and 2"), "{e}");
    }

    #[test]
    fn holes_may_touch_each_other_but_not_overlap_or_nearly_touch() {
        // Proposal 0050: a slab of 6 x 4 m, holes that meet.
        let boundary = json!([[0, 0], [6, 0], [6, 4], [0, 4]]);
        let lookup = |n: &str| (n == "boundary").then(|| boundary.clone());
        let mut s = slot(SlotType::CurveLoopList, json!({"inside": "boundary"}));
        s.name = "holes".into();
        let sq = |x: f64, y: f64, w: f64| json!([[x, y], [x + w, y], [x + w, y + w], [x, y + w]]);
        // In one corner point.
        let corner = json!([sq(1.0, 1.0, 1.0), sq(2.0, 2.0, 1.0)]);
        assert!(check(&s, &corner, &lookup).is_ok());
        // Along a whole edge, and along part of one.
        let edge = json!([sq(1.0, 1.0, 1.0), sq(2.0, 1.0, 1.0)]);
        assert!(check(&s, &edge, &lookup).is_ok());
        let part = json!([sq(1.0, 1.0, 1.0), sq(2.0, 1.5, 0.5)]);
        assert!(check(&s, &part, &lookup).is_ok());
        // Two circles that touch.
        let circles = json!([
            {"circle": {"centre": [2, 2], "radius": 0.5}},
            {"circle": {"centre": [3, 2], "radius": 0.5}}]);
        assert!(check(&s, &circles, &lookup).is_ok());
        // A shared edge that is a hair off straight (rounding of corners) still only touches.
        let hair = json!([
            sq(1.0, 1.0, 1.0),
            [
                [2.0 - 1e-13, 0.5],
                [3.0, 0.5],
                [3.0, 2.5],
                [2.0 + 1e-13, 2.5]
            ]
        ]);
        assert!(check(&s, &hair, &lookup).is_ok());
        // Overlap by a little, and one inside the other.
        let little = json!([sq(1.0, 1.0, 1.0), sq(1.99, 1.0, 1.0)]);
        let e = check(&s, &little, &lookup).unwrap_err();
        assert!(e.to_string().contains("holes 1 and 2 overlap"), "{e}");
        let inside = json!([sq(1.0, 1.0, 2.0), sq(1.5, 1.5, 0.5)]);
        let e = check(&s, &inside, &lookup).unwrap_err();
        assert!(e.to_string().contains("holes 1 and 2 overlap"), "{e}");
        // A gap of half a millimetre is neither touching nor clear.
        let near = json!([sq(1.0, 1.0, 1.0), sq(2.0005, 1.0, 1.0)]);
        let e = check(&s, &near, &lookup).unwrap_err();
        assert!(e.to_string().contains("within 1 mm"), "{e}");
        // A hole still may not touch the boundary.
        let wall = json!([sq(0.0, 1.0, 1.0)]);
        assert!(check(&s, &wall, &lookup).is_err());
    }

    #[test]
    fn the_straight_only_aliases_refuse_arcs() {
        let s = slot(SlotType::Polygon, json!({}));
        let e = check(&s, &square_with_arc(), &none).unwrap_err();
        assert!(e.to_string().contains("curve_loop"), "{e}");
        let s = slot(SlotType::Polyline, json!({}));
        let e = check(&s, &square_with_arc(), &none).unwrap_err();
        assert!(e.to_string().contains("curve"), "{e}");
        let straight = json!({"start": [0, 0], "segments": [{"line": {"to": [1, 0]}}, {"line": {"to": [1, 1]}}], "closed": true});
        assert!(check(&slot(SlotType::Polygon, json!({})), &straight, &none).is_ok());
    }
}
