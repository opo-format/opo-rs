//! Objects placed in a face of a pitched roof (proposal 0061). Needs the built library: set
//! `OPO_LIBRARY_BUILD` to its `build` folder; without it the tests do nothing.

use std::path::PathBuf;

use opo_engine::{AreaPlacement, Library, RoofFace, SceneInput, build_scene_with, roof_frame};
use opo_model::Lod;
use serde_json::{Map, Value, json};

fn build() -> Option<PathBuf> {
    std::env::var_os("OPO_LIBRARY_BUILD").map(PathBuf::from)
}

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn near(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "{got} vs {want}");
}

/// A 10 × 6 m gable roof at `slope` degrees, ridge along x (edges: 1 south, 2 east, 3 north,
/// 4 west).
fn gable(slope: f64) -> Map<String, Value> {
    map(json!({"form": "gable", "slope_mode": "angle", "slope": slope}))
}

fn boundary() -> Map<String, Value> {
    map(json!({"boundary": [[0, 0], [10, 0], [10, 6], [0, 6]]}))
}

#[test]
fn the_frame_of_a_face_follows_the_slope() {
    let Some(build) = build() else { return };
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    for slope in [30.0, 45.0] {
        let r = roof
            .evaluate(&lib, &gable(slope), &boundary(), None)
            .unwrap();
        let f = roof_frame(&r, RoofFace::Edge(1), 1.8, 2.4, false).unwrap();
        near(f.slope_angle, slope, 1e-6);
        // 2.4 m along the south eaves from the corner; 1.8 m up the slope.
        near(f.origin[0], 2.4, 1e-9);
        let c = slope.to_radians().cos();
        near(f.origin[1], 1.8 * c, 1e-9);
        near(f.x[0], 1.0, 1e-9);
        near(f.z[2], c, 1e-9);
        // How far the face goes from there: down to the eaves, up to the ridge (3 m of plan).
        let pv = f.provides();
        near(pv["run_down"].as_f64().unwrap(), 1.8, 1e-9);
        near(pv["run_up"].as_f64().unwrap(), 3.0 / c - 1.8, 1e-9);
        // The same face by a point over it.
        let g = roof_frame(&r, RoofFace::At([5.0, 1.0]), 1.8, 2.4, false).unwrap();
        near(g.origin[2], f.origin[2], 1e-9);
        // The north face runs the other way: x is still right-handed with z out of the face.
        let n = roof_frame(&r, RoofFace::Edge(3), 1.0, 1.0, false).unwrap();
        near(n.y[1], -c, 1e-9);
        assert!(n.y[2] > 0.0);
        // A number that does not carry the slope over the point is refused.
        assert!(roof_frame(&r, RoofFace::Both(3, [5.0, 1.0]), 1.0, 1.0, false).is_err());
    }
}

#[test]
fn a_square_hole_through_the_roof_takes_its_section_times_the_thickness() {
    let Some(build) = build() else { return };
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    let term = lib
        .load(&spec().join("examples/hosted/ceiling-terminal"))
        .unwrap();
    for slope in [30.0, 45.0] {
        let r = roof
            .evaluate(&lib, &gable(slope), &boundary(), None)
            .unwrap();
        let gross = r.value("roof_volume").unwrap().as_f64().unwrap();
        let t = r.value("total_thickness").unwrap().as_f64().unwrap();
        let f = roof_frame(&r, RoofFace::Edge(1), 1.8, 2.4, false).unwrap();
        let obj = term
            .evaluate(
                &lib,
                &map(json!({"through": true})),
                &Map::new(),
                Some(&f.provides()),
            )
            .unwrap();
        let s = build_scene_with(
            &SceneInput::new(Lod::Medium)
                .with_others(&[&r])
                .with_area_objects(&[AreaPlacement::in_roof(&obj, 0, f.clone())]),
        )
        .unwrap();
        assert!(
            s.objects[0].warnings.is_empty(),
            "{:?}",
            s.objects[0].warnings
        );
        // 0.4 × 0.4 m square to the slope through the thickness t (square to the slope).
        near(s.elements[0].body.volume(), gross - 0.16 * t, 1e-6);
    }
}

fn scene_of(r: &opo_engine::Evaluated<'_>, placed: &[AreaPlacement<'_, '_>]) -> opo_engine::Scene {
    build_scene_with(
        &SceneInput::new(Lod::Medium)
            .with_others(&[r])
            .with_area_objects(placed),
    )
    .unwrap()
}

#[test]
fn a_vertical_hole_takes_its_plan_times_the_upright_thickness() {
    let Some(build) = build() else { return };
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    let term = lib
        .load(&spec().join("examples/hosted/ceiling-terminal"))
        .unwrap();
    for slope in [30.0, 45.0] {
        let r = roof
            .evaluate(&lib, &gable(slope), &boundary(), None)
            .unwrap();
        let gross = r.value("roof_volume").unwrap().as_f64().unwrap();
        let t = r.value("total_thickness").unwrap().as_f64().unwrap();
        let upright = t / slope.to_radians().cos();
        // Standing on the roof, by the face and the distances.
        let f = roof_frame(&r, RoofFace::Edge(1), 1.8, 2.4, true).unwrap();
        // A pipe long enough to go through the roof over the whole of its plan: from 1 m below
        // the top surface to 1 m above it.
        let mut long = f.provides();
        long.insert("bottom".into(), json!(f.origin[2] - 1.0));
        long.insert("thickness".into(), json!(2.0 - 0.02));
        let on = term
            .evaluate(
                &lib,
                &map(json!({"through": true})),
                &Map::new(),
                Some(&long),
            )
            .unwrap();
        let s = scene_of(&r, &[AreaPlacement::in_roof(&on, 0, f.clone())]);
        assert!(
            s.objects[0].warnings.is_empty(),
            "{:?}",
            s.objects[0].warnings
        );
        near(s.elements[0].body.volume(), gross - 0.16 * upright, 1e-6);
        // Standing where it is: from below the roof up through it, at a plan point that does
        // not change with the slope. The roof does not move it.
        let provided = map(json!({"bottom": -1.0, "thickness": 8.0}));
        let chimney = term
            .evaluate(
                &lib,
                &map(json!({"through": true})),
                &Map::new(),
                Some(&provided),
            )
            .unwrap();
        let s = scene_of(&r, &[AreaPlacement::new(&chimney, 0, [3.0, 1.5])]);
        near(s.elements[0].body.volume(), gross - 0.16 * upright, 1e-6);
        let (lo, _) = opo_recipe::chord::bounds(&s.objects[0].parts[0].body).unwrap();
        near(lo[0], 3.0 - 0.2, 1e-9);
        near(lo[1], 1.5 - 0.2, 1e-9);
    }
}

#[test]
fn a_window_across_the_ridge_is_refused_with_its_name_and_the_edge() {
    let Some(build) = build() else { return };
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    let term = lib
        .load(&spec().join("examples/hosted/ceiling-terminal"))
        .unwrap();
    let r = roof
        .evaluate(&lib, &gable(30.0), &boundary(), None)
        .unwrap();
    let gross = r.value("roof_volume").unwrap().as_f64().unwrap();
    // The south face is 3 / cos 30° = 3.46 m up the slope; the window's top is at 3.5 m.
    let f = roof_frame(&r, RoofFace::Edge(1), 3.3, 5.0, false).unwrap();
    let obj = term
        .evaluate(
            &lib,
            &map(json!({"through": true})),
            &Map::new(),
            Some(&f.provides()),
        )
        .unwrap();
    let s = scene_of(
        &r,
        &[AreaPlacement::in_roof(&obj, 0, f).with_label("roof window 'Velux 1'")],
    );
    let w = &s.objects[0].warnings;
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].contains("roof window 'Velux 1'") && w[0].contains("face 1") && w[0].contains("ridge"),
        "{}",
        w[0]
    );
    // The roof is not cut.
    near(s.elements[0].body.volume(), gross, 1e-9);
}

#[test]
fn an_object_drawn_for_a_wall_is_turned_into_the_face_not_mirrored() {
    let Some(build) = build() else { return };
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    let r = roof
        .evaluate(&lib, &gable(30.0), &boundary(), None)
        .unwrap();
    for e in [1, 3] {
        let f = roof_frame(&r, RoofFace::Edge(e), 1.0, 2.0, false)
            .unwrap()
            .with_wall_axes();
        let m = f.matrix(0.0);
        // The columns are the object's x, y, z in the world: a rotation (determinant +1),
        // y out of the face, z up the slope.
        let col = |j: usize| [m[0][j], m[1][j], m[2][j]];
        let (x, y, z) = (col(0), col(1), col(2));
        let cross = [
            x[1] * y[2] - x[2] * y[1],
            x[2] * y[0] - x[0] * y[2],
            x[0] * y[1] - x[1] * y[0],
        ];
        for k in 0..3 {
            near(cross[k], z[k], 1e-9);
            near(y[k], f.z[k], 1e-9);
            near(z[k], f.y[k], 1e-9);
        }
        assert!(z[2] > 0.0 && y[2] > 0.0);
    }
}

#[test]
fn a_chimney_void_that_stops_below_the_roof_warns() {
    let Some(build) = build() else { return };
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    let chim = lib
        .load(&build.join("library/objects/chimney-fireplace"))
        .unwrap();
    let r = roof
        .evaluate(&lib, &gable(30.0), &boundary(), None)
        .unwrap();
    let host = r.provides().unwrap();
    for (rise, warns) in [(1.0, true), (2.1, false)] {
        let c = chim
            .evaluate(
                &lib,
                &map(json!({"rise": rise, "height_above_roof": 0.9, "fireplace": "none"})),
                &Map::new(),
                Some(&host),
            )
            .unwrap();
        let s = scene_of(&r, &[AreaPlacement::new(&c, 0, [7.5, 2.7])]);
        assert_eq!(
            !s.objects[0].warnings.is_empty(),
            warns,
            "{rise}: {:?}",
            s.objects[0].warnings
        );
        // The same standing on the roof by face and distances (a vertical frame).
        let f = roof_frame(&r, RoofFace::Edge(1), 1.0, 7.5, true).unwrap();
        let g = chim
            .evaluate(
                &lib,
                &map(json!({"rise": if warns { 0.3 } else { 3.0 }, "height_above_roof": 0.9, "fireplace": "none"})),
                &Map::new(),
                Some(&f.provides()),
            )
            .unwrap();
        let s = scene_of(&r, &[AreaPlacement::in_roof(&g, 0, f)]);
        let short = s.objects[0]
            .warnings
            .iter()
            .any(|w| w.contains("stops below the top of the roof"));
        assert_eq!(short, warns, "framed {rise}: {:?}", s.objects[0].warnings);
    }
}

#[test]
fn an_object_whose_check_fails_in_a_roof_face_is_left_out_with_its_message() {
    let Some(build) = build() else { return };
    let folder = build.join("library/objects/vent-pipe");
    if !folder.exists() {
        return;
    }
    let lib = Library::new(&build);
    let roof = lib
        .load(&build.join("library/objects/roof-pitched"))
        .unwrap();
    let pipe = lib.load(&folder).unwrap();
    let r = roof
        .evaluate(&lib, &gable(30.0), &boundary(), None)
        .unwrap();
    let gross = r.value("roof_volume").unwrap().as_f64().unwrap();
    let f = roof_frame(&r, RoofFace::Edge(1), 1.8, 2.4, true).unwrap();
    // A collar narrower than the pipe: the object's own rule `collar_fits` fails (error).
    let bad = pipe
        .evaluate(
            &lib,
            &map(json!({"collar_width": 0.1})),
            &Map::new(),
            Some(&f.provides()),
        )
        .unwrap();
    let s = scene_of(&r, &[AreaPlacement::in_roof(&bad, 0, f.clone())]);
    assert!(s.objects[0].parts.is_empty());
    assert!(s.objects[0].warnings[0].contains("collar"));
    // The roof is left whole.
    near(s.elements[0].body.volume(), gross, 1e-9);
    // With a good collar the pipe is placed and the roof is cut.
    let good = pipe
        .evaluate(&lib, &Map::new(), &Map::new(), Some(&f.provides()))
        .unwrap();
    let s = scene_of(&r, &[AreaPlacement::in_roof(&good, 0, f)]);
    assert!(s.objects[0].warnings.is_empty());
    assert!(!s.objects[0].parts.is_empty());
    assert!(s.elements[0].body.volume() < gross);
}
