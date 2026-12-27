//! `overlap_area(a, b, ...)` (proposal 0040): the area that simple polygons have in common.

use geo::{Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon};

use crate::value::Value;

/// A polygon from a FEEL list of `[x, y]` points; `None` for anything else or fewer than three
/// points.
fn polygon(v: &Value) -> Option<Polygon<f64>> {
    // A closed curve of lines, arcs and splines (proposal 0012) is cut into chords no further
    // than 2e-8 m from it, which keeps the area to about 1e-7 m2 for outlines of a few metres.
    if !matches!(v, Value::List(_)) {
        let curve = crate::curve::Curve::from_value(v, true).ok()?;
        let mut pts = curve.polyline(2e-8);
        if pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        if pts.len() < 3 {
            return None;
        }
        let ring: Vec<Coord<f64>> = pts.iter().map(|p| Coord { x: p[0], y: p[1] }).collect();
        return Some(Polygon::new(LineString::new(ring), vec![]));
    }
    let pts = v.as_list()?;
    if pts.len() < 3 {
        return None;
    }
    let ring: Vec<Coord<f64>> = pts
        .iter()
        .map(|p| match p.as_list() {
            Some([x, y, ..]) => x
                .as_number()
                .zip(y.as_number())
                .map(|(x, y)| Coord { x, y }),
            _ => None,
        })
        .collect::<Option<_>>()?;
    Some(Polygon::new(LineString::new(ring), vec![]))
}

/// The area common to all the polygons given (two or more), in the units of the points squared:
/// `0` when they do not all overlap, `null` when an argument is not a list of at least three
/// `[x, y]` points.
pub fn call(args: &[Value]) -> Value {
    let Some(polys) = args.iter().map(polygon).collect::<Option<Vec<_>>>() else {
        return Value::Null;
    };
    let mut it = polys.into_iter();
    let Some(first) = it.next() else {
        return Value::Null;
    };
    let mut common = MultiPolygon::new(vec![first]);
    for p in it {
        common = common.intersection(&p);
    }
    Value::Number(common.unsigned_area())
}

#[cfg(test)]
mod tests {
    use crate::{Scope, eval_str};

    fn num(src: &str) -> Option<f64> {
        match eval_str(src, &Scope::new()).unwrap() {
            crate::Value::Number(n) => Some(n),
            _ => None,
        }
    }

    #[test]
    fn overlap_of_two_squares() {
        let n =
            num("overlap_area([[0, 0], [2, 0], [2, 2], [0, 2]], [[1, 1], [3, 1], [3, 3], [1, 3]])");
        assert!((n.unwrap() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_closed_curve_is_a_polygon_of_chords() {
        let half = "{start: [2, 0], closed: true, segments: [{arc: {through: [0, 2], to: [-2, 0]}}, {line: {to: [2, 0]}}]}";
        // The half disc (area 2 pi) against the square [0, 1] x [-1, 1]: 1 m x 1 m above the
        // axis, the part below the axis is outside.
        let n = num(&format!(
            "overlap_area({half}, [[0, -1], [1, -1], [1, 1], [0, 1]])"
        ))
        .unwrap();
        assert!((n - 1.0).abs() < 1e-6, "{n}");
        // The whole half disc inside a big square.
        let m = num(&format!(
            "overlap_area({half}, [[-9, -9], [9, -9], [9, 9], [-9, 9]])"
        ))
        .unwrap();
        assert!((m - 2.0 * std::f64::consts::PI).abs() < 1e-5, "{m}");
    }

    #[test]
    fn disjoint_and_inside() {
        assert_eq!(
            num("overlap_area([[0, 0], [1, 0], [1, 1], [0, 1]], [[5, 5], [6, 5], [6, 6], [5, 6]])"),
            Some(0.0)
        );
        let n =
            num("overlap_area([[0, 0], [4, 0], [4, 4], [0, 4]], [[1, 1], [2, 1], [2, 2], [1, 2]])");
        assert!((n.unwrap() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn either_direction_and_concave() {
        // An L of area 12 and a square across its inner corner.
        let l = "[[0, 0], [4, 0], [4, 2], [2, 2], [2, 4], [0, 4]]";
        let sq = "[[1, 1], [3, 1], [3, 3], [1, 3]]";
        let a = num(&format!("overlap_area({l}, {sq})")).unwrap();
        let b = num(&format!("overlap_area({sq}, {l})")).unwrap();
        assert!((a - 3.0).abs() < 1e-12 && (a - b).abs() < 1e-12);
        let r =
            num("overlap_area([[0, 0], [1, 0], [1, 1], [0, 1]], [[1, 0], [2, 0], [2, 1], [1, 1]])");
        assert_eq!(r, Some(0.0));
    }

    #[test]
    fn three_polygons() {
        let n = num(
            "overlap_area([[0, 0], [4, 0], [4, 4], [0, 4]], [[1, 1], [5, 1], [5, 5], [1, 5]], [[2, 0], [6, 0], [6, 3], [2, 3]])",
        );
        // The three share [2, 4] x [1, 3].
        assert!((n.unwrap() - 4.0).abs() < 1e-12);
    }

    #[test]
    fn bad_arguments_give_null() {
        assert_eq!(
            num("overlap_area([[0, 0], [1, 1]], [[0, 0], [1, 0], [1, 1]])"),
            None
        );
        assert_eq!(num("overlap_area(1, 2)"), None);
    }
}
