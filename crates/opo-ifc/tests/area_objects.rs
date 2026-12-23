//! Objects in a slab or covering (proposal 0048): the void they declare is an opening in the
//! host, filled by the object, and the host's net volume is what the void leaves.

use std::path::PathBuf;

use opo_engine::{Context, Library};
use opo_ifc::{AreaHosted, Free};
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

/// The value of the quantity that starts with `head` (`IFCQUANTITYVOLUME('NetVolume'`).
fn quantity(f: &str, head: &str) -> f64 {
    let rest = &f[f.find(head).unwrap_or_else(|| panic!("no {head}")) + head.len()..];
    let rest = rest.strip_prefix(",$,$,").unwrap();
    rest[..rest.find(',').unwrap()].parse().unwrap()
}

fn assert_near(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
}

fn count(f: &str, entity: &str) -> usize {
    f.matches(&format!("={entity}(")).count()
}

fn written(through: bool, schema: opo_ifc::Schema) -> String {
    written_with(through, schema, [3.0, 2.0])
}

fn written_at(at: [f64; 2]) -> String {
    written_with(true, opo_ifc::Schema::Ifc4x3, at)
}

fn written_with(through: bool, schema: opo_ifc::Schema, at: [f64; 2]) -> String {
    let lib = Library::new(&fixtures());
    let so = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    let to = lib
        .load(&fixtures().join("examples/hosted/ceiling-terminal"))
        .unwrap();
    let slab = so
        .evaluate_in(
            &lib,
            &map(json!({
                "layers": [
                    {"material": "plaster", "thickness": 0.06, "function": "finish"},
                    {"material": "concrete", "thickness": 0.2, "function": "structure", "core": true},
                ],
                "elevation_offset": 3.0,
            })),
            &map(json!({"boundary": [[0, 0], [6, 0], [6, 4], [0, 4]]})),
            None,
            &Context::default(),
        )
        .unwrap();
    let provided = slab.provides().unwrap();
    let t = to
        .evaluate_in(
            &lib,
            &map(json!({"through": through})),
            &Map::new(),
            Some(&provided),
            &Context::default(),
        )
        .unwrap();
    let free = [Free::new(&slab, [0.0, 0.0])];
    let areas = [AreaHosted::new(&t, 0, at)];
    let options = opo_ifc::Options {
        schema,
        lod: opo_model::Lod::Medium,
        ..Default::default()
    };
    let f = opo_ifc::write_scene_with_areas(&[], &[], &free, &[], &areas, &options).unwrap();
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(
            PathBuf::from(dir).join(format!(
                "ceiling-terminal-{}-{:?}-{}.ifc",
                through, schema, at[0]
            )),
            &f,
        )
        .unwrap();
    }
    f
}

#[test]
fn the_void_of_an_object_in_a_slab_is_an_opening_the_object_fills() {
    for schema in [opo_ifc::Schema::Ifc4x3, opo_ifc::Schema::Ifc4] {
        let f = written(true, schema);
        assert_eq!(count(&f, "IFCSLAB"), 1);
        assert_eq!(count(&f, "IFCOPENINGELEMENT"), 1, "{schema:?}");
        assert_eq!(count(&f, "IFCRELVOIDSELEMENT"), 1);
        assert_eq!(count(&f, "IFCRELFILLSELEMENT"), 1);
        // 0.4 × 0.4 m through 0.26 m: the net volume and the net plan area lose it.
        assert_near(
            quantity(&f, "IFCQUANTITYVOLUME('NetVolume'"),
            6.24 - 0.16 * 0.26,
        );
        assert_near(quantity(&f, "IFCQUANTITYAREA('NetArea'"), 24.0 - 0.16);
        assert_near(quantity(&f, "IFCQUANTITYVOLUME('GrossVolume'"), 6.24);
    }
}

#[test]
fn an_object_that_is_not_in_the_ceiling_makes_no_opening() {
    // Placed off the host (z of the storey height, outside the slab's plan).
    let f = written_at([30.0, 2.0]);
    assert_eq!(count(&f, "IFCOPENINGELEMENT"), 0);
    assert_eq!(count(&f, "IFCRELVOIDSELEMENT"), 0);
}

#[test]
fn an_object_must_name_a_host_that_exists() {
    let lib = Library::new(&fixtures());
    let to = lib
        .load(&fixtures().join("examples/hosted/ceiling-terminal"))
        .unwrap();
    let t = to
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let areas = [AreaHosted::new(&t, 3, [0.0, 0.0])];
    let e = opo_ifc::write_scene_with_areas(&[], &[], &[], &[], &areas, &Default::default());
    assert!(e.is_err());
}
