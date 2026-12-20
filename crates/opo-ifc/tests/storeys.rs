//! A building of two storeys: each with a slab, a column, and a wall with a door; a stair on
//! the first (opo-rs#118).

use std::collections::BTreeMap;
use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Free, Hosted, Options, Storey, Wall};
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

fn options() -> Options {
    Options {
        storeys: vec![
            Storey {
                name: "Ground".into(),
                elevation: 0.0,
            },
            Storey {
                name: "First".into(),
                elevation: 3.0,
            },
        ],
        ..Options::default()
    }
}

fn written() -> String {
    let lib = Library::new(&fixtures());
    let templates = fixtures().join("library/templates");
    let wall_t = lib.load(&templates.join("IfcWall")).unwrap();
    let slab_t = lib.load(&templates.join("IfcSlab")).unwrap();
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let stair_t = lib.load(&templates.join("IfcStair")).unwrap();
    let beam = std::fs::read_to_string(templates.join("IfcBeam/object.ifcx")).unwrap();
    let column_t = lib
        .load_bytes(
            "column",
            beam.replace("\"class\": \"IfcBeam\"", "\"class\": \"IfcColumn\"")
                .as_bytes(),
        )
        .unwrap();
    let none = Map::new();
    let layers = map(json!({"layers": [{"material": "reinforced_concrete", "thickness": 0.2}]}));
    let path = map(json!({"path": [[0.0, 0.0, 0.0], [0.0, 0.0, 2.8]]}));
    let column_values = map(json!({"width": 0.3, "depth": 0.3}));

    let mut wall_ev = Vec::new();
    let mut doors = Vec::new();
    let mut slabs = Vec::new();
    let mut columns = Vec::new();
    for elevation in [0.0, 3.0] {
        let ctx = Context {
            level_elevation: elevation,
            ..Context::default()
        };
        let wall = wall_t
            .evaluate_in(
                &lib,
                &none,
                &map(json!({"path": [[0, 0], [5, 0]]})),
                None,
                &ctx,
            )
            .unwrap();
        let host = wall.provides().unwrap();
        doors.push(
            door_t
                .evaluate_in(&lib, &none, &none, Some(&host), &ctx)
                .unwrap(),
        );
        wall_ev.push(wall);
        slabs.push(
            slab_t
                .evaluate_in(&lib, &layers, &none, None, &ctx)
                .unwrap(),
        );
        columns.push(
            column_t
                .evaluate_in(&lib, &column_values, &path, None, &ctx)
                .unwrap(),
        );
    }
    let stair = stair_t
        .evaluate_in(&lib, &none, &none, None, &Context::default())
        .unwrap();
    let walls: Vec<Wall<'_, '_>> = wall_ev
        .iter()
        .enumerate()
        .map(|(storey, w)| Wall {
            storey,
            ..Wall::new(w)
        })
        .collect();
    let objects = [
        Hosted::new(Placement::new(&doors[0], 0, 2.0)),
        Hosted::new(Placement::new(&doors[1], 1, 2.0)),
    ];
    let mut free = Vec::new();
    for storey in 0..2 {
        free.push(Free {
            storey,
            ..Free::new(&slabs[storey], [0.0, 0.0])
        });
        free.push(Free {
            storey,
            ..Free::new(&columns[storey], [1.0, 1.0])
        });
    }
    free.push(Free::new(&stair, [4.0, 1.0]));
    opo_ifc::write_all(&walls, &objects, &free, &options()).unwrap()
}

/// The entities of a file by number: `(class, arguments)`.
fn entities(f: &str) -> BTreeMap<String, (String, String)> {
    f.lines()
        .filter_map(|l| {
            let (id, rest) = l.strip_prefix('#')?.split_once('=')?;
            let (class, args) = rest.split_once('(')?;
            Some((format!("#{id}"), (class.to_string(), args.to_string())))
        })
        .collect()
}

/// The classes of the elements contained in each storey, by the storey's name.
fn contents(f: &str) -> BTreeMap<String, Vec<String>> {
    let e = entities(f);
    let mut out = BTreeMap::new();
    for (class, args) in e.values() {
        if class != "IFCRELCONTAINEDINSPATIALSTRUCTURE" {
            continue;
        }
        let rest = args.split_once(",$,$,$,(").unwrap().1;
        let (list, rest) = rest.split_once("),").unwrap();
        let storey = rest.trim_end_matches(");");
        let name = e[storey].1.split(',').nth(2).unwrap().trim_matches('\'');
        let classes = list.split(',').map(|id| e[id].0.clone()).collect();
        out.insert(name.to_string(), classes);
    }
    out
}

fn count(classes: &[String], class: &str) -> usize {
    classes.iter().filter(|c| *c == class).count()
}

#[test]
fn two_storeys_hold_their_own_elements() {
    let f = written();
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(PathBuf::from(dir).join("storeys.ifc"), &f).unwrap();
    }
    assert_eq!(f.matches("=IFCBUILDINGSTOREY(").count(), 2);
    assert!(f.contains("'Ground',$,$,#") && f.contains("'First',$,$,#"));
    assert!(f.contains(",.ELEMENT.,0.0);") && f.contains(",.ELEMENT.,3.0);"));
    let c = contents(&f);
    for storey in ["Ground", "First"] {
        let here = &c[storey];
        for class in ["IFCSLAB", "IFCCOLUMN", "IFCWALL", "IFCDOOR"] {
            assert_eq!(count(here, class), 1, "{storey} {class}: {here:?}");
        }
    }
    assert_eq!(count(&c["Ground"], "IFCSTAIR"), 1);
    assert_eq!(count(&c["First"], "IFCSTAIR"), 0);
    // The second storey's elements are placed relative to it: one storey placement at 3 m.
    assert_eq!(f.matches("IFCCARTESIANPOINT((0.,0.,3.0))").count(), 1);
}

#[test]
fn a_storey_that_does_not_exist_is_an_error() {
    let lib = Library::new(&fixtures());
    let slab_t = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    let slab = slab_t
        .evaluate(&lib, &Map::new(), &Map::new(), None)
        .unwrap();
    let free = [Free {
        storey: 2,
        ..Free::new(&slab, [0.0, 0.0])
    }];
    let err = opo_ifc::write_all(&[], &[], &free, &options()).unwrap_err();
    assert!(err.0.contains("storey 2"), "{err}");
}
