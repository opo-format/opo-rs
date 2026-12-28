//! The `opo` binary: help, usage errors, and `opo check` on the pinned spec's templates.

use std::path::PathBuf;
use std::process::Command;

fn opo() -> Command {
    Command::new(env!("CARGO_BIN_EXE_opo"))
}

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

#[test]
fn help_and_usage_errors() {
    let out = opo().arg("--help").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("opo check"));
    assert_eq!(
        opo().arg("frobnicate").output().unwrap().status.code(),
        Some(2)
    );
    assert_eq!(opo().arg("check").output().unwrap().status.code(), Some(2));
}

#[test]
fn check_templates() {
    let spec = spec_dir().join("conformance/fixtures");
    let out = opo()
        .args(["check", "--root"])
        .arg(&spec)
        .arg(spec.join("library/templates/IfcWall"))
        .arg(spec.join("library/templates/IfcSlab"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(
        // 27 cases in the older copy of the IfcWall fixture, 29 in the one that follows the library template.
        text.contains("IfcWall")
            && (text.contains("27 cases: OK")
                || text.contains("29 cases; volume check 29 cases: OK")),
        "{text}"
    );
    // 19 cases before the `centre` option of the slab fixture, 20 after.
    assert!(
        text.contains("volume check 19 cases: OK") || text.contains("volume check 20 cases: OK"),
        "{text}"
    );
}

#[test]
fn check_reports_problems_with_exit_code_1() {
    let spec = spec_dir().join("conformance/fixtures");
    let tmp = std::env::temp_dir().join(format!("opo-cli-broken-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copy_dir(&spec.join("library/templates/IfcBoiler"), &tmp);
    let file = tmp.join("object.ifcx");
    let text = std::fs::read_to_string(&file).unwrap().replacen(
        "\"opo::object\"",
        "\"opo::colour\": \"red\", \"opo::object\"",
        1,
    );
    std::fs::write(&file, text).unwrap();
    let out = opo()
        .args(["check", "--root"])
        .arg(&spec)
        .arg(&tmp)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("opo::colour is not declared"));
}

fn copy_dir(src: &std::path::Path, dst: &std::path::Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let p = e.unwrap().path();
        let t = dst.join(p.file_name().unwrap());
        if p.is_dir() {
            copy_dir(&p, &t);
        } else {
            std::fs::copy(&p, &t).unwrap();
        }
    }
}

#[test]
fn bake_pack_unpack_check() {
    let spec = spec_dir().join("conformance/fixtures");
    let tmp = std::env::temp_dir().join(format!("opo-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let door = tmp.join("examples/door/single-swing-door");
    copy_dir(&spec.join("examples/door/single-swing-door"), &door);
    let ok = |c: &mut Command| {
        let out = c.output().unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // The base defaults to the folder relative to --root.
    let text = ok(opo().args(["bake", "--root"]).arg(&tmp).arg(&door));
    assert!(text.contains("meshes"), "{text}");
    // Nested objects resolve under the spec; the rebaked door passes the check.
    ok(opo().args(["check", "--root"]).arg(&spec).arg(&door));
    let package = tmp.join("door.opo");
    ok(opo().arg("pack").arg(&door).arg("-o").arg(&package));
    let out = tmp.join("door-unpacked");
    ok(opo().arg("unpack").arg(&package).arg("-o").arg(&out));
    assert_eq!(
        std::fs::read(door.join("object.ifcx")).unwrap(),
        std::fs::read(out.join("object.ifcx")).unwrap()
    );
    // --base is needed outside --root.
    assert_eq!(
        opo()
            .args(["bake", "--root"])
            .arg(&spec)
            .arg(&door)
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn render_plan_and_model() {
    let spec = spec_dir().join("conformance/fixtures");
    let wall = spec.join("library/templates/IfcWall");
    let out = opo()
        .args(["render", "--root"])
        .arg(&spec)
        .arg(&wall)
        .args([
            "--scale",
            "20",
            "--inputs",
            "{\"path\": [[0, 0], [1.2, 0]]}",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("<clipPath"));
    let out = opo()
        .args(["render", "--root"])
        .arg(&spec)
        .arg(&wall)
        .args(["--view", "model"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("<image"));
    assert_eq!(
        opo()
            .args(["render"])
            .arg(&wall)
            .args(["--view", "side"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        opo()
            .args(["render"])
            .arg(&wall)
            .args(["--values", "[1]"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn export_then_build() {
    let spec = spec_dir().join("conformance/fixtures");
    let tmp = std::env::temp_dir().join(format!("opo-cli-src-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let lib = tmp.join("lib");
    let ok = |c: &mut Command| {
        let out = c.output().unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    ok(opo()
        .arg("export")
        .arg(spec.join("library/templates/IfcWall"))
        .args(["--base", "library/templates/IfcWall", "--library"])
        .arg(&lib)
        .arg("-o")
        .arg(lib.join("templates/IfcWall")));
    assert!(
        lib.join("styles/materials.yaml").exists()
            && lib
                .join("templates/IfcWall/layers/types-examples.yaml")
                .exists()
    );
    let out = tmp.join("out");
    ok(opo()
        .arg("build")
        .arg(lib.join("templates/IfcWall"))
        .arg("--library")
        .arg(&lib)
        .arg("-o")
        .arg(&out)
        .args(["--timestamp", "2026-11-24"]));
    let built = out.join("library/templates/IfcWall");
    assert!(
        built.join("object.ifcx").exists() && built.join("layers/types-examples.ifcx").exists()
    );
    ok(opo().args(["check", "--root"]).arg(&spec).arg(&built));
    ok(opo()
        .arg("build")
        .arg(lib.join("templates/IfcWall"))
        .arg("--library")
        .arg(&lib)
        .arg("-o")
        .arg(&out)
        .arg("--package"));
    assert!(out.join("library/templates/IfcWall.opo").exists());
    assert_eq!(
        opo()
            .arg("build")
            .arg(lib.join("templates/IfcWall"))
            .output()
            .unwrap()
            .status
            .code(),
        Some(2),
        "--library is required"
    );
}

#[test]
fn compare_folders() {
    let spec = spec_dir().join("conformance/fixtures");
    let wall = spec.join("library/templates/IfcWall");
    let out = opo().arg("compare").arg(&wall).arg(&wall).output().unwrap();
    assert!(out.status.success());
    let out = opo()
        .arg("compare")
        .arg(&wall)
        .arg(spec.join("library/templates/IfcSlab"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("type node id"));
}

#[test]
fn ifc_from_uml() {
    let dir = std::env::temp_dir().join(format!("opo-cli-ifc-{}", std::process::id()));
    let (src, out) = (dir.join("schemas"), dir.join("out"));
    std::fs::create_dir_all(&src).unwrap();
    // No .uml files: a usage error.
    let r = opo().args(["ifc"]).arg(&src).output().unwrap();
    assert_eq!(r.status.code(), Some(2));
    std::fs::write(
        src.join("a.uml"),
        r#"<?xml version="1.0"?>
<uml:Model xmlns:xmi="http://www.omg.org/spec/XMI/20131001" xmlns:uml="http://www.eclipse.org/uml2/5.0.0/UML" xmi:id="m" name="m">
  <packagedElement xmi:type="uml:Class" xmi:id="cl_IfcElement" name="IfcElement" isAbstract="true"/>
  <packagedElement xmi:type="uml:Class" xmi:id="cl_IfcBox" name="IfcBox">
    <generalization xmi:type="uml:Generalization" xmi:id="g" general="cl_IfcElement"/>
  </packagedElement>
  <packagedElement xmi:type="uml:Class" xmi:id="cl_Pset_BoxCommon" name="Pset_BoxCommon">
    <ownedAttribute xmi:type="uml:Property" xmi:id="p" name="Label">
      <type xmi:type="uml:DataType" href="m.uml#dt_IfcLabel"/>
    </ownedAttribute>
  </packagedElement>
  <packagedElement xmi:type="uml:Dependency" xmi:id="d" client="cl_Pset_BoxCommon" supplier="cl_IfcBox"/>
</uml:Model>
"#,
    )
    .unwrap();
    let r = opo()
        .arg("ifc")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let read = |f: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(out.join(f)).unwrap()).unwrap()
    };
    assert_eq!(read("elements.json")[1][1], "IfcBox");
    assert_eq!(
        read("psets.json")["IfcBox"][0]["props"][0]["measure"],
        "IfcLabel"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn catalogue_and_planned_objects() {
    let root = std::env::temp_dir().join(format!("opo-cli-catalogue-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let obj = root.join("objects/door-double-swing");
    std::fs::create_dir_all(&obj).unwrap();
    std::fs::write(
        obj.join("object.yaml"),
        "id: \"door-double-swing\"\nname: \"Double swing door\"\nstatus: \"planned\"\npriority: \"P2\"\ncatalogue_id: \"O-02\"\nifc:\n  class: \"IfcDoor\"\nsheet:\n  scope: \"Two leaves in one frame.\"\n",
    )
    .unwrap();
    // A planned object is listed but not built.
    let r = opo()
        .arg("build")
        .arg(&obj)
        .arg("--library")
        .arg(&root)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(String::from_utf8_lossy(&r.stdout).contains("planned, not built"));
    assert!(
        !root
            .join("build")
            .join("library/objects/door-double-swing")
            .exists()
    );
    let md = root.join("build/catalogue.md");
    let r = opo()
        .args(["catalogue", "--library"])
        .arg(&root)
        .arg("-o")
        .arg(&md)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stdout));
    assert!(
        std::fs::read_to_string(&md)
            .unwrap()
            .contains("| O-02 | Double swing door |")
    );
    // A problem in an entry: exit code 1.
    std::fs::write(
        obj.join("object.yaml"),
        "id: \"door-double-swing\"\nname: \"X\"\nstatus: \"planned\"\n",
    )
    .unwrap();
    let r = opo()
        .args(["catalogue", "--library"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(r.status.code(), Some(1));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn coverage_table() {
    let root = std::env::temp_dir().join(format!("opo-cli-coverage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("templates")).unwrap();
    std::fs::create_dir_all(root.join("ifc")).unwrap();
    std::fs::write(
        root.join("ifc/elements.json"),
        r#"[[0, "IfcElement", true, null], [1, "IfcBuiltElement", false, null], [2, "IfcWall", false, ["STANDARD"]]]"#,
    )
    .unwrap();
    std::fs::write(
        root.join("templates/classes.yaml"),
        "IfcWall:\n  archetype: \"wall\"\n",
    )
    .unwrap();
    let md = root.join("build/coverage.md");
    let r = opo()
        .args(["coverage", "--library"])
        .arg(&root)
        .arg("--ifc")
        .arg(root.join("ifc"))
        .arg("-o")
        .arg(&md)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(
        std::fs::read_to_string(&md)
            .unwrap()
            .contains("| · `IfcWall` | wall | yes | STANDARD | — |")
    );
    // A class that is not a concrete element class: exit code 1.
    std::fs::write(
        root.join("templates/classes.yaml"),
        "IfcFoo:\n  archetype: \"wall\"\n",
    )
    .unwrap();
    let r = opo()
        .args(["coverage", "--library"])
        .arg(&root)
        .arg("--ifc")
        .arg(root.join("ifc"))
        .output()
        .unwrap();
    assert_eq!(r.status.code(), Some(1));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn exact_scene_on_a_storey() {
    let spec = spec_dir().join("conformance/fixtures");
    let file = std::env::temp_dir().join(format!("opo-exact-{}.json", std::process::id()));
    let scene = serde_json::json!({
        "root": spec,
        "context": {"level_height": 2.5},
        "walls": [{
            "folder": "library/templates/IfcWall",
            "values": {"top_mode": "storey"},
            "inputs": {"path": [[0, 0], [4, 0]]}
        }]
    });
    std::fs::write(&file, scene.to_string()).unwrap();
    let out = opo().arg("exact").arg(&file).output().unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let dir = &j["walls"][0]["body"]["direction"];
    assert_eq!(
        dir[2].as_f64().map(|h| (h * 1e6).round()),
        Some(2.5e6),
        "{dir}"
    );
}

#[test]
fn exact_scene_with_an_object_in_a_slab() {
    // Proposal 0048: a terminal that names the slab as its host cuts it; the 0.4 m square is
    // cut right through 0.26 m of slab.
    let spec = spec_dir().join("conformance/fixtures");
    let file = std::env::temp_dir().join(format!("opo-exact-area-{}.json", std::process::id()));
    let scene = serde_json::json!({
        "root": spec,
        "elements": [{
            "folder": "library/templates/IfcSlab",
            "values": {
                "layers": [
                    {"material": "plaster", "thickness": 0.06, "function": "finish"},
                    {"material": "concrete", "thickness": 0.2, "function": "structure", "core": true}
                ],
                "elevation_offset": 3.0
            },
            "inputs": {"boundary": [[0, 0], [6, 0], [6, 4], [0, 4]]}
        }],
        "objects": [{
            "folder": "examples/hosted/ceiling-terminal",
            "element": 0,
            "at": [3, 2],
            "values": {"through": true}
        }]
    });
    std::fs::write(&file, scene.to_string()).unwrap();
    let out = opo().arg("exact").arg(&file).output().unwrap();
    let ifc = opo()
        .arg("exact")
        .arg(&file)
        .arg("-o")
        .arg(file.with_extension("ifc"))
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(j["objects"].as_array().map(Vec::len), Some(1), "{j}");
    assert!(j["objects"][0]["void"].is_object());
    assert!(
        j["elements"][0]["body"]
            .to_string()
            .to_lowercase()
            .contains("difference"),
        "{}",
        j["elements"][0]["body"]
    );
    // IFC holds the slab whole, the opening the terminal cuts, and the terminal that fills it.
    assert!(
        ifc.status.success(),
        "{}",
        String::from_utf8_lossy(&ifc.stderr)
    );
    let ifc = std::fs::read_to_string(file.with_extension("ifc")).unwrap();
    assert_eq!(ifc.matches("=IFCOPENINGELEMENT(").count(), 1);
    assert_eq!(ifc.matches("=IFCRELVOIDSELEMENT(").count(), 1);
    assert_eq!(ifc.matches("=IFCRELFILLSELEMENT(").count(), 1);
}

#[test]
fn a_kerb_in_a_roof_stands_on_the_highest_surface_under_it() {
    // Proposal 0075: the roof falls from a ridge on y = 0 (0.4 m) to its gutters (0.3 m,
    // `host.top`). A kerb 1.2 x 0.9 m centred at (1, 0.2) is across the ridge: its foot is 0.1 m
    // below `top_max` = 0.4 and its top 0.15 m above it (0.55 m), not at 0.3 + 0.15 = 0.45 m.
    let spec = spec_dir().join("conformance/fixtures");
    let file = std::env::temp_dir().join(format!("opo-exact-kerb-{}.json", std::process::id()));
    let object = |at: [f64; 2]| serde_json::json!({"folder": "examples/hosted/roof-kerb", "element": 0, "at": at});
    let scene = serde_json::json!({
        "root": spec,
        "elements": [{"folder": "examples/hosted/falls-roof", "values": {"case": "ridge"}}],
        "objects": [object([1.0, 0.2]), object([1.0, 2.5])]
    });
    std::fs::write(&file, scene.to_string()).unwrap();
    let out = opo().arg("exact").arg(&file).output().unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let void = |k: usize| {
        let v = &j["objects"][k]["void"];
        let foot = v["outer"][0]["points"][0][2].as_f64().unwrap();
        (foot, foot + v["direction"][2].as_f64().unwrap())
    };
    // Across the ridge: top_max 0.4. On one face at y from 2.05 to 2.95: 0.4 - 0.02 x 2.05.
    let (foot, top) = void(0);
    assert!(
        (foot - 0.3).abs() < 1e-9 && (top - 0.55).abs() < 1e-9,
        "{foot} {top}"
    );
    let (foot, top) = void(1);
    assert!(
        (foot - 0.259).abs() < 1e-9 && (top - 0.509).abs() < 1e-9,
        "{foot} {top}"
    );
}

#[test]
fn the_net_volume_of_a_roof_with_falls_is_its_gross_volume_less_what_the_kerb_takes() {
    // The roof 10 x 10 m, bottom 0.045 m, top 0.3 + 0.02 (5 - |y|): mean top 0.35, gross
    // 100 x (0.35 - 0.045) = 30.5 m3. The kerb's hole (1.2 x 0.9 m, y from -0.25 to 0.65, from
    // z = 0.3 up) takes the roof above 0.3 m there: 1.2 x (0.1 x 0.9 - 0.02 (0.25^2 + 0.65^2) / 2)
    // = 0.102180 m3, so the net volume is 30.397820 m3.
    let spec = spec_dir().join("conformance/fixtures");
    let file = std::env::temp_dir().join(format!("opo-net-{}.json", std::process::id()));
    let scene = serde_json::json!({
        "root": spec,
        "elements": [{"folder": "examples/hosted/falls-roof", "values": {"case": "ridge"}}],
        "objects": [{"folder": "examples/hosted/roof-kerb", "element": 0, "at": [1.0, 0.2]}]
    });
    std::fs::write(&file, scene.to_string()).unwrap();
    let ifc_file = file.with_extension("ifc");
    let out = opo()
        .arg("exact")
        .arg(&file)
        .arg("-o")
        .arg(&ifc_file)
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ifc = std::fs::read_to_string(&ifc_file).unwrap();
    std::fs::remove_file(&ifc_file).ok();
    let volume = |name: &str| -> f64 {
        let key = format!("IFCQUANTITYVOLUME('{name}',$,$,");
        let at = ifc.find(&key).unwrap_or_else(|| panic!("no {name}")) + key.len();
        ifc[at..].split(',').next().unwrap().parse().unwrap()
    };
    assert!(
        (volume("NetVolume") - 30.39782).abs() < 1e-5,
        "{}",
        volume("NetVolume")
    );
}

#[test]
fn a_section_of_a_slab_hatches_each_layer() {
    let fixtures = spec_dir().join("conformance/fixtures");
    let out = opo()
        .args(["render"])
        .arg(fixtures.join("library/templates/IfcSlab"))
        .args(["--root"])
        .arg(&fixtures)
        .args(["--view", "section", "--axis", "x", "--at", "1"])
        .args(["--representation", "model.medium"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8_lossy(&out.stdout);
    // The slab template has a finish, insulation and structure layer: one clipped hatch each,
    // cut from the layer solids, not one region for the whole body.
    assert!(svg.matches("<clipPath").count() >= 2, "{svg}");
}

#[test]
fn a_section_through_a_wall_and_a_slab_cuts_both() {
    let fixtures = spec_dir().join("conformance/fixtures");
    let file = std::env::temp_dir().join(format!("opo-section-{}.json", std::process::id()));
    let scene = serde_json::json!({
        "root": fixtures,
        "context": {"level_height": 3.0},
        "walls": [{
            "folder": "library/templates/IfcWall",
            "inputs": {"path": [[0, 0], [4, 0]]}
        }],
        "elements": [{
            "folder": "library/templates/IfcSlab",
            "values": {"elevation_offset": 2.8},
            "inputs": {"boundary": [[0, -1.5], [4, -1.5], [4, 1.5], [0, 1.5]]}
        }]
    });
    std::fs::write(&file, scene.to_string()).unwrap();
    let out = opo()
        .arg("section")
        .arg(&file)
        .args(["--axis", "x", "--at", "2"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8_lossy(&out.stdout);
    assert!(svg.starts_with("<?xml") && svg.contains("<svg"));
    // Regions of the wall's layers and of the slab's, each filled white under its hatch.
    assert!(svg.matches("fill=\"#ffffff\"").count() >= 4, "{svg}");
}

#[test]
fn a_section_through_a_wall_under_a_top_line_reaches_the_line() {
    let fixtures = spec_dir().join("conformance/fixtures");
    let file = std::env::temp_dir().join(format!("opo-section-top-{}.json", std::process::id()));
    // The wall is 3 m high flat and 4.5 m at the middle of its top line; the slab is far from it,
    // so nothing cuts the wall. Its section at the middle must still be 4.5 m high.
    let scene = serde_json::json!({
        "root": fixtures,
        "context": {"level_height": 3.0},
        "walls": [{
            "folder": "library/templates/IfcWall",
            "inputs": {"path": [[0, 0], [4, 0]], "top_line": [[0, 3], [2, 4.5], [4, 3]]}
        }],
        "elements": [{
            "folder": "library/templates/IfcSlab",
            "values": {"elevation_offset": 0.0},
            "inputs": {"boundary": [[10, 10], [14, 10], [14, 12], [10, 12]]}
        }]
    });
    std::fs::write(&file, scene.to_string()).unwrap();
    let out = opo()
        .arg("section")
        .arg(&file)
        .args(["--axis", "x", "--at", "2"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8_lossy(&out.stdout);
    assert!(
        svg.contains("-4.5"),
        "the wall stops short of its top line: {svg}"
    );
}

#[test]
fn two_equal_layers_side_by_side_keep_the_line_between_them_in_a_section() {
    // The hatch follows the layers as they are set up: double plasterboard is two layers, so two
    // areas with a line between them, in a wall and in a slab.
    let fixtures = spec_dir().join("conformance/fixtures");
    let file = std::env::temp_dir().join(format!("opo-two-equal-{}.json", std::process::id()));
    let layer = |m: &str, t: f64| serde_json::json!({"material": m, "thickness": t, "function": "structure", "core": true});
    let scene = serde_json::json!({
        "root": fixtures,
        "context": {"level_height": 3.0},
        "walls": [{
            "folder": "library/templates/IfcWall",
            "values": {"layers": [layer("concrete", 0.1), layer("concrete", 0.1)]},
            "inputs": {"path": [[0, 0], [4, 0]]}
        }],
        "elements": [{
            "folder": "library/templates/IfcSlab",
            "values": {"elevation_offset": 5.8, "layers": [layer("brick", 0.1), layer("brick", 0.1)]},
            "inputs": {"boundary": [[0, -1.5], [4, -1.5], [4, 1.5], [0, 1.5]]}
        }]
    });
    std::fs::write(&file, scene.to_string()).unwrap();
    let out = opo()
        .arg("section")
        .arg(&file)
        .args(["--axis", "x", "--at", "2"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8_lossy(&out.stdout);
    // Two areas for the wall and two for the slab, each filled white under its hatch.
    assert_eq!(svg.matches("fill=\"#ffffff\"").count(), 4, "{svg}");
}

#[test]
fn two_equal_layers_of_a_wall_keep_their_line_in_the_plan_too() {
    // The plan and the section draw the same layers: one layer of concrete is one area, two
    // layers of concrete are two.
    let fixtures = spec_dir().join("conformance/fixtures");
    let paths = |layers: serde_json::Value, name: &str| {
        let file =
            std::env::temp_dir().join(format!("opo-plan-{name}-{}.json", std::process::id()));
        let scene = serde_json::json!({
            "root": fixtures,
            "context": {"level_height": 3.0},
            "walls": [{
                "folder": "library/templates/IfcWall",
                "values": {"layers": layers},
                "inputs": {"path": [[0, 0], [4, 0]]}
            }],
            "elements": []
        });
        std::fs::write(&file, scene.to_string()).unwrap();
        let out = opo().arg("scene").arg(&file).output().unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout)
            .matches("<path")
            .count()
    };
    let layer = |t: f64| serde_json::json!({"material": "concrete", "thickness": t, "function": "structure", "core": true});
    let one = paths(serde_json::json!([layer(0.2)]), "one");
    let two = paths(serde_json::json!([layer(0.1), layer(0.1)]), "two");
    assert!(two > one, "{two} paths for two layers, {one} for one");
}

#[test]
fn two_arcs_end_to_end_are_drawn_in_plan_as_the_engine_joins_them() {
    // Two half-quarter arcs of different thickness, end to end. The plan joins them the way
    // the engine does; it once drew an extra strip and a stray piece outside the walls.
    let fixtures = spec_dir().join("conformance/fixtures");
    let arc = |t: f64, start: [f64; 2], end: [f64; 2]| {
        serde_json::json!({
            "folder": "library/templates/IfcWall",
            "values": {"layers": [{"material": "concrete", "thickness": t, "function": "structure", "core": true}]},
            "inputs": {"path": {"type": "path", "segments": [{"arc": {
                "start": start, "end": end, "center": [0, 0], "ccw": true}}]}}
        })
    };
    let scene = serde_json::json!({
        "root": fixtures,
        "context": {"level_height": 3.0},
        "walls": [arc(0.2, [2.0, 0.0], [0.0, 2.0]), arc(0.3, [0.0, 2.0], [-2.0, 0.0])],
        "elements": []
    });
    let file = std::env::temp_dir().join(format!("opo-arcs-{}.json", std::process::id()));
    std::fs::write(&file, scene.to_string()).unwrap();
    let out = opo().arg("scene").arg(&file).output().unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8_lossy(&out.stdout);
    // The free end of the second arc is square to its wall (the plan once tilted it).
    assert!(svg.contains("L-2.15 0 L-1.85 0"), "{svg}");
}

#[test]
fn a_wall_along_an_arc_that_meets_no_other_is_drawn_in_plan() {
    // A half circle, and a full circle (path start = end), each alone in the scene.
    let fixtures = spec_dir().join("conformance/fixtures");
    for end in [[-2.0, 0.0], [2.0, 0.0]] {
        let scene = serde_json::json!({
            "root": fixtures,
            "context": {"level_height": 3.0},
            "walls": [{
                "folder": "library/templates/IfcWall",
                "values": {"layers": [{"material": "concrete", "thickness": 0.2, "function": "structure", "core": true}]},
                "inputs": {"path": {"type": "path", "segments": [{"arc": {
                    "start": [2.0, 0.0], "end": end, "center": [0, 0], "ccw": true}}]}}
            }],
            "elements": []
        });
        let file = std::env::temp_dir().join(format!("opo-lone-{}.json", std::process::id()));
        std::fs::write(&file, scene.to_string()).unwrap();
        let out = opo().arg("scene").arg(&file).output().unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("<path"),
            "nothing drawn for an arc ending at {end:?}"
        );
    }
}

#[test]
fn a_section_draws_a_wall_alone_a_round_wall_and_a_round_slab_and_names_what_it_cannot() {
    // A lone straight wall, a full circle wall and a slab with a circular boundary: each was
    // left out of the section (an empty drawing, or every layer named as left out).
    let fixtures = spec_dir().join("conformance/fixtures");
    let circle = |r: f64| {
        serde_json::json!({"type": "path", "closed": true, "segments": [{"arc": {
            "start": [r, 0.0], "end": [r, 0.0], "center": [0, 0], "ccw": true}}]})
    };
    let round = serde_json::json!({"start": [2.0, 0.0], "closed": true, "segments": [
        {"arc": {"through": [0.0, 2.0], "to": [-2.0, 0.0]}},
        {"arc": {"through": [0.0, -2.0], "to": [2.0, 0.0]}}]});
    let wall = |path: serde_json::Value| serde_json::json!({"folder": "library/templates/IfcWall", "inputs": {"path": path}});
    let slab = serde_json::json!({
        "folder": "library/templates/IfcSlab",
        "values": {"elevation_offset": 0.0},
        "inputs": {"boundary": round}
    });
    let cases = [
        (
            "straight wall alone",
            vec![wall(serde_json::json!([[0, 0], [4, 0]]))],
            vec![],
        ),
        ("full circle wall", vec![wall(circle(2.0))], vec![]),
        ("round slab", vec![], vec![slab]),
    ];
    for (name, walls, elements) in cases {
        let scene = serde_json::json!({
            "root": fixtures,
            "context": {"level_height": 3.0},
            "walls": walls,
            "elements": elements
        });
        let file = std::env::temp_dir().join(format!("opo-round-{}.json", std::process::id()));
        std::fs::write(&file, scene.to_string()).unwrap();
        let out = opo()
            .arg("section")
            .arg(&file)
            .args(["--axis", "x", "--at", "0.5"])
            .output()
            .unwrap();
        std::fs::remove_file(&file).ok();
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let svg = String::from_utf8_lossy(&out.stdout);
        assert!(
            svg.contains("fill=\"#ffffff\""),
            "{name}: nothing drawn: {svg}"
        );
        assert!(
            !String::from_utf8_lossy(&out.stderr).contains("left out"),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn a_full_circle_wall_has_no_spike_at_its_closing_point_in_plan() {
    // The outline of every layer is a circle; a spike to the path point at the seam made the
    // wall look cut across.
    let fixtures = spec_dir().join("conformance/fixtures");
    let scene = serde_json::json!({
        "root": fixtures,
        "context": {"level_height": 3.0},
        "walls": [{
            "folder": "library/templates/IfcWall",
            "values": {"layers": [{"material": "concrete", "thickness": 0.2, "function": "structure", "core": true}]},
            "inputs": {"path": {"type": "path", "closed": true, "segments": [{"arc": {
                "start": [2.0, 0.0], "end": [2.0, 0.0], "center": [0, 0], "ccw": true}}]}}
        }],
        "elements": []
    });
    let file = std::env::temp_dir().join(format!("opo-circle-{}.json", std::process::id()));
    std::fs::write(&file, scene.to_string()).unwrap();
    let out = opo().arg("scene").arg(&file).output().unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let svg = String::from_utf8_lossy(&out.stdout);
    let first = svg
        .split("<path d=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    for ring in first.split('M').skip(1) {
        let radii: Vec<f64> = ring
            .split(['L', 'Z'])
            .filter_map(|p| {
                let mut n = p.split_whitespace().map(|v| v.parse::<f64>());
                Some((n.next()?.ok()?).hypot(n.next()?.ok()?))
            })
            .collect();
        let (lo, hi) = radii
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), r| (a.min(*r), b.max(*r)));
        assert!(hi - lo < 1e-3, "radii from {lo} to {hi}");
    }
}

/// Proposal 0074: `opo render --values` reads a former name of a setting as the current one,
/// and `opo check` refuses an alias that is another setting's name.
#[test]
fn render_values_and_check_read_aliases() {
    let spec = spec_dir().join("conformance/fixtures");
    let door = spec.join("examples/door/single-swing-door");
    let copy = std::env::temp_dir().join(format!("opo-cli-alias-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(&copy).unwrap();
    let edit = |aliases: serde_json::Value| {
        let mut doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(door.join("object.ifcx")).unwrap())
                .unwrap();
        for n in doc["data"].as_array_mut().unwrap() {
            if let Some(ps) = n["attributes"].get_mut("opo::parameters") {
                for p in ps.as_array_mut().unwrap() {
                    if p["name"] == "nominal_width" {
                        p["aliases"] = aliases.clone();
                    }
                }
            }
        }
        std::fs::write(copy.join("object.ifcx"), doc.to_string()).unwrap();
    };
    let render = |values: &str| {
        let out = opo()
            .args(["render", "--root"])
            .arg(&spec)
            .arg(&copy)
            .args(["--values", values])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    edit(serde_json::json!(["door_width"]));
    let by_name = render("{\"nominal_width\": 1.2}");
    assert_eq!(by_name, render("{\"door_width\": 1.2}"));
    assert_ne!(by_name, render("{}"), "the width reaches the drawing");

    edit(serde_json::json!(["nominal_height"]));
    let out = opo()
        .args(["check", "--root"])
        .arg(&spec)
        .arg(&copy)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("alias `nominal_height` of `nominal_width`"),
        "{text}"
    );
    std::fs::remove_dir_all(&copy).unwrap();
}
