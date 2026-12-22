//! Screw-shaped parts (a revolve with a rise) as advanced B-reps (proposal 0054).

use std::path::PathBuf;

use opo_engine::{Context, Library};
use opo_ifc::Free;
use serde_json::Map;

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

#[test]
fn a_curved_stair_is_written_with_smooth_faces_and_says_so() {
    let lib = Library::new(&fixtures());
    let stair = lib
        .load(&fixtures().join("examples/curves/arc-stair"))
        .unwrap();
    let ev = stair
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let f = opo_ifc::write_all(
        &[],
        &[],
        &[Free::new(&ev, [0.0, 0.0])],
        &opo_ifc::Options::default(),
    )
    .unwrap();
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(PathBuf::from(dir).join("screw.ifc"), &f).unwrap();
    }
    assert!(f.contains("=IFCADVANCEDBREP("), "a screw part is a B-rep");
    assert!(
        f.contains("IFCBSPLINESURFACEWITHKNOTS(")
            || f.contains("IFCRATIONALBSPLINESURFACEWITHKNOTS(")
    );
    // The header says what is approximated, and by how much.
    let header = f
        .lines()
        .find(|l| l.starts_with("FILE_DESCRIPTION"))
        .unwrap();
    assert!(
        header.contains("approximated by cubic B-spline faces"),
        "{header}"
    );
    assert!(header.contains(" mm from the true helix"), "{header}");
}
