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
    let opts = Options {
        resolver: &resolver,
        ifc: Some(&ifc),
    };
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
    let opts = Options {
        resolver: &resolver,
        ifc: Some(&ifc),
    };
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
    let opts = Options {
        resolver: &resolver,
        ifc: Some(&ifc),
    };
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

    // Paths to a formula's literal and to an option of a choice (proposal 0042).
    let d = copy(&src, "provenance-selectors");
    edit(&d, |a| {
        let expr = a["opo::rules"]["derived"]
            .as_array()
            .and_then(|l| {
                l.iter().find_map(|e| {
                    let x = e["expr"].as_str()?;
                    let lit = opo_model::numeric_literals(x).first().copied()?;
                    Some(format!("{}.expr@{lit}", e["name"].as_str()?))
                })
            })
            .expect("a derived value with a number in the fixture");
        let (name, sel) = expr.split_once(".expr").unwrap();
        a.insert(
            "opo::provenance".into(),
            serde_json::json!({
                format!("rules.derived.{name}.expr{sel}"): {"status": "to_verify", "note": "Check."},
                format!("rules.derived.{name}.expr@987654"): {"status": "illustrative", "note": "No such number."}
            }),
        );
    });
    let r = check_dir(&d, &opts);
    assert_eq!(r.to_verify.len(), 1, "{:?}", r.to_verify);
    assert!(
        r.errors.iter().any(|e| e.contains("@987654' on")),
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
    let opts = Options {
        resolver: &resolver,
        ifc: Some(&ifc),
    };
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
    let opts = Options {
        resolver: &resolver,
        ifc: Some(&ifc),
    };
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
    let opts = Options {
        resolver: &resolver,
        ifc: None,
    };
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
    assert!(cases.len() > 20);
    let mut problems = Vec::new();
    for c in cases {
        let path = c["path"].as_str().unwrap();
        let got = match opo_model::split_provenance_path(path) {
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
