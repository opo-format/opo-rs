//! Connection points of a distribution element: `opo::ports` as `IfcDistributionPort`
//! nested in the element, at the port's position and turned with the element (spec §4.9a).

use std::path::PathBuf;

use opo_engine::{Context, Library};
use opo_ifc::{Free, Options, Schema};
use serde_json::Map;

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

/// The pipe fitting template (a bend), turned a quarter turn about the vertical, standing at
/// (2, 3), 2.5 m above the storey.
fn written(schema: Schema) -> String {
    let lib = Library::new(&fixtures());
    let fitting_t = lib
        .load(&fixtures().join("library/templates/IfcPipeFitting"))
        .unwrap();
    let fitting = fitting_t
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let mut free = Free::new(&fitting, [2.0, 3.0]).with_rotation(90.0);
    free.height = 2.5;
    opo_ifc::write_all(&[], &[], &[free], &Options::new().with_schema(schema)).unwrap()
}

#[test]
fn each_port_is_a_nested_distribution_port_with_its_flow_direction_and_type() {
    for schema in [Schema::Ifc4, Schema::Ifc4x3] {
        let f = written(schema);
        let ports: Vec<&str> = f
            .lines()
            .filter(|l| l.contains("=IFCDISTRIBUTIONPORT("))
            .collect();
        // A bend has two ports: the branch is there only for a tee.
        assert_eq!(ports.len(), 2, "{f}");
        assert!(
            ports.iter().all(|p| p.contains(".SOURCEANDSINK.,.PIPE.")),
            "{ports:?}"
        );
        // One relationship nests them all in the fitting.
        assert_eq!(f.matches("=IFCRELNESTS(").count(), 1, "{f}");
        let rel = f.lines().find(|l| l.contains("=IFCRELNESTS(")).unwrap();
        assert_eq!(rel.matches('#').count(), 2 + ports.len(), "{rel}");
    }
}

#[test]
fn a_port_stands_where_the_element_stands_and_points_out_of_it() {
    let f = written(Schema::Ifc4x3);
    // The template is a bend. Port 1 is at the origin of the fitting pointing along -x:
    // turned a quarter turn about the vertical and moved to (2, 3, 2.5) it points along -y.
    // Port 2 is at the end of the bend, (0.075, -0.075) from the first one, pointing along -x
    // after the turn.
    assert!(f.contains("IFCCARTESIANPOINT((2.0,3.0,2.5))"), "{f}");
    assert!(f.contains("IFCDIRECTION((0.0,-1.0,0.0))"), "{f}");
    assert!(f.contains("IFCCARTESIANPOINT((1.925,3.075,2.5))"), "{f}");
    assert!(f.contains("IFCDIRECTION((-1.0,0.0,0.0))"), "{f}");
}
