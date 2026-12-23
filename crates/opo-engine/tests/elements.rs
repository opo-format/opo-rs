//! Slabs and columns in a scene, cut against walls (proposal 0011): the volumes of the
//! conformance cases, from real objects.

use std::path::{Path, PathBuf};

use opo_engine::{Evaluated, Library, Object, Scene, SceneInput, build_scene_with};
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

fn rect(x: [f64; 2], y: [f64; 2]) -> Value {
    json!([[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]])
}

fn template(lib: &Library, name: &str) -> Object {
    lib.load(&fixtures().join("library/templates").join(name))
        .unwrap()
}

/// The slab template as a column: the same layers and boundary, another class.
fn column_object(lib: &Library) -> Object {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.path().is_dir() {
                copy(&e.path(), &to.join(e.file_name()));
            } else if e.file_name() == "object.ifcx" {
                let text = std::fs::read_to_string(e.path())
                    .unwrap()
                    .replace("IfcSlab", "IfcColumn");
                std::fs::write(to.join("object.ifcx"), text).unwrap();
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }
    let to = std::env::temp_dir().join(format!("opo-rs-column-{}", std::process::id()));
    copy(&fixtures().join("library/templates/IfcSlab"), &to);
    lib.load(&to).unwrap()
}

/// A wall of plaster 0.02, brick 0.2 (core) and plaster 0.02, 4 m long along x, from z = -0.26
/// to 3, centred on y = 0.
fn wall<'a>(lib: &Library, o: &'a Object) -> Evaluated<'a> {
    o.evaluate(
        lib,
        &map(json!({
            "layers": [
                {"material": "plaster", "thickness": 0.02, "function": "finish"},
                {"material": "brick", "thickness": 0.2, "function": "structure", "core": true},
                {"material": "plaster", "thickness": 0.02, "function": "finish"},
            ],
            "base_offset": -0.26,
        })),
        &map(json!({"path": [[0, 0], [4, 0]]})),
        None,
    )
    .unwrap()
}

/// A slab with its top at z = `top`, layers top to bottom as `(thickness, core)`.
fn slab<'a>(
    lib: &Library,
    o: &'a Object,
    boundary: Value,
    top: f64,
    layers: &[(f64, bool)],
) -> Evaluated<'a> {
    let layers: Vec<Value> = layers
        .iter()
        .map(|(t, core)| {
            if *core {
                json!({"material": "concrete", "thickness": t, "function": "structure", "core": true})
            } else {
                json!({"material": "screed", "thickness": t, "function": "finish"})
            }
        })
        .collect();
    o.evaluate(
        lib,
        &map(json!({"layers": layers, "elevation_offset": top})),
        &map(json!({"boundary": boundary})),
        None,
    )
    .unwrap()
}

fn wall_volumes(s: &Scene) -> Vec<f64> {
    s.walls[0].cut.iter().map(|p| p.volume).collect()
}

fn element_volumes(s: &Scene, i: usize) -> Vec<f64> {
    s.elements[i].layers.iter().map(|p| p.volume).collect()
}

fn scene(w: &Evaluated, others: &[&Evaluated], whole: &[(usize, usize)]) -> Scene {
    build_scene_with(
        &SceneInput::new(Lod::Medium)
            .with_walls(&[w])
            .with_others(others)
            .with_whole(whole),
    )
    .unwrap()
}

#[test]
fn a_slab_cuts_a_wall_and_the_wall_cuts_the_slab() {
    let lib = Library::new(&fixtures());
    let (wo, so) = (template(&lib, "IfcWall"), template(&lib, "IfcSlab"));
    let w = wall(&lib, &wo);
    let layers = [(0.06, false), (0.2, true)];
    // Test 1: wall 3.1296 -> 3.0976, screed 0.7488 -> 0.7008, concrete 2.496 -> 2.336.
    let s = slab(&lib, &so, rect([0.0, 4.0], [-0.12, 3.0]), 0.0, &layers);
    let r = scene(&w, &[&s], &[]);
    near(wall_volumes(&r).iter().sum(), 3.0976);
    near(r.walls[0].body.volume(), 3.0976);
    near(wall_volumes(&r)[1], 4.0 * 0.2 * 3.26);
    let v = element_volumes(&r, 0);
    near(v[0], 0.7008);
    near(v[1], 2.336);
    near(r.elements[0].body.volume(), 0.7008 + 2.336);
    // Test 2: the slab starts at the outer face of the brick.
    let s = slab(&lib, &so, rect([0.0, 4.0], [-0.10, 3.0]), 0.0, &layers);
    let r = scene(&w, &[&s], &[]);
    near(wall_volumes(&r).iter().sum(), 3.1136);
    near(r.walls[0].body.volume(), 3.1136);
    let v = element_volumes(&r, 0);
    near(v[0], 0.696);
    near(v[1], 2.32);
    // The application keeps the pair whole: nothing is cut.
    let r = scene(&w, &[&s], &[(0, 1)]);
    near(wall_volumes(&r).iter().sum(), 3.1296);
    near(r.walls[0].body.volume(), 3.1296);
    near(element_volumes(&r, 0).iter().sum(), 0.744 + 2.48);
}

#[test]
fn a_column_cuts_a_wall_and_is_not_cut() {
    // Test 3: 0.3 x 0.3 m in the middle of the wall over its full height.
    let lib = Library::new(&fixtures());
    let (wo, so) = (template(&lib, "IfcWall"), column_object(&lib));
    let w = wall(&lib, &wo);
    let c = slab(
        &lib,
        &so,
        rect([1.85, 2.15], [-0.15, 0.15]),
        3.0,
        &[(2.0, false), (1.26, false)],
    );
    let r = scene(&w, &[&c], &[]);
    near(r.walls[0].body.volume(), 3.1296 - 0.234720);
    near(element_volumes(&r, 0).iter().sum(), 0.09 * 3.26);
}

#[test]
fn two_slabs_cut_by_core_before_finish_and_then_by_order() {
    // Test 4: two slabs of 4 x 3 m with tops at z = 0 overlap in a strip of 1 x 3 m.
    let lib = Library::new(&fixtures());
    let (wo, so) = (template(&lib, "IfcWall"), template(&lib, "IfcSlab"));
    let w = wall(&lib, &wo);
    let first = slab(
        &lib,
        &so,
        rect([0.0, 4.0], [1.0, 4.0]),
        0.0,
        &[(0.06, false), (0.2, true)],
    );
    let second = slab(&lib, &so, rect([3.0, 7.0], [1.0, 4.0]), 0.0, &[(0.2, true)]);
    let r = scene(&w, &[&first, &second], &[]);
    let (a, b) = (element_volumes(&r, 0), element_volumes(&r, 1));
    near(a[0], 0.54);
    near(a[1], 2.4);
    near(b[0], 1.98);
    // Passed the other way round: the screed still loses to a core, but between the two
    // cores the one listed first now wins, so the first slab's concrete loses 0.14 x 3 m³.
    let r = scene(&w, &[&second, &first], &[]);
    let (b, a) = (element_volumes(&r, 0), element_volumes(&r, 1));
    near(a[0], 0.54);
    near(b[0], 2.4);
    near(a[1], 2.4 - 0.14 * 3.0);
}

#[test]
fn the_openings_of_a_wall_are_taken_out_of_its_cut_layers() {
    use opo_engine::Placement;
    let lib = Library::new(&fixtures());
    let (wo, so, oo) = (
        template(&lib, "IfcWall"),
        template(&lib, "IfcSlab"),
        template(&lib, "IfcOpeningElement"),
    );
    let w = wall(&lib, &wo);
    let none = Map::new();
    let o = oo
        .evaluate(&lib, &none, &none, Some(&w.provides().unwrap()))
        .unwrap();
    let s = slab(
        &lib,
        &so,
        rect([0.0, 4.0], [-0.12, 3.0]),
        0.0,
        &[(0.06, false), (0.2, true)],
    );
    let r = build_scene_with(
        &SceneInput::new(Lod::Medium)
            .with_walls(&[&w])
            .with_objects(&[Placement::new(&o, 0, 2.0)])
            .with_others(&[&s]),
    )
    .unwrap();
    // The cut wall (3.0976 m³) less the opening, 1 m wide, 1 m high and through the wall's
    // 0.24 m. (The wall's solid reads 0.02 m³ less: its void box is 0.26 m deep, and a
    // difference counts the whole box.)
    let layers: f64 = wall_volumes(&r).iter().sum();
    near(layers, 3.0976 - 0.24);
}

/// The slab template with its layer solids replaced by a sloped bar: 0.24 m across (y from
/// -0.12 to 0.12), 4 m along x, 0.2 m thick and rising 10 m per metre of y.
fn sloped_slab_object(lib: &Library) -> Object {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.path().is_dir() {
                copy(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }
    let to = std::env::temp_dir().join(format!("opo-rs-sloped-{}", std::process::id()));
    copy(&fixtures().join("library/templates/IfcSlab"), &to);
    let file = to.join("object.ifcx");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let steps = v["data"][0]["attributes"]["opo::recipe"]
        .as_array_mut()
        .unwrap();
    let step = steps
        .iter_mut()
        .find(|s| s["id"] == "layer_solids")
        .unwrap();
    step["plane"] = json!("yz");
    step["args"]["do"] =
        json!("extrude(region([[-0.12, -0.3], [0.12, 2.1], [0.12, 2.3], [-0.12, -0.1]]), 0, 4)");
    std::fs::write(&file, serde_json::to_string(&v).unwrap()).unwrap();
    lib.load(&to).unwrap()
}

#[test]
fn a_sloped_slab_cuts_the_finishes_of_a_wall() {
    let lib = Library::new(&fixtures());
    let (wo, so) = (template(&lib, "IfcWall"), sloped_slab_object(&lib));
    let w = wall(&lib, &wo);
    let s = so
        .evaluate(
            &lib,
            &map(json!({"layers": [
                {"material": "concrete", "thickness": 0.2, "function": "structure", "core": true}
            ]})),
            &map(json!({"boundary": rect([0.0, 4.0], [-0.12, 0.12])})),
            None,
        )
        .unwrap();
    let r = scene(&w, &[&s], &[]);
    // The brick runs through; each plaster loses what the slab takes (0.016 and 0.01568 m³, the layer on the high side first).
    let v = wall_volumes(&r);
    near(v[0], 0.2608 - 0.016);
    near(v[1], 2.608);
    near(v[2], 0.2608 - 0.01568);
    // The slab loses the part inside the brick.
    near(element_volumes(&r, 0)[0], 0.032);
    // Its solid is the bar less the brick that beats it.
    assert!(matches!(
        r.elements[0].layers[0].body,
        opo_recipe::exact::Body::Difference { .. }
    ));
}

fn area_of(x: [f64; 2], y: [f64; 2]) -> opo_engine::Profile {
    let (a, b) = (x, y);
    opo_engine::Profile::Area {
        outer: opo_engine::Loop::polygon(&[
            [a[0], b[0], 0.0],
            [a[1], b[0], 0.0],
            [a[1], b[1], 0.0],
            [a[0], b[1], 0.0],
        ]),
        holes: vec![],
    }
}

#[test]
fn touching_regions_of_one_material_merge_and_others_keep_their_line() {
    let concrete = Some("concrete".to_string());
    let brick = Some("brick".to_string());
    // A slab section, a beam of the same material under it (touching), and a brick wall
    // beside the slab.
    let regions = vec![
        (area_of([0.0, 4.0], [0.0, 0.2]), concrete.clone()),
        (area_of([1.0, 1.4], [-0.4, 0.0]), concrete.clone()),
        (area_of([4.0, 4.2], [-0.4, 0.2]), brick.clone()),
    ];
    let merged = opo_engine::merge_by_material(&regions);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].1, concrete);
    // One piece (no line between slab and beam): its outline has the notch of the beam.
    let c = merged[0].0.to_polygons().unwrap();
    assert_eq!(c.0.len(), 1);
    near(merged[0].0.area(), 0.8 + 0.16);
    assert_eq!(merged[1].1, brick);
    near(merged[1].0.area(), 0.12);
}

#[test]
fn layers_of_one_element_are_never_merged_but_the_same_layer_in_pieces_is() {
    use opo_engine::{Profile, merge_by_layer};
    let sq = |x: f64| {
        Profile::polygons(&opo_recipe::MultiPolygon(vec![opo_recipe::Polygon::new(
            opo_recipe::LineString::from(vec![
                (x, 0.0),
                (x + 1.0, 0.0),
                (x + 1.0, 1.0),
                (x, 1.0),
                (x, 0.0),
            ]),
            vec![],
        )]))
    };
    let m = Some("plasterboard".to_string());
    // Element 0: two layers, the second in two pieces. Element 1: one layer of the same material.
    let regions = [
        (sq(0.0), m.clone(), 0, 0),
        (sq(1.0), m.clone(), 0, 1),
        (sq(2.0), m.clone(), 0, 1),
        (sq(3.0), m.clone(), 1, 0),
    ];
    let merged = merge_by_layer(&regions);
    // Two groups: the first layer (with the other element's), and the second layer.
    assert_eq!(merged.len(), 2);
}

#[test]
fn a_finish_meets_the_other_walls_layer_where_they_touch_whatever_its_number() {
    use opo_engine::{Profile, merge_by_layer};
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
        Profile::polygons(&opo_recipe::MultiPolygon(vec![opo_recipe::Polygon::new(
            opo_recipe::LineString::from(vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]),
            vec![],
        )]))
    };
    let m = Some("plaster".to_string());
    // Wall 0: layer 0 and layer 1 side by side. Wall 1 touches layer 1 with its layer 4 (the
    // finish on the other side of a crossing), and its layer 5 touches wall 1's own layer 4.
    let regions = [
        (rect(0.0, 0.0, 1.0, 2.0), m.clone(), 0, 0),
        (rect(1.0, 0.0, 2.0, 2.0), m.clone(), 0, 1),
        (rect(2.0, 0.0, 3.0, 1.0), m.clone(), 1, 4),
        (rect(2.0, 1.0, 3.0, 2.0), m.clone(), 1, 5),
    ];
    let merged = merge_by_layer(&regions);
    // Wall 0's two layers stay apart; wall 1's finish joins wall 0's layer it touches; wall 1's
    // second layer is not put in one area with its first.
    assert_eq!(merged.len(), 3);
}
