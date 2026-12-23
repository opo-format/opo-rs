//! Objects placed in a slab or a covering cut it by their void (proposal 0048): the conformance
//! cases of `hosted/area-voids.json`, and what follows from them.

use std::path::PathBuf;

use opo_engine::{AreaPlacement, Evaluated, Library, Object, Scene, SceneInput, build_scene_with};
use opo_model::Lod;
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn near(got: f64, want: f64) {
    assert!(
        (got - want).abs() <= 1e-6 * want.abs().max(1e-3),
        "{got} vs {want}"
    );
}

fn load(lib: &Library, path: &str) -> Object {
    lib.load(&fixtures().join(path)).unwrap()
}

/// A ceiling slab 6 × 4 m: a finish of 0.06 m on top of a core of 0.2 m, its top at 3 m, so
/// its underside is at 2.74 m.
fn ceiling<'a>(lib: &Library, o: &'a Object) -> Evaluated<'a> {
    o.evaluate(
        lib,
        &map(json!({
            "layers": [
                {"material": "plaster", "thickness": 0.06, "function": "finish"},
                {"material": "concrete", "thickness": 0.2, "function": "structure", "core": true},
            ],
            "elevation_offset": 3.0,
        })),
        &map(json!({"boundary": [[0, 0], [6, 0], [6, 4], [0, 4]]})),
        None,
    )
    .unwrap()
}

/// The terminal, in the host if it has one.
fn terminal<'a>(
    lib: &Library,
    o: &'a Object,
    values: Value,
    host: Option<&Evaluated<'_>>,
) -> Evaluated<'a> {
    let provided = host.map(|h| h.provides().unwrap());
    o.evaluate(lib, &map(values), &Map::new(), provided.as_ref())
        .unwrap()
}

fn scene(host: &Evaluated, placed: &[AreaPlacement]) -> Scene {
    build_scene_with(
        &SceneInput::new(Lod::Medium)
            .with_others(&[host])
            .with_area_objects(placed),
    )
    .unwrap()
}

const GROSS: f64 = 6.0 * 4.0 * 0.26;

fn layer_volumes(s: &Scene) -> Vec<f64> {
    s.elements[0].layers.iter().map(|l| l.volume).collect()
}

#[test]
fn a_slab_provides_its_underside_to_the_object_that_names_it() {
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    let host = slab.provides().unwrap();
    near(host["bottom"].as_f64().unwrap(), 2.74);
    near(host["thickness"].as_f64().unwrap(), 0.26);
    // In the host the plate sits on the underside; free, on the storey height (3 m).
    let hosted = terminal(&lib, &to, json!({}), Some(&slab));
    let free = terminal(&lib, &to, json!({}), None);
    let z = |e: &Evaluated| {
        let m = e.model(Lod::Medium).unwrap();
        let (lo, hi) = opo_recipe::chord::bounds(&m[0].body).unwrap();
        (lo[2], hi[2])
    };
    let (lo, hi) = z(&hosted);
    near(hi, 2.74);
    near(lo, 2.73);
    let (lo, hi) = z(&free);
    near(hi, 3.0);
    near(lo, 2.99);
}

#[test]
fn a_neck_that_passes_through_cuts_the_whole_thickness() {
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    let t = terminal(&lib, &to, json!({"through": true}), Some(&slab));
    let s = scene(&slab, &[AreaPlacement::new(&t, 0, [3.0, 2.0])]);
    // 0.4 × 0.4 m through 0.26 m.
    near(s.elements[0].body.volume(), GROSS - 0.16 * 0.26);
    let v = layer_volumes(&s);
    near(v[0], 24.0 * 0.06 - 0.16 * 0.06);
    near(v[1], 24.0 * 0.2 - 0.16 * 0.2);
    // The hole is in the plan areas of both layers.
    for l in &s.elements[0].layers {
        near(l.footprint.area(), 24.0 - 0.16);
    }
    assert!(s.objects[0].void.is_some());
    assert_eq!(s.objects[0].parts.len(), 1);
}

#[test]
fn a_housing_that_stops_inside_makes_a_pocket() {
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    let t = terminal(&lib, &to, json!({"recess": 0.1}), Some(&slab));
    let s = scene(&slab, &[AreaPlacement::new(&t, 0, [3.0, 2.0])]);
    // 0.1 m up from the underside (2.74 to 2.84): only the core is touched, and not through.
    near(s.elements[0].body.volume(), GROSS - 0.16 * 0.1);
    let v = layer_volumes(&s);
    near(v[0], 24.0 * 0.06);
    near(v[1], 24.0 * 0.2 - 0.16 * 0.1);
    // A pocket leaves the layer under it: the plan areas are whole.
    for l in &s.elements[0].layers {
        near(l.footprint.area(), 24.0);
    }
}

#[test]
fn a_pocket_deep_enough_reaches_the_next_layer() {
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    // 0.23 m up: through the core (0.2) and 0.03 m into the finish.
    let t = terminal(&lib, &to, json!({"recess": 0.23}), Some(&slab));
    let s = scene(&slab, &[AreaPlacement::new(&t, 0, [3.0, 2.0])]);
    let v = layer_volumes(&s);
    near(v[0], 24.0 * 0.06 - 0.16 * 0.03);
    near(v[1], 24.0 * 0.2 - 0.16 * 0.2);
    near(s.elements[0].body.volume(), GROSS - 0.16 * 0.23);
    // The core is cut through (its hole is in its plan area), the finish is not.
    near(s.elements[0].layers[1].footprint.area(), 24.0 - 0.16);
    near(s.elements[0].layers[0].footprint.area(), 24.0);
}

#[test]
fn a_round_void_cuts_a_round_hole() {
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    let t = terminal(
        &lib,
        &to,
        json!({"shape": "round", "through": true, "size": 0.4}),
        Some(&slab),
    );
    let s = scene(&slab, &[AreaPlacement::new(&t, 0, [3.0, 2.0])]);
    // The true circle, not its box: pi r^2 = 0.125664 m2 (0.16 for the box). The plan area is
    // that of the circle drawn as a polygon, as for walls.
    let hole = std::f64::consts::PI * 0.2 * 0.2;
    let got = s.elements[0].body.volume();
    assert!(
        (got - (GROSS - hole * 0.26)).abs() < 1e-5,
        "{got} vs {}",
        GROSS - hole * 0.26
    );
    assert!(
        (s.elements[0].layers[1].footprint.area() - (24.0 - hole)).abs() < 3e-3,
        "{}",
        s.elements[0].layers[1].footprint.area()
    );
}

#[test]
fn a_void_at_the_edge_cuts_only_what_lies_in_the_host() {
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    let t = terminal(&lib, &to, json!({"through": true}), Some(&slab));
    // Half of the 0.4 m square lies outside the slab.
    let s = scene(&slab, &[AreaPlacement::new(&t, 0, [0.0, 2.0])]);
    near(s.elements[0].body.volume(), GROSS - 0.08 * 0.26);
}

#[test]
fn an_object_off_the_host_cuts_nothing() {
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    let t = terminal(&lib, &to, json!({"through": true}), Some(&slab));
    let s = scene(&slab, &[AreaPlacement::new(&t, 0, [20.0, 2.0])]);
    near(s.elements[0].body.volume(), GROSS);
    near(s.elements[0].layers[1].footprint.area(), 24.0);
}

#[test]
fn an_object_that_does_not_name_the_ceiling_cuts_nothing() {
    // Hosting is explicit: the same object, right under the slab, with no placement in it
    // changes nothing in the slab, and keeps its own place (the storey height).
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    let free = terminal(&lib, &to, json!({"through": true}), None);
    let s = scene(&slab, &[]);
    near(s.elements[0].body.volume(), GROSS);
    assert!(s.objects.is_empty());
    let with = build_scene_with(&SceneInput::new(Lod::Medium).with_others(&[&slab])).unwrap();
    assert_eq!(with.elements, s.elements);
    drop(free);
}

#[test]
fn two_objects_and_a_turn() {
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    let a = terminal(&lib, &to, json!({"through": true}), Some(&slab));
    let b = terminal(&lib, &to, json!({"recess": 0.1, "size": 0.3}), Some(&slab));
    let s = scene(
        &slab,
        &[
            AreaPlacement::new(&a, 0, [1.5, 1.0]).with_angle(45.0),
            AreaPlacement::new(&b, 0, [4.5, 3.0]),
        ],
    );
    near(
        s.elements[0].body.volume(),
        GROSS - 0.16 * 0.26 - 0.09 * 0.1,
    );
    assert_eq!(s.objects.len(), 2);
    // The first is turned a quarter of a right angle: its box reaches 0.4 * sqrt 2 / 2 either
    // side of its place.
    let (lo, hi) = opo_recipe::chord::bounds(s.objects[0].void.as_ref().unwrap()).unwrap();
    let half = 0.2 * 2.0_f64.sqrt();
    near(hi[0], 1.5 + half);
    near(lo[1], 1.0 - half);
}

#[test]
fn an_object_names_a_host_that_exists() {
    let lib = Library::new(&fixtures());
    let (so, to) = (
        load(&lib, "library/templates/IfcSlab"),
        load(&lib, "examples/hosted/ceiling-terminal"),
    );
    let slab = ceiling(&lib, &so);
    let t = terminal(&lib, &to, json!({}), Some(&slab));
    let e = build_scene_with(
        &SceneInput::new(Lod::Medium)
            .with_others(&[&slab])
            .with_area_objects(&[AreaPlacement::new(&t, 3, [0.0, 0.0])]),
    )
    .unwrap_err();
    assert!(e.to_string().contains("element 3"), "{e}");
}

#[test]
fn the_conformance_cases_of_hosted_voids() {
    let file = fixtures().join("../hosted/area-voids.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let dir = file.parent().unwrap();
    let lib = Library::new(&fixtures());
    let so = lib.load(&dir.join(doc["slab"].as_str().unwrap())).unwrap();
    let to = lib
        .load(&dir.join(doc["object"].as_str().unwrap()))
        .unwrap();
    let slab = so
        .evaluate(
            &lib,
            &map(doc["slab_values"].clone()),
            &map(json!({"boundary": doc["boundary"]})),
            None,
        )
        .unwrap();
    // What the slab gives its objects.
    let provided = slab.provides().unwrap();
    for (k, v) in doc["provides"].as_object().unwrap() {
        near(provided[k].as_f64().unwrap(), v.as_f64().unwrap());
    }
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let objects = case["objects"].as_array().unwrap();
        let evaluated: Vec<_> = objects
            .iter()
            .map(|o| {
                let host = o["host"].as_bool().unwrap_or(true);
                terminal(
                    &lib,
                    &to,
                    o["values"].clone(),
                    if host { Some(&slab) } else { None },
                )
            })
            .collect();
        let placed: Vec<_> = objects
            .iter()
            .zip(&evaluated)
            .filter(|(o, _)| o["host"].as_bool().unwrap_or(true))
            .map(|(o, e)| {
                let at = o["at"].as_array().unwrap();
                AreaPlacement::new(e, 0, [at[0].as_f64().unwrap(), at[1].as_f64().unwrap()])
                    .with_angle(o["angle"].as_f64().unwrap_or(0.0))
            })
            .collect();
        let s = scene(&slab, &placed);
        let want = &case["expected"];
        let tol = want["tolerance"]
            .as_f64()
            .unwrap_or(doc["tolerance"].as_f64().unwrap());
        let area_tol = want["area_tolerance"].as_f64().unwrap_or(tol);
        let close = |got: f64, want: f64, tol: f64, what: &str| {
            assert!(
                (got - want).abs() <= tol * want.abs().max(1.0),
                "{id}: {what} {got} vs {want}"
            );
        };
        close(
            s.elements[0].body.volume(),
            want["volume"].as_f64().unwrap(),
            tol,
            "volume",
        );
        for (i, v) in want["layer_volume"].as_array().unwrap().iter().enumerate() {
            close(
                s.elements[0].layers[i].volume,
                v.as_f64().unwrap(),
                tol,
                &format!("layer {i} volume"),
            );
        }
        for (i, v) in want["layer_area"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            close(
                s.elements[0].layers[i].footprint.area(),
                v.as_f64().unwrap(),
                area_tol,
                &format!("layer {i} area"),
            );
        }
        for (o, e) in objects.iter().zip(&evaluated) {
            if let Some(top) = o["plate_top"].as_f64() {
                let plate = e.model(Lod::Medium).unwrap();
                let (_, hi) = opo_recipe::chord::bounds(&plate[0].body).unwrap();
                close(hi[2], top, 1e-9, "plate top");
            }
        }
        assert_eq!(s.objects.len(), placed.len(), "{id}");
    }
}
