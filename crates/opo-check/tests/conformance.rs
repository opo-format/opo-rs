//! Checks the door and the nine class templates of the pinned spec. They are valid, and the
//! number of evaluation cases and volume checks per template matches the prototype checker
//! (`tools/check_opo.py`). Broken copies are reported.

use std::path::{Path, PathBuf};

use opo_check::{DirResolver, IfcTemplates, Options, check_dir};

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

/// The IFC property set table written by `just ifc` (or `$OPO_IFC_DIR/psets.json`).
fn ifc_psets() -> PathBuf {
    let p = std::env::var_os("OPO_IFC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ifc"))
        .join("psets.json");
    assert!(p.exists(), "{} is missing; run `just ifc`", p.display());
    p
}

fn options(spec: &Path) -> (DirResolver, IfcTemplates) {
    (
        DirResolver {
            prefix: "opo-format.org/".into(),
            root: spec.to_path_buf(),
        },
        IfcTemplates::read(&ifc_psets()).expect("IFC templates"),
    )
}

#[test]
fn reference_objects_are_valid() {
    let spec = spec_dir().join("conformance/fixtures");
    let (resolver, ifc) = options(&spec);
    let opts = Options::new(&resolver).with_ifc(&ifc);
    // (template, cases, volume checks) as reported by tools/check_opo.py
    let expected = [
        ("IfcBeam", 29, 29),
        ("IfcBoiler", 6, 0),
        ("IfcElementAssembly", 32, 0),
        ("IfcMember", 33, 33),
        ("IfcOpeningElement", 8, 0),
        ("IfcPipeFitting", 10, 0),
        // 20 once the fixture has `reference: centre` (one more choice option, one more case).
        ("IfcSlab", 19, 19),
        ("IfcStair", 20, 0),
        ("IfcWall", 27, 0),
    ];
    let mut problems = Vec::new();
    for (name, cases, volumes) in expected {
        let r = check_dir(&spec.join("library/templates").join(name), &opts);
        problems.extend(r.errors.iter().map(|e| format!("{name}: {e}")));
        let slab_with_centre = name == "IfcSlab" && (r.cases, r.volume_checks) == (20, 20);
        // The IfcWall fixture follows the library template (one layer, a volume check per case):
        // 29 cases and 29 volume checks; the older copy has 27 and 0.
        let wall_current = name == "IfcWall" && (r.cases, r.volume_checks) == (29, 29);
        if (r.cases, r.volume_checks) != (cases, volumes) && !slab_with_centre && !wall_current {
            problems.push(format!(
                "{name}: {} cases, {} volume checks; want {cases}, {volumes}",
                r.cases, r.volume_checks
            ));
        }
    }
    let door = check_dir(&spec.join("examples/door/single-swing-door"), &opts);
    problems.extend(door.errors.iter().map(|e| format!("door: {e}")));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Copy an object folder to a temporary place.
fn copy(src: &Path, name: &str) -> PathBuf {
    let dst = std::env::temp_dir().join(format!("opo-check-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dst);
    std::fs::create_dir_all(dst.join("layers")).unwrap();
    for e in std::fs::read_dir(src)
        .unwrap()
        .chain(std::fs::read_dir(src.join("layers")).into_iter().flatten())
    {
        let p = e.unwrap().path();
        if p.is_file() {
            let rel = p.strip_prefix(src).unwrap();
            std::fs::copy(&p, dst.join(rel)).unwrap();
        }
    }
    dst
}

fn edit(dir: &Path, f: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) {
    let path = dir.join("object.ifcx");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let node = doc["data"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["attributes"].get("opo::object").is_some())
        .unwrap();
    f(node["attributes"].as_object_mut().unwrap());
    std::fs::write(&path, serde_json::to_string(&doc).unwrap()).unwrap();
}

#[test]
fn broken_objects_are_reported() {
    let spec = spec_dir().join("conformance/fixtures");
    let (resolver, ifc) = options(&spec);
    let opts = Options::new(&resolver).with_ifc(&ifc);
    let src = spec.join("library/templates/IfcBoiler");

    let d = copy(&src, "names");
    edit(&d, |a| {
        a["opo::rules"]["checks"][0]["expr"] = "no_such_name > 0".into()
    });
    let r = check_dir(&d, &opts);
    assert!(
        r.errors
            .iter()
            .any(|e| e.contains("unknown names [\"no_such_name\"]")),
        "{:?}",
        r.errors
    );

    let d = copy(&src, "ifc");
    edit(&d, |a| {
        a["opo::ifc"]["properties"] =
            serde_json::json!({"Pset_BoilerTypeCommon.NoSuchProperty": "1"});
    });
    let r = check_dir(&d, &opts);
    assert!(
        r.errors.iter().any(|e| e.contains("NoSuchProperty")),
        "{:?}",
        r.errors
    );

    let d = copy(&src, "attr");
    edit(&d, |a| {
        a.insert("opo::colour".into(), "red".into());
    });
    let r = check_dir(&d, &opts);
    assert!(
        r.errors
            .iter()
            .any(|e| e.contains("opo::colour is not declared")),
        "{:?}",
        r.errors
    );

    let d = copy(&src, "baked");
    let path = d.join("object.ifcx");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mesh = doc["data"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find_map(|n| n["attributes"].get_mut("usd::usdgeom::mesh"))
        .unwrap();
    mesh["points"][0][0] = serde_json::json!(99.0);
    std::fs::write(&path, doc.to_string()).unwrap();
    let r = check_dir(&d, &opts);
    assert!(
        r.errors.iter().any(|e| e.contains("baked mesh differs")),
        "{:?}",
        r.errors
    );
}

#[test]
fn provenance_is_checked_and_to_verify_reported() {
    let spec = spec_dir().join("conformance/fixtures");
    let (resolver, ifc) = options(&spec);
    let opts = Options::new(&resolver).with_ifc(&ifc);
    let src = spec.join("library/templates/IfcBoiler");
    let first = |a: &serde_json::Map<String, serde_json::Value>| {
        a["opo::parameters"][0]["name"].as_str().unwrap().to_owned()
    };

    let d = copy(&src, "provenance-ok");
    edit(&d, |a| {
        let p = first(a);
        a.insert(
            "opo::provenance".into(),
            serde_json::json!({
                format!("parameters.{p}.default"): {"source": "x", "status": "to_verify", "note": "Check."}
            }),
        );
    });
    let r = check_dir(&d, &opts);
    assert!(r.ok(), "{:?}", r.errors);
    assert_eq!(r.to_verify.len(), 1);

    // A path to a whole formula, and to a value (proposals 0002 and 0042). The `@<number>`
    // form of the first draft of 0042 is gone: a number in a formula gets a name in `values`.
    let d = copy(&src, "provenance-formula");
    edit(&d, |a| {
        let name = a["opo::rules"]["derived"][0]["name"]
            .as_str()
            .expect("a derived value in the fixture")
            .to_owned();
        a.insert(
            "opo::provenance".into(),
            serde_json::json!({
                format!("rules.derived.{name}.expr"): {"status": "to_verify", "note": "Check."},
                format!("rules.derived.{name}.expr@0.5"): {"status": "illustrative", "note": "Not a path."}
            }),
        );
    });
    let r = check_dir(&d, &opts);
    assert_eq!(r.to_verify.len(), 1, "{:?}", r.to_verify);
    assert!(
        r.errors.iter().any(|e| e.contains("expr@0.5")),
        "{:?}",
        r.errors
    );
    assert_eq!(r.errors.len(), 1, "{:?}", r.errors);

    let d = copy(&src, "provenance-bad");
    edit(&d, |a| {
        a.insert(
            "opo::provenance".into(),
            serde_json::json!({
                "parameters.no_such_parameter.default": {"status": "norm", "source": "x"},
                "values.width": {"status": "maker"}
            }),
        );
    });
    let r = check_dir(&d, &opts);
    for want in ["no_such_parameter.default' on", "needs a source"] {
        assert!(
            r.errors.iter().any(|e| e.contains(want)),
            "{want}: {:?}",
            r.errors
        );
    }
}

#[test]
fn grid_class_rules_see_their_member() {
    let spec = spec_dir().join("conformance/fixtures");
    let (resolver, ifc) = options(&spec);
    let opts = Options::new(&resolver).with_ifc(&ifc);
    let src = spec.join("library/templates/IfcBoiler");
    let d = copy(&src, "grid");
    edit(&d, |a| {
        a["opo::recipe"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id": "g", "op": "grid", "args": {
                    "surface": "{baseline: [[0, 0], [2, 0]], base: 0, top: 2}",
                    "u": "{pattern: [{size: 1}]}", "v": "{pattern: [{size: 1}]}",
                    "classes": {"segment": "segment.cls", "cell": "cell.cls + no_such_name"}
                }
            }));
    });
    let r = check_dir(&d, &opts);
    let names: Vec<&String> = r
        .errors
        .iter()
        .filter(|e| e.contains("unknown names"))
        .collect();
    assert_eq!(names.len(), 1, "{:?}", r.errors);
    assert!(names[0].contains("classes.cell") && names[0].contains("no_such_name"));
}

#[test]
fn component_objects_must_declare_the_interface() {
    let spec = spec_dir().join("conformance/fixtures");
    let (resolver, ifc) = options(&spec);
    let opts = Options::new(&resolver).with_ifc(&ifc);
    let src = spec.join("library/templates/IfcBoiler");
    let d = copy(&src, "component");
    edit(&d, |a| {
        a["opo::parameters"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name": "mullion", "type": "component", "interface": "frame",
                "default": "opo-format.org/library/templates/IfcBeam", "label": "M", "group": "G",
                "allowed": {"ifc_class": "IfcMember"}
            }));
    });
    let r = check_dir(&d, &opts);
    assert!(
        r.errors.iter().any(|e| e.contains("declares no interface")),
        "{:?}",
        r.errors
    );
    assert!(
        r.errors.iter().any(|e| e.contains("allows IfcMember")),
        "{:?}",
        r.errors
    );
}

#[test]
fn property_sets_warn_about_names_without_a_source() {
    // Proposal 0022: `Missing` has neither a key nor a parameter; `depth` has both and their
    // values differ. Warnings, not errors.
    let spec = spec_dir();
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.join("conformance/fixtures"),
    };
    let opts = Options::new(&resolver);
    let r = check_dir(
        &spec.join("conformance/fixtures/examples/properties/property-sources"),
        &opts,
    );
    assert!(r.ok(), "{:?}", r.errors);
    assert!(
        r.warnings
            .iter()
            .any(|w| w.contains("Pset_Sources.Missing has no source")),
        "{:?}",
        r.warnings
    );
    assert!(
        r.warnings
            .iter()
            .any(|w| w.contains("Pset_Sources.depth is both")),
        "{:?}",
        r.warnings
    );
    assert_eq!(r.warnings.len(), 2, "{:?}", r.warnings);
}

/// `conformance/provenance/paths.json` (proposal 0042): which provenance paths name a value of
/// a node, which are refused, and with what message.
#[test]
fn provenance_paths_follow_the_conformance_cases() {
    let file = spec_dir().join("conformance/provenance/paths.json");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let suite: serde_json::Value = serde_json::from_str(&text).unwrap();
    let attrs = suite["node"]["attributes"].as_object().unwrap();
    let cases = suite["cases"].as_array().unwrap();
    assert!(cases.len() >= 15);
    let mut problems = Vec::new();
    for c in cases {
        let path = c["path"].as_str().unwrap();
        let got = match opo_model::check_provenance_path(path) {
            Err(e) => Some(e),
            Ok(_) if !opo_check::provenance_names_value(attrs, path) => {
                Some(format!("provenance '{path}' names no value"))
            }
            Ok(_) => None,
        };
        match (&c["expected"], got) {
            (serde_json::Value::String(s), None) if s == "ok" => {}
            (e, Some(msg)) if e["error"].as_str().is_some_and(|t| msg.contains(t)) => {}
            (e, got) => problems.push(format!("{}: expected {e}, got {got:?}", c["id"])),
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

/// Proposal 0074: aliases and retired names, checked in an object's own file. A copy of the
/// boiler template, `mount_height` renamed to `outlet_height` with the old name as an alias.
#[test]
fn aliases_are_checked_and_old_names_work_in_variants() {
    let spec = spec_dir().join("conformance/fixtures");
    let (resolver, ifc) = options(&spec);
    let opts = Options::new(&resolver).with_ifc(&ifc);
    let src = spec.join("library/templates/IfcBoiler");
    let rename = |a: &mut serde_json::Map<String, serde_json::Value>| {
        // Rename the setting in its record and in every formula that reads it.
        for p in a["opo::parameters"].as_array_mut().unwrap() {
            if p["name"] == "mount_height" {
                p["name"] = "outlet_height".into();
                p["aliases"] = serde_json::json!(["mount_height"]);
            }
        }
        let text = serde_json::to_string(&a["opo::rules"]).unwrap();
        a["opo::rules"] =
            serde_json::from_str(&text.replace("mount_height", "outlet_height")).unwrap();
    };

    // A rename with its alias passes `opo check`, including the evaluation of every case.
    let d = copy(&src, "alias-ok");
    edit(&d, rename);
    let r = check_dir(&d, &opts);
    assert!(r.errors.is_empty(), "{:?}", r.errors);

    // The old name in a formula is an unknown name, as before.
    let d = copy(&src, "alias-formula");
    edit(&d, |a| {
        rename(a);
        a["opo::rules"]["checks"][0]["expr"] = "mount_height > 0".into();
    });
    let r = check_dir(&d, &opts);
    assert!(
        r.errors
            .iter()
            .any(|e| e.contains("unknown names [\"mount_height\"]")),
        "{:?}",
        r.errors
    );

    // An alias that is another setting's name, and one listed under two settings.
    let d = copy(&src, "alias-clash");
    edit(&d, |a| {
        rename(a);
        for p in a["opo::parameters"].as_array_mut().unwrap() {
            if p["name"] == "outlet_height" {
                p["aliases"] = serde_json::json!(["mount_height", "width"]);
            }
            if p["name"] == "depth" {
                p["aliases"] = serde_json::json!(["mount_height"]);
            }
        }
    });
    let r = check_dir(&d, &opts);
    let said = r.errors.join("\n");
    assert!(said.contains("alias `width` of `outlet_height`"), "{said}");
    assert!(
        said.contains("alias `mount_height` is listed under two settings"),
        "{said}"
    );

    // A retired name taken by a setting.
    let d = copy(&src, "alias-retired");
    edit(&d, |a| {
        a["opo::object"]["retired_names"] = serde_json::json!(["width"]);
    });
    let r = check_dir(&d, &opts);
    assert!(
        r.errors
            .iter()
            .any(|e| e.contains("retired name `width` is taken again")),
        "{:?}",
        r.errors
    );

    // A variant saved with the old name is read as the new one: the number runs, and a value
    // that cannot be a height fails exactly as it would under the current name.
    let variant_run = |name: &str, value: serde_json::Value| {
        let d = copy(&src, name);
        edit(&d, rename);
        let base: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("object.ifcx")).unwrap()).unwrap();
        let type_path = base["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["attributes"].get("opo::object").is_some())
            .unwrap()["path"]
            .clone();
        std::fs::write(
            d.join("layers/variants.ifcx"),
            serde_json::json!({
                "header": {"id": "variants", "ifcxVersion": "ifcx_alpha", "dataVersion": "1.0.0",
                    "author": "a", "timestamp": "2026-12-27T00:00:00Z"},
                "imports": [],
                "schemas": {},
                "data": [{"path": "variant-old-name", "inherits": {"type": type_path},
                    "attributes": {"bsi::ifc::prop::TypeName": "Old name",
                        "opo::values": {"mount": "wall", "mount_height": value}}}]
            })
            .to_string(),
        )
        .unwrap();
        check_dir(&d, &opts)
    };
    let r = variant_run("alias-variant-ok", serde_json::json!(1.5));
    assert!(
        r.errors.is_empty() && r.cases == 7,
        "{} {:?}",
        r.cases,
        r.errors
    );
    let r = variant_run("alias-variant-bad", serde_json::json!("high"));
    assert!(
        r.errors.iter().any(|e| e.contains("Old name")),
        "the old name was not read: {:?}",
        r.errors
    );
}

/// The suite `conformance/aliases/cases.json` (proposal 0074): what `opo check` says about
/// aliases, option aliases and retired names. Each valid object has no error; each invalid one
/// has an error that names every listed name. A spec checkout older than the proposal has no
/// such suite, and the test says so and passes.
#[test]
fn alias_check_suite() {
    let suite_dir = spec_dir().join("conformance/aliases");
    let Ok(text) = std::fs::read_to_string(suite_dir.join("cases.json")) else {
        eprintln!("skipped: no conformance/aliases in {}", suite_dir.display());
        return;
    };
    let suite: serde_json::Value = serde_json::from_str(&text).unwrap();
    let fixtures = spec_dir().join("conformance/fixtures");
    let (resolver, ifc) = options(&fixtures);
    let opts = Options::new(&resolver).with_ifc(&ifc);
    let mut problems = Vec::new();
    for v in suite["valid"].as_array().unwrap() {
        let r = check_dir(&suite_dir.join(v.as_str().unwrap()), &opts);
        problems.extend(r.errors.iter().map(|e| format!("{v}: {e}")));
    }
    let invalid = suite["invalid"].as_array().unwrap();
    assert!(invalid.len() >= 13, "{} invalid cases", invalid.len());
    for c in invalid {
        let r = check_dir(&suite_dir.join(c["object"].as_str().unwrap()), &opts);
        let names: Vec<&str> = c["names"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        // One error whose text contains every listed name.
        let found = r.errors.iter().any(|e| names.iter().all(|n| e.contains(n)));
        if !found {
            problems.push(format!(
                "{}: no error names {names:?}: {:?}",
                c["id"], r.errors
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn a_rating_or_status_never_gets_a_default_value() {
    // Proposal 0070: these properties come from what a person typed, never from the object.
    let spec = spec_dir().join("conformance/fixtures");
    let (resolver, ifc) = options(&spec);
    let opts = Options::new(&resolver).with_ifc(&ifc);
    let src = spec.join("examples/properties/property-sources");
    let dir = copy(&src, "never-filled-in");
    edit(&dir, |attrs| {
        let ifc = attrs.get_mut("opo::ifc").unwrap();
        ifc["properties"]["bsi::ifc::prop::FireRating"] = serde_json::json!("\"EI 60\"");
        ifc["properties"]["Pset_WallCommon.Reference"] = serde_json::json!("\"\"");
        ifc["property_sets"]["Pset_WallCommon"] =
            serde_json::json!(["FireRating", "Reference", "Status"]);
    });
    let r = check_dir(&dir, &opts);
    let never: Vec<&String> = r
        .errors
        .iter()
        .filter(|e| e.contains("never fills it in"))
        .collect();
    assert_eq!(never.len(), 1, "{:?}", r.errors);
    assert!(never[0].contains("FireRating"), "{:?}", never);
    let _ = std::fs::remove_dir_all(&dir);
}
