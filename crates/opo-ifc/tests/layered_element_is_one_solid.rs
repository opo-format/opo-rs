//! Every layered element is one solid; its layers are drawn, not modelled (decision 0031). A
//! slab whose layer solids have `role: layer_solid` is written as one solid, with its layer set.

use std::path::{Path, PathBuf};

use opo_engine::{Context, Library, Object};
use opo_ifc::Free;
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn count(f: &str, entity: &str) -> usize {
    f.matches(&format!("={entity}(")).count()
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

/// Every `items` list of the medium and high models: the body, then the layer solids with
/// `role: layer_solid` (what the library writes after decision 0031).
fn one_solid_models(v: &mut Value) {
    match v {
        Value::Object(m) => {
            let model = matches!(
                m.get("id").and_then(Value::as_str),
                Some("model.medium" | "model.high")
            );
            if model {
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

fn slab(lib: &Library, layered: bool) -> Object {
    let to = std::env::temp_dir().join(format!("opo-rs-slab-{layered}-{}", std::process::id()));
    copy(&fixtures().join("library/templates/IfcSlab"), &to);
    if layered {
        let file = to.join("object.ifcx");
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        one_solid_models(&mut v);
        std::fs::write(&file, serde_json::to_string(&v).unwrap()).unwrap();
    }
    lib.load(&to).unwrap()
}

fn written(lib: &Library, object: &Object) -> String {
    let ev = object
        .evaluate_in(lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let free = [Free::new(&ev, [0.0, 0.0])];
    opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap()
}

#[test]
fn a_slab_is_one_solid_in_ifc_and_keeps_its_layer_set() {
    let lib = Library::new(&fixtures());
    let old = written(&lib, &slab(&lib, false));
    let new = written(&lib, &slab(&lib, true));
    let solids = |f: &str| count(f, "IFCEXTRUDEDAREASOLID") + count(f, "IFCBOOLEANRESULT");
    assert!(solids(&old) > 1, "the old form has a solid for each layer");
    assert_eq!(solids(&new), 1, "one solid for the whole slab");
    assert_eq!(count(&new, "IFCSLAB"), 1);
    assert_eq!(
        count(&new, "IFCMATERIALLAYER"),
        count(&old, "IFCMATERIALLAYER"),
        "the layer set stays"
    );
    assert!(count(&new, "IFCMATERIALLAYER") >= 1);
}
