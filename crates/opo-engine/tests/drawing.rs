//! Plans and sections cut through a scene (proposal 0011): what the plane cuts of each layer
//! after the cuts between walls and slabs, from real objects.

use std::path::PathBuf;

use opo_engine::cuts::{DrawingCut, merge_by_material};
use opo_engine::{DrawnRegion, Evaluated, Library, Object, Placement, scene_drawing};
use opo_model::Lod;
use opo_recipe::Area;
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

fn template(lib: &Library, name: &str) -> Object {
    lib.load(&fixtures().join("library/templates").join(name))
        .unwrap()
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

/// A slab 4 m along x from y = -0.12 to 3, its top at z = 0: screed 0.06 over concrete 0.2
/// (core).
fn slab<'a>(lib: &Library, o: &'a Object) -> Evaluated<'a> {
    o.evaluate(
        lib,
        &map(json!({
            "layers": [
                {"material": "screed", "thickness": 0.06, "function": "finish"},
                {"material": "concrete", "thickness": 0.2, "function": "structure", "core": true},
            ],
            "elevation_offset": 0.0,
        })),
        &map(json!({"boundary": [[0, -0.12], [4, -0.12], [4, 3], [0, 3]]})),
        None,
    )
    .unwrap()
}

/// The area of each (element, layer) drawn.
fn areas(regions: &[DrawnRegion]) -> Vec<((usize, usize), f64)> {
    regions
        .iter()
        .map(|r| ((r.element, r.layer), r.region.unsigned_area()))
        .collect()
}

#[test]
fn a_section_through_a_wall_on_a_slab() {
    let lib = Library::new(&fixtures());
    let (wo, so) = (template(&lib, "IfcWall"), template(&lib, "IfcSlab"));
    let (w, s) = (wall(&lib, &wo), slab(&lib, &so));
    let r = scene_drawing(
        &[&w],
        &[],
        &[&s],
        Lod::Medium,
        &[],
        &[],
        DrawingCut::SectionX(2.0),
    )
    .unwrap();
    // The brick runs through the slab; the plaster stops on the concrete (a core beats a
    // finish) and stands on it from z = -0.06; the slab's layers lose the brick's width. The
    // plaster and the screed both stay whole where they meet; the wall is listed first, so the
    // drawing gives that overlap to the plaster (proposal 0023) and the screed starts at the
    // wall's face.
    let want = [
        ((0, 0), 0.02 * 3.06),
        ((0, 1), 0.2 * 3.26),
        ((0, 2), 0.02 * 3.06),
        ((1, 0), 2.88 * 0.06),
        ((1, 1), 2.92 * 0.2),
    ];
    let got = areas(&r);
    assert_eq!(got.len(), want.len(), "{got:?}");
    for ((k, a), (wk, wa)) in got.iter().zip(want) {
        assert_eq!(*k, wk);
        near(*a, wa);
    }
    assert_eq!(r[1].material.as_deref(), Some("brick"));
    // Merged by material: the two plaster strips stay apart, as does the concrete on either
    // side of the brick.
    let merged = merge_by_material(r.iter().map(|d| (d.material.clone(), d.region.clone())));
    let count = |m: &str| {
        merged
            .iter()
            .find(|(k, _)| k.as_deref() == Some(m))
            .map(|(_, s)| s.0.len())
    };
    assert_eq!(merged.len(), 4);
    assert_eq!(count("plaster"), Some(2));
    assert_eq!(count("brick"), Some(1));
    assert_eq!(count("concrete"), Some(2));
}

#[test]
fn a_plan_above_the_slab_shows_only_the_wall() {
    let lib = Library::new(&fixtures());
    let (wo, so) = (template(&lib, "IfcWall"), template(&lib, "IfcSlab"));
    let (w, s) = (wall(&lib, &wo), slab(&lib, &so));
    let r = scene_drawing(
        &[&w],
        &[],
        &[&s],
        Lod::Medium,
        &[],
        &[],
        DrawingCut::Plan(1.2),
    )
    .unwrap();
    let got = areas(&r);
    assert_eq!(got.len(), 3, "{got:?}");
    for ((k, a), wa) in got.iter().zip([0.08, 0.8, 0.08]) {
        assert_eq!(k.0, 0);
        near(*a, wa);
    }
}

#[test]
fn walls_alone_are_drawn_with_their_openings_taken_out() {
    let lib = Library::new(&fixtures());
    let (wo, oo) = (
        template(&lib, "IfcWall"),
        template(&lib, "IfcOpeningElement"),
    );
    let w = wall(&lib, &wo);
    let none = Map::new();
    let o = oo
        .evaluate(&lib, &none, &none, Some(&w.provides().unwrap()))
        .unwrap();
    let whole = scene_drawing(
        &[&w],
        &[],
        &[],
        Lod::Medium,
        &[],
        &[],
        DrawingCut::SectionX(2.0),
    )
    .unwrap();
    let total = |r: &[DrawnRegion]| r.iter().map(|d| d.region.unsigned_area()).sum::<f64>();
    near(total(&whole), 0.24 * 3.26);
    // The opening is 1 m wide and 1 m high, through the wall's 0.24 m.
    let cut = scene_drawing(
        &[&w],
        &[Placement::new(&o, 0, 1.8)],
        &[],
        Lod::Medium,
        &[],
        &[],
        DrawingCut::SectionX(2.0),
    )
    .unwrap();
    near(total(&cut), 0.24 * 3.26 - 0.24);
    // Beside the opening the section is whole again.
    let beside = scene_drawing(
        &[&w],
        &[Placement::new(&o, 0, 1.8)],
        &[],
        Lod::Medium,
        &[],
        &[],
        DrawingCut::SectionX(3.9),
    )
    .unwrap();
    near(total(&beside), 0.24 * 3.26);
}

/// The wall of [`wall`] with the front plaster wrapping at openings or not, on the slab of
/// [`slab`], with an empty opening placed 1.8 m along it; the areas of the wall's layers in a
/// section across it at x = 2.
fn wall_layers_through_opening(wrap: &str) -> Vec<f64> {
    let lib = Library::new(&fixtures());
    let (wo, so, oo) = (
        template(&lib, "IfcWall"),
        template(&lib, "IfcSlab"),
        template(&lib, "IfcOpeningElement"),
    );
    let w = wo
        .evaluate(
            &lib,
            &map(json!({
                "layers": [
                    {"material": "plaster", "thickness": 0.02, "function": "finish", "wrap": wrap},
                    {"material": "brick", "thickness": 0.2, "function": "structure", "core": true},
                    {"material": "plaster", "thickness": 0.02, "function": "finish"},
                ],
                "base_offset": -0.26,
            })),
            &map(json!({"path": [[0, 0], [4, 0]]})),
            None,
        )
        .unwrap();
    let s = slab(&lib, &so);
    let none = Map::new();
    let o = oo
        .evaluate(&lib, &none, &none, Some(&w.provides().unwrap()))
        .unwrap();
    let r = scene_drawing(
        &[&w],
        &[Placement::new(&o, 0, 1.8)],
        &[&s],
        Lod::Medium,
        &[],
        &[],
        DrawingCut::SectionX(2.0),
    )
    .unwrap();
    // The slab is drawn as before: its screed starts at the wall's face (proposal 0023).
    let slab_areas: Vec<f64> = r
        .iter()
        .filter(|d| d.element == 1)
        .map(|d| d.region.unsigned_area())
        .collect();
    assert_eq!(slab_areas.len(), 2);
    near(slab_areas[0], 2.88 * 0.06);
    near(slab_areas[1], 2.92 * 0.2);
    let mut layers = vec![0.0; 3];
    for d in r.iter().filter(|d| d.element == 0) {
        layers[d.layer] += d.region.unsigned_area();
    }
    layers
}

#[test]
fn a_section_through_an_opening_wraps_the_layers_that_wrap() {
    let square = wall_layers_through_opening("none");
    let wrapped = wall_layers_through_opening("openings");
    // Cut square: the wall less the opening (1 m high through the wall's 0.24 m) and less the
    // plaster that the slab's concrete took at its foot (two strips 0.02 m by 0.2 m).
    near(square.iter().sum(), 0.24 * 3.26 - 0.24 - 2.0 * 0.02 * 0.2);
    near(square[1], 0.2 * 3.26 - 0.2);
    // Wrapped: the same in all, but the front plaster turns under the head and over the sill,
    // each a return 0.02 m deep across the 0.22 m of the layers inside it.
    near(wrapped.iter().sum(), square.iter().sum());
    near(wrapped[0] - square[0], 2.0 * 0.02 * 0.22);
}

#[test]
fn a_plan_at_the_cut_height_wraps_round_the_sides_of_an_opening() {
    use opo_engine::build_scene;
    let lib = Library::new(&fixtures());
    let (wo, oo) = (
        template(&lib, "IfcWall"),
        template(&lib, "IfcOpeningElement"),
    );
    let layers_of = |wrap: &str, z: f64| -> (Vec<f64>, Vec<f64>) {
        let w = wo
            .evaluate(
                &lib,
                &map(json!({
                    "layers": [
                        {"material": "plaster", "thickness": 0.02, "function": "finish", "wrap": wrap},
                        {"material": "brick", "thickness": 0.2, "function": "structure", "core": true},
                        {"material": "plaster", "thickness": 0.02, "function": "finish"},
                    ],
                })),
                &map(json!({"path": [[0, 0], [4, 0]]})),
                None,
            )
            .unwrap();
        let none = Map::new();
        let o = oo
            .evaluate(&lib, &none, &none, Some(&w.provides().unwrap()))
            .unwrap();
        let place = [Placement::new(&o, 0, 1.8)];
        let r = scene_drawing(
            &[&w],
            &place,
            &[],
            Lod::Medium,
            &[],
            &[],
            DrawingCut::Plan(z),
        )
        .unwrap();
        let mut drawn = vec![0.0; 3];
        for d in &r {
            drawn[d.layer] += d.region.unsigned_area();
        }
        let scene = build_scene(&[&w], &place, Lod::Medium).unwrap();
        let own = scene.walls[0]
            .layers
            .iter()
            .map(|(p, _)| p.area())
            .collect();
        (drawn, own)
    };
    // At the walls' cut height (1.2 m) the plan is the wall's own plan, wrapped at the jambs.
    let (wrapped, own) = layers_of("openings", 1.2);
    for (a, b) in wrapped.iter().zip(&own) {
        near(*a, *b);
    }
    let (square, _) = layers_of("none", 1.2);
    near(wrapped.iter().sum(), square.iter().sum());
    // Two jamb returns 0.02 m along the wall across the 0.22 m inside the front plaster.
    near(wrapped[0] - square[0], 2.0 * 0.02 * 0.22);
    // At another height the layers are cut square.
    let (other, _) = layers_of("openings", 1.5);
    let (other_square, _) = layers_of("none", 1.5);
    for (a, b) in other.iter().zip(&other_square) {
        near(*a, *b);
    }
}

#[test]
fn a_section_through_a_door_draws_its_parts() {
    use opo_engine::build_scene;
    let lib = Library::new(&fixtures());
    let wo = template(&lib, "IfcWall");
    let w = wo
        .evaluate(
            &lib,
            &Map::new(),
            &map(json!({"path": [[0, 0], [4, 0]]})),
            None,
        )
        .unwrap();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let d = door
        .evaluate(&lib, &Map::new(), &Map::new(), Some(&w.provides().unwrap()))
        .unwrap();
    let place = [Placement::new(&d, 0, 1.5)];
    // Where the door's parts are along the wall.
    let scene = build_scene(&[&w], &place, Lod::Medium).unwrap();
    let [mut lo, mut hi] = [f64::MAX, f64::MIN];
    let mut cut_parts = 0;
    for p in &scene.objects[0].parts {
        if let Some(solids) = opo_recipe::convex::from_body(&p.body) {
            cut_parts += 1;
            for s in &solids {
                let [a, b] = s.bounds();
                lo = lo.min(a[0]);
                hi = hi.max(b[0]);
            }
        }
    }
    assert!(
        cut_parts > 0 && lo < hi,
        "the door has straight-edged parts"
    );
    let draw = |plane| scene_drawing(&[&w], &place, &[], Lod::Medium, &[], &[], plane).unwrap();
    // Through the middle of the door: its parts are drawn after the wall's layers, as element
    // 1, inside the wall's height.
    let middle = draw(DrawingCut::SectionX((lo + hi) / 2.0));
    let door_regions: Vec<_> = middle.iter().filter(|r| r.element == 1).collect();
    assert!(!door_regions.is_empty());
    for r in &door_regions {
        for p in &r.region.0 {
            for c in p.exterior().coords() {
                assert!(c.y > -1e-9 && c.y < 3.0 + 1e-9, "{c:?}");
            }
        }
    }
    assert!(middle.iter().all(|r| r.element <= 1));
    // Beside the door, and in a plan, no part of it is drawn.
    let beside = draw(DrawingCut::SectionX(hi + 0.3));
    assert!(beside.iter().all(|r| r.element == 0));
    let plan = draw(DrawingCut::Plan(1.2));
    assert!(plan.iter().all(|r| r.element == 0));
}
