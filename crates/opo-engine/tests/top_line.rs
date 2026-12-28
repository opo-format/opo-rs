//! The wall top line (proposal 0019): the conformance cases of `joins/top-line.json`, and the
//! plan, section and join behaviour that follows from it.

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement, build_scene};
use opo_model::Lod;
use serde_json::{Map, Value, json};

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn object(m: &Value) -> Map<String, Value> {
    m.as_object().cloned().unwrap_or_default()
}

#[test]
fn top_line_follows_the_conformance_cases() {
    let file = spec().join("conformance/joins/top-line.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let tol = doc["tolerance"].as_f64().unwrap();
    let dir = file.parent().unwrap();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let wall = lib.load(&dir.join(doc["wall"].as_str().unwrap())).unwrap();
    let opening = lib
        .load(&dir.join(doc["opening"].as_str().unwrap()))
        .unwrap();
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let ctx = Context::default();
        let walls: Vec<_> = case["walls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| {
                let mut inputs = object(&json!({"path": w["path"], "top_line": w["top_line"]}));
                if let Some(b) = w.get("bottom_line") {
                    inputs.insert("bottom_line".into(), b.clone());
                }
                wall.evaluate_in(&lib, &object(&w["values"]), &inputs, None, &ctx)
                    .unwrap_or_else(|e| panic!("{id}: {e}"))
            })
            .collect();
        let hosted: Vec<_> = case["openings"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|o| {
                let w = o["wall"].as_u64().unwrap() as usize;
                let values = object(&json!({
                    "width": o["width"], "height": o["height"], "sill_height": o["sill"]
                }));
                let ev = opening
                    .evaluate_in(
                        &lib,
                        &values,
                        &Map::new(),
                        Some(&walls[w].provides().unwrap()),
                        &ctx,
                    )
                    .unwrap_or_else(|e| panic!("{id}: {e}"));
                (
                    ev,
                    w,
                    o["at"].as_f64().unwrap(),
                    o["sill"].as_f64().unwrap(),
                )
            })
            .collect();
        let placements: Vec<_> = hosted
            .iter()
            .map(|(ev, w, at, _)| Placement::new(ev, *w, *at))
            .collect();
        let refs: Vec<_> = walls.iter().collect();
        let scene =
            build_scene(&refs, &placements, Lod::Medium).unwrap_or_else(|e| panic!("{id}: {e}"));
        let want = case["expected"]["volume"].as_array().unwrap();
        for (i, (w, got)) in want.iter().zip(&scene.walls).enumerate() {
            let v = got
                .body
                .exact_volume()
                .unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!((v - w.as_f64().unwrap()).abs() < tol, "{id} wall {i}: {v}");
        }
        for (i, (notes, got)) in case["expected"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .zip(&scene.walls)
            .enumerate()
        {
            let notes = notes.as_array().unwrap();
            assert_eq!(
                notes.is_empty(),
                got.notes.is_empty(),
                "{id} wall {i}: {:?}",
                got.notes
            );
            for n in notes {
                assert!(
                    got.notes.iter().any(|g| g.contains(n.as_str().unwrap())),
                    "{id} wall {i}: {:?}",
                    got.notes
                );
            }
        }
    }
}

fn gable_wall<'a>(
    lib: &Library,
    wall: &'a opo_engine::Object,
    ctx: &Context,
) -> opo_engine::Evaluated<'a> {
    let inputs = object(&json!({
        "path": [[0, 0], [6, 0]],
        "top_line": [[0, 3], [3, 4.5], [6, 3]]
    }));
    wall.evaluate_in(lib, &Map::new(), &inputs, None, ctx)
        .unwrap()
}

fn load() -> (Library, opo_engine::Object) {
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let wall = lib
        .load(&spec().join("conformance/fixtures/examples/walls/top-line-wall"))
        .unwrap();
    (lib, wall)
}

#[test]
fn a_plan_cut_shows_the_wall_only_where_the_line_is_above_it() {
    let (lib, wall) = load();
    // Cut at 3.75 m: the gable is above it from 1.5 m to 4.5 m along the wall.
    let ctx = Context::new().with_cut_height(3.75);
    let w = gable_wall(&lib, &wall, &ctx);
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((total - 3.0 * 0.23).abs() < 1e-9, "{total}");
    // Cut above the highest point: nothing of the wall is cut.
    let ctx = Context::new().with_cut_height(4.6);
    let w = gable_wall(&lib, &wall, &ctx);
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!(total.abs() < 1e-9, "{total}");
    // Cut below the lowest point: the whole plan.
    let w = gable_wall(&lib, &wall, &Context::default());
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((total - 6.0 * 0.23).abs() < 1e-9, "{total}");
}

#[test]
fn a_section_is_as_high_as_the_line_where_it_is_cut() {
    let (lib, wall) = load();
    let w = gable_wall(&lib, &wall, &Context::default());
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let height = |at: f64| -> f64 {
        // Area of the section across the wall over its thickness: the height.
        scene.walls[0]
            .section(at)
            .iter()
            .map(|(p, _)| p.area())
            .sum::<f64>()
            / 0.23
    };
    assert!((height(0.0) - 3.0).abs() < 1e-9);
    assert!((height(1.5) - 3.75).abs() < 1e-9);
    assert!((height(3.0) - 4.5).abs() < 1e-9);
    assert!((height(4.5) - 3.75).abs() < 1e-9);
}

#[test]
fn each_sloping_edge_of_the_gable_is_as_long_as_the_line() {
    let (lib, wall) = load();
    let w = gable_wall(&lib, &wall, &Context::default());
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let section = scene.walls[0].section.as_ref().unwrap();
    assert_eq!(section.top_line.len(), 3);
    let edge = |a: [f64; 2], b: [f64; 2]| ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    for k in 0..2 {
        let l = edge(section.top_line[k], section.top_line[k + 1]);
        assert!((l - 3.354102).abs() < 1e-6, "{l}");
        // The top face of that slope has the area of the edge times the thickness.
        assert!((l * 0.23 - 0.771443).abs() < 1e-5);
    }
}

#[test]
fn a_wall_without_a_top_line_is_as_before() {
    let (lib, wall) = load();
    let inputs = object(&json!({"path": [[0, 0], [6, 0]]}));
    let w = wall
        .evaluate_in(&lib, &Map::new(), &inputs, None, &Context::default())
        .unwrap();
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    assert!(scene.walls[0].notes.is_empty());
    assert!(scene.walls[0].section.as_ref().unwrap().top_line.is_empty());
    assert!((scene.walls[0].body.volume() - 4.14).abs() < 1e-9);
}

// Bottom lines and top faces (proposal 0024).

fn one_layer() -> Value {
    json!([{"material": "concrete_block", "thickness": 0.2, "function": "structure", "core": true}])
}

fn ramp_wall<'a>(
    lib: &Library,
    wall: &'a opo_engine::Object,
    ctx: &Context,
) -> opo_engine::Evaluated<'a> {
    let inputs = object(&json!({
        "path": [[0, 0], [6, 0]],
        "bottom_line": [[0, 0], [6, 2]]
    }));
    wall.evaluate_in(
        lib,
        &object(&json!({"layers": one_layer()})),
        &inputs,
        None,
        ctx,
    )
    .unwrap()
}

#[test]
fn a_plan_cut_shows_the_wall_only_where_the_bottom_line_is_below_it() {
    let (lib, wall) = load();
    // Cut at 1.2 m: the underside of the ramp reaches 1.2 m at 3.6 m along the wall.
    let ctx = Context::new().with_cut_height(1.2);
    let w = ramp_wall(&lib, &wall, &ctx);
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((total - 3.6 * 0.2).abs() < 1e-9, "{total}");
    // Cut above the whole underside (2 m): the whole plan, up to the top at 3 m.
    let ctx = Context::new().with_cut_height(2.5);
    let w = ramp_wall(&lib, &wall, &ctx);
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((total - 6.0 * 0.2).abs() < 1e-9, "{total}");
}

#[test]
fn a_section_starts_at_the_bottom_line_where_it_is_cut() {
    let (lib, wall) = load();
    let w = ramp_wall(&lib, &wall, &Context::default());
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let height = |at: f64| -> f64 {
        scene.walls[0]
            .section(at)
            .iter()
            .map(|(p, _)| p.area())
            .sum::<f64>()
            / 0.2
    };
    assert!((height(0.0) - 3.0).abs() < 1e-9);
    assert!((height(3.0) - 2.0).abs() < 1e-9);
    assert!((height(6.0) - 1.0).abs() < 1e-9);
    assert_eq!(
        scene.walls[0].section.as_ref().unwrap().bottom_line.len(),
        2
    );
}

fn face_wall<'a>(
    lib: &Library,
    wall: &'a opo_engine::Object,
    values: Value,
    ctx: &Context,
) -> opo_engine::Evaluated<'a> {
    let mut v = object(&json!({
        "layers": one_layer(), "top_mode": "unconnected", "unconnected_height": 8,
        "top_face_on": true, "top_face_height": 3
    }));
    v.extend(object(&values));
    wall.evaluate_in(
        lib,
        &v,
        &object(&json!({"path": [[0, 0], [5, 0]]})),
        None,
        ctx,
    )
    .unwrap()
}

#[test]
fn a_plan_cut_shows_the_wall_only_where_the_face_is_above_it() {
    let (lib, wall) = load();
    // The face rises to the left (30 degrees), 3 m on the path: a cut at 3 m shows the left
    // half of the wall only.
    let ctx = Context::new().with_cut_height(3.0);
    let w = face_wall(&lib, &wall, json!({"top_face_slope_across": 30}), &ctx);
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((total - 5.0 * 0.1).abs() < 1e-9, "{total}");
}

#[test]
fn a_section_is_as_high_as_the_face_on_the_path() {
    let (lib, wall) = load();
    let w = face_wall(
        &lib,
        &wall,
        json!({"top_face_slope_along": 45}),
        &Context::default(),
    );
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let height = |at: f64| -> f64 {
        scene.walls[0]
            .section(at)
            .iter()
            .map(|(p, _)| p.area())
            .sum::<f64>()
            / 0.2
    };
    assert!((height(0.0) - 3.0).abs() < 1e-9);
    assert!((height(2.0) - 5.0).abs() < 1e-9);
    // A wall under a face still has every layer and a body.
    assert!((scene.walls[0].body.exact_volume().unwrap() - 0.2 * 5.0 * 5.5).abs() < 1e-9);
}

#[test]
fn a_section_under_a_face_is_sloped_across_the_wall() {
    let (lib, wall) = load();
    let w = face_wall(
        &lib,
        &wall,
        json!({"top_face_slope_across": 30}),
        &Context::default(),
    );
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    // The wall is 0.2 m thick, centred on its path; the face is 3 m high on the path and rises
    // towards the left (positive offsets).
    let t = 30f64.to_radians().tan();
    let section = scene.walls[0].section(2.0);
    let total: f64 = section.iter().map(|(p, _)| p.area()).sum();
    assert!((total - 0.2 * 3.0).abs() < 1e-9, "{total}");
    let mut pts: Vec<[f64; 3]> = Vec::new();
    for (p, _) in &section {
        if let opo_engine::Profile::Area { outer, .. } = p {
            pts.extend(outer.0.iter().flat_map(|c| c.points.iter().copied()));
        }
    }
    let (xs, ys): (Vec<f64>, Vec<f64>) = pts.iter().map(|q| (q[0], q[1])).unzip();
    let high = xs
        .iter()
        .zip(&ys)
        .filter(|(_, y)| (**y - 0.1).abs() < 1e-9)
        .map(|(x, _)| *x)
        .fold(f64::MIN, f64::max);
    let low = xs
        .iter()
        .zip(&ys)
        .filter(|(_, y)| (**y + 0.1).abs() < 1e-9)
        .map(|(x, _)| *x)
        .fold(f64::MIN, f64::max);
    assert!((high - (3.0 + 0.1 * t)).abs() < 1e-9, "{high}");
    assert!((low - (3.0 - 0.1 * t)).abs() < 1e-9, "{low}");
}

#[test]
fn a_bottom_line_with_a_top_line_gives_a_body_of_the_true_shape() {
    let (lib, wall) = load();
    let inputs = object(&json!({
        "path": [[0, 0], [6, 0]],
        "top_line": [[0, 3], [3, 4.5], [6, 3]],
        "bottom_line": [[0, 0], [6, 1]]
    }));
    let w = wall
        .evaluate_in(&lib, &Map::new(), &inputs, None, &Context::default())
        .unwrap();
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    assert!(scene.walls[0].notes.is_empty());
    assert!((scene.walls[0].body.exact_volume().unwrap() - 4.485).abs() < 1e-9);
    let section = scene.walls[0].section.as_ref().unwrap();
    assert_eq!(section.top_line.len(), 3);
    assert_eq!(section.bottom_line.len(), 2);
    assert!(section.face.is_none());
}

// The top line on a bent path (proposal 0024).

fn bent_wall<'a>(
    lib: &Library,
    wall: &'a opo_engine::Object,
    ctx: &Context,
) -> opo_engine::Evaluated<'a> {
    let inputs = object(&json!({
        "path": [[0, 0], [4, 0], [4, 3]],
        "top_line": [[0, 2], [3.5, 3], [4.5, 3], [7, 4]]
    }));
    wall.evaluate_in(
        lib,
        &object(&json!({"layers": one_layer()})),
        &inputs,
        None,
        ctx,
    )
    .unwrap()
}

#[test]
fn a_bent_wall_is_one_solid_under_its_line() {
    let (lib, wall) = load();
    let w = bent_wall(&lib, &wall, &Context::default());
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    assert!(
        scene.walls[0].notes.is_empty(),
        "{:?}",
        scene.walls[0].notes
    );
    let v = scene.walls[0].body.exact_volume().unwrap();
    assert!((v - 4.1).abs() < 1e-9, "{v}");
    let section = scene.walls[0].section.as_ref().unwrap();
    assert_eq!(section.top_line.len(), 4);
}

#[test]
fn a_plan_cut_of_a_bent_wall_shows_it_only_where_the_line_is_above_the_cut() {
    let (lib, wall) = load();
    // Cut at 2.5 m: the line is below it for the first 1.75 m of the first leg.
    let ctx = Context::new().with_cut_height(2.5);
    let w = bent_wall(&lib, &wall, &ctx);
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((total - (1.4 - 0.2 * 1.75)).abs() < 1e-9, "{total}");
    // Cut at 3.5 m: it is above it from 5.75 m to 7.0 m along the path (the second leg ends at 7).
    let ctx = Context::new().with_cut_height(3.5);
    let w = bent_wall(&lib, &wall, &ctx);
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((total - 0.2 * 1.25).abs() < 1e-9, "{total}");
}

#[test]
fn a_section_of_a_bent_wall_is_as_high_as_the_line_where_it_is_cut() {
    let (lib, wall) = load();
    let w = bent_wall(&lib, &wall, &Context::default());
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    let height = |at: f64| -> f64 {
        scene.walls[0]
            .section(at)
            .iter()
            .map(|(p, _)| p.area())
            .sum::<f64>()
            / 0.2
    };
    assert!((height(1.75) - 2.5).abs() < 1e-9);
    assert!((height(4.0) - 3.0).abs() < 1e-9);
    assert!((height(5.75) - 3.5).abs() < 1e-9);
}

#[test]
fn an_opening_in_the_second_leg_is_cut_off_at_the_line() {
    let (lib, wall) = load();
    let opening = lib
        .load(&spec().join("conformance/fixtures/library/templates/IfcOpeningElement"))
        .unwrap();
    let ctx = Context::default();
    let w = bent_wall(&lib, &wall, &ctx);
    let values = object(&json!({"width": 1.0, "height": 3.5, "sill_height": 0.0}));
    let ev = opening
        .evaluate_in(
            &lib,
            &values,
            &Map::new(),
            Some(&w.provides().unwrap()),
            &ctx,
        )
        .unwrap();
    let placements = [Placement::new(&ev, 0, 5.5)];
    let scene = build_scene(&[&w], &placements, Lod::Medium).unwrap();
    assert!(
        scene.walls[0].notes.iter().any(|n| n.contains("top line")),
        "{:?}",
        scene.walls[0].notes
    );
    // The opening takes the wall under the line, up to 3.5 m: 0.2 x (6.7 / 2 x 0.75 + 0.25 x 3.5).
    let v = scene.walls[0].body.exact_volume().unwrap();
    assert!(
        (v - (4.1 - 0.2 * (3.35 * 0.75 + 0.875))).abs() < 1e-9,
        "{v}"
    );
}

#[test]
fn a_line_that_climbs_through_a_bend_leaves_the_flat_top_and_says_so() {
    let (lib, wall) = load();
    let inputs = object(&json!({"path": [[0, 0], [4, 0], [4, 3]], "top_line": [[0, 2], [7, 4]]}));
    let w = wall
        .evaluate_in(
            &lib,
            &object(&json!({"layers": one_layer()})),
            &inputs,
            None,
            &Context::default(),
        )
        .unwrap();
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    assert!(
        scene.walls[0].notes.iter().any(|n| n.contains("level")),
        "{:?}",
        scene.walls[0].notes
    );
    let v = scene.walls[0].body.exact_volume().unwrap();
    assert!((v - 4.2).abs() < 1e-9, "{v}");
}

#[test]
fn a_step_inside_a_bend_is_not_level_but_one_at_its_edge_is() {
    let (lib, wall) = load();
    let run = |line: Value| {
        let inputs = object(&json!({"path": [[0, 0], [4, 0], [4, 3]], "top_line": line}));
        let w = wall
            .evaluate_in(
                &lib,
                &object(&json!({"layers": one_layer()})),
                &inputs,
                None,
                &Context::default(),
            )
            .unwrap();
        build_scene(&[&w], &[], Lod::Medium).unwrap().walls[0]
            .notes
            .clone()
    };
    // The zone is from 3.9 m to 4.1 m.
    assert!(!run(json!([[0, 3], [4, 3], [4, 4], [7, 4]])).is_empty());
    assert!(run(json!([[0, 3], [4.1, 3], [4.1, 4], [7, 4]])).is_empty());
    assert!(run(json!([[0, 3], [3.9, 3], [3.9, 4], [7, 4]])).is_empty());
}

// The bottom line and the top face on a bent path (proposal 0024).

fn bent_values<'a>(
    lib: &Library,
    wall: &'a opo_engine::Object,
    values: Value,
    inputs: Value,
    ctx: &Context,
) -> opo_engine::Evaluated<'a> {
    let mut v =
        object(&json!({"layers": one_layer(), "top_mode": "unconnected", "unconnected_height": 8}));
    v.extend(object(&values));
    let mut i = object(&json!({"path": [[0, 0], [4, 0], [4, 3]]}));
    i.extend(object(&inputs));
    wall.evaluate_in(lib, &v, &i, None, ctx).unwrap()
}

fn area_over_thickness(scene: &opo_engine::Scene, at: f64) -> f64 {
    scene.walls[0]
        .section(at)
        .iter()
        .map(|(p, _)| p.area())
        .sum::<f64>()
        / 0.2
}

#[test]
fn a_bent_wall_stands_on_its_bottom_line() {
    let (lib, wall) = load();
    let ctx = Context::new().with_cut_height(1.5);
    let w = bent_values(
        &lib,
        &wall,
        json!({"unconnected_height": 3}),
        json!({"bottom_line": [[0, 0], [3.5, 1], [4.5, 1], [7, 2]]}),
        &ctx,
    );
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    assert!(
        scene.walls[0].notes.is_empty(),
        "{:?}",
        scene.walls[0].notes
    );
    // 0.2 x (21 - 6.5) m3 (proposal 0024, part 2).
    let v = scene.walls[0].body.exact_volume().unwrap();
    assert!((v - 2.9).abs() < 1e-9, "{v}");
    // A plan cut at 1.5 m: the bottom line is above it from 5.75 m along the path.
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((total - 0.2 * 5.75).abs() < 1e-9, "{total}");
    // A section across the second leg starts at the line.
    assert!((area_over_thickness(&scene, 5.75) - 1.5).abs() < 1e-9);
    assert!((area_over_thickness(&scene, 4.0) - 2.0).abs() < 1e-9);
}

#[test]
fn a_bottom_line_that_climbs_through_a_bend_leaves_the_flat_bottom_and_says_so() {
    let (lib, wall) = load();
    let w = bent_values(
        &lib,
        &wall,
        json!({"unconnected_height": 3}),
        json!({"bottom_line": [[0, 0], [7, 2]]}),
        &Context::default(),
    );
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    assert!(
        scene.walls[0].notes.iter().any(|n| n.contains("level")),
        "{:?}",
        scene.walls[0].notes
    );
    let v = scene.walls[0].body.exact_volume().unwrap();
    assert!((v - 4.2).abs() < 1e-9, "{v}");
}

#[test]
fn a_bent_wall_under_a_face_is_cut_by_one_plane() {
    let (lib, wall) = load();
    // z = 3 + y in the frame of the first leg: 1.4 x 3 + 0.899 m3.
    let w = bent_values(
        &lib,
        &wall,
        json!({"top_face_on": true, "top_face_height": 3, "top_face_slope_across": 45}),
        json!({}),
        &Context::new().with_cut_height(4.0),
    );
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    assert!(
        scene.walls[0].notes.is_empty(),
        "{:?}",
        scene.walls[0].notes
    );
    let v = scene.walls[0].body.exact_volume().unwrap();
    assert!((v - 5.099).abs() < 1e-9, "{v}");
    // A plan cut at 4 m: the face is above it only where y > 1 (a strip of the second leg).
    let total: f64 = scene.walls[0].layers.iter().map(|(p, _)| p.area()).sum();
    assert!((total - 0.2 * 2.0).abs() < 1e-9, "{total}");
    // A section across the second leg (at (4, 1.5)) is 3 + 1.5 high, level across the wall.
    assert!((area_over_thickness(&scene, 5.5) - 4.5).abs() < 1e-9);
}

#[test]
fn a_section_across_a_later_leg_sees_the_plane_turned() {
    let (lib, wall) = load();
    let w = bent_values(
        &lib,
        &wall,
        json!({"top_face_on": true, "top_face_height": 3, "top_face_slope_along": 45, "unconnected_height": 9}),
        json!({}),
        &Context::default(),
    );
    let scene = build_scene(&[&w], &[], Lod::Medium).unwrap();
    // z = 3 + x: across the second leg (x = 4 +- 0.1) the section is 7 m high on average,
    // sloped across the wall.
    assert!((area_over_thickness(&scene, 5.5) - 7.0).abs() < 1e-9);
    let mut ys: Vec<(f64, f64)> = Vec::new();
    for (p, _) in &scene.walls[0].section(5.5) {
        if let opo_engine::Profile::Area { outer, .. } = p {
            ys.extend(
                outer
                    .0
                    .iter()
                    .flat_map(|c| c.points.iter().map(|q| (q[0], q[1]))),
            );
        }
    }
    let top_at = |y: f64| {
        ys.iter()
            .filter(|(_, v)| (v - y).abs() < 1e-9)
            .map(|(x, _)| *x)
            .fold(f64::MIN, f64::max)
    };
    // Left of the second leg (direction +y) is -x: lower x, lower plane.
    assert!((top_at(0.1) - 6.9).abs() < 1e-9, "{}", top_at(0.1));
    assert!((top_at(-0.1) - 7.1).abs() < 1e-9, "{}", top_at(-0.1));
}

#[test]
fn an_opening_in_the_second_leg_is_cut_off_at_the_face() {
    let (lib, wall) = load();
    let opening = lib
        .load(&spec().join("conformance/fixtures/library/templates/IfcOpeningElement"))
        .unwrap();
    let notes = |height: f64| {
        let ctx = Context::default();
        let w = bent_values(
            &lib,
            &wall,
            json!({"top_face_on": true, "top_face_height": 3, "top_face_slope_across": 45}),
            json!({}),
            &ctx,
        );
        let ev = opening
            .evaluate_in(
                &lib,
                &object(&json!({"width": 1.0, "height": height, "sill_height": 0.0})),
                &Map::new(),
                Some(&w.provides().unwrap()),
                &ctx,
            )
            .unwrap();
        let placements = [Placement::new(&ev, 0, 5.5)];
        let scene = build_scene(&[&w], &placements, Lod::Medium).unwrap();
        scene.walls[0].notes.clone()
    };
    // The face is 4 m high where the opening starts (y = 1) and 5 m where it ends.
    assert!(notes(3.5).is_empty());
    assert!(notes(4.5).iter().any(|n| n.contains("top face")));
}

#[test]
fn an_opening_in_a_wall_along_an_arc_is_cut_off_at_the_face() {
    let (lib, _) = load();
    let wall = lib
        .load(&spec().join("conformance/fixtures/examples/walls/ifc-wall-default"))
        .unwrap();
    let opening = lib
        .load(&spec().join("conformance/fixtures/library/templates/IfcOpeningElement"))
        .unwrap();
    let notes = |height: f64| {
        let ctx = Context::default();
        let mut v = object(&json!({"layers": [
            {"material": "plaster", "thickness": 0.1, "function": "finish"},
            {"material": "concrete_block", "thickness": 0.1, "function": "structure", "core": true},
            {"material": "plaster", "thickness": 0.1, "function": "finish"}],
            "top_mode": "unconnected", "unconnected_height": 8}));
        v.extend(object(
            &json!({"top_face_on": true, "top_face_height": 3, "top_face_slope_across": 0}),
        ));
        let i = object(&json!({"path": {"type": "path", "segments": [
            {"arc": {"start": [4, 0], "end": [0, 4], "center": [0, 0], "ccw": true}}]}}));
        let w = wall.evaluate_in(&lib, &v, &i, None, &ctx).unwrap();
        let ev = opening
            .evaluate_in(
                &lib,
                &object(&json!({"width": 1.0, "height": height, "sill_height": 0.0})),
                &Map::new(),
                Some(&w.provides().unwrap()),
                &ctx,
            )
            .unwrap();
        let placements = [Placement::new(&ev, 0, 3.0)];
        let scene = build_scene(&[&w], &placements, Lod::Medium).unwrap();
        scene.walls[0].notes.clone()
    };
    // The face is level at 3 m, as on a straight wall: the same note.
    assert!(
        !notes(2.9).iter().any(|n| n.contains("top face")),
        "{:?}",
        notes(2.9)
    );
    let n = notes(4.5);
    assert!(n.iter().any(|n| n.contains("top face")), "{n:?}");
}
