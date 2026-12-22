//! A room of four walls with two doors, one flipped, written as IFC (opo-rs#70).

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_model::Lod;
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

/// The room's file, written twice to show it is the same.
fn room(options: &opo_ifc::Options) -> (String, String) {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let none = Map::new();
    let corners = [[0, 0], [5, 0], [5, 4], [0, 4], [0, 0]];
    let walls: Vec<_> = corners
        .windows(2)
        .map(|c| {
            wall.evaluate_in(
                &lib,
                &none,
                &map(json!({"path": [c[0], c[1]]})),
                None,
                &options.context,
            )
            .unwrap()
        })
        .collect();
    let host = |i: usize| walls[i].provides().unwrap();
    let a = door
        .evaluate_in(&lib, &none, &none, Some(&host(0)), &options.context)
        .unwrap();
    let flip = map(json!({"flip": {"x": "right", "y": "back"}}));
    let b = door
        .evaluate_in(&lib, &flip, &none, Some(&host(1)), &options.context)
        .unwrap();
    let refs: Vec<_> = walls.iter().collect();
    let placed = [Placement::new(&a, 0, 1.5), Placement::new(&b, 1, 2.0)];
    (
        opo_ifc::write(&refs, &placed, options).unwrap(),
        opo_ifc::write(&refs, &placed, options).unwrap(),
    )
}

fn count(f: &str, entity: &str) -> usize {
    f.matches(&format!("={entity}(")).count()
}

#[test]
fn a_room_is_written_with_its_walls_doors_and_openings() {
    let options = opo_ifc::Options {
        context: Context {
            level_elevation: 3.0,
            ..Context::default()
        },
        lod: Lod::High,
        ..Default::default()
    };
    let (f, again) = room(&options);
    assert_eq!(f, again, "the same scene gives the same file");
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(PathBuf::from(dir).join("room.ifc"), &f).unwrap();
    }
    assert!(f.starts_with("ISO-10303-21;\n") && f.ends_with("END-ISO-10303-21;\n"));
    assert!(f.contains("FILE_SCHEMA(('IFC4X3_ADD2'));"));
    assert_eq!(count(&f, "IFCWALL"), 4);
    assert_eq!(count(&f, "IFCDOOR"), 2);
    assert_eq!(count(&f, "IFCOPENINGELEMENT"), 2);
    assert_eq!(count(&f, "IFCRELVOIDSELEMENT"), 2);
    assert_eq!(count(&f, "IFCRELFILLSELEMENT"), 2);
    assert_eq!(count(&f, "IFCRELCONTAINEDINSPATIALSTRUCTURE"), 1);
    assert!(
        f.contains(",.DOOR.,.SINGLE_SWING_LEFT.,$);"),
        "the door's predefined type"
    );
    // One type object for the four walls (same variant), one for the two doors, each related
    // to all its occurrences, and both declared by the project.
    assert_eq!(count(&f, "IFCWALLTYPE"), 1);
    assert_eq!(count(&f, "IFCDOORTYPE"), 1);
    assert_eq!(count(&f, "IFCRELDEFINESBYTYPE"), 2);
    assert_eq!(count(&f, "IFCRELDECLARES"), 1);
    assert!(f.contains("IFCDOORTYPE(") && f.contains(",.DOOR.,.NOTDEFINED.,$,$);"));
    // The two doors turn the other way, so their type does not say which.
    let mut related: Vec<usize> = f
        .lines()
        .filter(|l| l.contains("=IFCRELDEFINESBYTYPE("))
        .map(|l| {
            let list = l.split(",(").nth(1).and_then(|r| r.split(')').next());
            list.map_or(0, |r| r.split(',').count())
        })
        .collect();
    related.sort();
    assert_eq!(related, [2, 4], "doors and walls related to their types");
    // The walls' quantities (`opo::ifc.quantities`): length, width and height of each.
    assert_eq!(count(&f, "IFCELEMENTQUANTITY"), 4);
    assert!(f.contains("=IFCQUANTITYLENGTH('Length',$,$,5.0,$);"));
    assert!(f.contains("=IFCQUANTITYLENGTH('Length',$,$,4.0,$);"));
    assert!(f.contains("=IFCQUANTITYLENGTH('Height',$,$,3.0,$);"));
    assert!(f.contains("'Qto_WallBaseQuantities',$,$,("));
    assert!(f.contains("IFCBUILDINGSTOREY(") && f.contains(",.ELEMENT.,3.0);"));
    assert!(
        f.contains("'OPO_Parameters'"),
        "parameters in their property set"
    );
    // Every GlobalId is different.
    let ids: Vec<&str> = f
        .lines()
        .filter_map(|l| l.split_once("('").and_then(|(_, r)| r.get(..22)))
        .filter(|id| id.len() == 22 && !id.contains(['\'', ',', ' ']))
        .collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert!(ids.len() > 20 && unique.len() == ids.len(), "{ids:?}");
    // Another seed, other ids, the same geometry.
    let other = room(&opo_ifc::Options {
        seed: "another project".into(),
        ..options.clone()
    })
    .0;
    assert_ne!(f, other);
    assert_eq!(f.lines().count(), other.lines().count());
}

#[test]
fn a_door_has_its_overall_size_and_operation_type() {
    let (f, _) = room(&opo_ifc::Options::default());
    // The door's `frame_height`/`frame_width` and its flip-dependent operation type.
    let doors: Vec<&str> = f.lines().filter(|l| l.contains("=IFCDOOR(")).collect();
    assert_eq!(doors.len(), 2);
    assert!(
        doors.iter().all(|l| !l.contains(",$,$,.DOOR.,")),
        "no door is left without its size: {doors:?}"
    );
    assert!(
        doors[0].contains(",.DOOR.,.SINGLE_SWING_LEFT.,$);"),
        "{}",
        doors[0]
    );
    assert!(
        doors[1].contains(",.DOOR.,.SINGLE_SWING_RIGHT.,$);"),
        "{}",
        doors[1]
    );
    let size: Vec<f64> = doors[0]
        .rsplit_once(",.DOOR.")
        .and_then(|(head, _)| {
            let parts: Vec<&str> = head.rsplit(',').take(2).collect();
            parts.iter().map(|p| p.parse().ok()).collect()
        })
        .unwrap();
    assert!(size.iter().all(|v| *v > 0.5 && *v < 3.0), "{size:?}");
    assert!(f.contains("IFCDOORTYPE(") && f.contains(",.DOOR.,.NOTDEFINED.,$,$);"));
}

#[test]
fn an_ifc4_file_holds_the_same_content_as_the_ifc43_file() {
    let (f43, _) = room(&opo_ifc::Options::default());
    let (f4, _) = room(&opo_ifc::Options {
        schema: opo_ifc::Schema::Ifc4,
        ..Default::default()
    });
    assert!(f43.contains("FILE_SCHEMA(('IFC4X3_ADD2'));"));
    assert!(f4.contains("FILE_SCHEMA(('IFC4'));"));
    assert_eq!(
        f43.replace("FILE_SCHEMA(('IFC4X3_ADD2'));", "FILE_SCHEMA(('IFC4'));"),
        f4,
        "only the schema name differs"
    );
}
