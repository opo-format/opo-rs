//! The exact volume of a body cut twice (a difference cut again): cutters that share space are
//! not counted twice (opo-rs#305, after #283).

use opo_recipe::exact::{Body, Loop};

fn slab() -> Body {
    Body::Extrusion {
        outer: Loop::polygon(&[
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 4.0, 0.0],
            [0.0, 4.0, 0.0],
        ]),
        holes: vec![],
        direction: [0.0, 0.0, 1.0],
    }
}

fn round(c: [f64; 2], r: f64) -> Body {
    Body::Extrusion {
        outer: Loop::circle(c, r, -0.5),
        holes: vec![],
        direction: [0.0, 0.0, 2.0],
    }
}

fn cut(from: Body, minus: Vec<Body>) -> Body {
    Body::Difference {
        from: Box::new(from),
        minus,
    }
}

/// A result that is a number must be the right one; a refusal is allowed, a wrong number is not.
fn right_or_refused(v: Result<f64, String>, want: f64) {
    match v {
        Ok(v) => assert!((v - want).abs() < 1e-6, "got {v}, want {want}"),
        Err(why) => assert!(!why.is_empty()),
    }
}

#[test]
fn a_liner_inside_a_shaft_is_not_counted_twice() {
    // The chimney: a casing with a round shaft, and a liner that lies exactly inside the shaft.
    let shaft = round([2.0, 2.0], 1.0);
    let liner = round([2.0, 2.0], 0.9);
    let once = cut(slab(), vec![shaft]);
    let twice = cut(once.clone(), vec![liner]);
    let want = 16.0 - std::f64::consts::PI;
    assert!((once.exact_volume().unwrap() - want).abs() < 1e-6);
    right_or_refused(twice.exact_volume(), want);
}

#[test]
fn a_round_hole_cut_twice_where_the_second_lies_in_the_first_is_not_counted_twice() {
    // A door in a curved wall: the opening, then a leaf that fills part of it.
    let opening = round([1.0, 1.0], 0.5);
    let leaf = round([1.0, 1.0], 0.3);
    let twice = cut(cut(slab(), vec![opening]), vec![leaf]);
    right_or_refused(twice.exact_volume(), 16.0 - std::f64::consts::PI * 0.25);
}

#[test]
fn cutters_that_do_not_meet_are_still_measured_exactly() {
    let twice = cut(
        cut(slab(), vec![round([1.0, 1.0], 0.3)]),
        vec![round([3.0, 3.0], 0.3)],
    );
    let want = 16.0 - 2.0 * std::f64::consts::PI * 0.09;
    let got = twice.exact_volume().expect("disjoint cutters are measured");
    assert!((got - want).abs() < 1e-6, "{got} {want}");
}

#[test]
fn a_straight_cutter_inside_a_curved_one_is_not_counted_twice() {
    let b = Body::Extrusion {
        outer: Loop::polygon(&[
            [1.5, 1.5, -0.5],
            [2.5, 1.5, -0.5],
            [2.5, 2.5, -0.5],
            [1.5, 2.5, -0.5],
        ]),
        holes: vec![],
        direction: [0.0, 0.0, 2.0],
    };
    let twice = cut(cut(slab(), vec![round([2.0, 2.0], 1.0)]), vec![b]);
    right_or_refused(twice.exact_volume(), 16.0 - std::f64::consts::PI);
}
