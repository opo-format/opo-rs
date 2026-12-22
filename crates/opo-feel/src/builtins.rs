//! Built-in functions (spec §4.4): the FEEL subset plus OPO's unit helpers and trigonometry
//! in degrees.

use crate::Error;
use crate::value::{EPSILON, Value};

const NAMES: [&str; 46] = [
    "layout",
    "component_for",
    "cells_with_component",
    "runs",
    "pieces",
    "support_runs",
    "roof_planes",
    "roof_planes_problem",
    "overlap_area",
    "mm",
    "cm",
    "m",
    "inch",
    "ft",
    "deg",
    "min",
    "max",
    "abs",
    "sqrt",
    "ceiling",
    "floor",
    "round",
    "modulo",
    "sin",
    "cos",
    "tan",
    "atan2",
    "sum",
    "count",
    "sublist",
    "flatten",
    "append",
    "concatenate",
    "reverse",
    "index_of",
    "list_contains",
    "not",
    "area",
    "perimeter",
    "length",
    "point_at",
    "divide",
    "count_by_spacing",
    "sub_curve",
    "bounds",
    "offset",
];

/// True if `name` is a built-in function.
pub fn is_builtin(name: &str) -> bool {
    NAMES.contains(&name)
}

fn arity(name: &str, args: &[Value], ok: impl Fn(usize) -> bool) -> Result<(), Error> {
    if ok(args.len()) {
        Ok(())
    } else {
        Err(Error::Arity {
            function: name.into(),
            given: args.len(),
        })
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_number()
}

/// Apply a number function to the single argument; non-numbers give null.
fn unary(name: &str, args: &[Value], f: impl Fn(f64) -> f64) -> Result<Value, Error> {
    arity(name, args, |n| n == 1)?;
    Ok(match num(&args[0]) {
        Some(x) => {
            let r = f(x);
            if r.is_finite() {
                Value::Number(r)
            } else {
                Value::Null
            }
        }
        None => Value::Null,
    })
}

/// The numbers of `f(list)` or `f(a, b, …)`; `None` if any item is not a number.
fn numbers(args: &[Value]) -> Option<Vec<f64>> {
    let items: &[Value] = match args {
        [Value::List(l)] => l,
        _ => args,
    };
    items.iter().map(num).collect()
}

/// Round half to even at `scale` decimals; values within [`EPSILON`] of a half are halves.
fn round_half_even(x: f64, scale: i32) -> f64 {
    let f = 10f64.powi(scale);
    let y = x * f;
    let lo = y.floor();
    let frac = y - lo;
    let r = if (frac - 0.5).abs() < EPSILON {
        if lo % 2.0 == 0.0 { lo } else { lo + 1.0 }
    } else if frac > 0.5 {
        lo + 1.0
    } else {
        lo
    };
    r / f
}

fn flatten_into(items: &[Value], out: &mut Vec<Value>) {
    for v in items {
        match v {
            Value::List(l) => flatten_into(l, out),
            other => out.push(other.clone()),
        }
    }
}

/// Call a built-in function. The caller has checked [`is_builtin`].
pub(crate) fn call(name: &str, args: &[Value]) -> Result<Value, Error> {
    Ok(match name {
        "layout" => return crate::layout::call(args),
        // The object for a member class in a class map, else its `default`; a plain object
        // id is returned as it is (proposal 0001 §2).
        "component_for" => {
            arity(name, args, |n| n == 2)?;
            match (&args[0], &args[1]) {
                (Value::Context(m), Value::String(cls)) => m
                    .get(cls)
                    .filter(|v| !matches!(v, Value::Null))
                    .or_else(|| m.get("default"))
                    .cloned()
                    .unwrap_or(Value::Null),
                (Value::String(id), _) => Value::String(id.clone()),
                _ => Value::Null,
            }
        }
        // The cells of a grid that are not empty (proposal 0028) or subdivided (0031): `cells_with_component(g)`.
        "cells_with_component" => {
            arity(name, args, |n| n == 1)?;
            match &args[0] {
                Value::Context(g) => match g.get("cells") {
                    Some(Value::List(cells)) => Value::List(
                        cells
                            .iter()
                            .filter(|c| {
                                // Not empty (0028) and not divided into sub-cells (0031).
                                !matches!(c, Value::Context(m)
                                    if matches!(m.get("empty"), Some(Value::Bool(true)))
                                        || matches!(m.get("subdivided"), Some(Value::Bool(true))))
                            })
                            .cloned()
                            .collect(),
                    ),
                    _ => Value::Null,
                },
                _ => Value::Null,
            }
        }
        // Every run of every segment of a grid, with the data of its segment (proposal 0029 §2):
        // `runs(g)`. A run replaces the segment's `start`, `end`, `path`, `length`, trims and
        // end cuts and adds `from`, `to` and `run`.
        "runs" => {
            arity(name, args, |n| n == 1)?;
            expand(&args[0], "segments", "runs", "run")
        }
        // Every run of every support of a grid, with the data of its support (proposal 0030):
        // `support_runs(g)`. A run replaces the support's `start`, `end`, `path`, `length` and
        // trims and adds `from`, `to` and `part` (`run` already says which run of the baseline).
        "support_runs" => {
            arity(name, args, |n| n == 1)?;
            expand(&args[0], "supports", "runs", "part")
        }
        // The slopes of a hip roof over any polygon (proposal 0034):
        // `roof_planes(boundary, slopes, options)`. `null` when there is no roof;
        // `roof_planes_problem` with the same arguments says why (and is `null` when there is one).
        "roof_planes" | "roof_planes_problem" => {
            arity(name, args, |n| n == 2 || n == 3)?;
            if matches!(args.first(), Some(Value::Context(_))) {
                // A boundary with arcs (proposal 0041).
                match (name, crate::roof_arcs::call(args)) {
                    ("roof_planes", Ok(v)) => v,
                    ("roof_planes_problem", Err(e)) => Value::String(e),
                    _ => Value::Null,
                }
            } else {
                match (name, crate::roof::call(args)) {
                    ("roof_planes", Ok(r)) => crate::roof::to_value(&r),
                    ("roof_planes_problem", Err(e)) => Value::String(e),
                    _ => Value::Null,
                }
            }
        }
        // The area two polygons have in common (proposal 0040): `overlap_area(a, b)`.
        "overlap_area" => {
            arity(name, args, |n| n >= 2)?;
            crate::overlap::call(args)
        }
        // Every piece of every cell of a grid that is not empty or subdivided, with the data of its cell:
        // `pieces(g)`. A piece replaces the cell's `outline`, `panel_outline`, `insets` and
        // `area` and adds `voids` and `piece`.
        "pieces" => {
            arity(name, args, |n| n == 1)?;
            let cells = match &args[0] {
                Value::Context(g) => g.get("cells").cloned(),
                _ => None,
            };
            let kept = match cells {
                Some(Value::List(l)) => Value::List(
                    l.into_iter()
                        .filter(|c| {
                            !matches!(c, Value::Context(m) if matches!(m.get("empty"), Some(Value::Bool(true)))
                                || matches!(m.get("subdivided"), Some(Value::Bool(true))))
                        })
                        .collect(),
                ),
                _ => return Ok(Value::Null),
            };
            let mut g = std::collections::BTreeMap::new();
            g.insert("cells".to_string(), kept);
            expand(&Value::Context(g), "cells", "pieces", "piece")
        }
        "mm" => return unary(name, args, |v| v / 1000.0),
        "cm" => return unary(name, args, |v| v / 100.0),
        "m" | "deg" => return unary(name, args, |v| v),
        "inch" => return unary(name, args, |v| v * 0.0254),
        "ft" => return unary(name, args, |v| v * 0.3048),
        "abs" => return unary(name, args, f64::abs),
        "sqrt" => return unary(name, args, f64::sqrt),
        // Values within EPSILON of a whole number are that number (ceiling(2.8 / 0.175) = 16).
        "ceiling" => return unary(name, args, |v| (v - EPSILON).ceil()),
        "floor" => return unary(name, args, |v| (v + EPSILON).floor()),
        "sin" => return unary(name, args, |a| a.to_radians().sin()),
        "cos" => return unary(name, args, |a| a.to_radians().cos()),
        "tan" => return unary(name, args, |a| a.to_radians().tan()),
        "atan2" => {
            arity(name, args, |n| n == 2)?;
            match (num(&args[0]), num(&args[1])) {
                (Some(y), Some(x)) => Value::Number(y.atan2(x).to_degrees()),
                _ => Value::Null,
            }
        }
        "round" => {
            arity(name, args, |n| n == 1 || n == 2)?;
            let scale = if args.len() == 2 {
                num(&args[1])
            } else {
                Some(0.0)
            };
            match (num(&args[0]), scale) {
                (Some(x), Some(s)) => Value::Number(round_half_even(x, s.trunc() as i32)),
                _ => Value::Null,
            }
        }
        "modulo" => {
            arity(name, args, |n| n == 2)?;
            match (num(&args[0]), num(&args[1])) {
                (Some(_), Some(0.0)) => Value::Null,
                // The result has the sign of the divisor.
                (Some(a), Some(b)) => Value::Number(a - b * (a / b).floor()),
                _ => Value::Null,
            }
        }
        "min" | "max" => {
            arity(name, args, |n| n >= 1)?;
            match numbers(args) {
                Some(xs) if !xs.is_empty() => Value::Number(if name == "min" {
                    xs.into_iter().fold(f64::INFINITY, f64::min)
                } else {
                    xs.into_iter().fold(f64::NEG_INFINITY, f64::max)
                }),
                _ => Value::Null,
            }
        }
        "sum" => {
            arity(name, args, |n| n >= 1)?;
            // sum([]) is null, as in FEEL.
            match numbers(args) {
                Some(xs) if !xs.is_empty() => Value::Number(xs.iter().sum()),
                _ => Value::Null,
            }
        }
        "count" => {
            arity(name, args, |n| n == 1)?;
            match &args[0] {
                Value::List(l) => Value::Number(l.len() as f64),
                _ => Value::Null,
            }
        }
        "sublist" => {
            arity(name, args, |n| n == 2 || n == 3)?;
            let (Value::List(l), Some(start)) = (&args[0], num(&args[1])) else {
                return Ok(Value::Null);
            };
            let n = l.len() as i64;
            let start = start.trunc() as i64;
            let s = if start > 0 { start - 1 } else { n + start }.clamp(0, n) as usize;
            let e = match args.get(2) {
                None => l.len(),
                Some(len) => match num(len) {
                    Some(len) => (s + len.max(0.0).trunc() as usize).min(l.len()),
                    None => return Ok(Value::Null),
                },
            };
            Value::List(l[s..e].to_vec())
        }
        "flatten" => {
            arity(name, args, |n| n == 1)?;
            match &args[0] {
                Value::List(l) => {
                    let mut out = Vec::new();
                    flatten_into(l, &mut out);
                    Value::List(out)
                }
                _ => Value::Null,
            }
        }
        "append" => {
            arity(name, args, |n| n >= 1)?;
            match &args[0] {
                Value::List(l) => Value::List(l.iter().chain(&args[1..]).cloned().collect()),
                _ => Value::Null,
            }
        }
        "concatenate" => {
            let mut out = Vec::new();
            for a in args {
                match a {
                    Value::List(l) => out.extend(l.iter().cloned()),
                    _ => return Ok(Value::Null),
                }
            }
            Value::List(out)
        }
        "reverse" => {
            arity(name, args, |n| n == 1)?;
            match &args[0] {
                Value::List(l) => Value::List(l.iter().rev().cloned().collect()),
                _ => Value::Null,
            }
        }
        "index_of" => {
            arity(name, args, |n| n == 2)?;
            match &args[0] {
                Value::List(l) => Value::List(
                    l.iter()
                        .enumerate()
                        .filter(|(_, v)| v.feel_eq(&args[1]))
                        .map(|(i, _)| Value::Number((i + 1) as f64))
                        .collect(),
                ),
                _ => Value::Null,
            }
        }
        "list_contains" => {
            arity(name, args, |n| n == 2)?;
            match &args[0] {
                Value::List(l) => Value::Bool(l.iter().any(|v| v.feel_eq(&args[1]))),
                _ => Value::Null,
            }
        }
        "area" | "perimeter" | "length" => {
            arity(name, args, |n| n == 1)?;
            return Ok(crate::curve::call(name, args));
        }
        "point_at" | "divide" | "count_by_spacing" => {
            arity(name, args, |n| n == 2)?;
            return Ok(crate::curve::call(name, args));
        }
        "sub_curve" => {
            arity(name, args, |n| n == 3)?;
            return Ok(crate::curve::call(name, args));
        }
        "bounds" => {
            arity(name, args, |n| n == 1)?;
            return Ok(crate::offset::bounds_value(&args[0]).unwrap_or(Value::Null));
        }
        "offset" => {
            arity(name, args, |n| n == 2 || n == 3)?;
            let r = args[1].as_number().ok_or(()).and_then(|d| {
                let join = crate::offset::join_of(args.get(2)).map_err(|_| ())?;
                crate::offset::offset_value(&args[0], d, join).map_err(|_| ())
            });
            return Ok(r.unwrap_or(Value::Null));
        }
        "not" => {
            arity(name, args, |n| n == 1)?;
            match &args[0] {
                Value::Bool(b) => Value::Bool(!b),
                _ => Value::Null,
            }
        }
        _ => return Err(Error::UnknownName(name.into())),
    })
}

/// The items of `list` in the context `g`, each one split over its own `inner` list: one item
/// for every element, with the element's fields over the item's (proposal 0029). `index_name`
/// is the position of the element in its list.
fn expand(g: &Value, list: &str, inner: &str, index_name: &str) -> Value {
    let Value::Context(g) = g else {
        return Value::Null;
    };
    let Some(Value::List(items)) = g.get(list) else {
        return Value::Null;
    };
    let mut out = Vec::new();
    for item in items {
        let Value::Context(base) = item else {
            continue;
        };
        let Some(Value::List(parts)) = base.get(inner) else {
            continue;
        };
        for (k, part) in parts.iter().enumerate() {
            let Value::Context(over) = part else {
                continue;
            };
            let mut m = base.clone();
            m.remove(inner);
            for (key, v) in over {
                m.insert(key.clone(), v.clone());
            }
            m.insert(index_name.to_string(), Value::Number(k as f64));
            out.push(Value::Context(m));
        }
    }
    Value::List(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Scope, eval_str};

    fn ev(src: &str) -> Value {
        eval_str(src, &Scope::new()).unwrap()
    }

    #[test]
    fn wrong_argument_count_is_an_error() {
        assert!(matches!(
            eval_str("abs(1, 2)", &Scope::new()),
            Err(Error::Arity { .. })
        ));
        assert!(matches!(
            eval_str("count()", &Scope::new()),
            Err(Error::Arity { .. })
        ));
    }

    #[test]
    fn invalid_arguments_give_null() {
        assert_eq!(ev("sqrt(-1)"), Value::Null);
        assert_eq!(ev("min([])"), Value::Null);
        assert_eq!(ev("max([1, null])"), Value::Null);
        assert_eq!(ev("sum([1, null])"), Value::Null);
        assert_eq!(ev("modulo(1, 0)"), Value::Null);
        assert_eq!(ev("count(1)"), Value::Null);
        assert_eq!(ev("mm(\"a\")"), Value::Null);
        assert_eq!(ev("concatenate([1], 2)"), Value::Null);
    }

    #[test]
    fn round_ties_go_to_even_with_tolerance() {
        assert_eq!(round_half_even(0.125, 2), 0.12);
        assert_eq!(round_half_even(-2.5, 0), -2.0);
        assert_eq!(round_half_even(1250.0, -2), 1200.0);
        // 2.675 is 2.67499999… in binary; within the tolerance it is a half, so it goes to even.
        assert_eq!(round_half_even(2.675, 2), 2.68);
    }

    #[test]
    fn floor_and_ceiling_snap_near_whole_numbers() {
        assert_eq!(ev("floor(2.9999999999)"), Value::Number(3.0));
        assert_eq!(ev("ceiling(3.0000000001)"), Value::Number(3.0));
    }

    #[test]
    fn sublist_edges() {
        assert_eq!(ev("sublist([1, 2, 3], 5)"), ev("[]"));
        assert_eq!(ev("sublist([1, 2, 3], -9, 1)"), ev("[1]"));
        assert_eq!(ev("sublist([1, 2, 3], 2, 9)"), ev("[2, 3]"));
    }

    #[test]
    fn roof_planes_over_arcs() {
        let num = |v: &Value| v.as_number().unwrap();
        // A circle of 5 m radius at 30 degrees: one cone.
        let c = "{circle: {centre: [0, 0], radius: 5}}";
        let a = ev(&format!("roof_planes({c}, 30).slopes[1].area"));
        let want = std::f64::consts::PI * 25.0 / 30f64.to_radians().cos();
        assert!((num(&a) - want).abs() < 1e-6, "{a:?} {want}");
        let h = ev(&format!("roof_planes({c}, 30).slopes[1].apex_height"));
        assert!((num(&h) - 5.0 * 30f64.to_radians().tan()).abs() < 1e-9);
        let v = ev(&format!("roof_planes({c}, 30).slopes[1].volume"));
        let want = std::f64::consts::PI * 125.0 * 30f64.to_radians().tan() / 3.0;
        assert!((num(&v) - want).abs() < 1e-6, "{v:?} {want}");
        // 10 x 6 m, corner radius 1 m, 30 degrees: slopes 68.291 m2.
        let r = "{start: [1, 0], closed: true, segments: [\
            {line: {to: [9, 0]}}, {arc: {through: [9.7071067811865, 0.2928932188135], to: [10, 1]}},\
            {line: {to: [10, 5]}}, {arc: {through: [9.7071067811865, 5.7071067811865], to: [9, 6]}},\
            {line: {to: [1, 6]}}, {arc: {through: [0.2928932188135, 5.7071067811865], to: [0, 5]}},\
            {line: {to: [0, 1]}}, {arc: {through: [0.2928932188135, 0.2928932188135], to: [1, 0]}}]}";
        let total = ev(&format!(
            "sum(for s in roof_planes({r}, 30).slopes return s.area)"
        ));
        assert!((num(&total) - 68.291).abs() < 1e-3, "{total:?}");
        let plan = ev(&format!(
            "sum(for s in roof_planes({r}, 30).slopes return s.plan_area)"
        ));
        assert!(
            (num(&plan) - (60.0 - (4.0 - std::f64::consts::PI))).abs() < 1e-6,
            "{plan:?}"
        );
        assert_eq!(ev(&format!("count(roof_planes({r}, 30).ridges)")), ev("1"));
    }

    #[test]
    fn roof_planes_over_arcs_cut_off_flat() {
        let num = |v: &Value| v.as_number().unwrap();
        let c = "{circle: {centre: [0, 0], radius: 5}}";
        let t0 = 1.0 / 30f64.to_radians().tan();
        let pi = std::f64::consts::PI;
        let a = ev(&format!(
            "roof_planes({c}, 30, {{cut_height: 1}}).slopes[1].plan_area"
        ));
        assert!(
            (num(&a) - pi * (25.0 - (5.0 - t0).powi(2))).abs() < 1e-6,
            "{a:?}"
        );
        let top = ev(&format!("roof_planes({c}, 30, {{cut_height: 1}}).top.area"));
        assert!(
            (num(&top) - pi * (5.0 - t0).powi(2)).abs() < 1e-6,
            "{top:?}"
        );
        // A cut above the roof leaves it whole.
        assert_eq!(
            ev(&format!("roof_planes({c}, 30, {{cut_height: 9}}).top")),
            Value::Null
        );
        // 10 x 6 m rectangle drawn as a curve, cut at 1 m: hips are cut where they cross.
        let r = "{start: [0, 0], closed: true, segments: [{line: {to: [10, 0]}}, {line: {to: [10, 6]}}, {line: {to: [0, 6]}}]}";
        let z = ev(&format!(
            "roof_planes({r}, 30, {{cut_height: 1}}).hips[1].end[3]"
        ));
        assert!((num(&z) - 1.0).abs() < 1e-9, "{z:?}");
        let tp = ev(&format!("roof_planes({r}, 30, {{cut_height: 1}}).top.area"));
        let t = 1.0 / 30f64.to_radians().tan();
        assert!(
            (num(&tp) - (10.0 - 2.0 * t) * (6.0 - 2.0 * t)).abs() < 1e-6,
            "{tp:?}"
        );
    }

    #[test]
    fn roof_planes_over_arcs_says_when_a_cell_is_straight() {
        // Rounded corners of 1 m on 10 x 6 m: every cell is a polygon or a sector.
        let r = "{start: [1, 0], closed: true, segments: [\
            {line: {to: [9, 0]}}, {arc: {through: [9.7071067811865, 0.2928932188135], to: [10, 1]}},\
            {line: {to: [10, 5]}}, {arc: {through: [9.7071067811865, 5.7071067811865], to: [9, 6]}},\
            {line: {to: [1, 6]}}, {arc: {through: [0.2928932188135, 5.7071067811865], to: [0, 5]}},\
            {line: {to: [0, 1]}}, {arc: {through: [0.2928932188135, 0.2928932188135], to: [1, 0]}}]}";
        assert_eq!(
            ev(&format!(
                "sum(for s in roof_planes({r}, 30).slopes return if s.straight then 0 else 1)"
            )),
            ev("0")
        );
        let cone = ev(&format!("roof_planes({r}, 30).slopes[2].sweep"));
        assert!((cone.as_number().unwrap() - 90.0).abs() < 1e-9, "{cone:?}");
        // A half disc of radius 3 on a straight base: the cone meets the base plane in a
        // parabola, so both cells are curved.
        let q = "{start: [-3, 0], closed: true, segments: [{line: {to: [3, 0]}}, {arc: {through: [0, 3], to: [-3, 0]}}]}";
        assert_eq!(
            ev(&format!(
                "sum(for s in roof_planes({q}, 30).slopes return if s.straight then 0 else 1)"
            )),
            ev("2")
        );
        // Their areas still add up to the plan: a half disc.
        let plan = ev(&format!(
            "sum(for s in roof_planes({q}, 30).slopes return s.plan_area)"
        ));
        let want = 4.5 * std::f64::consts::PI;
        assert!(
            (plan.as_number().unwrap() - want).abs() < 1e-6,
            "{plan:?} {want}"
        );
    }

    #[test]
    fn roof_planes_over_arcs_takes_an_angle_for_each_edge() {
        // Half disc of radius 3: base at 45°, round part at 30°; they meet in corners.
        let d = "{start: [-3, 0], closed: true, segments: [{line: {to: [3, 0]}}, {arc: {through: [0, 3], to: [-3, 0]}}]}";
        let angle = ev(&format!("roof_planes({d}, [45, 30]).slopes[1].angle"));
        assert_eq!(angle, ev("45"));
        let plan = ev(&format!(
            "sum(for s in roof_planes({d}, [45, 30]).slopes return s.plan_area)"
        ));
        assert!((plan.as_number().unwrap() - 4.5 * std::f64::consts::PI).abs() < 1e-6);
        // The base is steeper, so its plane is higher over the same plan: its slope area is
        // plan / cos 45°.
        let base = ev(&format!("roof_planes({d}, [45, 30]).slopes[1].area"));
        let base_plan = ev(&format!("roof_planes({d}, [45, 30]).slopes[1].plan_area"));
        assert!(
            (base.as_number().unwrap() - base_plan.as_number().unwrap() / 45f64.to_radians().cos())
                .abs()
                < 1e-9
        );
        // Edges that meet without a corner cannot change slope.
        let s = "{start: [0, 0], closed: true, segments: [{line: {to: [4, 0]}}, {arc: {through: [6, 2], to: [4, 4]}}, {line: {to: [0, 4]}}, {line: {to: [0, 0]}}]}";
        assert!(matches!(
            ev(&format!("roof_planes_problem({s}, [30, 45, 30, 30])")),
            Value::String(_)
        ));
    }

    #[test]
    fn roof_planes_refuses_a_boundary_with_arcs_for_now() {
        let q = "roof_planes_problem({segments: []}, 30)";
        assert!(matches!(ev(q), Value::String(_)));
        assert_eq!(ev("roof_planes({segments: []}, 30)"), Value::Null);
    }

    #[test]
    fn roof_planes_reads_a_boundary_slopes_and_options() {
        let b = "[[0, 0], [10, 0], [10, 6], [0, 6]]";
        assert_eq!(ev(&format!("count(roof_planes({b}, 30).slopes)")), ev("4"));
        assert_eq!(
            ev(&format!("roof_planes({b}, 30).ridges[1].length")),
            ev("4")
        );
        assert_eq!(
            ev(&format!("count(roof_planes({b}, [30, 90, 30, 90]).gables)")),
            ev("2")
        );
        assert_eq!(
            ev(&format!("roof_planes({b}, 30, {{cut_height: 1}}).top.z")),
            ev("1")
        );
        assert_eq!(ev(&format!("roof_planes({b}, 30).top")), Value::Null);
        // No roof: null, and the problem says why.
        assert_eq!(ev(&format!("roof_planes({b}, 120)")), Value::Null);
        assert_eq!(ev(&format!("roof_planes({b}, [30, 30])")), Value::Null);
        assert_eq!(ev(&format!("roof_planes_problem({b}, 30)")), Value::Null);
        assert!(matches!(
            ev(&format!("roof_planes_problem({b}, 120)")),
            Value::String(s) if s.contains("120")
        ));
        assert_eq!(ev("roof_planes(1, 30)"), Value::Null);
    }

    #[test]
    fn index_of_and_contains_use_number_tolerance() {
        assert_eq!(ev("index_of([0.3, 1], 0.1 + 0.2)"), ev("[1]"));
        assert_eq!(ev("list_contains([0.3], 0.1 + 0.2)"), Value::Bool(true));
    }

    #[test]
    fn runs_and_pieces_split_a_grid_over_its_parts() {
        let g = r#"{segments: [{id: "a", length: 2, runs: [{length: 1}, {length: 0.5}]}, {id: "b", length: 1, runs: []}],
                    cells: [{id: "c", empty: false, area: 4, pieces: [{area: 3}, {area: 1}]}, {id: "d", empty: true, pieces: [{area: 9}]}]}"#;
        assert_eq!(ev(&format!("count(runs({g}))")), ev("2"));
        assert_eq!(ev(&format!("runs({g})[2].id")), ev(r#""a""#));
        assert_eq!(ev(&format!("runs({g})[2].length")), ev("0.5"));
        assert_eq!(ev(&format!("runs({g})[2].run")), ev("1"));
        assert_eq!(ev(&format!("count(pieces({g}))")), ev("2"));
        assert_eq!(ev(&format!("pieces({g})[1].area")), ev("3"));
        assert_eq!(ev(&format!("pieces({g})[2].id")), ev(r#""c""#));
        let sp = r#"{supports: [{id: "s", run: 0, length: 3, runs: [{length: 1}, {length: 1.5}]}, {id: "t", length: 3, runs: []}]}"#;
        assert_eq!(ev(&format!("count(support_runs({sp}))")), ev("2"));
        assert_eq!(ev(&format!("support_runs({sp})[2].length")), ev("1.5"));
        assert_eq!(ev(&format!("support_runs({sp})[2].part")), ev("1"));
        assert_eq!(ev(&format!("support_runs({sp})[2].run")), ev("0"));
        assert_eq!(ev("support_runs(1)"), Value::Null);
        assert_eq!(ev("runs(1)"), Value::Null);
    }

    #[test]
    fn component_for_reads_class_maps() {
        assert_eq!(
            ev(r#"component_for({main: "a", default: "d"}, "main")"#),
            ev(r#""a""#)
        );
        assert_eq!(
            ev(r#"component_for({main: "a", default: "d"}, "spandrel")"#),
            ev(r#""d""#)
        );
        assert_eq!(ev(r#"component_for("x", "main")"#), ev(r#""x""#));
        assert_eq!(ev("component_for(1, 2)"), Value::Null);
    }

    #[test]
    fn builtin_list_is_complete() {
        for n in ["mm", "not", "list_contains", "atan2"] {
            assert!(is_builtin(n));
        }
        assert!(is_builtin("length"));
        assert!(!is_builtin("extrude"));
    }
}
