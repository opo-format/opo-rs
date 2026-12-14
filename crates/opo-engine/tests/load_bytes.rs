//! Loading an object held in memory (opo-rs#72).

use std::io::Write;
use std::path::PathBuf;

use opo_engine::Library;
use opo_model::Lod;
use serde_json::Map;

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

/// A zip in memory with the given entries.
fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        w.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[test]
fn a_type_loads_from_a_package_or_its_ifcx_alone() {
    let lib = Library::new(&fixtures());
    let folder = fixtures().join("examples/door/single-swing-door");
    let ifcx = std::fs::read(folder.join("object.ifcx")).unwrap();
    let from_folder = lib.load(&folder).unwrap();
    let from_ifcx = lib.load_bytes("door.ifcx", &ifcx).unwrap();
    let from_package = lib
        .load_bytes("door.opo", &zip(&[("object.ifcx", &ifcx)]))
        .unwrap();
    let none = Map::new();
    let model = |o: &opo_engine::Object| {
        let e = o.evaluate(&lib, &none, &none, None).unwrap();
        format!("{:?}", e.model(Lod::High).unwrap())
    };
    assert_eq!(from_folder.parameters(), from_ifcx.parameters());
    assert_eq!(from_folder.parameters(), from_package.parameters());
    assert_eq!(model(&from_folder), model(&from_ifcx));
    assert_eq!(model(&from_folder), model(&from_package));
}

#[test]
fn bad_bytes_are_errors_that_name_their_source() {
    let lib = Library::new(&fixtures());
    let e = lib
        .load_bytes("empty.opo", &zip(&[("readme.txt", b"hi")]))
        .unwrap_err();
    assert!(e.0.contains("empty.opo: no object.ifcx"), "{e}");
    let e = lib.load_bytes("bad.ifcx", b"{ not json").unwrap_err();
    assert!(e.0.contains("bad.ifcx"), "{e}");
    assert!(lib.load_bytes("bin", &[0xff, 0xfe]).is_err());
}
