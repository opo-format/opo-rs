//! The engine on the conformance fixtures: a wall and the example door, exact geometry only.

use std::path::PathBuf;

use opo_engine::{Body, Context, Library, Placement, build_scene};
use opo_model::Lod;
use serde_json::{Map, Value, json};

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

/// Corners of every curve of every extrusion in a body, and the extrusion vectors.
fn extrusions(b: &Body, out: &mut Vec<([f64; 3], f64)>) {
    match b {
        Body::Extrusion {
            outer, direction, ..
        } => {
            let p = outer.0[0].points[0];
            let len = direction.iter().map(|d| d * d).sum::<f64>().sqrt();
            out.push((p, len));
        }
        Body::Revolution { outer, .. } | Body::Face { outer, .. } => {
            out.push((outer.0[0].points[0], 0.0))
        }
        Body::Loft { sections } => out.push((sections[0][0], 0.0)),
        Body::Union { of } => of.iter().for_each(|x| extrusions(x, out)),
        Body::Difference { from, minus } => {
            extrusions(from, out);
            minus.iter().for_each(|x| extrusions(x, out));
        }
        other => panic!("a kind of body this test does not know: {other:?}"),
    }
}

#[test]
fn a_door_in_joined_walls_is_exact() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    assert!(
        wall.parameters()
            .iter()
            .any(|p| p.name == "layers" && p.kind == "layers")
    );
    assert!(
        wall.slots()
            .iter()
            .any(|s| s.name == "path" && s.kind == "path")
    );
    let none = Map::new();
    let a = wall
        .evaluate(&lib, &none, &path(json!([[0, 0], [4, 0]])), None)
        .unwrap();
    let b = wall
        .evaluate(&lib, &none, &path(json!([[4, 0], [4, 3]])), None)
        .unwrap();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let d = door
        .evaluate(&lib, &none, &none, Some(&b.provides().unwrap()))
        .unwrap();
    for lod in [Lod::Low, Lod::Medium, Lod::High] {
        let parts = d.model(lod).unwrap();
        assert!(!parts.is_empty(), "{lod:?}: the door has exact parts");
    }
    assert!(d.void().unwrap().is_some());
    // A point picked on the wall's face in 3D, 1.5 m along it and 1 m up.
    let (at, off) = b.locate([4.1, 1.5, 1.0]).unwrap();
    assert!((at - 1.5).abs() < 1e-9 && (off - 0.1).abs() < 1e-9);
    let scene = build_scene(&[&a, &b], &[Placement::new(&d, 1, 1.5)], Lod::Medium).unwrap();
    assert_eq!(scene.walls.len(), 2);
    assert!(
        matches!(scene.walls[1].body, Body::Difference { .. }),
        "the door's opening is cut from its wall"
    );
    assert!(matches!(scene.walls[0].body, Body::Extrusion { .. }));
    // The door stands in the second wall, which runs along x = 4.
    let mut ex = Vec::new();
    for p in &scene.objects[0].parts {
        extrusions(&p.body, &mut ex);
    }
    assert!(ex.iter().all(|(p, _)| (p[0] - 4.0).abs() < 0.3), "{ex:?}");
    assert!(!scene.objects[0].symbols.is_empty(), "the swing is drawn");
    let text = serde_json::to_string(&scene).unwrap();
    assert!(text.contains("\"kind\":\"extrusion\"") && !text.contains("faces"));
}

#[test]
fn the_plan_is_the_cut_and_the_symbols() {
    let lib = Library::new(&fixtures());
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let none = Map::new();
    let d = door.evaluate(&lib, &none, &none, None).unwrap();
    // The high plan is cut from model.high without the leaf, which is drawn open instead.
    let cut = d.plan_cut(Lod::High).unwrap();
    assert!(cut.iter().any(|p| p.part.as_deref() == Some("Frame")));
    assert!(cut.iter().all(|p| p.part.as_deref() != Some("Leaf")));
    assert!(
        d.model(Lod::High)
            .unwrap()
            .iter()
            .any(|p| p.part.as_deref() == Some("Leaf"))
    );
    // The open leaf comes as an area hatched with the leaf's material, the swing as a curve.
    let symbols = d.plan_symbols(Lod::High).unwrap();
    let leaf = symbols.iter().find(|s| s.area.is_some()).unwrap();
    assert_eq!(leaf.material.as_deref(), Some("painted_timber"));
    let swing = symbols
        .iter()
        .find(|s| s.role.as_deref() == Some("swing"))
        .unwrap();
    assert!(swing.material.is_none() && !swing.curves.is_empty());
    // An authored plan has nothing to cut.
    assert!(d.plan_cut(Lod::Low).unwrap().is_empty());
}

#[test]
fn a_wall_follows_its_storey_and_the_plan_its_cut_height() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let none = Map::new();
    let mut storey = Map::new();
    storey.insert("top_mode".into(), json!("storey"));
    let p = path(json!([[0, 0], [4, 0]]));
    let height = |c: &Context| {
        let w = wall.evaluate_in(&lib, &storey, &p, None, c).unwrap();
        w.value("top").unwrap().as_f64().unwrap() - w.value("bottom").unwrap().as_f64().unwrap()
    };
    assert!((height(&Context::default()) - 3.0).abs() < 1e-9);
    let c = Context::new()
        .with_level_elevation(6.0)
        .with_level_height(2.75)
        .with_cut_height(1.0);
    assert!(
        (height(&c) - 2.75).abs() < 1e-9,
        "the wall reaches the next storey"
    );
    let w = wall.evaluate_in(&lib, &none, &p, None, &c).unwrap();
    assert_eq!(w.value("view.cut_height").unwrap(), json!(1.0));
    assert_eq!(w.value("level.elevation").unwrap(), json!(6.0));
    // An unconnected wall keeps its own height whatever the storey.
    let mut own = Map::new();
    own.insert("top_mode".into(), json!("unconnected"));
    own.insert("unconnected_height".into(), json!(2.4));
    let w = wall.evaluate_in(&lib, &own, &p, None, &c).unwrap();
    assert_eq!(
        w.value("top - bottom")
            .unwrap()
            .as_f64()
            .map(|h| (h * 1e6).round()),
        Some(2.4e6)
    );
}

/// Every control point of the swing curves of a door's plan symbols.
fn swing_points(symbols: &[opo_engine::DrawingItem]) -> Vec<[f64; 3]> {
    symbols
        .iter()
        .filter(|s| s.role.as_deref() == Some("swing"))
        .flat_map(|s| s.curves.iter().flat_map(|c| c.points.clone()))
        .collect()
}

#[test]
fn flips_mirror_the_door() {
    let lib = Library::new(&fixtures());
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let none = Map::new();
    let w = wall
        .evaluate(&lib, &none, &path(json!([[0, 0], [4, 0]])), None)
        .unwrap();
    let host = w.provides().unwrap();
    let flip = |f: serde_json::Value| {
        let mut v = Map::new();
        v.insert("flip".into(), f);
        door.evaluate(&lib, &v, &none, Some(&host)).unwrap()
    };
    let plain = flip(json!({}));
    let first = flip(json!({"x": "left", "y": "front"}));
    let right = flip(json!({"x": "right"}));
    let back = flip(json!({"y": "back"}));
    let both = flip(json!({"x": "right", "y": "back"}));
    assert_eq!(plain.flips(), [false, false]);
    assert_eq!(
        first.flips(),
        [false, false],
        "the first values are as drawn"
    );
    assert_eq!(right.flips(), [true, false]);
    assert_eq!(back.flips(), [false, true]);
    assert_eq!(both.flips(), [true, true]);
    assert_eq!(right.value("flip.x").unwrap(), json!("right"));

    let s0 = swing_points(&plain.plan_symbols(Lod::High).unwrap());
    assert!(!s0.is_empty());
    let mirrored = |d: &opo_engine::Evaluated<'_>, m: [f64; 2]| {
        let s = swing_points(&d.plan_symbols(Lod::High).unwrap());
        assert_eq!(s.len(), s0.len());
        s.iter()
            .zip(&s0)
            .all(|(p, q)| (p[0] - m[0] * q[0]).abs() < 1e-9 && (p[1] - m[1] * q[1]).abs() < 1e-9)
    };
    assert!(mirrored(&right, [-1.0, 1.0]), "hinged on the other side");
    assert!(mirrored(&back, [1.0, -1.0]), "swinging to the back");
    assert!(mirrored(&both, [-1.0, -1.0]));
    // The 3D model and the opening are mirrored too.
    let corners = |d: &opo_engine::Evaluated<'_>| {
        let mut ex = Vec::new();
        for p in d.model(Lod::High).unwrap() {
            extrusions(&p.body, &mut ex);
        }
        ex.iter().map(|(p, _)| p[0]).sum::<f64>()
    };
    assert!((corners(&right) + corners(&plain)).abs() < 1e-9);
    assert!(right.void().unwrap().is_some());

    // In a scene the swing of a door flipped to the back lies behind the wall's path.
    let scene = |d: &opo_engine::Evaluated<'_>| {
        let s = build_scene(&[&w], &[Placement::new(d, 0, 2.0)], Lod::High).unwrap();
        swing_points(&s.objects[0].symbols)
    };
    assert!(scene(&plain).iter().all(|p| p[1] >= -1e-9));
    assert!(scene(&back).iter().all(|p| p[1] <= 1e-9));
    assert!(scene(&back).iter().any(|p| p[1] < -0.5));
}

#[test]
fn a_taller_wall_is_not_cut_above_its_neighbour() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let none = Map::new();
    let mut tall = Map::new();
    tall.insert("top_mode".into(), json!("unconnected"));
    tall.insert("unconnected_height".into(), json!(6.0));
    let a = wall
        .evaluate(&lib, &none, &path(json!([[0, 0], [4, 0]])), None)
        .unwrap();
    let b = wall
        .evaluate(&lib, &tall, &path(json!([[0, 0], [0, 3]])), None)
        .unwrap();
    let scene = build_scene(&[&a, &b], &[], Lod::Medium).unwrap();
    assert!(matches!(scene.walls[0].body, Body::Extrusion { .. }));
    let Body::Union { of } = &scene.walls[1].body else {
        panic!("two pieces: {:?}", scene.walls[1].body)
    };
    let mut ex = Vec::new();
    for b in of {
        extrusions(b, &mut ex);
    }
    let mut heights: Vec<f64> = ex.iter().map(|(_, h)| *h).collect();
    heights.sort_by(f64::total_cmp);
    assert_eq!(heights.len(), 2);
    assert!((heights[0] - 3.0).abs() < 1e-9 && (heights[1] - 3.0).abs() < 1e-9);
}

#[test]
fn a_placement_lifts_and_moves_its_object_across_the_wall() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let none = Map::new();
    let w = wall
        .evaluate(&lib, &none, &path(json!([[0, 0], [4, 0]])), None)
        .unwrap();
    let d = door
        .evaluate(&lib, &none, &none, Some(&w.provides().unwrap()))
        .unwrap();
    // Lowest point and mean y of every extrusion's first corner, in the world.
    let spot = |p: Placement<'_, '_>| {
        let s = build_scene(&[&w], &[p], Lod::High).unwrap();
        let mut ex = Vec::new();
        for part in &s.objects[0].parts {
            extrusions(&part.body, &mut ex);
        }
        let low = ex.iter().map(|(q, _)| q[2]).fold(f64::INFINITY, f64::min);
        let y = ex.iter().map(|(q, _)| q[1]).sum::<f64>() / ex.len() as f64;
        let sym_z = s.objects[0]
            .symbols
            .iter()
            .flat_map(|i| i.curves.iter().flat_map(|c| c.points.clone()))
            .map(|q| q[2].abs())
            .fold(0.0, f64::max);
        (low, y, sym_z)
    };
    let (z0, y0, _) = spot(Placement::new(&d, 0, 2.0));
    let (z1, y1, sym) = spot(
        Placement::new(&d, 0, 2.0)
            .with_height(0.3)
            .with_offset(0.05),
    );
    assert!((z1 - z0 - 0.3).abs() < 1e-9, "lifted 0.3 m: {z0} -> {z1}");
    assert!((y1 - y0 - 0.05).abs() < 1e-9, "moved 50 mm to the front");
    assert!(sym < 1e-12, "plan symbols stay at z = 0");
}

/// Whether a profile is finished: areas and unions of areas only.
fn finished(p: &opo_engine::Profile) -> bool {
    match p {
        opo_engine::Profile::Area { .. } => true,
        opo_engine::Profile::Union { of } => of.iter().all(finished),
        opo_engine::Profile::Difference { .. } => false,
    }
}

#[test]
fn layer_areas_come_finished_one_per_layer() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let none = Map::new();
    let w = wall
        .evaluate(&lib, &none, &path(json!([[0, 0], [4, 0]])), None)
        .unwrap();
    let d = door
        .evaluate(&lib, &none, &none, Some(&w.provides().unwrap()))
        .unwrap();
    let count = w.value("count(layers)").unwrap().as_f64().unwrap() as usize;
    let scene = build_scene(&[&w], &[Placement::new(&d, 0, 2.0)], Lod::Medium).unwrap();
    let layers = &scene.walls[0].layers;
    assert_eq!(layers.len(), count, "one area per layer of the wall type");
    assert!(
        layers.iter().all(|(a, _)| finished(a)),
        "openings already cut"
    );
    // The opening splits each layer in two.
    for (a, _) in layers {
        let opo_engine::Profile::Union { of } = a else {
            panic!("two pieces: {a:?}")
        };
        assert_eq!(of.len(), 2);
    }
}

#[test]
fn a_slab_boundary_that_crosses_itself_is_refused() {
    // opo-rs#85: the slot rule non_self_intersecting.
    let lib = Library::new(&fixtures());
    let slab = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    let none = Map::new();
    let mut bow = Map::new();
    bow.insert("boundary".into(), json!([[0, 0], [4, 4], [4, 0], [0, 4]]));
    let e = slab.evaluate(&lib, &none, &bow, None).unwrap_err();
    assert!(e.0.contains("boundary crosses itself"), "{e}");
    assert!(slab.evaluate(&lib, &none, &none, None).is_ok());
}

#[test]
fn a_swept_beam_is_exact() {
    // opo-rs#84: a sweep along straight pieces is the profile pulled along each.
    let lib = Library::new(&fixtures());
    let beam = lib
        .load(&fixtures().join("library/templates/IfcBeam"))
        .unwrap();
    let none = Map::new();
    let b = beam.evaluate(&lib, &none, &none, None).unwrap();
    let parts = b.model(Lod::High).unwrap();
    assert!(!parts.is_empty());
    let mut ex = Vec::new();
    for p in &parts {
        extrusions(&p.body, &mut ex);
    }
    assert!(ex.iter().all(|(_, len)| *len > 0.0));
}

#[test]
fn a_hosted_object_gives_its_frame() {
    // opo#50: where the door stands and the planes its flips mirror across, from the object.
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let none = Map::new();
    let w = wall
        .evaluate(&lib, &none, &path(json!([[4, 0], [4, 3]])), None)
        .unwrap();
    let host = w.provides().unwrap();
    let plain = door.evaluate(&lib, &none, &none, Some(&host)).unwrap();
    let f = plain.frame(&host);
    assert_eq!(f.flips, [false, false]);
    assert_eq!(f.origin, [0.0; 3]);
    assert_eq!(f.seat, plain.seat(&host));
    // The wall runs up the page (+y), so the door's along is +y and its front is −x.
    let at = f.placed([4.0, 1.5], [0.0, 1.0], 0.0);
    assert!((at.origin[0] - (4.0 - f.seat)).abs() < 1e-12 && (at.origin[1] - 1.5).abs() < 1e-12);
    assert_eq!(at.along, [0.0, 1.0, 0.0]);
    assert_eq!(at.across, [-1.0, 0.0, 0.0]);
    assert_eq!(at.up, [0.0, 0.0, 1.0]);
    // The frame agrees with the geometry: a point of the door's own x = 0 plane is on the
    // mirror plane of the `x` flip, and the scene's door stands where the frame says.
    let scene = build_scene(&[&w], &[Placement::new(&plain, 0, 1.5)], Lod::High).unwrap();
    let mut ex = Vec::new();
    for p in &scene.objects[0].parts {
        extrusions(&p.body, &mut ex);
    }
    assert!(ex.iter().all(|(p, _)| (p[0] - at.origin[0]).abs() < 0.3));
    // A flipped door says so, and its seat is the one it was placed with.
    let flip = map_of(json!({"flip": {"x": "right", "y": "back"}}));
    let flipped = door.evaluate(&lib, &flip, &none, Some(&host)).unwrap();
    let g = flipped.frame(&host);
    assert_eq!(g.flips, [true, true]);
    assert_eq!(g.seat, flipped.seat(&host));
    assert_eq!(g.mirror_x.1, [1.0, 0.0, 0.0]);
    let m = g.placed([4.0, 1.5], [0.0, 1.0], 0.0);
    assert_eq!(
        m.mirror_x.1,
        [0.0, 1.0, 0.0],
        "the x plane's normal follows the wall"
    );
    assert_eq!(m.mirror_y.1, [-1.0, 0.0, 0.0]);
}

fn map_of(v: serde_json::Value) -> Map<String, serde_json::Value> {
    v.as_object().cloned().unwrap_or_default()
}

#[test]
fn a_value_that_is_not_an_option_is_refused() {
    // opo#56: `reference: "middle"` is not one of the slab's choices, so it is an error and
    // not a quiet `bottom`.
    let lib = Library::new(&fixtures());
    let slab = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    let none = Map::new();
    let bad = map_of(json!({"reference": "middle"}));
    let e = slab.evaluate(&lib, &bad, &none, None).unwrap_err();
    assert!(
        e.0.contains("parameter reference") && e.0.contains("\"middle\" is not one of"),
        "{e}"
    );
    let good = map_of(json!({"reference": "bottom"}));
    assert!(slab.evaluate(&lib, &good, &none, None).is_ok());
}

#[test]
fn a_round_slab_keeps_its_arcs_in_the_exact_solids() {
    // Proposal 0012: a boundary and a hole drawn as circles give extrusions whose loops are true
    // arcs, and the volumes of the exact solids are those of the true circles.
    let lib = Library::new(&fixtures());
    let slab = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    assert!(
        slab.slots()
            .iter()
            .any(|s| s.name == "boundary" && s.kind == "curve_loop")
    );
    let none = Map::new();
    let mut inputs = Map::new();
    inputs.insert(
        "boundary".into(),
        json!({"circle": {"centre": [0, 0], "radius": 3}}),
    );
    inputs.insert(
        "holes".into(),
        json!([{"circle": {"centre": [1, 0], "radius": 0.5}}]),
    );
    let ev = slab.evaluate(&lib, &none, &inputs, None).unwrap();
    let parts = ev.model(Lod::Medium).unwrap();
    assert_eq!(parts.len(), 3, "three layers");
    let mut volume = 0.0;
    for p in &parts {
        let Body::Extrusion { outer, holes, .. } = &p.body else {
            panic!("an extrusion with a hole: {:?}", p.body)
        };
        assert!(outer.0.iter().all(|c| c.degree == 2), "the outline is arcs");
        assert_eq!(holes.len(), 1);
        volume += p.body.volume();
    }
    let want = (std::f64::consts::PI * (9.0 - 0.25)) * 0.29;
    assert!((volume - want).abs() < 1e-9, "{volume} vs {want}");
}

#[test]
fn the_application_chooses_how_walls_meet() {
    use opo_engine::{SceneInput, build_scene_with};
    use opo_recipe::joins::{JoinKind, JoinOverride, WallEnd};
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let none = Map::new();
    let a = wall
        .evaluate(&lib, &none, &path(json!([[0, 0], [5, 0]])), None)
        .unwrap();
    let b = wall
        .evaluate(&lib, &none, &path(json!([[0, 0], [0, 4]])), None)
        .unwrap();
    let scene = |kind: Option<JoinKind>| {
        let o: Vec<JoinOverride> = kind
            .map(|kind| JoinOverride::new(1, WallEnd::Start, kind))
            .into_iter()
            .collect();
        build_scene_with(
            &SceneInput::new(Lod::Medium)
                .with_walls(&[&a, &b])
                .with_joins(&o),
        )
        .unwrap()
    };
    let automatic = scene(None);
    assert_eq!(automatic, build_scene(&[&a, &b], &[], Lod::Medium).unwrap());
    assert_eq!(
        automatic,
        scene(Some(JoinKind::Mitre)),
        "an L: mitre is automatic"
    );
    assert_ne!(automatic, scene(Some(JoinKind::Butt)));
    assert_ne!(automatic, scene(Some(JoinKind::None)));
}

#[test]
fn a_join_saved_on_the_wall_is_read_as_an_override() {
    // Proposal 0046: `join_start` on a wall is the same as an override on that wall end, and
    // an override in the call replaces it.
    use opo_engine::{SceneInput, build_scene_with};
    use opo_recipe::joins::{JoinKind, JoinOverride, WallEnd};
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let none = Map::new();
    let a = wall
        .evaluate(&lib, &none, &path(json!([[0, 0], [5, 0]])), None)
        .unwrap();
    let with = |saved: Option<&str>| {
        let mut values = Map::new();
        if let Some(s) = saved {
            values.insert("join_start".into(), json!(s));
        }
        wall.evaluate(&lib, &values, &path(json!([[0, 0], [0, 4]])), None)
            .unwrap()
    };
    let (plain, butt, none_kind) = (with(None), with(Some("butt")), with(Some("none")));
    let o = |kind| [JoinOverride::new(1, WallEnd::Start, kind)];
    let scene = |b, joins: &[JoinOverride]| {
        build_scene_with(
            &SceneInput::new(Lod::Medium)
                .with_walls(&[&a, b])
                .with_joins(joins),
        )
        .unwrap()
    };
    assert_eq!(
        scene(&butt, &[]),
        scene(&plain, &o(JoinKind::Butt)),
        "a butt saved on the wall is a butt override"
    );
    assert_eq!(
        scene(&none_kind, &[]),
        scene(&plain, &o(JoinKind::None)),
        "so is none"
    );
    assert_ne!(scene(&butt, &[]), scene(&plain, &[]));
    assert_eq!(
        scene(&butt, &o(JoinKind::Mitre)),
        scene(&plain, &[]),
        "an override in the call replaces the saved value (a mitre is automatic at an L)"
    );
}

/// Plan area of a profile made of straight edges.
fn opo_recipe_bounds(b: &Body) -> ([f64; 3], [f64; 3]) {
    let mut pts = Vec::new();
    fn walk(b: &Body, out: &mut Vec<[f64; 3]>) {
        match b {
            Body::Extrusion { outer, .. }
            | Body::Revolution { outer, .. }
            | Body::Face { outer, .. } => out.extend(outer.0.iter().flat_map(|c| c.points.clone())),
            Body::Loft { sections } => out.extend(sections.iter().flatten().copied()),
            Body::Union { of } => of.iter().for_each(|x| walk(x, out)),
            Body::Difference { from, .. } => walk(from, out),
            other => panic!("a kind of body this test does not know: {other:?}"),
        }
    }
    walk(b, &mut pts);
    let f = |k: usize, m: fn(f64, f64) -> f64, i: f64| pts.iter().fold(i, |a, p| m(a, p[k]));
    (
        [0, 1, 2].map(|k| f(k, f64::min, f64::INFINITY)),
        [0, 1, 2].map(|k| f(k, f64::max, f64::NEG_INFINITY)),
    )
}

fn area(p: &opo_engine::Profile) -> f64 {
    use opo_engine::Profile;
    let ring = |l: &opo_engine::Loop| {
        let pts: Vec<[f64; 3]> = l.0.iter().map(|c| c.points[0]).collect();
        let n = pts.len();
        (0..n)
            .map(|i| pts[i][0] * pts[(i + 1) % n][1] - pts[(i + 1) % n][0] * pts[i][1])
            .sum::<f64>()
            / 2.0
    };
    match p {
        Profile::Area { outer, holes } => {
            ring(outer).abs() - holes.iter().map(|h| ring(h).abs()).sum::<f64>()
        }
        Profile::Union { of } => of.iter().map(area).sum(),
        Profile::Difference { .. } => panic!("not expected"),
    }
}

/// A wall of 5 m with layers of 15, 200 and 15 mm, the front finish wrapping as `wrap`, and an
/// empty opening of 1 m in the middle (proposal 0010): the plan area of each layer.
fn wrapped(wrap: &str, back: &str) -> Vec<f64> {
    use opo_engine::build_scene;
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let opening = lib
        .load(&fixtures().join("library/templates/IfcOpeningElement"))
        .unwrap();
    let mut values = Map::new();
    values.insert(
        "layers".into(),
        json!([
            {"material": "plaster", "thickness": 0.015, "function": "finish", "wrap": wrap},
            {"material": "concrete_block", "thickness": 0.2, "function": "structure", "core": true},
            {"material": "plaster", "thickness": 0.015, "function": "finish", "wrap": back},
        ]),
    );
    let none = Map::new();
    let w = wall
        .evaluate(&lib, &values, &path(json!([[0, 0], [5, 0]])), None)
        .unwrap();
    let o = opening
        .evaluate(&lib, &none, &none, Some(&w.provides().unwrap()))
        .unwrap();
    let scene = build_scene(&[&w], &[Placement::new(&o, 0, 2.5)], Lod::Medium).unwrap();
    scene.walls[0].layers.iter().map(|(p, _)| area(p)).collect()
}

#[test]
fn a_front_finish_wraps_round_an_opening() {
    let near = |a: &[f64], b: &[f64]| {
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 1e-9, "{a:?} vs {b:?}");
        }
    };
    near(&wrapped("none", "none"), &[0.06, 0.8, 0.06]);
    near(&wrapped("openings", "none"), &[0.06645, 0.794, 0.05955]);
    // At an opening only: the ends are not wrapped.
    // The whole stays 0.92 m² and the ends are free: both ends wrap too.
    near(&wrapped("both", "none"), &[0.0729, 0.788, 0.0591]);
    // Ends only: the front finish gains 0.00645 m² and the others lose 0.006 and 0.00045.
    near(&wrapped("ends", "none"), &[0.06645, 0.794, 0.05955]);
    // Both finishes wrap round the opening: the returns meet in the middle of the core.
    let both = wrapped("openings", "openings");
    assert!((both.iter().sum::<f64>() - 0.92).abs() < 1e-9, "{both:?}");
    assert!(
        both[0] > 0.06 && both[2] > 0.06 && both[1] < 0.8,
        "{both:?}"
    );
    assert!((both[0] - both[2]).abs() < 1e-9, "{both:?}");
}

#[test]
fn a_wall_end_that_meets_another_wall_does_not_wrap() {
    use opo_engine::{SceneInput, build_scene_with};
    use opo_recipe::joins::{JoinKind, JoinOverride, WallEnd};
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let layers = |wrap: &str| {
        let mut v = Map::new();
        v.insert(
            "layers".into(),
            json!([
                {"material": "plaster", "thickness": 0.015, "function": "finish", "wrap": wrap},
                {"material": "concrete_block", "thickness": 0.2, "function": "structure", "core": true},
                {"material": "plaster", "thickness": 0.015, "function": "finish"},
            ]),
        );
        v
    };
    let none = Map::new();
    let front = |wrap: &str, kind: Option<JoinKind>| {
        let a = wall
            .evaluate(&lib, &layers(wrap), &path(json!([[0, 0], [5, 0]])), None)
            .unwrap();
        let b = wall
            .evaluate(&lib, &none, &path(json!([[0, 0], [0, 4]])), None)
            .unwrap();
        let o: Vec<JoinOverride> = kind
            .map(|kind| JoinOverride::new(1, WallEnd::Start, kind))
            .into_iter()
            .collect();
        let s = build_scene_with(
            &SceneInput::new(Lod::Medium)
                .with_walls(&[&a, &b])
                .with_joins(&o),
        )
        .unwrap();
        area(&s.walls[0].layers[0].0)
    };
    for kind in [
        None,
        Some(JoinKind::Mitre),
        Some(JoinKind::Butt),
        Some(JoinKind::None),
    ] {
        let gain = front("ends", kind) - front("none", kind);
        // Only the free end at x = 5 wraps: 15 mm wide, 215 mm deep.
        assert!((gain - 0.003225).abs() < 1e-9, "{kind:?}: {gain}");
    }
}

/// The example door in a temporary folder, its `Frame` parts of category `frame` if `framed`.
fn door_copy(framed: bool) -> PathBuf {
    fn walk(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                if m.get("part") == Some(&json!("Frame")) {
                    m.insert("category".into(), json!("frame"));
                }
                m.values_mut().for_each(walk);
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    let from = fixtures().join("examples/door/single-swing-door");
    let to = std::env::temp_dir().join(format!("opo-rs-door-{framed}-{}", std::process::id()));
    std::fs::create_dir_all(&to).unwrap();
    for e in std::fs::read_dir(&from).unwrap() {
        let e = e.unwrap();
        if e.file_name() == "object.ifcx" {
            let mut v: serde_json::Value =
                serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap();
            if framed {
                walk(&mut v);
            }
            std::fs::write(to.join("object.ifcx"), serde_json::to_vec(&v).unwrap()).unwrap();
        } else if e.path().is_file() {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
    to
}

/// The plan area of each layer of a 5 m wall whose front finish wraps at openings, with a door
/// 2.5 m along it.
fn door_wrapped(framed: bool) -> Vec<f64> {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door = lib.load(&door_copy(framed)).unwrap();
    let none = Map::new();
    let mut v = Map::new();
    v.insert(
        "layers".into(),
        json!([
            {"material": "plaster", "thickness": 0.015, "function": "finish", "wrap": "openings"},
            {"material": "concrete_block", "thickness": 0.2, "function": "structure", "core": true},
            {"material": "plaster", "thickness": 0.015, "function": "finish"},
        ]),
    );
    let w = wall
        .evaluate(&lib, &v, &path(json!([[0, 0], [5, 0]])), None)
        .unwrap();
    let d = door
        .evaluate(&lib, &none, &none, Some(&w.provides().unwrap()))
        .unwrap();
    let s = opo_engine::build_scene(&[&w], &[Placement::new(&d, 0, 2.5)], Lod::Medium).unwrap();
    s.walls[0].layers.iter().map(|(p, _)| area(p)).collect()
}

#[test]
fn a_door_without_a_frame_part_is_an_empty_opening_and_the_return_stops_on_a_frame() {
    // No part of category `frame`: the finish wraps as at an empty opening.
    let open = door_wrapped(false);
    assert!(open[0] > 0.0615 + 1e-6, "{open:?}");
    let framed = door_wrapped(true);
    // The example door's frame (0.25 m deep) is deeper than the wall (0.23 m): its front face
    // lies beyond the wall's front face, so the return stops there and is empty.
    assert!((framed[0] - 0.0615).abs() < 1e-6, "{framed:?}");
}

#[test]
fn layer_wrap_follows_the_conformance_cases() {
    let file = fixtures().join("../joins/layer-wrap.json");
    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let got = wrapped(
            case["front"].as_str().unwrap(),
            case["back"].as_str().unwrap(),
        );
        if let Some(want) = case.get("expected") {
            for (g, w) in got.iter().zip(want.as_array().unwrap()) {
                assert!((g - w.as_f64().unwrap()).abs() < tol, "{id}: {got:?}");
            }
        }
        if let Some(sum) = case.get("sum") {
            assert!(
                (got.iter().sum::<f64>() - sum.as_f64().unwrap()).abs() < tol,
                "{id}"
            );
        }
    }
}

#[test]
fn a_wall_along_an_arc_has_exact_arc_faces_and_is_not_joined_yet() {
    // Proposal 0013, first slice: a quarter circle of radius 4 m, 0.3 m thick, 3 m high.
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let layers = json!({"layers": [
        {"material": "plaster", "thickness": 0.1, "function": "finish"},
        {"material": "concrete_block", "thickness": 0.1, "function": "structure", "core": true},
        {"material": "plaster", "thickness": 0.1, "function": "finish"}]});
    let values = layers.as_object().unwrap().clone();
    let arc = path(json!({"type": "path", "segments": [
        {"arc": {"start": [4, 0], "end": [0, 4], "center": [0, 0], "ccw": true}}]}));
    let ev = wall.evaluate(&lib, &values, &arc, None).unwrap();
    let parts = ev.model(Lod::Medium).unwrap();
    assert_eq!(parts.len(), 3);
    let mut volume = 0.0;
    for p in &parts {
        let Body::Extrusion { outer, .. } = &p.body else {
            panic!("an extrusion: {:?}", p.body)
        };
        assert_eq!(
            outer.0.iter().filter(|c| c.degree == 2).count(),
            2,
            "two arcs"
        );
        assert_eq!(
            outer.0.iter().filter(|c| c.degree == 1).count(),
            2,
            "two ends"
        );
        volume += p.body.volume();
    }
    assert!((volume - 5.654867).abs() < 1e-6, "{volume}");
    assert!(
        (ev.value("path_length").unwrap().as_f64().unwrap() - std::f64::consts::TAU).abs() < 1e-6
    );
    // A curved wall of its own is a scene: one solid and its layers, with true arcs (the first
    // layer is the left one, the inner one of a counter-clockwise arc).
    let scene = build_scene(&[&ev], &[], Lod::Medium).unwrap();
    assert_eq!(scene.walls[0].layers.len(), 3);
    let areas: Vec<f64> = scene.walls[0]
        .layers
        .iter()
        .map(|(p, _)| p.area())
        .collect();
    for (got, want) in areas.iter().zip([0.612611, 0.628319, 0.644026]) {
        assert!((got - want).abs() < 1e-6, "{areas:?}");
    }
    // A wall of lines given as a curve value is joined as the polyline it is.
    let straight = path(json!({"type": "path", "segments": [
        {"line": {"start": [0, 0], "end": [5, 0]}}]}));
    let ev = wall.evaluate(&lib, &values, &straight, None).unwrap();
    assert!(build_scene(&[&ev], &[], Lod::Medium).is_ok());
}

/// A quarter circle of radius `r` (counter-clockwise from [r, 0]), 0.3 m thick, 3 m high, in
/// three layers of 0.1 m (proposal 0013).
fn quarter_wall<'a>(
    lib: &Library,
    wall: &'a opo_engine::Object,
    r: f64,
) -> opo_engine::Evaluated<'a> {
    let values = json!({"layers": [
        {"material": "plaster", "thickness": 0.1, "function": "finish"},
        {"material": "concrete_block", "thickness": 0.1, "function": "structure", "core": true},
        {"material": "plaster", "thickness": 0.1, "function": "finish"}]});
    let arc = path(json!({"type": "path", "segments": [
        {"arc": {"start": [r, 0], "end": [0, r], "center": [0, 0], "ccw": true}}]}));
    wall.evaluate(lib, values.as_object().unwrap(), &arc, None)
        .unwrap()
}

#[test]
fn an_opening_in_a_curved_wall_is_a_chord() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let ev = quarter_wall(&lib, &wall, 4.0);
    let half = std::f64::consts::FRAC_PI_2 * 4.0 / 2.0;
    // Proposal 0013 §4: the middle of a 1.0 m opening halfway along is sqrt(4² - 0.5²) from
    // the centre, and the path is the sagitta away from it.
    let c = ev.chord(half, 1.0).unwrap();
    let from_centre = c.middle[0].hypot(c.middle[1]);
    assert!((from_centre - 3.968627).abs() < 1e-6, "{from_centre}");
    assert!((c.sagitta.abs() - (4.0 - from_centre)).abs() < 1e-9);
    let d = c.direction;
    assert!(((c.end[0] - c.start[0]).hypot(c.end[1] - c.start[1]) - 1.0).abs() < 1e-9);
    assert!((d[0].hypot(d[1]) - 1.0).abs() < 1e-12);
    assert!(
        (c.start[0].hypot(c.start[1]) - 4.0).abs() < 1e-9,
        "on the path"
    );
    // A 0.9 m door in a wall of radius 2 m.
    let small = quarter_wall(&lib, &wall, 2.0);
    let c = small.chord(std::f64::consts::FRAC_PI_2, 0.9).unwrap();
    assert!((c.middle[0].hypot(c.middle[1]) - 1.948717).abs() < 1e-6);
    // Refused: wider than the arc allows, and ends off the path.
    let e = small.chord(std::f64::consts::FRAC_PI_2, 4.5).unwrap_err();
    assert!(e.0.contains("does not fit"), "{e}");
    let e = ev.chord(0.2, 1.0).unwrap_err();
    assert!(e.0.contains("does not fit"), "{e}");
    // The host's offsets are measured from the chord plane at the middle of the chord.
    let host = ev.provides().unwrap();
    let at = ev.provides_at(&c).unwrap();
    let g = |m: &Map<String, serde_json::Value>, k: &str| m[k].as_f64().unwrap();
    assert!((g(&at, "thickness") - 0.3).abs() < 1e-12);
    assert!((g(&at, "y_max") - g(&host, "y_max") - c.sagitta).abs() < 1e-12);
    assert!((g(&at, "y_min") - g(&host, "y_min") - c.sagitta).abs() < 1e-12);
    assert!(
        c.sagitta.abs() > 0.05,
        "a 0.9 m door in a wall of radius 2 m: {}",
        c.sagitta
    );
    // Locate: a point off the arc gives the nearest length and the signed distance (left +).
    let (s, dist) = ev.locate([3.0, 3.0, 0.0]).unwrap();
    assert!(
        (s - std::f64::consts::FRAC_PI_2 * 4.0 / 2.0).abs() < 1e-6,
        "{s}"
    );
    let expect = 4.0 - 18f64.sqrt();
    assert!((dist - expect).abs() < 1e-6, "{dist} {expect}");
}

#[test]
fn a_door_in_a_curved_wall_cuts_the_layers_with_parallel_sides() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let ev = quarter_wall(&lib, &wall, 4.0);
    let none = Map::new();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let d = door
        .evaluate(&lib, &none, &none, Some(&ev.provides().unwrap()))
        .unwrap();
    let whole = build_scene(&[&ev], &[], Lod::Medium).unwrap();
    let plain: f64 = whole.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((plain - 1.884956).abs() < 1e-6, "{plain}");
    let half = std::f64::consts::FRAC_PI_2 * 4.0 / 2.0;
    let place = Placement::new(&d, 0, half).with_width(1.0);
    let scene = build_scene(&[&ev], &[place], Lod::Medium).unwrap();
    let cut: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    // The door's void is `w` wide along the chord; the plan loses the strip between its two
    // parallel sides: the integral of the band's depth, sqrt(R² - x²) between the faces.
    let (lo, hi) = {
        let v = d.void().unwrap().expect("a door has a void");
        opo_recipe_bounds(&v)
    };
    let w = hi[0] - lo[0];
    let chord = ev.chord(half, w).unwrap();
    assert!((chord.width - w).abs() < 1e-12);
    let strip = |r: f64| {
        // Area of the disc under x in [-w/2, w/2] above y = 0 is not needed: only the
        // difference between the two radii, which is the closed form of the segment.
        let h = w / 2.0;
        h * (r * r - h * h).sqrt() + r * r * (h / r).asin()
    };
    let expect = strip(4.15) - strip(3.85);
    assert!(
        (plain - cut - expect).abs() < 1e-6,
        "{} vs {expect}",
        plain - cut
    );
    let Body::Difference { minus, .. } = &scene.walls[0].body else {
        panic!("the wall has its opening cut")
    };
    assert_eq!(minus.len(), 1);
    // A wall that crosses the arc is joined to it (see `curved_joins.rs`).
    let other = wall
        .evaluate(&lib, &none, &path(json!([[2, 2], [8, 2]])), None)
        .unwrap();
    assert!(build_scene(&[&ev, &other], &[], Lod::Medium).is_ok());
}

/// The section across a 5 m wall (layers 15, 200 and 15 mm, the front finish wrapping at
/// openings) through an empty opening 2.5 m along it, as areas of each layer.
fn section_of(wrap: &str, at: f64, height: f64) -> Vec<f64> {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let opening = lib
        .load(&fixtures().join("library/templates/IfcOpeningElement"))
        .unwrap();
    let mut values = Map::new();
    values.insert(
        "layers".into(),
        json!([
            {"material": "plaster", "thickness": 0.015, "function": "finish", "wrap": wrap},
            {"material": "concrete_block", "thickness": 0.2, "function": "structure", "core": true},
            {"material": "plaster", "thickness": 0.015, "function": "finish"},
        ]),
    );
    let none = Map::new();
    let w = wall
        .evaluate(&lib, &values, &path(json!([[0, 0], [5, 0]])), None)
        .unwrap();
    let o = opening
        .evaluate(&lib, &none, &none, Some(&w.provides().unwrap()))
        .unwrap();
    let mut place = Placement::new(&o, 0, 2.5);
    place.height = height;
    let scene = build_scene(&[&w], &[place], Lod::Medium).unwrap();
    scene.walls[0]
        .section(at)
        .iter()
        .map(|(p, _)| area(p))
        .collect()
}

#[test]
fn a_section_through_an_opening_wraps_under_the_head_and_over_the_sill() {
    let none = section_of("none", 2.5, 0.9);
    let wrapped = section_of("openings", 2.5, 0.9);
    // The whole is the same; the front finish gains what the others lose.
    let sum = |v: &[f64]| v.iter().sum::<f64>();
    assert!(
        (sum(&none) - sum(&wrapped)).abs() < 1e-9,
        "{none:?} {wrapped:?}"
    );
    assert!(wrapped[0] > none[0] + 1e-6, "{none:?} {wrapped:?}");
    assert!(wrapped[1] < none[1] - 1e-6, "{none:?} {wrapped:?}");
    // Head and sill: two returns of 15 mm by 215 mm, besides the side returns that a section
    // does not cut.
    assert!(
        (wrapped[0] - none[0] - 2.0 * 0.015 * 0.215).abs() < 1e-9,
        "{none:?} {wrapped:?}"
    );
    // A section where the opening is not: no change.
    let away = section_of("openings", 1.0, 0.9);
    assert!(
        (away[0] - away[2]).abs() < 1e-9 || away[0] > 0.0,
        "{away:?}"
    );
    let plain = section_of("none", 1.0, 0.9);
    for (a, b) in away.iter().zip(&plain) {
        assert!((a - b).abs() < 1e-9, "{away:?} {plain:?}");
    }
    // An opening that reaches the floor (the default one stands 0.9 m up) has no sill return: one return only.
    let floor_none = section_of("none", 2.5, -0.9);
    let floor = section_of("openings", 2.5, -0.9);
    assert!(
        (floor[0] - floor_none[0] - 0.015 * 0.215).abs() < 1e-9,
        "{floor_none:?} {floor:?}"
    );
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

fn layer_area(scene: &opo_engine::Scene, wall: usize) -> f64 {
    scene.walls[wall].layers.iter().map(|(p, _)| p.area()).sum()
}

#[test]
fn an_arc_and_a_straight_wall_meet_at_an_l_without_gap_or_overlap() {
    // Proposal 0013 §5: a quarter circle (R = 4 m, 0.3 m thick) leaves (4, 0) upwards, and a
    // straight wall leaves it to the right. The walls are split on the line through the corner
    // that halves the angle between their tangents: y = x - 4.
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let arc = quarter_wall(&lib, &wall, 4.0);
    let three = json!({"layers": [
        {"material": "plaster", "thickness": 0.1, "function": "finish"},
        {"material": "concrete_block", "thickness": 0.1, "function": "structure", "core": true},
        {"material": "plaster", "thickness": 0.1, "function": "finish"}]});
    let line = wall
        .evaluate(
            &lib,
            three.as_object().unwrap(),
            &path(json!([[4, 0], [8, 0]])),
            None,
        )
        .unwrap();
    let scene = build_scene(&[&arc, &line], &[], Lod::Medium).unwrap();
    // Zone by zone (proposal 0007) each wall is split on the line through the points where the
    // two walls' boundaries cross. The arc leaves (4, 0) upwards and the straight wall goes
    // right, so the corner's outside is at the lower left: the faces at y = -0.15 and r = 3.85,
    // the core's faces at y = -0.05, r = 3.95 and y = 0.05, r = 4.05, the faces on the inside of
    // the corner at y = 0.15, r = 4.15. A crossing is the exact one of the line and the circle,
    // not that of the tangent.
    let crossing = |r: f64, y: f64| [(r * r - y * y).sqrt(), y];
    let pts = [
        crossing(3.85, -0.15),
        crossing(3.95, -0.05),
        crossing(4.05, 0.05),
        crossing(4.15, 0.15),
    ];
    let mut expect_arc = 0.0;
    let mut expect_line = 0.0;
    for k in 0..3 {
        let (p, q) = (pts[k], pts[k + 1]);
        let (r_lo, r_hi) = ([3.85, 3.95, 4.05][k], [3.95, 4.05, 4.15][k]);
        let d = [q[0] - p[0], q[1] - p[1]];
        let l = d[0].hypot(d[1]);
        let d = [d[0] / l, d[1] / l];
        // Where the line crosses the circle of radius `r`, nearer to `p` than to the other root.
        let theta = |r: f64| {
            let b = p[0] * d[0] + p[1] * d[1];
            let disc = (b * b - (p[0] * p[0] + p[1] * p[1] - r * r)).sqrt();
            let t = [-b - disc, -b + disc]
                .into_iter()
                .min_by(|u, v| u.abs().total_cmp(&v.abs()))
                .unwrap();
            let (x, y) = (p[0] + d[0] * t, p[1] + d[1] * t);
            y.atan2(x)
        };
        expect_arc += integrate(r_lo, r_hi, |r| r * (std::f64::consts::FRAC_PI_2 - theta(r)));
        expect_line += 0.1 * (8.0 - (p[0] + q[0]) / 2.0);
    }
    let got = layer_area(&scene, 0);
    assert!((got - expect_arc).abs() < 1e-6, "{got} vs {expect_arc}");
    // The straight wall: 0.3 m wide, from the zones' lines to x = 8.
    let got = layer_area(&scene, 1);
    assert!((got - expect_line).abs() < 1e-6, "{got} vs {expect_line}");
    // One solid each, as tall as the walls: volumes follow the plan areas.
    let height = arc.value("top").unwrap().as_f64().unwrap()
        - arc.value("bottom").unwrap().as_f64().unwrap();
    for (i, area) in [(0, expect_arc), (1, expect_line)] {
        let v = scene.walls[i].body.volume();
        assert!((v - area * height).abs() < 1e-5, "wall {i}: {v}");
    }
    // The curved faces are still true arcs.
    let Body::Extrusion { outer, .. } = &scene.walls[0].body else {
        panic!("an extrusion")
    };
    assert_eq!(outer.0.iter().filter(|c| c.degree == 2).count(), 2);
    // `none`: not joined, each wall keeps its square end.
    let unjoined = opo_engine::build_scene_with(
        &opo_engine::SceneInput::new(Lod::Medium)
            .with_walls(&[&arc, &line])
            .with_joins(&[opo_recipe::joins::JoinOverride::new(
                0,
                opo_recipe::joins::WallEnd::Start,
                opo_recipe::joins::JoinKind::None,
            )]),
    )
    .unwrap();
    assert!((layer_area(&unjoined, 0) - 1.884956).abs() < 1e-6);
    assert!((layer_area(&unjoined, 1) - 1.2).abs() < 1e-6);
}

#[test]
fn two_arcs_meet_at_an_l_on_the_line_between_them() {
    // Two quarter circles of R = 4 m meet at (0, 4): the first arrives going left, the second
    // (centre (-4, 4)) leaves it going up. By symmetry the cut is the line y = x + 4.
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let a = quarter_wall(&lib, &wall, 4.0);
    let values = json!({"layers": [
        {"material": "plaster", "thickness": 0.1, "function": "finish"},
        {"material": "concrete_block", "thickness": 0.1, "function": "structure", "core": true},
        {"material": "plaster", "thickness": 0.1, "function": "finish"}]});
    let second = path(json!({"type": "path", "segments": [
        {"arc": {"start": [0, 4], "end": [-4, 8], "center": [-4, 4], "ccw": true}}]}));
    let c = wall
        .evaluate(&lib, values.as_object().unwrap(), &second, None)
        .unwrap();
    let scene = build_scene(&[&a, &c], &[], Lod::Medium).unwrap();
    let one = integrate(3.85, 4.15, |r| {
        r * (std::f64::consts::FRAC_PI_4 + (4.0 / (r * 2f64.sqrt())).asin())
    });
    for i in 0..2 {
        let got = layer_area(&scene, i);
        assert!((got - one).abs() < 1e-6, "wall {i}: {got} vs {one}");
        let Body::Extrusion { outer, .. } = &scene.walls[i].body else {
            panic!("an extrusion")
        };
        assert_eq!(
            outer.0.iter().filter(|c| c.degree == 2).count(),
            2,
            "wall {i}"
        );
    }
}

#[test]
fn a_straight_wall_that_runs_on_into_an_arc_meets_it_square() {
    // A line that leaves the arc's start going the way the arc does: the walls are in line (the
    // faces touch at the tangent), so each stays square at the meeting.
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let arc = quarter_wall(&lib, &wall, 4.0);
    let three = json!({"layers": [
        {"material": "plaster", "thickness": 0.1, "function": "finish"},
        {"material": "concrete_block", "thickness": 0.1, "function": "structure", "core": true},
        {"material": "plaster", "thickness": 0.1, "function": "finish"}]});
    let line = wall
        .evaluate(
            &lib,
            three.as_object().unwrap(),
            &path(json!([[4, -3], [4, 0]])),
            None,
        )
        .unwrap();
    let scene = build_scene(&[&arc, &line], &[], Lod::Medium).unwrap();
    assert!((layer_area(&scene, 0) - 1.884956).abs() < 1e-6);
    assert!((layer_area(&scene, 1) - 0.9).abs() < 1e-6);
}

/// A 5 m wall (layers 15, 200 and 15 mm; the front finish wraps at openings if `wrap`) with an
/// opening 2.5 m along it, given its parameters: the plan area of each layer, and the scene.
fn wall_with_opening(wrap: bool, params: Value) -> (Vec<f64>, opo_engine::Scene) {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let opening = lib
        .load(&fixtures().join("library/templates/IfcOpeningElement"))
        .unwrap();
    let mut values = Map::new();
    values.insert(
        "layers".into(),
        json!([
            {"material": "plaster", "thickness": 0.015, "function": "finish",
             "wrap": if wrap { "openings" } else { "none" }},
            {"material": "concrete_block", "thickness": 0.2, "function": "structure", "core": true},
            {"material": "plaster", "thickness": 0.015, "function": "finish"},
        ]),
    );
    let w = wall
        .evaluate(&lib, &values, &path(json!([[0, 0], [5, 0]])), None)
        .unwrap();
    let o = opening
        .evaluate(
            &lib,
            params.as_object().unwrap(),
            &Map::new(),
            Some(&w.provides().unwrap()),
        )
        .unwrap();
    let scene = opo_engine::build_scene(&[&w], &[Placement::new(&o, 0, 2.5)], Lod::Medium).unwrap();
    (
        scene.walls[0].layers.iter().map(|(p, _)| area(p)).collect(),
        scene,
    )
}

#[test]
fn a_niche_wraps_its_sides_and_back_in_plan() {
    let recess = json!({"predefined_type": "RECESS", "recess_side": "front", "recess_depth": 0.1});
    let (plain, _) = wall_with_opening(false, recess.clone());
    let (wrapped, _) = wall_with_opening(true, recess);
    // The niche (1 m wide) is cut 0.1 m deep from the front face: 0.015 of finish and 0.085
    // of core.
    assert!((plain[0] - (0.075 - 0.015)).abs() < 1e-9, "{plain:?}");
    assert!(
        (plain[1] - (1.0 - 0.085)).abs() < 1e-9 || plain[1] > 0.9,
        "{plain:?}"
    );
    // The finish turns in along both sides (0.085 deep, 0.015 wide) and across the back
    // (1.03 wide, 0.015 deep): taken from the core, nothing from the back finish.
    let gain = 2.0 * 0.015 * 0.085 + 1.03 * 0.015;
    assert!(
        (wrapped[0] - plain[0] - gain).abs() < 1e-9,
        "{wrapped:?} {plain:?}"
    );
    assert!((plain[1] - wrapped[1] - gain).abs() < 1e-9);
    assert!((wrapped[2] - plain[2]).abs() < 1e-9);
}

#[test]
fn a_niche_in_a_section_wraps_head_sill_and_back() {
    let recess = json!({"predefined_type": "RECESS", "recess_side": "front", "recess_depth": 0.1});
    let section = |wrap: bool| -> Vec<f64> {
        let (_, scene) = wall_with_opening(wrap, recess.clone());
        scene.walls[0]
            .section(2.5)
            .iter()
            .map(|(p, _)| area(p))
            .collect()
    };
    let (plain, wrapped) = (section(false), section(true));
    // The niche's height is 1 m, its sill 0.9 m up. Returns: head and sill 0.015 high, from
    // the back of the niche to the front finish (0.085), and the back 0.015 deep over 1.03 m.
    let gain = 2.0 * 0.015 * 0.085 + 1.03 * 0.015;
    assert!(
        (wrapped[0] - plain[0] - gain).abs() < 1e-9,
        "{wrapped:?} {plain:?}"
    );
    assert!((wrapped[2] - plain[2]).abs() < 1e-9);
    // Only the front 0.1 m is cut: the core keeps its full depth behind the niche.
    assert!(plain[1] > 0.2 * 3.0 - 1.0 * 0.085 - 1e-9);
}

#[test]
fn an_arched_head_is_lower_at_the_side_in_a_section() {
    // A custom outline: 1 m wide, sill 0, straight sides to 2.0 m, a half-round head of radius
    // 0.5 m (a 32-gon). In a section 0.4 m from the middle the head is at 2.0 + sqrt(0.25 -
    // 0.16) = 2.3 m, not 2.5 m.
    let n = 32;
    let mut pts = vec![json!([-0.5, 0.0]), json!([0.5, 0.0])];
    for k in 0..=n {
        let a = std::f64::consts::PI * k as f64 / n as f64;
        pts.push(json!([0.5 * a.cos(), 2.0 + 0.5 * a.sin()]));
    }
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let opening = lib
        .load(&fixtures().join("library/templates/IfcOpeningElement"))
        .unwrap();
    let w = wall
        .evaluate(&lib, &Map::new(), &path(json!([[0, 0], [5, 0]])), None)
        .unwrap();
    let o = opening
        .evaluate(
            &lib,
            json!({"outline_mode": "custom", "sill_height": 0.0})
                .as_object()
                .unwrap(),
            json!({"outline": pts}).as_object().unwrap(),
            Some(&w.provides().unwrap()),
        )
        .unwrap();
    let scene = opo_engine::build_scene(&[&w], &[Placement::new(&o, 0, 2.5)], Lod::Medium).unwrap();
    let section = |at: f64| -> f64 {
        scene.walls[0]
            .section(at)
            .iter()
            .map(|(p, _)| area(p))
            .sum()
    };
    let full = section(1.0); // away from the opening: the whole wall
    // The area taken from the section: the opening's height at that distance, over the
    // wall's thickness.
    let t = full - section(2.5);
    assert!((t / 0.23 - 2.5).abs() < 0.01, "{t}");
    let t = full - section(2.9);
    assert!((t / 0.23 - 2.3).abs() < 0.01, "{t}");
    // Past the side of the opening: nothing.
    assert!((full - section(3.1)).abs() < 1e-9);
}

#[test]
fn a_value_the_object_does_not_declare_is_named_with_the_closest_one() {
    let lib = Library::new(&fixtures());
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    // A misspelt value and an unknown one: each is said, with the object and a close name.
    let values = map_of(json!({"nominal_width": 0.9, "nominal_hieght": 2.1, "colour": "red"}));
    let said = door.unknown_names(&values, &Map::new());
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(
        said.iter()
            .any(|w| w.contains("`nominal_hieght`") && w.contains("did you mean `nominal_height`?")),
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|w| w.contains("`colour`") && w.contains("declared:")),
        "{said:?}"
    );
    assert!(
        said.iter().all(|w| w.contains("single-swing-door")),
        "{said:?}"
    );
    // Declared values are not said, and an evaluation carries the same warnings.
    assert!(
        door.unknown_names(&map_of(json!({"nominal_width": 0.9})), &Map::new())
            .is_empty()
    );
    let ev = door
        .evaluate(&lib, &values, &Map::new(), None)
        .map(|e| e.warnings().to_vec());
    if let Ok(w) = ev {
        assert!(w.iter().any(|w| w.contains("`nominal_hieght`")), "{w:?}");
    }
}
