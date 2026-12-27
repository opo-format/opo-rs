//! A union counts the space its members share once (opo-rs#441).

use opo_recipe::exact::{Body, Loop};

fn slab(x0: f64, x1: f64) -> Body {
    Body::cuboid([x0, 0.0, 0.0], [x1, 1.0, 1.0])
}

fn loft_box(x0: f64, x1: f64) -> Body {
    let square = |z: f64| vec![[x0, 0.0, z], [x1, 0.0, z], [x1, 1.0, z], [x0, 1.0, z]];
    Body::Loft {
        sections: vec![square(0.0), square(1.0)],
    }
}

#[test]
fn overlapping_boxes_are_counted_once() {
    let u = Body::Union {
        of: vec![slab(0.0, 2.0), slab(1.0, 3.0)],
    };
    assert!((u.volume() - 3.0).abs() < 1e-12, "{}", u.volume());
    let m = u.try_volume().unwrap();
    assert!((m.value - 3.0).abs() < 1e-12 && m.tolerance == 0.0);
}

#[test]
fn boxes_that_only_touch_or_stand_apart_are_added() {
    let u = Body::Union {
        of: vec![slab(0.0, 1.0), slab(1.0, 2.0), slab(5.0, 6.0)],
    };
    assert!((u.volume() - 3.0).abs() < 1e-12);
}

#[test]
fn overlapping_flat_lofts_are_counted_once() {
    let u = Body::Union {
        of: vec![loft_box(0.0, 2.0), loft_box(1.0, 3.0), loft_box(1.5, 2.5)],
    };
    assert!((u.volume() - 3.0).abs() < 1e-9, "{}", u.volume());
}

#[test]
fn a_nested_union_and_a_difference_member_are_counted_once() {
    let hollow = Body::Difference {
        from: Box::new(slab(0.0, 2.0)),
        minus: vec![Body::cuboid([0.5, 0.25, 0.25], [1.5, 0.75, 0.75])],
    };
    // The hollow slab is 2 - 0.25 = 1.75. The filler (2.0 x 0.5 x 0.5) fills the hollow (0.25)
    // and stands 0.5 m out beyond x = 2 (0.5 x 0.5 x 0.5 = 0.125): 1.75 + 0.25 + 0.125.
    let filler = Body::cuboid([0.5, 0.25, 0.25], [2.5, 0.75, 0.75]);
    let u = Body::Union {
        of: vec![Body::Union { of: vec![hollow] }, filler],
    };
    assert!((u.volume() - 2.125).abs() < 1e-9, "{}", u.volume());
}

#[test]
fn curved_members_keep_their_sum_for_now() {
    // What curved members share is not measured yet (opo-rs#441): the sum, as before.
    let round = |x: f64| Body::Extrusion {
        outer: Loop::circle([x, 0.0], 0.5, 0.0),
        holes: vec![],
        direction: [0.0, 0.0, 1.0],
    };
    let u = Body::Union {
        of: vec![round(0.0), round(5.0)],
    };
    assert!((u.volume() - 2.0 * round(0.0).volume()).abs() < 1e-12);
}
