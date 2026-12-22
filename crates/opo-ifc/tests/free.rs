//! Objects that stand on their own: a slab, a column and a stair (opo-rs#118).

use std::path::PathBuf;

use opo_engine::{Context, Library, Object};
use opo_ifc::{Free, Info};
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

fn template(lib: &Library, name: &str) -> Object {
    lib.load(&fixtures().join("library/templates").join(name))
        .unwrap()
}

/// The beam template with its class changed to a column, for a vertical member (the library's
/// own column is not built yet).
fn column_template(lib: &Library) -> Object {
    let path = fixtures().join("library/templates/IfcBeam/object.ifcx");
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains("\"class\": \"IfcBeam\""));
    let text = text.replace("\"class\": \"IfcBeam\"", "\"class\": \"IfcColumn\"");
    lib.load_bytes("column", text.as_bytes()).unwrap()
}

fn count(f: &str, entity: &str) -> usize {
    f.matches(&format!("={entity}(")).count()
}

/// A slab of 6 × 4 m and 0.2 m, a column of 0.3 × 0.3 m and 2.8 m, and a stair.
fn written() -> String {
    written_with(opo_ifc::Options::default(), Info::default())
}

/// The same, with options and the column's name, description and tag.
fn written_with(options: opo_ifc::Options, column_info: Info) -> String {
    let lib = Library::new(&fixtures());
    let ctx = Context::default();
    let (slab_t, column_t, stair_t) = (
        template(&lib, "IfcSlab"),
        column_template(&lib),
        template(&lib, "IfcStair"),
    );
    let slab = slab_t
        .evaluate_in(
            &lib,
            &map(json!({"layers": [{"material": "reinforced_concrete", "thickness": 0.2}]})),
            &Map::new(),
            None,
            &ctx,
        )
        .unwrap();
    let column = column_t
        .evaluate_in(
            &lib,
            &map(json!({"width": 0.3, "depth": 0.3})),
            &map(json!({"path": [[0.0, 0.0, 0.0], [0.0, 0.0, 2.8]]})),
            None,
            &ctx,
        )
        .unwrap();
    let stair = stair_t
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &ctx)
        .unwrap();
    let free: Vec<Free<'_, '_>> = vec![
        Free::new(&slab, [0.0, 0.0]),
        Free {
            info: column_info,
            ..Free::new(&column, [1.0, 1.0])
        },
        Free {
            rotation: 90.0,
            ..Free::new(&stair, [2.0, 0.5])
        },
    ];
    let walls: Vec<opo_ifc::Wall<'_, '_>> = Vec::new();
    opo_ifc::write_all(&walls, &[], &free, &options).unwrap()
}

#[test]
fn a_slab_a_column_and_a_stair_are_written_as_elements_of_their_classes() {
    let f = written();
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(PathBuf::from(dir).join("free.ifc"), &f).unwrap();
    }
    assert_eq!(count(&f, "IFCSLAB"), 1);
    assert_eq!(count(&f, "IFCCOLUMN"), 1);
    assert_eq!(count(&f, "IFCSTAIR"), 1);
    // Each with its own type object, and all contained in the storey.
    assert_eq!(count(&f, "IFCSLABTYPE"), 1);
    assert_eq!(count(&f, "IFCCOLUMNTYPE"), 1);
    assert_eq!(count(&f, "IFCSTAIRTYPE"), 1);
    assert_eq!(count(&f, "IFCRELCONTAINEDINSPATIALSTRUCTURE"), 1);
    // The slab's one layer is 0.2 m deep; the column is 2.8 m high.
    assert!(
        f.contains("IFCEXTRUDEDAREASOLID(") && f.contains(",0.2);"),
        "{f}"
    );
    assert!(f.contains(",2.8);"), "{f}");
}

#[test]
fn free_objects_are_written_the_same_every_time() {
    assert_eq!(written(), written());
}

#[test]
fn names_descriptions_and_tags_come_from_the_application() {
    let options = opo_ifc::Options {
        site: "Plot 12".into(),
        building: "House \u{c4}".into(),
        ..Default::default()
    };
    let info = Info {
        name: Some("C1".into()),
        description: Some("Concrete column, grid B/2".into()),
        tag: Some("17".into()),
        key: None,
        ..Info::default()
    };
    let f = written_with(options, info);
    let column = f
        .lines()
        .find(|l| l.contains("=IFCCOLUMN("))
        .expect("a column");
    assert!(
        column.contains(",'C1','Concrete column, grid B/2',"),
        "{column}"
    );
    assert!(column.contains(",'17',"), "{column}");
    // The others keep the default name, an empty description and no tag.
    let slab = f.lines().find(|l| l.contains("=IFCSLAB(")).unwrap();
    assert!(slab.contains(",'Slab (class template) 1',$,"), "{slab}");
    assert!(f.contains("=IFCSITE(") && f.contains(",'Plot 12',"));
    assert!(f.contains(",'House \\X2\\00C4\\X0\\',"));
}

#[test]
fn a_name_does_not_change_the_global_id() {
    let id = |f: &str| {
        let line = f.lines().find(|l| l.contains("=IFCCOLUMN(")).unwrap();
        line.split('\'').nth(1).unwrap().to_string()
    };
    let named = Info {
        name: Some("C1".into()),
        ..Info::default()
    };
    assert_eq!(
        id(&written()),
        id(&written_with(opo_ifc::Options::default(), named))
    );
}

/// A column without plan symbols is drawn in plan by the outline of its solid (`FootPrint`),
/// and its footprint area is measured when its template lists it under `from_geometry`.
#[test]
fn a_column_without_symbols_gets_a_plan_footprint_and_its_area() {
    let lib = Library::new(&fixtures());
    let path = fixtures().join("library/templates/IfcBeam/object.ifcx");
    let text = std::fs::read_to_string(path)
        .unwrap()
        .replace("\"class\": \"IfcBeam\"", "\"class\": \"IfcColumn\"")
        .replacen(
            "\"OuterSurfaceArea\",",
            "\"GrossFootPrintArea\",\n\"NetFootPrintArea\",",
            1,
        );
    assert!(text.contains("\"GrossFootPrintArea\""));
    let column_t = lib.load_bytes("column", text.as_bytes()).unwrap();
    let column = column_t
        .evaluate_in(
            &lib,
            &map(json!({"width": 0.3, "depth": 0.5})),
            &map(json!({"path": [[0.0, 0.0, 0.0], [0.0, 0.0, 2.8]]})),
            None,
            &Context::default(),
        )
        .unwrap();
    assert!(
        column
            .plan_symbols(opo_ifc::Options::default().lod)
            .unwrap()
            .is_empty()
    );
    let free = [Free::new(&column, [1.0, 1.0])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    assert!(f.contains("'FootPrint','Curve2D'"), "{f}");
    assert_eq!(count(&f, "IFCGEOMETRICREPRESENTATIONSUBCONTEXT"), 3);
    for name in ["GrossFootPrintArea", "NetFootPrintArea"] {
        let head = format!("IFCQUANTITYAREA('{name}',$,$,");
        let v: f64 = f
            .split_once(&head)
            .and_then(|(_, r)| r.split(',').next()?.parse().ok())
            .unwrap_or_else(|| panic!("{name} missing:\n{f}"));
        assert!((v - 0.15).abs() < 1e-9, "{name} = {v}");
    }
}

/// A column's surface area and length are measured when its template lists them under
/// `from_geometry`: two caps of 0.3 × 0.5 m and four sides of 2.8 m.
#[test]
fn a_column_gets_its_surface_area_and_length() {
    let lib = Library::new(&fixtures());
    let path = fixtures().join("library/templates/IfcBeam/object.ifcx");
    let text = std::fs::read_to_string(path)
        .unwrap()
        .replace("\"class\": \"IfcBeam\"", "\"class\": \"IfcColumn\"")
        .replacen(
            "\"OuterSurfaceArea\",",
            "\"Length\",\n\"OuterSurfaceArea\",\n\"TotalSurfaceArea\",",
            1,
        );
    let column_t = lib.load_bytes("column", text.as_bytes()).unwrap();
    let column = column_t
        .evaluate_in(
            &lib,
            &map(json!({"width": 0.3, "depth": 0.5})),
            &map(json!({"path": [[0.0, 0.0, 0.0], [0.0, 0.0, 2.8]]})),
            None,
            &Context::default(),
        )
        .unwrap();
    let free = [Free::new(&column, [1.0, 1.0])];
    let f = opo_ifc::write_all(&[], &[], &free, &opo_ifc::Options::default()).unwrap();
    let value = |class: &str, name: &str| -> f64 {
        let head = format!("{class}('{name}',$,$,");
        f.split_once(&head)
            .and_then(|(_, r)| r.split(',').next()?.parse().ok())
            .unwrap_or_else(|| panic!("{name} missing:\n{f}"))
    };
    let expected = 2.0 * 0.15 + 2.0 * (0.3 + 0.5) * 2.8;
    for name in [
        "OuterSurfaceArea",
        "GrossSurfaceArea",
        "NetSurfaceArea",
        "TotalSurfaceArea",
    ] {
        if f.contains(&format!("IFCQUANTITYAREA('{name}'")) {
            assert!(
                (value("IFCQUANTITYAREA", name) - expected).abs() < 1e-9,
                "{name}"
            );
        }
    }
    assert!((value("IFCQUANTITYAREA", "OuterSurfaceArea") - expected).abs() < 1e-9);
    assert!((value("IFCQUANTITYLENGTH", "Length") - 2.8).abs() < 1e-9);
}

#[test]
fn properties_the_application_adds_are_in_property_sets() {
    use opo_ifc::{Property, PropertyValue};
    let prop = |set: &str, name: &str, value| Property {
        set: set.into(),
        name: name.into(),
        value,
    };
    let info = Info {
        properties: vec![
            prop("Project", "Supplier", PropertyValue::Text("Acme".into())),
            prop("Project", "Cover", PropertyValue::Length(0.035)),
            prop("Project", "Rake", PropertyValue::Angle(180.0)),
            prop("Project", "Count", PropertyValue::Integer(4)),
            prop("Project", "Ratio", PropertyValue::Real(0.5)),
            prop("Project", "Precast", PropertyValue::Bool(true)),
            prop("Other", "Note", PropertyValue::Text("x".into())),
        ],
        ..Info::default()
    };
    let f = written_with(opo_ifc::Options::default(), info);
    for want in [
        "IFCPROPERTYSINGLEVALUE('Supplier',$,IFCLABEL('Acme'),$)",
        "IFCPROPERTYSINGLEVALUE('Cover',$,IFCLENGTHMEASURE(0.035),$)",
        "IFCPROPERTYSINGLEVALUE('Count',$,IFCINTEGER(4),$)",
        "IFCPROPERTYSINGLEVALUE('Precast',$,IFCBOOLEAN(.T.),$)",
        "IFCPROPERTYSINGLEVALUE('Note',$,IFCLABEL('x'),$)",
    ] {
        assert!(f.contains(want), "missing {want}");
    }
    let rake = f.lines().find(|l| l.contains("'Rake'")).unwrap();
    assert!(rake.contains("IFCPLANEANGLEMEASURE(3.14159"), "{rake}");
    assert_eq!(count(&f, "IFCPROPERTYSET"), 2 + base_sets());
    // The two sets define the column.
    assert!(f.contains("'Project'") && f.contains("'Other'"));
}

/// Property sets the column has without the application's.
fn base_sets() -> usize {
    count(&written(), "IFCPROPERTYSET")
}
