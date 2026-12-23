//! `opo ifc-objects`: every built object written as IFC, with its engine volume beside it.

use std::path::{Path, PathBuf};
use std::process::Command;

fn opo() -> Command {
    Command::new(env!("CARGO_BIN_EXE_opo"))
}

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// A built "library": the wall template and one hosted object of the fixtures.
fn built_library(name: &str) -> Option<PathBuf> {
    let f = fixtures();
    let object = f.join("examples/hosted/ceiling-terminal");
    if !object.exists() || !f.join("library/templates/IfcWall").exists() {
        assert!(
            std::env::var_os("CI").is_none(),
            "the opo-spec checkout is too old"
        );
        eprintln!("skipped: no fixtures in {}", f.display());
        return None;
    }
    let root = std::env::temp_dir().join(format!("opo-ifc-objects-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy(
        &f.join("library/templates"),
        &root.join("library/templates"),
    );
    copy(&object, &root.join("library/objects/ceiling-terminal"));
    Some(root)
}

#[test]
fn an_object_is_written_as_ifc_with_its_volume() {
    let Some(root) = built_library("ok") else {
        return;
    };
    let out = root.join("out");
    let r = opo()
        .arg("ifc-objects")
        .arg(&root)
        .args(["-o"])
        .arg(&out)
        .args(["--lod", "medium", "ceiling-terminal"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&r.stdout);
    assert!(
        r.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&r.stderr)
    );
    assert!(
        said.contains("OK ceiling-terminal 00 default hosted="),
        "{said}"
    );
    let ifc = std::fs::read_to_string(out.join("ceiling-terminal__00.ifc")).unwrap();
    assert!(ifc.contains("FILE_SCHEMA(('IFC4X3_ADD2'))"));
    let vol: f64 = std::fs::read_to_string(out.join("ceiling-terminal__00.vol"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(vol > 0.0, "{vol}");
}

#[test]
fn the_schema_can_be_ifc4() {
    let Some(root) = built_library("ifc4") else {
        return;
    };
    let out = root.join("out");
    let r = opo()
        .arg("ifc-objects")
        .arg(&root)
        .arg("-o")
        .arg(&out)
        .args(["--schema", "ifc4", "--lod", "medium", "ceiling-terminal"])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stdout));
    let ifc = std::fs::read_to_string(out.join("ceiling-terminal__00.ifc")).unwrap();
    assert!(ifc.contains("FILE_SCHEMA(('IFC4'))"));
}

#[test]
fn a_missing_output_folder_is_an_error() {
    let r = opo().args(["ifc-objects", "somewhere"]).output().unwrap();
    assert_eq!(r.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&r.stderr).contains("-o OUT_DIR"));
}

/// Writes the fixture object with its IFC class changed to `IfcKerb`, in the given schema.
fn kerb_file(schema: &str) -> Option<String> {
    let root = built_library(&format!("kerb-{schema}"))?;
    let f = root.join("library/objects/ceiling-terminal/object.ifcx");
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(text.contains("\"class\": \"IfcBuildingElementProxy\""));
    std::fs::write(
        &f,
        text.replace(
            "\"class\": \"IfcBuildingElementProxy\"",
            "\"class\": \"IfcKerb\"",
        ),
    )
    .unwrap();
    let out = root.join("out");
    let r = opo()
        .arg("ifc-objects")
        .arg(&root)
        .arg("-o")
        .arg(&out)
        .args(["--schema", schema, "--lod", "medium", "ceiling-terminal"])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stdout));
    Some(std::fs::read_to_string(out.join("ceiling-terminal__00.ifc")).unwrap())
}

#[test]
fn a_kerb_is_a_kerb_in_ifc43_and_a_named_proxy_in_ifc4() {
    if let Some(f) = kerb_file("ifc4x3") {
        assert!(f.contains("=IFCKERB("), "{f}");
    }
    if let Some(f) = kerb_file("ifc4") {
        assert!(!f.contains("IFCKERB"), "IFC 4 has no IfcKerb");
        assert!(f.contains("=IFCBUILDINGELEMENTPROXY("));
        assert!(
            f.contains(",'Kerb',") && f.contains(".USERDEFINED.);"),
            "{f}"
        );
    }
}
