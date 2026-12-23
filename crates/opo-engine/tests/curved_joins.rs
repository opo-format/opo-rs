//! Walls along arcs that join other walls, with openings and the other ways walls can meet
//! (proposal 0013 §5): the engine on the conformance fixtures.

use std::path::PathBuf;

use opo_engine::{Evaluated, Library, Object, Placement, build_scene};
use opo_model::Lod;
use serde_json::{Map, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn path(p: serde_json::Value) -> Map<String, serde_json::Value> {
    let mut m = Map::new();
    m.insert("path".into(), p);
    m
}

fn three() -> Map<String, serde_json::Value> {
    json!({"layers": [
        {"material": "plaster", "thickness": 0.1, "function": "finish"},
        {"material": "concrete_block", "thickness": 0.1, "function": "structure", "core": true},
        {"material": "plaster", "thickness": 0.1, "function": "finish"}]})
    .as_object()
    .unwrap()
    .clone()
}

fn load(lib: &Library) -> Object {
    lib.load(&fixtures().join("library/templates/IfcWall"))
        .unwrap()
}

/// A wall of three layers of 0.1 m along `p`.
fn wall_along<'a>(lib: &Library, wall: &'a Object, p: serde_json::Value) -> Evaluated<'a> {
    wall.evaluate(lib, &three(), &path(p), None).unwrap()
}

/// A quarter circle of radius `r`, counter-clockwise from [r, 0].
fn quarter<'a>(lib: &Library, wall: &'a Object, r: f64) -> Evaluated<'a> {
    wall_along(
        lib,
        wall,
        json!({"type": "path", "segments": [
            {"arc": {"start": [r, 0], "end": [0, r], "center": [0, 0], "ccw": true}}]}),
    )
}

fn layer_area(scene: &opo_engine::Scene, wall: usize) -> f64 {
    scene.walls[wall].layers.iter().map(|(p, _)| p.area()).sum()
}

/// Simpson's rule for `f` from `a` to `b`.
fn integrate(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let n = 2000;
    let h = (b - a) / n as f64;
    let mut s = f(a) + f(b);
    for i in 1..n {
        s += f(a + h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    s * h / 3.0
}

#[test]
fn a_door_in_a_curved_wall_that_is_joined_cuts_the_layers_on_the_chord() {
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let arc = quarter(&lib, &wall, 4.0);
    let line = wall_along(&lib, &wall, json!([[4, 0], [8, 0]]));
    let none = Map::new();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let d = door
        .evaluate(&lib, &none, &none, Some(&arc.provides().unwrap()))
        .unwrap();
    let joined = build_scene(&[&arc, &line], &[], Lod::Medium).unwrap();
    let before = layer_area(&joined, 0);
    let half = std::f64::consts::FRAC_PI_2 * 4.0 / 2.0;
    let place = Placement::new(&d, 0, half).with_width(1.0);
    let scene = build_scene(&[&arc, &line], &[place], Lod::Medium).unwrap();
    // The same strip goes from the layers as from the wall alone (0.9 m of door void on the
    // chord of a 1.0 m opening: parallel sides, right through).
    let alone = build_scene(&[&arc], &[], Lod::Medium).unwrap();
    let alone_cut = build_scene(
        &[&arc],
        &[Placement::new(&d, 0, half).with_width(1.0)],
        Lod::Medium,
    )
    .unwrap();
    let expect = layer_area(&alone, 0) - layer_area(&alone_cut, 0);
    let got = before - layer_area(&scene, 0);
    assert!(expect > 0.2, "{expect}");
    assert!((got - expect).abs() < 5e-6, "{got} vs {expect}");
    // The other wall is untouched, and the solid has its hole.
    assert!((layer_area(&scene, 1) - layer_area(&joined, 1)).abs() < 1e-12);
    assert!(matches!(
        scene.walls[0].body,
        opo_engine::Body::Difference { .. }
    ));
}

/// Tolerance of areas where a wall has been cut against a face tessellated at 10 µm.
const TOL: f64 = 1e-5;

#[test]
fn a_straight_wall_ends_on_a_wall_along_an_arc_as_a_t() {
    // Proposal 0013 §5, T join. A straight stem leaves the back of the arc (R = 4 m) at 45°
    // along the radius. Its finishes stop at the arc's back face (r = 4.15), its core at the
    // core face (r = 4.05), and its core interrupts the arc's back finish.
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let arc = quarter(&lib, &wall, 4.0);
    let c = 4.0 * std::f64::consts::FRAC_1_SQRT_2;
    let k = 8.0 * std::f64::consts::FRAC_1_SQRT_2;
    let stem = wall_along(&lib, &wall, json!([[k, k], [c, c]]));
    let scene = build_scene(&[&arc, &stem], &[], Lod::Medium).unwrap();
    // Along the radius: the stem runs from r = 8 in, a layer between lateral offsets y0 and y1
    // starts where the face of radius `r` is: x = sqrt(r² - y²).
    let band = |y0: f64, y1: f64, r: f64| integrate(y0, y1, |y| 8.0 - (r * r - y * y).sqrt());
    let stem_area = 2.0 * band(0.05, 0.15, 4.15) + band(-0.05, 0.05, 4.05);
    let lost = integrate(-0.05, 0.05, |y| {
        (4.15f64 * 4.15 - y * y).sqrt() - (4.05f64 * 4.05 - y * y).sqrt()
    });
    let (got_arc, got_stem) = (layer_area(&scene, 0), layer_area(&scene, 1));
    assert!(
        (got_stem - stem_area).abs() < TOL,
        "{got_stem} vs {stem_area}"
    );
    assert!(
        (got_arc - (1.884956 - lost)).abs() < TOL,
        "{got_arc} vs {}",
        1.884956 - lost
    );
    let height = 3.0;
    for (i, a) in [(0, got_arc), (1, got_stem)] {
        let v = scene.walls[i].body.volume();
        assert!(
            (v - a * height).abs() < 1e-4,
            "wall {i}: {v} vs {}",
            a * height
        );
    }
    // `none` leaves both whole.
    let unjoined = opo_engine::build_scene_with(
        &opo_engine::SceneInput::new(Lod::Medium)
            .with_walls(&[&arc, &stem])
            .with_joins(&[opo_recipe::joins::JoinOverride::new(
                1,
                opo_recipe::joins::WallEnd::End,
                opo_recipe::joins::JoinKind::None,
            )]),
    )
    .unwrap();
    assert!((layer_area(&unjoined, 0) - 1.884956).abs() < 1e-6);
}

#[test]
fn a_wall_along_an_arc_ends_on_a_straight_wall_as_a_t() {
    // The arc (R = 4 m) leaves the front of a straight wall along the x axis at (4, 0), going
    // up. Its finishes stop at the wall's front face (y = 0.15), its core at the core face
    // (y = 0.05), and its core interrupts the wall's front finish.
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let arc = quarter(&lib, &wall, 4.0);
    let line = wall_along(&lib, &wall, json!([[0, 0], [8, 0]]));
    let scene = build_scene(&[&arc, &line], &[], Lod::Medium).unwrap();
    let from = |r1: f64, r2: f64, y: f64| {
        integrate(r1, r2, |r| {
            r * (std::f64::consts::FRAC_PI_2 - (y / r).asin())
        })
    };
    let expect_arc = from(3.85, 3.95, 0.15) + from(3.95, 4.05, 0.05) + from(4.05, 4.15, 0.15);
    let lost = integrate(0.05, 0.15, |y| {
        (4.05f64 * 4.05 - y * y).sqrt() - (3.95f64 * 3.95 - y * y).sqrt()
    });
    let (got_arc, got_line) = (layer_area(&scene, 0), layer_area(&scene, 1));
    assert!(
        (got_arc - expect_arc).abs() < TOL,
        "{got_arc} vs {expect_arc}"
    );
    assert!(
        (got_line - (2.4 - lost)).abs() < TOL,
        "{got_line} vs {}",
        2.4 - lost
    );
}

#[test]
fn a_straight_wall_crosses_a_wall_along_an_arc() {
    // The arc is listed first and keeps its core whole; the straight wall's core runs to it.
    // Nothing is lost and nothing doubled: the two walls together cover what the plain walls
    // cover.
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let arc = quarter(&lib, &wall, 4.0);
    let line = wall_along(&lib, &wall, json!([[2, 2], [8, 2]]));
    let scene = build_scene(&[&arc, &line], &[], Lod::Medium).unwrap();
    let overlap = integrate(1.85, 2.15, |y| {
        (4.15f64 * 4.15 - y * y).sqrt() - (3.85f64 * 3.85 - y * y).sqrt()
    });
    let union = 1.884956 + 1.8 - overlap;
    let got = layer_area(&scene, 0) + layer_area(&scene, 1);
    assert!((got - union).abs() < TOL, "{got} vs {union}");
    // The arc's core is whole: 0.1 m of the 0.3 m, a third of the plain arc.
    let core = scene.walls[0].layers[1].0.area();
    assert!((core - 1.884956 / 3.0 * 1.0).abs() < 1e-3, "{core}");
    // Listed the other way round the straight wall's core is whole instead.
    let scene = build_scene(&[&line, &arc], &[], Lod::Medium).unwrap();
    let got = layer_area(&scene, 0) + layer_area(&scene, 1);
    assert!((got - union).abs() < TOL, "{got} vs {union}");
    let core = scene.walls[0].layers[1].0.area();
    assert!((core - 0.6).abs() < 1e-6, "{core}");
}

#[test]
fn a_kink_between_a_line_and_an_arc_is_a_mitre() {
    // A wall along a line to (4, 0) and then a quarter arc about the origin (R = 4 m) that
    // leaves at a right angle, joined in line to a straight wall at its start. The faces meet
    // where they cross: the left one (y = 0.15, r = 3.85) at P, the right one (y = -0.15,
    // r = 4.15) at Q.
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let kinked = wall_along(
        &lib,
        &wall,
        json!({"type": "path", "segments": [
            {"line": {"start": [0, 0], "end": [4, 0]}},
            {"arc": {"start": [4, 0], "end": [0, 4], "center": [0, 0], "ccw": true}}]}),
    );
    let before = wall_along(&lib, &wall, json!([[-4, 0], [0, 0]]));
    let scene = build_scene(&[&kinked, &before], &[], Lod::Medium).unwrap();
    let p = [(3.85f64 * 3.85 - 0.15 * 0.15).sqrt(), 0.15];
    let q = [(4.15f64 * 4.15 - 0.15 * 0.15).sqrt(), -0.15];
    // The straight part: the polygon (0, 0.15), P, Q, (0, -0.15).
    let pts = [[0.0, 0.15], p, q, [0.0, -0.15]];
    let shoelace: f64 = (0..4)
        .map(|i| pts[i][0] * pts[(i + 1) % 4][1] - pts[(i + 1) % 4][0] * pts[i][1])
        .sum::<f64>()
        / 2.0;
    // The arc part, from the mitre line PQ to the end at 90°: the integral of r dr (π/2 - φ).
    let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
    let arc_part = integrate(0.0, 1.0, |t| {
        let (x, y) = (p[0] + t * dx, p[1] + t * dy);
        (x * dx + y * dy) * (std::f64::consts::FRAC_PI_2 - y.atan2(x))
    });
    let expect = shoelace.abs() + arc_part;
    let got = layer_area(&scene, 0);
    assert!((got - expect).abs() < TOL, "{got} vs {expect}");
    assert!((layer_area(&scene, 1) - 1.2).abs() < TOL);
}

#[test]
fn a_butt_join_with_a_wall_along_an_arc_lets_the_first_wall_run_through() {
    // Proposal 0009: the wall placed first runs through, zone by zone, to the outer face of the
    // other's zone; the other starts at the inner face of the first's zone. Wall A runs along
    // the x axis from the origin; wall B leaves the origin upwards on an arc about (-4, 0).
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let a = wall_along(&lib, &wall, json!([[0, 0], [8, 0]]));
    let b = wall_along(
        &lib,
        &wall,
        json!({"type": "path", "segments": [
            {"arc": {"start": [0, 0], "end": [-4, 4], "center": [-4, 0], "ccw": true}}]}),
    );
    let butt = |kind| {
        opo_engine::build_scene_with(
            &opo_engine::SceneInput::new(Lod::Medium)
                .with_walls(&[&a, &b])
                .with_joins(&[opo_recipe::joins::JoinOverride::new(
                    0,
                    opo_recipe::joins::WallEnd::Start,
                    kind,
                )]),
        )
        .unwrap()
    };
    let scene = butt(opo_recipe::joins::JoinKind::Butt);
    // A runs on to B's outer face of each zone: x = -4 + sqrt(r² - y²).
    let reach = |r: f64, y0: f64, y1: f64| integrate(y0, y1, |y| 4.0 - (r * r - y * y).sqrt());
    let expect_a =
        2.4 + reach(3.85, -0.15, -0.05) + reach(3.95, -0.05, 0.05) + reach(4.05, 0.05, 0.15);
    // B starts where A's zones end: from y = -0.05, 0.05 and 0.15 up to the end at 90°.
    let from = |r1: f64, r2: f64, y: f64| {
        integrate(r1, r2, |r| {
            r * (std::f64::consts::FRAC_PI_2 - (y / r).asin())
        })
    };
    let expect_b = from(3.85, 3.95, -0.05) + from(3.95, 4.05, 0.05) + from(4.05, 4.15, 0.15);
    let (got_a, got_b) = (layer_area(&scene, 0), layer_area(&scene, 1));
    assert!((got_a - expect_a).abs() < TOL, "{got_a} vs {expect_a}");
    assert!((got_b - expect_b).abs() < TOL, "{got_b} vs {expect_b}");
    // Not the same as the default mitre.
    let mitre = build_scene(&[&a, &b], &[], Lod::Medium).unwrap();
    assert!((layer_area(&mitre, 0) - got_a).abs() > 1e-3);
}

#[test]
fn an_arc_and_a_straight_wall_with_no_back_finish_join_at_right_angles_either_way_round() {
    // Two layers (a finish and a core): the back finish has no thickness, so its face is the
    // core's. Its split line used to run along that face and the join was refused ("a join
    // line does not meet a face of the wall") in four of the seven ways of drawing the corner.
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let two = json!({"layers": [
        {"material": "plaster", "thickness": 0.1, "function": "finish"},
        {"material": "concrete_block", "thickness": 0.2, "function": "structure", "core": true}]})
    .as_object()
    .unwrap()
    .clone();
    let arc = |start: [f64; 2], end: [f64; 2], ccw: bool| {
        json!({"type": "path", "segments": [
            {"arc": {"start": start, "end": end, "center": [0, 0], "ccw": ccw}}]})
    };
    let line = |a: [f64; 2], b: [f64; 2]| json!([a, b]);
    let cases = [
        (
            arc([1.6, 0.0], [0.0, 1.6], true),
            line([1.6, 0.0], [3.2, 0.0]),
        ),
        (
            arc([1.6, 0.0], [0.0, 1.6], true),
            line([3.2, 0.0], [1.6, 0.0]),
        ),
        (
            arc([0.0, 1.6], [1.6, 0.0], false),
            line([1.6, 0.0], [3.2, 0.0]),
        ),
        (
            arc([0.0, 1.6], [1.6, 0.0], false),
            line([3.2, 0.0], [1.6, 0.0]),
        ),
        (
            arc([1.6, 0.0], [0.0, 1.6], true),
            line([0.0, 1.6], [0.0, 3.2]),
        ),
        (
            arc([1.6, 0.0], [0.0, 1.6], true),
            line([0.0, 3.2], [0.0, 1.6]),
        ),
        (
            arc([1.6, 0.0], [0.0, 1.6], true),
            line([1.6, 0.0], [1.6, -1.6]),
        ),
    ];
    for (i, (a, l)) in cases.iter().enumerate() {
        let curved = wall.evaluate(&lib, &two, &path(a.clone()), None).unwrap();
        let straight = wall.evaluate(&lib, &two, &path(l.clone()), None).unwrap();
        let scene = build_scene(&[&curved, &straight], &[], Lod::Medium)
            .unwrap_or_else(|e| panic!("case {i}: {e}"));
        // The solid of each wall is its layers' plan area over its height.
        for (k, w) in scene.walls.iter().enumerate() {
            let area: f64 = w.layers.iter().map(|l| l.0.area()).sum();
            let (v, want) = (w.body.volume(), area * 3.0);
            assert!(
                (v - want).abs() < 1e-6 * want,
                "case {i} wall {k}: {v} vs {want}"
            );
        }
    }
}

#[test]
fn a_stem_that_ends_on_the_face_of_a_wall_or_inside_it_joins_as_a_t_when_one_wall_is_curved() {
    // Walls of 0.3 m: the face is 0.15 m from the core. A stem ending on the through wall's
    // core, between core and face, or on its face joined as a T for straight walls; with an arc
    // in the pair it was refused ("lies along ... not supported").
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let check = |name: &str, a: &Evaluated, b: &Evaluated| {
        let scene =
            build_scene(&[a, b], &[], Lod::Medium).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (k, w) in scene.walls.iter().enumerate() {
            let area: f64 = w.layers.iter().map(|l| l.0.area()).sum();
            let (v, want) = (w.body.volume(), area * 3.0);
            assert!(
                (v - want).abs() < 1e-6 * want,
                "{name} wall {k}: {v} vs {want}"
            );
        }
    };
    for y in [0.0, 0.05, 0.15] {
        // An arc (R = 3, tangent to the y axis at its start) leaves a wall along x.
        let line = wall_along(&lib, &wall, json!([[-4, 0], [4, 0]]));
        let arc = wall_along(
            &lib,
            &wall,
            json!({"type": "path", "segments": [
                {"arc": {"start": [0, y], "end": [3.0, y + 3.0], "center": [3, y], "ccw": false}}]}),
        );
        check(&format!("arc on line, y = {y}"), &line, &arc);
        check(&format!("line then arc, y = {y}"), &arc, &line);
    }
    for r in [4.0, 4.1, 4.15] {
        // A straight stem along the radius at 30 degrees ends at radius r on an arc (R = 4).
        let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
        let arc = quarter(&lib, &wall, 4.0);
        let stem = wall_along(&lib, &wall, json!([[7.0 * c, 7.0 * s], [r * c, r * s]]));
        check(&format!("stem on arc, r = {r}"), &arc, &stem);
    }
}

#[test]
fn a_wall_that_ends_near_an_arc_wall_without_touching_it_is_not_refused() {
    // The stem stops 0.05 m short of the arc wall's outer face: no join, no overlap.
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let arc = quarter(&lib, &wall, 4.0);
    let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    let stem = wall_along(&lib, &wall, json!([[7.0 * c, 7.0 * s], [4.2 * c, 4.2 * s]]));
    let scene = build_scene(&[&arc, &stem], &[], Lod::Medium).unwrap();
    // Both walls are whole.
    for (k, w) in scene.walls.iter().enumerate() {
        let area: f64 = w.layers.iter().map(|l| l.0.area()).sum();
        assert!(
            (w.body.volume() - area * 3.0).abs() < 1e-6 * area,
            "wall {k}"
        );
    }
}

/// The points where the pieces of a profile's boundaries start and end.
fn curve_ends(p: &opo_engine::Profile, out: &mut Vec<[f64; 2]>) {
    use opo_engine::Profile;
    match p {
        Profile::Area { outer, holes } => {
            for l in std::iter::once(outer).chain(holes) {
                for c in &l.0 {
                    for q in [c.points.first(), c.points.last()].into_iter().flatten() {
                        out.push([q[0], q[1]]);
                    }
                }
            }
        }
        Profile::Union { of } => of.iter().for_each(|q| curve_ends(q, out)),
        Profile::Difference { from, minus } => {
            curve_ends(from, out);
            minus.iter().for_each(|q| curve_ends(q, out));
        }
    }
}

#[test]
fn the_outline_of_an_arc_and_a_straight_wall_joined_at_a_corner_has_no_point_beyond_both_faces() {
    // Walls of 0.3 m: a point of the corner's outline must lie within the band of the straight
    // wall or within the ring of the arc wall. A joint that ended on the crossing of the two
    // faces' tangents left a spike below the straight wall's face, beyond both.
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    // A brick finish, insulation and the core at the back: the back finish has no thickness.
    let layers = json!({"layers": [
        {"material": "brick_masonry", "thickness": 0.1, "function": "finish"},
        {"material": "mineral_wool", "thickness": 0.1, "function": "insulation"},
        {"material": "concrete_block", "thickness": 0.1, "function": "structure", "core": true}]})
    .as_object()
    .unwrap()
    .clone();
    let arc = |start: [f64; 2], end: [f64; 2], ccw: bool| {
        json!({"type": "path", "segments": [
            {"arc": {"start": start, "end": end, "center": [0, 0], "ccw": ccw}}]})
    };
    // (arc, straight wall's start, end, a point on the straight wall's line, its direction)
    let cases = [
        (arc([4.0, 0.0], [0.0, 4.0], true), [4.0, 0.0], [8.0, 0.0]),
        (arc([4.0, 0.0], [0.0, 4.0], true), [8.0, 0.0], [4.0, 0.0]),
        (arc([0.0, 4.0], [4.0, 0.0], false), [4.0, 0.0], [8.0, 0.0]),
        (arc([4.0, 0.0], [0.0, 4.0], true), [0.0, 4.0], [0.0, 8.0]),
        (arc([4.0, 0.0], [0.0, 4.0], true), [4.0, 0.0], [4.0, -4.0]),
        (arc([4.0, 0.0], [0.0, 4.0], true), [0.0, 8.0], [0.0, 4.0]),
    ];
    for (i, (a, s, e)) in cases.iter().enumerate() {
        let curved = wall
            .evaluate(&lib, &layers, &path(a.clone()), None)
            .unwrap();
        let straight = wall
            .evaluate(&lib, &layers, &path(json!([s, e])), None)
            .unwrap();
        let scene = build_scene(&[&curved, &straight], &[], Lod::Medium)
            .unwrap_or_else(|e| panic!("case {i}: {e}"));
        let d: [f64; 2] = [e[0] - s[0], e[1] - s[1]];
        let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
        let mut points = 0;
        for w in &scene.walls {
            for (profile, _) in &w.layers {
                let mut corners = Vec::new();
                curve_ends(profile, &mut corners);
                for c in corners {
                    points += 1;
                    let off = ((c[0] - s[0]) * d[1] - (c[1] - s[1]) * d[0]).abs() / l;
                    // The arc wall's face goes on past the end of the arc in the plane, so a point
                    // is within it only over the quarter circle's angles.
                    let angle = c[1].atan2(c[0]);
                    let along = (-1e-6..=std::f64::consts::FRAC_PI_2 + 1e-6).contains(&angle);
                    let ring = (c[0].hypot(c[1]) - 4.0).abs();
                    assert!(
                        off <= 0.15 + 1e-6 || (ring <= 0.15 + 1e-6 && along),
                        "case {i}: ({:.4}, {:.4}) is {off:.4} from the straight wall's \
                         path and {ring:.4} from the arc's",
                        c[0],
                        c[1]
                    );
                }
            }
        }
        assert!(points > 8, "case {i}: only {points} points");
    }
}

#[test]
fn a_stem_meets_a_full_round_wall_the_same_on_every_side_of_it() {
    // A circle is one arc of a full turn. A stem that ends on it 1.6 m off the radius, at about
    // 18 degrees, was joined on one half of the circle only: on the other half the end was taken
    // to be far from the ring and the wall was refused (or the stem lost). Ends from inside
    // the core to outside the face, on the four sides and each way round, must all join and give
    // the same areas.
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let ring = json!({"type": "path", "closed": true, "segments": [
        {"arc": {"start": [5, 0], "end": [5, 0], "center": [0, 0], "ccw": true}}]});
    for radius in [4.97_f64, 5.1] {
        let along = (radius * radius - 1.6 * 1.6).sqrt();
        let mut areas: Vec<(f64, f64)> = Vec::new();
        // Four stems: left and right of the ring, above and below the diameter.
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let stem = json!([[sx * along, sy * 1.6], [sx * 12.0, sy * 1.6]]);
            let circle = wall_along(&lib, &wall, ring.clone());
            let stem = wall_along(&lib, &wall, stem);
            let scene = build_scene(&[&circle, &stem], &[], Lod::Medium)
                .unwrap_or_else(|e| panic!("radius {radius}, side ({sx}, {sy}): {e}"));
            areas.push((layer_area(&scene, 0), layer_area(&scene, 1)));
        }
        for (i, a) in areas.iter().enumerate() {
            assert!(
                (a.0 - areas[0].0).abs() < 1e-4 && (a.1 - areas[0].1).abs() < 1e-4,
                "radius {radius}: side {i} gives {a:?}, side 0 gives {:?}",
                areas[0]
            );
            assert!(a.1 > 1.0, "radius {radius}: the stem is lost ({a:?})");
        }
    }
}

/// The number of lines and of arcs in the boundaries of a profile, and of its holes.
fn count_curves(p: &opo_engine::Profile, lines: &mut usize, arcs: &mut usize, holes: &mut usize) {
    use opo_engine::Profile;
    match p {
        Profile::Area { outer, holes: hs } => {
            *holes += hs.len();
            for l in std::iter::once(outer).chain(hs) {
                for c in &l.0 {
                    if c.degree == 1 {
                        *lines += 1;
                    } else {
                        *arcs += 1;
                    }
                }
            }
        }
        Profile::Union { of } => of.iter().for_each(|q| count_curves(q, lines, arcs, holes)),
        Profile::Difference { from, minus } => {
            count_curves(from, lines, arcs, holes);
            minus
                .iter()
                .for_each(|q| count_curves(q, lines, arcs, holes));
        }
    }
}

#[test]
fn a_round_wall_with_stems_stays_a_few_arcs_and_lines() {
    // The join of a stem with a full round wall is done on polygons (arcs tessellated at 10 µm).
    // The wall was then written as thousands of short lines with twenty slivers for holes,
    // which IfcOpenShell took minutes over or never finished. It is arcs and lines again.
    let lib = Library::new(&fixtures());
    let wall = load(&lib);
    let ring = json!({"type": "path", "closed": true, "segments": [
        {"arc": {"start": [5, 0], "end": [5, 0], "center": [0, 0], "ccw": true}}]});
    let along = (4.97_f64 * 4.97 - 1.6 * 1.6).sqrt();
    let circle = wall_along(&lib, &wall, ring);
    let south = wall_along(&lib, &wall, json!([[along, -1.6], [12.0, -1.6]]));
    let north = wall_along(&lib, &wall, json!([[12.0, 1.6], [along, 1.6]]));
    let scene = build_scene(&[&circle, &south, &north], &[], Lod::Medium).unwrap();
    for (w, wall) in scene.walls.iter().enumerate() {
        let (mut lines, mut arcs, mut holes) = (0, 0, 0);
        for (profile, _) in &wall.layers {
            count_curves(profile, &mut lines, &mut arcs, &mut holes);
        }
        // (The stems end on the circle's faces, which they keep as short lines.)
        if w == 0 {
            assert!(
                lines + arcs < 150 && holes < 8 && arcs > 0,
                "round wall: {lines} lines, {arcs} arcs, {holes} holes"
            );
        }
    }
}
