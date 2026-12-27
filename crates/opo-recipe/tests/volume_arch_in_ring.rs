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
    eprintln!("try {:?}", cut.try_volume());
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

#[test]
fn a_heavy_body_gives_up_after_a_fixed_number_of_steps_not_seconds() {
    // Two wall rings crossing a long board: many chords of many curves. Whatever the answer is
    // (measured, or not measured), it comes in a few seconds and is the same each time.
    let board = Body::cuboid([-6.0, -0.5, 0.0], [6.0, 0.5, 2.0]);
    let ring = |c: [f64; 2], r0: f64, r1: f64| Body::Difference {
        from: Box::new(Body::Extrusion {
            outer: Loop::circle(c, r1, -0.1),
            holes: vec![],
            direction: [0.0, 0.0, 2.2],
        }),
        minus: vec![Body::Extrusion {
            outer: Loop::circle(c, r0, -0.2),
            holes: vec![],
            direction: [0.0, 0.0, 2.4],
        }],
    };
    let cut = Body::Difference {
        from: Box::new(board),
        minus: vec![ring([0.0, 5.0], 4.8, 5.1), ring([0.5, -5.0], 4.8, 5.1)],
    };
    let start = Instant::now();
    let a = cut.try_volume();
    let b = cut.try_volume();
    eprintln!("{a:?} {b:?} in {:?}", start.elapsed());
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
    if let Ok(m) = a {
        assert!(m.value >= 0.0);
    }
    assert!(
        start.elapsed().as_secs_f64() < 20.0,
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_board_cut_by_a_ring_given_as_a_revolution_is_measured_with_its_tolerance() {
    // The wall's ring as a full turn of a rectangle (how the engine writes it), about the origin.
    let ring = Body::Revolution {
        outer: Loop::polygon(&[
            [4.95, 0.0, -0.1],
            [5.1, 0.0, -0.1],
            [5.1, 0.0, 3.1],
            [4.95, 0.0, 3.1],
        ]),
        holes: vec![],
        center: [0.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        angle: 360.0,
        rise: 0.0,
    };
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
    let cut = Body::Difference {
        from: Box::new(plank),
        minus: vec![ring],
    };
    // Hand value: for each x the part of 0 < y < 0.02 outside 4.95 <= r <= 5.1, over 2.1 m.
    let n = 300_000;
    let (x0, x1) = (4.9_f64, 5.2_f64);
    let mut area = 0.0;
    for i in 0..n {
        let x = x0 + (i as f64 + 0.5) * (x1 - x0) / n as f64;
        let inside = |r: f64| (r * r - x * x).max(0.0).sqrt().clamp(0.0, 0.02);
        let removed = if x > 5.1 {
            0.0
        } else {
            inside(5.1) - inside(4.95)
        };
        area += (0.02 - removed) * (x1 - x0) / n as f64;
    }
    let hand = area * 2.1;
    let m = cut.try_volume().expect("a ring and a board are measured");
    assert!(m.tolerance <= 1e-4, "{m:?}");
    assert!(
        (m.value - hand).abs() <= m.tolerance * hand + 1e-9,
        "{} against the hand value {hand}",
        m.value
    );
}

#[test]
fn a_ring_turned_from_a_rectangle_is_faceted_as_a_round_extrusion() {
    let ring = Body::Revolution {
        outer: Loop::polygon(&[
            [4.0, 4.0, 0.0],
            [4.5, 4.0, 0.0],
            [4.5, 4.0, 2.0],
            [4.0, 4.0, 2.0],
        ]),
        holes: vec![],
        center: [3.0, 4.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        angle: 360.0,
        rise: 0.0,
    };
    let hand = std::f64::consts::PI * (1.5 * 1.5 - 1.0 * 1.0) * 2.0;
    let v = ring.faceted(512).try_volume().unwrap().value;
    assert!((v - hand).abs() < 1e-4 * hand, "{v} against {hand}");
}

fn vertical_board(points: &[[f64; 3]], direction: [f64; 3]) -> Body {
    Body::Extrusion {
        outer: Loop::polygon(points),
        holes: vec![],
        direction,
    }
}

fn wall_ring() -> Body {
    Body::Revolution {
        outer: Loop::polygon(&[
            [4.95, 0.0, -0.1],
            [5.1, 0.0, -0.1],
            [5.1, 0.0, 3.1],
            [4.95, 0.0, 3.1],
        ]),
        holes: vec![],
        center: [0.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        angle: 360.0,
        rise: 0.0,
    }
}

#[test]
fn a_flat_board_in_a_ring_is_measured_by_slices_as_the_hand_integral() {
    let plank = vertical_board(
        &[
            [4.9, 0.0, 0.0],
            [5.2, 0.0, 0.0],
            [5.2, 0.0, 2.1],
            [4.9, 0.0, 2.1],
        ],
        [0.0, 0.02, 0.0],
    );
    let cut = Body::Difference {
        from: Box::new(plank),
        minus: vec![wall_ring()],
    };
    let n = 300_000;
    let mut area = 0.0;
    for i in 0..n {
        let x = 4.9 + (i as f64 + 0.5) * 0.3 / n as f64;
        let inside = |r: f64| (r * r - x * x).max(0.0).sqrt().clamp(0.0, 0.02);
        let removed = if x > 5.1 {
            0.0
        } else {
            inside(5.1) - inside(4.95)
        };
        area += (0.02 - removed) * 0.3 / n as f64;
    }
    let m = cut.try_volume().unwrap();
    assert!(m.tolerance <= 1e-4);
    assert!(
        (m.value - area * 2.1).abs() <= (m.tolerance + 1e-6) * area * 2.1,
        "{m:?} {}",
        area * 2.1
    );
}

#[test]
fn an_arched_casing_in_a_ring_is_fast_and_agrees_with_the_cut_into_pieces() {
    // The frame of an arched opening 0.9 wide, 2.1 high: a board 0.12 wide round it, 0.02 thick,
    // in the plane y = 0 at x = 5 (the wall's face), turned 20 degrees about the vertical.
    let arch = |half: f64, spring: f64, rise: f64| -> Vec<[f64; 3]> {
        let mut p = vec![[-half, 0.0, 0.0], [half, 0.0, 0.0], [half, 0.0, spring]];
        for k in 1..64 {
            let a = std::f64::consts::PI * k as f64 / 64.0;
            p.push([half * a.cos(), 0.0, spring + rise * a.sin()]);
        }
        p.push([-half, 0.0, spring]);
        p
    };
    let turn = |p: [f64; 3], thickness_at: f64| {
        let a = 20.0_f64.to_radians();
        let (x, y) = (p[0], p[1] + thickness_at);
        [
            5.0 + x * a.cos() - y * a.sin(),
            x * a.sin() + y * a.cos(),
            p[2],
        ]
    };
    let place =
        |pts: Vec<[f64; 3]>, at: f64| pts.into_iter().map(|p| turn(p, at)).collect::<Vec<_>>();
    let a = 20.0_f64.to_radians();
    let dir = |k: f64| [-a.sin() * k, a.cos() * k, 0.0];
    let board = Body::Difference {
        from: Box::new(vertical_board(
            &place(arch(0.51, 1.65, 0.45), 0.0),
            dir(0.02),
        )),
        minus: vec![vertical_board(
            &place(arch(0.45, 1.65, 0.45), -0.01),
            dir(0.04),
        )],
    };
    let cut = Body::Difference {
        from: Box::new(board),
        minus: vec![wall_ring()],
    };
    let start = Instant::now();
    let fast = cut.try_volume().unwrap();
    let t_fast = start.elapsed().as_secs_f64();
    // A debug build (the CI check) is about 20 times slower than a release one; the cut into pieces
    // took 3 s in release.
    assert!(t_fast < 5.0, "{t_fast} s");
    let slow = cut.faceted(512).exact_volume().unwrap();
    assert!(
        (fast.value - slow).abs() <= 1e-4 * slow,
        "{} against {slow} (tolerance {})",
        fast.value,
        fast.tolerance
    );
}
