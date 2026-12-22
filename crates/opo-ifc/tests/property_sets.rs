//! Runs `conformance/ifc/property-sets.json` of the pinned spec (proposal 0022): the sets of
//! `opo::ifc.property_sets` take each value from `bsi::ifc::prop::<name>` in
//! `opo::ifc.properties` first, then from the parameter of that name, typed by the IFC 4.3
//! templates. For every set the object lists, the file must hold exactly the expected
//! properties, each with its value and type; a set the case leaves out must not be written.
//! A spec without the file (pinned before proposal 0022's cases) skips the run.
//!
//! `check_warnings` (what `opo check` warns about) is not run here: it belongs to opo-check.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Free, Hosted, PsetTemplates, Wall};
use serde_json::{Map, Value as Json, json};

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

/// The IFC property set table written by `just ifc` (or `$OPO_IFC_DIR/psets.json`).
fn templates() -> PsetTemplates {
    let p = std::env::var_os("OPO_IFC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ifc"))
        .join("psets.json");
    assert!(p.exists(), "{} is missing; run `just ifc`", p.display());
    PsetTemplates::read(&p).expect("IFC templates")
}

/// A written property: its IFC type and value (a number, a boolean or a string), and whether
/// it is an enumerated value.
#[derive(Debug, PartialEq)]
struct Prop {
    ty: String,
    value: Json,
    enumerated: bool,
}

/// The entities of a STEP file by their reference (`#12` → `IFCPROPERTYSET(...)`).
fn entities(f: &str) -> BTreeMap<String, String> {
    f.lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.starts_with('#'))
        .map(|(k, v)| (k.to_string(), v.trim_end_matches(';').to_string()))
        .collect()
}

/// `IFCLABEL('SWINGING')` → (`IFCLABEL`, "SWINGING"); `IFCREAL(0.1)` → (`IFCREAL`, 0.1).
fn typed_value(s: &str) -> (String, Json) {
    let (ty, rest) = s.split_once('(').expect("a typed value");
    let inner = rest.strip_suffix(')').expect("a typed value");
    let value = if let Some(t) = inner.strip_prefix('\'') {
        Json::String(t.trim_end_matches('\'').replace("''", "'"))
    } else if inner == ".T." || inner == ".F." {
        Json::Bool(inner == ".T.")
    } else {
        json!(inner.parse::<f64>().expect("a number"))
    };
    (ty.to_string(), value)
}

/// The property sets of the file: set name → property name → property.
fn property_sets(f: &str) -> BTreeMap<String, BTreeMap<String, Prop>> {
    let e = entities(f);
    let mut out = BTreeMap::new();
    for body in e.values() {
        let Some(args) = body.strip_prefix("IFCPROPERTYSET(") else {
            continue;
        };
        // (gid,$,'Name',$,(#a,#b))
        let name = args.split('\'').nth(3).expect("a set name").to_string();
        let refs = args.rsplit_once(",(").expect("members").1;
        let mut props = BTreeMap::new();
        for r in refs.trim_end_matches("))").split(',') {
            let p = &e[r];
            let (single, rest) = if let Some(r) = p.strip_prefix("IFCPROPERTYSINGLEVALUE(") {
                (true, r)
            } else if let Some(r) = p.strip_prefix("IFCPROPERTYENUMERATEDVALUE(") {
                (false, r)
            } else {
                panic!("unexpected property {p}");
            };
            let (pname, rest) = rest[1..].split_once("',$,").expect("a property name");
            let v = rest.strip_suffix(",$)").expect("a property value");
            let v = if single {
                v
            } else {
                v.strip_prefix('(')
                    .and_then(|v| v.strip_suffix(')'))
                    .unwrap()
            };
            let (ty, value) = typed_value(v);
            props.insert(
                pname.to_string(),
                Prop {
                    ty,
                    value,
                    enumerated: !single,
                },
            );
        }
        out.insert(name, props);
    }
    out
}

fn close(a: &Json, b: &Json, tol: f64) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() <= tol * y.abs().max(1.0),
        _ => a == b,
    }
}

#[test]
fn property_set_values_come_from_properties_first() {
    let spec = spec_dir().join("conformance");
    let file = spec.join("ifc/property-sets.json");
    if !file.exists() {
        eprintln!("{} is not in the pinned spec; skipped", file.display());
        return;
    }
    let suite: Json = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let tol = suite["tolerance"].as_f64().unwrap_or(1e-9);
    let fixtures = spec.join("fixtures");
    let lib = Library::new(&fixtures);
    let ctx = Context::default();
    let none = Map::new();
    let options = opo_ifc::Options {
        templates: Some(Arc::new(templates())),
        ..Default::default()
    };
    // A wall of one layer `host.thickness` thick, for doors and windows.
    let thickness = suite["host"]["thickness"].as_f64().unwrap_or(0.2);
    let wall_t = lib
        .load(&fixtures.join("library/templates/IfcWall"))
        .unwrap();
    let wall = wall_t
        .evaluate_in(
            &lib,
            &json!({"layers": [{"material": "reinforced_concrete", "thickness": thickness}]})
                .as_object()
                .cloned()
                .unwrap(),
            &json!({"path": [[0, 0], [5, 0]]})
                .as_object()
                .cloned()
                .unwrap(),
            None,
            &ctx,
        )
        .unwrap();
    let mut failures = Vec::new();
    for case in suite["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let dir = file
            .parent()
            .unwrap()
            .join(case["object"].as_str().unwrap());
        let t = lib.load(&dir).unwrap_or_else(|e| panic!("{id}: {e}"));
        let values = case["values"].as_object().cloned().unwrap_or_default();
        let hosted = matches!(t.definition().ifc.class.as_str(), "IfcDoor" | "IfcWindow");
        let ev = t
            .evaluate_in(
                &lib,
                &values,
                &none,
                hosted.then(|| wall.provides().unwrap()).as_ref(),
                &ctx,
            )
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        let f = if hosted {
            let walls = [Wall::new(&wall)];
            let objects = [Hosted::new(Placement::new(&ev, 0, 1.5))];
            opo_ifc::write_all(&walls, &objects, &[], &options)
        } else {
            opo_ifc::write_all(&[], &[], &[Free::new(&ev, [0.0, 0.0])], &options)
        }
        .unwrap_or_else(|e| panic!("{id}: {e}"));
        let got = property_sets(&f);
        let want = case["expected"]["property_sets"].as_object().unwrap();
        let listed = t.definition().ifc.property_sets.clone().unwrap_or_default();
        for set in listed.as_object().into_iter().flatten().map(|(k, _)| k) {
            match (got.get(set), want.get(set)) {
                (None, None) => {}
                (Some(_), None) => failures.push(format!("{id}: {set} should not be written")),
                (None, Some(_)) => failures.push(format!("{id}: {set} is not written")),
                (Some(g), Some(w)) => {
                    let w = w.as_object().unwrap();
                    for name in g.keys().filter(|n| !w.contains_key(*n)) {
                        failures.push(format!("{id}: {set}.{name} should not be written"));
                    }
                    for (name, wp) in w {
                        let Some(gp) = g.get(name) else {
                            failures.push(format!("{id}: {set}.{name} is not written"));
                            continue;
                        };
                        let ty = wp["type"].as_str().unwrap().to_ascii_uppercase();
                        let enumerated = wp["enumerated"].as_bool().unwrap_or(false);
                        if gp.ty != ty
                            || gp.enumerated != enumerated
                            || !close(&gp.value, &wp["value"], tol)
                        {
                            failures.push(format!("{id}: {set}.{name}: want {wp}, got {gp:?}"));
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
