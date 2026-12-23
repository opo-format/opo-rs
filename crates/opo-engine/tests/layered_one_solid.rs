//! A slab whose layer solids have `role: layer_solid` (decision 0031): one solid in 3D, and the same
//! layers, cuts and volumes as before.

use std::path::{Path, PathBuf};

use opo_engine::{Evaluated, Library, Object, SceneInput, build_scene_with};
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

fn one_solid_models(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if matches!(
                m.get("id").and_then(Value::as_str),
                Some("model.medium" | "model.high")
            ) {
                m.insert(
                    "items".into(),
                    json!([
                        {"geometry": "body", "material": "layers[core_index].material"},
                        {"geometry": "layer_solids", "material": "each.material", "part": "Layer", "role": "layer_solid"}
                    ]),
                );
            }
            m.values_mut().for_each(one_solid_models);
        }
        Value::Array(a) => a.iter_mut().for_each(one_solid_models),
        _ => {}
    }
}

fn slab(lib: &Library, one: bool) -> Object {
    let to = std::env::temp_dir().join(format!("opo-rs-one-solid-{one}-{}", std::process::id()));
    copy(&fixtures().join("library/templates/IfcSlab"), &to);
    if one {
        let file = to.join("object.ifcx");
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        one_solid_models(&mut v);
        std::fs::write(&file, serde_json::to_string(&v).unwrap()).unwrap();
    }
    lib.load(&to).unwrap()
}

#[test]
fn layers_of_a_slab_are_read_from_role_layer_and_the_model_is_one_solid() {
    let lib = Library::new(&fixtures());
    let layers = json!([
        {"material": "screed", "thickness": 0.06, "function": "finish"},
        {"material": "concrete", "thickness": 0.2, "function": "structure", "core": true},
    ]);
    let boundary = json!([[0, 0], [4, 0], [4, 3], [0, 3]]);
    let (old, new) = (slab(&lib, false), slab(&lib, true));
    fn eval<'a>(lib: &Library, o: &'a Object, layers: &Value, boundary: &Value) -> Evaluated<'a> {
        o.evaluate(
            lib,
            &map(json!({"layers": layers})),
            &map(json!({"boundary": boundary})),
            None,
        )
        .unwrap()
    }
    let (a, b) = (
        eval(&lib, &old, &layers, &boundary),
        eval(&lib, &new, &layers, &boundary),
    );
    assert_eq!(
        a.model(Lod::Medium).unwrap().len(),
        2,
        "a solid for each layer"
    );
    assert_eq!(b.model(Lod::Medium).unwrap().len(), 1, "one solid");
    assert_eq!(b.layer_parts(Lod::Medium).unwrap().len(), 2);
    let run = |e: &opo_engine::Evaluated| {
        build_scene_with(&SceneInput::new(Lod::Medium).with_others(&[e])).unwrap()
    };
    let (ra, rb) = (run(&a), run(&b));
    let vol = |r: &opo_engine::Scene| -> Vec<f64> {
        r.elements[0].layers.iter().map(|p| p.volume).collect()
    };
    assert_eq!(vol(&ra), vol(&rb), "the same layers and volumes");
    assert!((vol(&rb)[0] - 0.06 * 12.0).abs() < 1e-9);

    // Cuts (the section) are made of the layer items alone, not of the body as well.
    let def = b.object().definition();
    let mut d = def
        .representation("section")
        .unwrap()
        .derive
        .clone()
        .unwrap();
    d.from = "model.medium".into();
    let table = opo_model::LodTable::default();
    let items = opo_recipe::derive::source_items(def, &d, None, &table).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].role.as_deref(), Some("layer_solid"));
}
