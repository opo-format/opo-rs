//! A wall with a top line is written as IFC (proposal 0019): the solid under the line, and
//! quantities from it.

use std::path::PathBuf;

use opo_engine::Library;
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

#[test]
fn a_gable_wall_is_written_with_quantities_of_its_true_shape() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("examples/walls/top-line-wall"))
        .unwrap();
    let options = opo_ifc::Options::default();
    let w = wall
        .evaluate_in(
            &lib,
            &Map::new(),
            &map(json!({"path": [[0, 0], [6, 0]], "top_line": [[0, 3], [3, 4.5], [6, 3]]})),
            None,
            &options.context,
        )
        .unwrap();
    let f = opo_ifc::write(&[&w], &[], &options).unwrap();
    assert_eq!(f.matches("=IFCWALL(").count(), 1);
    // Height is the highest point, and the volume the gable's: 22.5 m2 x 0.23 m.
    assert!(f.contains("IFCQUANTITYLENGTH('Height',$,$,4.5"), "height");
    assert!(
        f.lines()
            .any(|l| l.contains("'NetVolume'") && l.contains("5.175")),
        "volume"
    );
}

#[test]
fn a_wall_on_a_ramp_is_written_with_its_tallest_section_as_height() {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("examples/walls/top-line-wall"))
        .unwrap();
    let options = opo_ifc::Options::default();
    let w = wall
        .evaluate_in(
            &lib,
            &Map::new(),
            &map(json!({"path": [[0, 0], [6, 0]], "top_line": [[0, 3], [3, 4.5], [6, 3]], "bottom_line": [[0, 0], [6, 1]]})),
            None,
            &options.context,
        )
        .unwrap();
    let f = opo_ifc::write(&[&w], &[], &options).unwrap();
    assert_eq!(f.matches("=IFCWALL(").count(), 1);
    // The tallest section is 4 m (4.5 m at the middle, the underside at 0.5 m there), and the
    // volume is 19.5 m2 x 0.23 m.
    assert!(f.contains("IFCQUANTITYLENGTH('Height',$,$,4"), "height");
    assert!(
        f.lines()
            .any(|l| l.contains("'NetVolume'") && l.contains("4.485")),
        "volume"
    );
}
