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
    // finish) and stands on it from z = -0.06; the slab's layers lose the brick's width.
    let want = [
        ((0, 0), 0.02 * 3.06),
        ((0, 1), 0.2 * 3.26),
        ((0, 2), 0.02 * 3.06),
        ((1, 0), 2.92 * 0.06),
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
