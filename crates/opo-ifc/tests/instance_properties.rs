//! IFC properties that a project gives to one instance (proposal 0070): the cases of
//! `ifc/instance-properties.json`. Each case's entries go on a template wall; the property
//! sets of the IFC file are read back, or the error is checked.
//!
//! The case file arrives with the spec version that carries proposal 0070; with an older
//! spec the test says so and stops.

use std::collections::BTreeMap;
use std::path::PathBuf;

use opo_engine::{Context, Library};
use opo_ifc::{IfcEntry, Info, Options, PsetTemplates, Wall};
use serde_json::{Map, Value, json};

fn spec() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn templates() -> PsetTemplates {
    let p = std::env::var_os("OPO_IFC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ifc"))
        .join("psets.json");
    assert!(p.exists(), "{} is missing; run `just ifc`", p.display());
    PsetTemplates::read_file(&p).unwrap()
}

/// The entity lines of a file by number.
fn entities(f: &str) -> BTreeMap<u32, String> {
    f.lines()
        .filter_map(|l| {
            let (id, rest) = l.strip_prefix('#')?.split_once('=')?;
            Some((id.parse().ok()?, rest.trim_end_matches(';').to_string()))
        })
        .collect()
}

/// The first argument text of an entity, up to its closing quote: `'x'` → `x`.
fn quoted(s: &str) -> Option<String> {
    let s = s.strip_prefix('\'')?;
    Some(s[..s.find('\'')?].replace("''", "'"))
}

/// `Set.Name` → (measure type, value text, description) of every single value in the file.
fn properties(f: &str) -> BTreeMap<String, (String, String, Option<String>)> {
    let e = entities(f);
    let mut out = BTreeMap::new();
    for line in e.values() {
        let Some(args) = line.strip_prefix("IFCPROPERTYSET(") else {
            continue;
        };
        // IFCPROPERTYSET(gid,$,'Set',$,(#a,#b))
        let parts: Vec<&str> = args.splitn(4, ',').collect();
        let set = quoted(parts[2]).unwrap();
        let list = args.rsplit_once("(#").map(|(_, r)| r).unwrap_or("");
        for r in list.trim_end_matches("))").split(",#") {
            let Ok(id) = r.trim_start_matches('#').parse::<u32>() else {
                continue;
            };
            let Some(p) = e.get(&id) else { continue };
            let Some(body) = p
                .strip_prefix("IFCPROPERTYSINGLEVALUE(")
                .or_else(|| p.strip_prefix("IFCPROPERTYENUMERATEDVALUE("))
            else {
                continue;
            };
            let name = quoted(body).unwrap();
            let rest = &body[name.len() + 3..];
            let (description, rest) = if let Some(r) = rest.strip_prefix('$') {
                (None, r)
            } else {
                let d = quoted(rest).unwrap();
                (Some(d.clone()), &rest[d.len() + 2..])
            };
            let rest = rest.trim_start_matches(',').trim_start_matches('(');
            let (ty, val) = rest.split_once('(').unwrap();
            let val = val.split(')').next().unwrap().to_string();
            out.insert(format!("{set}.{name}"), (ty.to_string(), val, description));
        }
    }
    out
}

fn same(want: &Value, ty: &str, got: &str) -> bool {
    match want {
        Value::Bool(b) => got == if *b { ".T." } else { ".F." },
        Value::Number(n) => got
            .parse::<f64>()
            .is_ok_and(|g| (g - n.as_f64().unwrap()).abs() <= 1e-9 * g.abs().max(1.0)),
        Value::String(s) => quoted(got).as_deref() == Some(s) || (ty.is_empty() && got == s),
        _ => false,
    }
}

#[test]
fn instance_properties_follow_the_conformance_cases() {
    let file = spec().join("conformance/ifc/instance-properties.json");
    let Ok(text) = std::fs::read_to_string(&file) else {
        eprintln!("{} is not in this spec version; skipped", file.display());
        return;
    };
    let doc: Value = serde_json::from_str(&text).unwrap();
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let template = lib
        .load(
            &spec()
                .join("conformance/fixtures")
                .join(doc["element"]["template"].as_str().unwrap()),
        )
        .unwrap();
    let values = doc["element"]["values"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let inputs: Map<String, Value> = doc["element"]["inputs"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let ev = template
        .evaluate_in(&lib, &values, &inputs, None, &Context::default())
        .unwrap();
    let options = Options::new().with_templates(templates());
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let mut info = Info::new();
        for e in case["ifc_properties"].as_array().unwrap() {
            info.ifc_properties.push(IfcEntry::from_json(e).unwrap());
        }
        let mut wall = Wall::new(&ev);
        wall.info = info;
        let result = opo_ifc::write_all(&[wall], &[], &[], &options);
        let want = &case["expected"];
        if let Some(error) = want["error"].as_str() {
            let got = result.expect_err(id).to_string();
            assert!(got.contains(error), "{id}: error {got:?} lacks {error:?}");
            continue;
        }
        let f = result.unwrap_or_else(|e| panic!("{id}: {e}"));
        // `OPO_DUMP_DIR` keeps each case's file, for a look with an outside reader.
        if let Some(dir) = std::env::var_os("OPO_DUMP_DIR") {
            std::fs::write(PathBuf::from(dir).join(format!("{id}.ifc")), &f).unwrap();
        }
        if id == "the-instance-wins" {
            // The file says that the instance replaced the object's own value (STEP doubles the quote).
            assert!(f.contains("IsExternal is IFCBOOLEAN(.T.), the object''s own value"));
        }
        let props = properties(&f);
        for (name, v) in want["properties"].as_object().into_iter().flatten() {
            let (ty, got, _) = props
                .get(name)
                .unwrap_or_else(|| panic!("{id}: {name} is missing"));
            assert!(same(v, ty, got), "{id}: {name} is {got}, want {v}");
        }
        for name in want["absent"].as_array().into_iter().flatten() {
            let name = name.as_str().unwrap();
            assert!(!props.contains_key(name), "{id}: {name} is written");
        }
        for (name, d) in want["descriptions"].as_object().into_iter().flatten() {
            let got = &props
                .get(name)
                .unwrap_or_else(|| panic!("{id}: {name} is missing"))
                .2;
            assert_eq!(got.as_deref(), d.as_str(), "{id}: description of {name}");
        }
        for (name, t) in want["types"].as_object().into_iter().flatten() {
            let (ty, _, _) = props
                .get(name)
                .unwrap_or_else(|| panic!("{id}: {name} is missing"));
            assert_eq!(
                ty.to_lowercase(),
                t.as_str().unwrap().to_lowercase(),
                "{id}: type of {name}"
            );
        }
    }
}

#[test]
fn a_transmittance_brings_its_derived_unit_and_no_templates_brings_a_note() {
    let lib = Library::new(&spec().join("conformance/fixtures"));
    let dir = spec().join("conformance/fixtures/library/templates/IfcWall");
    let template = lib.load(&dir).unwrap();
    let ev = template
        .evaluate_in(
            &lib,
            &json!({"layers": [{"material": "reinforced_concrete", "thickness": 0.2}]})
                .as_object()
                .cloned()
                .unwrap(),
            &json!({"path": [[0, 0], [4, 0]]})
                .as_object()
                .cloned()
                .unwrap(),
            None,
            &Context::default(),
        )
        .unwrap();
    let entry = IfcEntry::value("Pset_WallCommon", "ThermalTransmittance", json!(0.21));
    let mut wall = Wall::new(&ev);
    wall.info = Info::new().with_ifc_property(entry);
    // Without templates: written, typed by its JSON type, and the header says it was not checked.
    let f = opo_ifc::write_all(&[wall.clone()], &[], &[], &Options::new()).unwrap();
    assert!(f.contains("not checked against the IFC property templates"));
    assert!(!f.contains("THERMALTRANSMITTANCEUNIT"));
    // With them: the measure of the template, and the unit in the unit assignment.
    let f = opo_ifc::write_all(
        &[wall],
        &[],
        &[],
        &Options::new().with_templates(templates()),
    )
    .unwrap();
    assert!(f.contains("IFCTHERMALTRANSMITTANCEMEASURE(0.21)"));
    assert!(f.contains(".THERMALTRANSMITTANCEUNIT."));
    assert!(!f.contains("not checked"));
}
