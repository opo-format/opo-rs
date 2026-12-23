//! A board that is a difference (an arched casing: a straight board with a curved cutter taken
//! from it) cut by a curved wall's ring: the exact volume is right or refused, quickly, and a
//! volume is never negative (opo-rs#385, #384).

use opo_recipe::exact::{Body, Loop};
use std::time::Instant;

fn board() -> Body {
    // A board 0.3 x 0.02 x 2.1 m on the face of the wall, with a conical cutter taken from it.
    let plank = Body::Extrusion {
        outer: Loop::polygon(&[
            [4.9, 0.0, 0.0],
            [5.2, 0.0, 0.0],
            [5.2, 0.02, 0.0],
            [4.9, 0.02, 0.0],
        ]),
        holes: vec![],
        direction: [0.0, 0.0, 2.1],
    };
    let cutter = Body::Revolution {
        outer: Loop::polygon(&[[0.1, 0.0, 0.5], [0.3, 0.0, 0.5], [0.3, 0.0, 0.9]]),
        holes: vec![],
        center: [5.0, 0.01, 0.0],
        axis: [0.0, 0.0, 1.0],
        angle: 360.0,
        rise: 0.0,
    };
    Body::Difference {
        from: Box::new(plank),
        minus: vec![cutter],
    }
}

fn ring() -> Body {
    // The wall: a ring of radius 4.95 to 5.1 about the z axis, 3 m high.
    let round = |r: f64, z0: f64, h: f64| Body::Extrusion {
        outer: Loop::circle([0.0, 0.0], r, z0),
        holes: vec![],
        direction: [0.0, 0.0, h],
    };
    Body::Difference {
        from: Box::new(round(5.1, -0.1, 3.2)),
        minus: vec![round(4.95, -0.2, 3.4)],
    }
}

#[test]
fn a_board_with_a_curved_cut_taken_by_a_ring_is_never_negative_and_quick() {
    let cut = Body::Difference {
        from: Box::new(board()),
        minus: vec![ring()],
    };
    let start = Instant::now();
    let exact = cut.exact_volume();
    let t_exact = start.elapsed().as_secs_f64();
    let v = cut.volume();
    eprintln!(
        "exact {exact:?} in {t_exact} s; volume {v}; all {} s",
        start.elapsed().as_secs_f64()
    );
    assert!(v >= 0.0, "negative volume {v}");
    assert!(
        start.elapsed().as_secs_f64() < 5.0,
        "too slow: {:?}",
        start.elapsed()
    );
    assert!(v <= board().volume() + 1e-9, "{v} more than the board");
}
