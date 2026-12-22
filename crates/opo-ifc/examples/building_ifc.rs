//! A small two-storey building in one IFC file, to test the writer as a whole:
//! `building_ifc BUILD_DIR OUT.ifc`, with BUILD_DIR the library's `build` folder.
//! Walls with a door and windows, a slab, a stair, a roof and rooms, on two storeys.

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Free, Hosted, Info, Options, Room, Storey, Wall};
use serde_json::{Map, Value, json};

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let build = PathBuf::from(&a[0]);
    let lib = Library::new(&build);
    let obj = |id: &str| lib.load(&build.join("library/objects").join(id)).unwrap();
    let tpl = |id: &str| lib.load(&build.join("library/templates").join(id)).unwrap();
    let none = Map::new();
    let level = |z: f64| Context {
        level_elevation: z,
        ..Context::default()
    };
    let (ground, first) = (level(0.0), level(3.0));
    let wall_t = obj("wall-block");
    let door_t = obj("door-single-swing");
    let window_t = obj("window-casement");
    let slab_t = tpl("IfcSlab");
    let stair_t = obj("stair-straight");
    let roof_t = obj("roof-pitched");

    // Walls round a 8 x 6 m footprint, and one partition, on each storey.
    let corners = [[0, 0], [8, 0], [8, 6], [0, 6], [0, 0]];
    let mut walls = Vec::new();
    let mut storey_of = Vec::new();
    for (s, ctx) in [&ground, &first].into_iter().enumerate() {
        for c in corners.windows(2) {
            walls.push(
                wall_t
                    .evaluate_in(&lib, &none, &map(json!({"path": [c[0], c[1]]})), None, ctx)
                    .unwrap(),
            );
            storey_of.push(s);
        }
    }
    walls.push(
        wall_t
            .evaluate_in(
                &lib,
                &none,
                &map(json!({"path": [[4, 0], [4, 6]]})),
                None,
                &ground,
            )
            .unwrap(),
    );
    storey_of.push(0);
    // Doors and windows: wall index, distance along.
    let hosts: Vec<_> = walls.iter().map(|w| w.provides().unwrap()).collect();
    let door = door_t
        .evaluate_in(&lib, &none, &none, Some(&hosts[0]), &ground)
        .unwrap();
    let door_in = door_t
        .evaluate_in(&lib, &none, &none, Some(&hosts[8]), &ground)
        .unwrap();
    let w1 = window_t
        .evaluate_in(&lib, &none, &none, Some(&hosts[1]), &ground)
        .unwrap();
    let w2 = window_t
        .evaluate_in(&lib, &none, &none, Some(&hosts[5]), &first)
        .unwrap();
    let w3 = window_t
        .evaluate_in(&lib, &none, &none, Some(&hosts[6]), &first)
        .unwrap();
    let placed = [
        (&door, 0usize, 2.0),
        (&door_in, 8, 2.5),
        (&w1, 1, 3.0),
        (&w2, 5, 3.0),
        (&w3, 6, 4.0),
    ];
    let outline = json!({"boundary": [[0, 0], [8, 0], [8, 6], [0, 6]]});
    let slab_ground = slab_t
        .evaluate_in(&lib, &none, &map(outline.clone()), None, &ground)
        .unwrap();
    let slab_first = slab_t
        .evaluate_in(&lib, &none, &map(outline.clone()), None, &first)
        .unwrap();
    let stair = stair_t
        .evaluate_in(&lib, &none, &none, None, &ground)
        .unwrap();
    let roof = roof_t
        .evaluate_in(
            &lib,
            &none,
            &map(outline),
            None,
            &Context {
                level_elevation: 6.0,
                ..Context::default()
            },
        )
        .unwrap();

    let wall_list: Vec<Wall> = walls
        .iter()
        .zip(&storey_of)
        .enumerate()
        .map(|(i, (w, s))| Wall {
            storey: *s,
            info: Info {
                key: Some(format!("wall-{i}")),
                ..Info::default()
            },
            ..Wall::new(w)
        })
        .collect();
    let hosted: Vec<Hosted> = placed
        .iter()
        .map(|(e, w, at)| Hosted::new(Placement::new(e, *w, *at)))
        .collect();
    let free = vec![
        Free::new(&slab_ground, [0.0, 0.0]),
        Free {
            storey: 1,
            ..Free::new(&slab_first, [0.0, 0.0])
        },
        Free {
            storey: 0,
            ..Free::new(&stair, [1.0, 1.0])
        },
        Free {
            storey: 1,
            height: 3.0,
            ..Free::new(&roof, [0.0, 0.0])
        },
    ];
    let square =
        |x: f64, y: f64, w: f64, h: f64| vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    let rooms = vec![
        Room {
            outline: square(0.1, 0.1, 3.8, 5.8),
            height: 2.7,
            predefined_type: Some("INTERNAL".into()),
            long_name: Some("Living room".into()),
            info: Info {
                name: Some("G01".into()),
                ..Info::default()
            },
            ..Room::default()
        },
        Room {
            outline: square(4.1, 0.1, 3.8, 5.8),
            holes: vec![square(5.0, 2.0, 0.4, 0.4)],
            height: 2.7,
            long_name: Some("Kitchen".into()),
            info: Info {
                name: Some("G02".into()),
                ..Info::default()
            },
            ..Room::default()
        },
        Room {
            outline: square(0.1, 0.1, 7.8, 5.8),
            height: 2.7,
            storey: 1,
            long_name: Some("Bedroom".into()),
            info: Info {
                name: Some("F01".into()),
                ..Info::default()
            },
            ..Room::default()
        },
    ];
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
    let file = opo_ifc::write_scene(&wall_list, &hosted, &free, &rooms, &options).unwrap();
    std::fs::write(&a[1], file).unwrap();
    println!("OK {}", a[1]);
}
