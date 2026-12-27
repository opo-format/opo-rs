//! Roofs over boundaries with concave arcs (proposal 0041, stage 3c): the refusals and the
//! cones. The volumes are checked against a brute-force sum in `roof_arcs.rs`.

use opo_feel::{Scope, Value, eval_str};

const CLASH: &str = "{start: [0, 0], closed: true, segments: [{line: {to: [2.5, 0]}}, {arc: {through: [6, 3.5], to: [9.5, 0]}}, {line: {to: [12, 0]}}, {line: {to: [12, 3]}}, {line: {to: [0, 3]}}]}";
const NOTCH: &str = "{start: [0, 0], closed: true, segments: [{line: {to: [8, 0]}}, {arc: {through: [10, 2], to: [8, 4]}}, {line: {to: [4, 4]}}, {line: {to: [4, 8]}}, {line: {to: [0, 8]}}]}";
const CUSP: &str = "{start: [0, 0], closed: true, segments: [{line: {to: [4, 0]}}, {arc: {through: [3, 1], to: [4, 2]}}, {line: {to: [0, 2]}}]}";
const BITE: &str = "{start: [0, 0], closed: true, segments: [{line: {to: [4.5, 0]}}, {arc: {through: [6, 1.5], to: [7.5, 0]}}, {line: {to: [12, 0]}}, {line: {to: [12, 6]}}, {line: {to: [0, 6]}}]}";

fn eval(e: &str) -> Value {
    eval_str(e, &Scope::default()).unwrap()
}

fn problem(b: &str) -> String {
    match eval(&format!("roof_planes_problem({b}, 30)")) {
        Value::String(s) => s,
        v => panic!("{v:?}"),
    }
}

#[test]
fn a_circle_that_reaches_another_edge_is_refused_with_its_reason() {
    assert_eq!(eval(&format!("roof_planes({CLASH}, 30)")), Value::Null);
    assert!(
        problem(CLASH).contains("circle of the concave arc"),
        "{}",
        problem(CLASH)
    );
}

#[test]
fn a_corner_that_turns_the_other_way_is_refused() {
    assert_eq!(eval(&format!("roof_planes({NOTCH}, 30)")), Value::Null);
    assert!(
        problem(NOTCH).contains("turns the wrong way"),
        "{}",
        problem(NOTCH)
    );
}

#[test]
fn an_arc_that_doubles_back_is_refused() {
    assert_eq!(eval(&format!("roof_planes({CUSP}, 30)")), Value::Null);
    assert!(problem(CUSP).contains("double back"), "{}", problem(CUSP));
}

#[test]
fn the_cone_over_a_concave_arc_is_below_the_eaves_and_flagged() {
    let r = |k: &str| eval(&format!("roof_planes({BITE}, 30).slopes[2].{k}"));
    assert_eq!(r("concave"), Value::Bool(true));
    assert_eq!(r("surface"), Value::String("cone".into()));
    let Value::Number(apex) = r("apex_height") else {
        panic!()
    };
    assert!((apex + 1.5 * 30f64.to_radians().tan()).abs() < 1e-12);
    let Value::Number(sweep) = r("sweep") else {
        panic!()
    };
    assert!((sweep + 180.0).abs() < 1e-9);
    // The other slopes are planes and not concave.
    assert_eq!(
        eval(&format!("roof_planes({BITE}, 30).slopes[1].concave")),
        Value::Null
    );
}

const FILLET: &str = "{start: [0, 0], closed: true, segments: [{line: {to: [8, 0]}}, {line: {to: [8, 4]}}, {line: {to: [5, 4]}}, {arc: {through: [4.292893218813452, 4.292893218813452], to: [4, 5]}}, {line: {to: [4, 8]}}, {line: {to: [0, 8]}}]}";
const END: &str = "{start: [0, 0], closed: true, segments: [{line: {to: [10, 0]}}, {arc: {through: [9, 3], to: [10, 6]}}, {line: {to: [0, 6]}}]}";
// A round end beside a steeper straight end: the cone meets planes in curves (convex arcs).
const ROUND: &str = "{start: [-3, 0], closed: true, segments: [{line: {to: [3, 0]}}, {arc: {through: [0, 3], to: [-3, 0]}}]}";
const HALF_ROUND: &str = "{start: [0, 0], closed: true, segments: [{line: {to: [8, 0]}}, {arc: {through: [10, 2], to: [8, 4]}}, {line: {to: [0, 4]}}]}";

#[test]
fn the_outline_of_every_cell_has_the_area_of_the_cell() {
    for b in [BITE, END, FILLET, ROUND, HALF_ROUND] {
        let Value::List(diffs) = eval(&format!(
            "for s in roof_planes({b}, 30).slopes return if s.outline = null then 1000 else area(s.outline) - s.plan_area"
        )) else {
            panic!("no roof for {b}")
        };
        assert!(!diffs.is_empty());
        for d in diffs {
            let Value::Number(d) = d else { panic!() };
            assert!(d.abs() < 1e-6, "{d} in {b}");
        }
    }
}
