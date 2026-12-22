//! Rooms written as `IfcSpace` (opo-rs#242).

use opo_ifc::{Info, Options, Room, Storey};

fn square(x: f64, y: f64, s: f64) -> Vec<[f64; 2]> {
    vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]]
}

fn room() -> Room {
    Room {
        outline: square(0.0, 0.0, 4.0),
        // A column, listed the other way round.
        holes: vec![square(1.0, 1.0, 0.5).into_iter().rev().collect()],
        height: 2.5,
        storey: 1,
        predefined_type: Some("INTERNAL".into()),
        long_name: Some("Living room".into()),
        info: Info {
            name: Some("101".into()),
            key: Some("room-101".into()),
            ..Info::default()
        },
        ..Room::default()
    }
}

fn written(rooms: &[Room]) -> String {
    let options = Options {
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
    };
    opo_ifc::write_scene(&[], &[], &[], rooms, &options).unwrap()
}

#[test]
fn a_room_is_a_space_below_its_storey_with_its_quantities() {
    let f = written(&[room()]);
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(std::path::PathBuf::from(dir).join("room.ifc"), &f).unwrap();
    }
    assert_eq!(f.matches("=IFCSPACE(").count(), 1);
    let space = f.lines().find(|l| l.contains("=IFCSPACE(")).unwrap();
    assert!(space.contains(",'101',$,$,"), "{space}");
    assert!(
        space.contains("'Living room',.ELEMENT.,.INTERNAL.,$);"),
        "{space}"
    );
    // The floor with its hole, pulled up by the height.
    assert_eq!(f.matches("=IFCARBITRARYPROFILEDEFWITHVOIDS(").count(), 1);
    assert!(f.contains("=IFCEXTRUDEDAREASOLID("));
    // 4 x 4 less 0.5 x 0.5 = 15.75 m2; 2.5 m high.
    assert!(f.contains("IFCQUANTITYAREA('NetFloorArea',$,$,15.75,$)"));
    assert!(f.contains("IFCQUANTITYAREA('GrossFloorArea',$,$,16.0,$)"));
    assert!(f.contains("IFCQUANTITYVOLUME('NetVolume',$,$,39.375,$)"));
    assert!(f.contains("IFCQUANTITYLENGTH('NetPerimeter',$,$,18.0,$)"));
    assert!(f.contains("'Qto_SpaceBaseQuantities'"));
    // On the first storey, aggregated, not contained.
    let id_of = |l: &str| l.split('=').next().unwrap().to_string();
    let (space_id, storey_id) = (
        id_of(space),
        id_of(
            f.lines()
                .find(|l| l.contains("=IFCBUILDINGSTOREY(") && l.contains("'First'"))
                .unwrap(),
        ),
    );
    let rel = f
        .lines()
        .find(|l| l.contains("=IFCRELAGGREGATES(") && l.contains(&format!(",{storey_id},(")))
        .expect("the storey aggregates the room");
    assert!(rel.contains(&format!("({space_id})")), "{rel}");
    assert!(!f.contains("IFCRELCONTAINEDINSPATIALSTRUCTURE"));
}

#[test]
fn the_same_rooms_give_the_same_file_and_a_bad_room_is_refused() {
    assert_eq!(written(&[room()]), written(&[room()]));
    let mut flat = room();
    flat.height = 0.0;
    let options = Options::default();
    assert!(opo_ifc::write_scene(&[], &[], &[], &[flat], &options).is_err());
    let mut high = room();
    high.storey = 7;
    assert!(opo_ifc::write_scene(&[], &[], &[], &[high], &options).is_err());
}
