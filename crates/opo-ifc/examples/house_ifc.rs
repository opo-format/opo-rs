//! An example house in one IFC file: `house_ifc BUILD_DIR OUT.ifc`, with BUILD_DIR the
//! library's `build` folder. Two storeys, layered walls, slabs with the stair opening, a
//! pitched roof with the walls ending at its underside, a stair with a railing, doors, windows,
//! a curtain wall, a kitchen, a bathroom and named rooms.
//!
//! Every object is a library object at its own settings; this file only says where each one
//! stands. Walls are one solid each, their layers hatches (decisions 0028 and 0031).

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Free, Hosted, Info, Options, Room, Storey, Wall};
use serde_json::{Map, Value, json};

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn named(name: &str) -> Info {
    Info {
        name: Some(name.into()),
        ..Info::default()
    }
}

/// The roof's slope, and how far it stands out past the wall axes.
const ANGLE: f64 = 30.0;
const OVERHANG: f64 = 0.3;
/// Underside of the roof above the eaves line (its layers, square to the slope, drop from the
/// top; docs/applications/walls-under-roofs.md in the standard).
const EAVES_UNDERSIDE: f64 = 2.5785;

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
    let ctxs = [&ground, &first];

    let outer_t = obj("wall-brick-cavity");
    let inner_t = obj("wall-stud-partition");
    let door_t = obj("door-single-swing");
    let double_t = obj("door-double-swing");
    let casement_t = obj("window-casement");
    let fixed_t = obj("window-fixed");
    let slab_t = tpl("IfcSlab");
    let stair_t = obj("stair-straight");
    let roof_t = obj("roof-pitched");
    let curtain_t = obj("curtain-wall-stick");
    let kitchen_t = obj("kitchen-run");
    let wc_t = obj("sanitary-wc");
    let basin_t = obj("sanitary-washbasin");
    let bath_t = obj("sanitary-bathtub");
    let bed_t = obj("furniture-bed");
    let sofa_t = obj("furniture-sofa");
    let table_t = obj("furniture-table");

    // ---- Walls: (template, storey, path, extra values, extra inputs, name) ------------------
    // The footprint is 10 x 7 m, counter-clockwise, so the inside is to the left of each path.
    // Under the eaves (south and north) the wall ends on a plane; at the gables (east and west)
    // on a line up to the ridge.
    let tan = ANGLE.to_radians().tan();
    let at_axis = EAVES_UNDERSIDE + OVERHANG * tan;
    let ridge = at_axis + 3.5 * tan;
    let eaves = json!({
        "top_face_on": true,
        "top_face_height": at_axis,
        "top_face_slope_along": 0.0,
        "top_face_slope_across": ANGLE,
    });
    let gable = json!({"top_line": [[0.0, at_axis], [3.5, ridge], [7.0, at_axis]]});
    let ext = |v: Value| {
        let mut m = map(v);
        m.insert("is_external".into(), json!(true));
        m
    };
    struct Spec<'a> {
        t: &'a opo_engine::Object,
        storey: usize,
        values: Map<String, Value>,
        inputs: Map<String, Value>,
        name: &'a str,
    }
    let mut specs: Vec<Spec> = Vec::new();
    // Ground: south wall in two parts (the curtain wall fills the west part), east, north, west.
    for (t, s, path, values, extra, name) in [
        (
            &outer_t,
            0,
            json!([[5, 0], [10, 0]]),
            ext(json!({})),
            json!({}),
            "South wall, kitchen",
        ),
        (
            &outer_t,
            0,
            json!([[10, 0], [10, 7]]),
            ext(json!({})),
            json!({}),
            "East wall",
        ),
        (
            &outer_t,
            0,
            json!([[10, 7], [0, 7]]),
            ext(json!({})),
            json!({}),
            "North wall",
        ),
        (
            &outer_t,
            0,
            json!([[0, 7], [0, 0]]),
            ext(json!({})),
            json!({}),
            "West wall",
        ),
        (
            &inner_t,
            0,
            json!([[5, 0], [5, 7]]),
            map(json!({})),
            json!({}),
            "Partition, living room",
        ),
        (
            &inner_t,
            0,
            json!([[5, 4], [10, 4]]),
            map(json!({})),
            json!({}),
            "Partition, bathroom",
        ),
        (
            &outer_t,
            1,
            json!([[0, 0], [10, 0]]),
            ext(eaves.clone()),
            json!({}),
            "South wall, first floor",
        ),
        (
            &outer_t,
            1,
            json!([[10, 0], [10, 7]]),
            ext(json!({})),
            gable.clone(),
            "East wall, first floor",
        ),
        (
            &outer_t,
            1,
            json!([[10, 7], [0, 7]]),
            ext(eaves.clone()),
            json!({}),
            "North wall, first floor",
        ),
        (
            &outer_t,
            1,
            json!([[0, 7], [0, 0]]),
            ext(json!({})),
            gable.clone(),
            "West wall, first floor",
        ),
        (
            &inner_t,
            1,
            json!([[5, 0], [5, 7]]),
            map(json!({})),
            json!({}),
            "Partition, bedrooms",
        ),
    ] {
        let mut inputs = map(json!({"path": path}));
        inputs.extend(map(extra));
        specs.push(Spec {
            t,
            storey: s,
            values,
            inputs,
            name,
        });
    }
    let walls: Vec<_> = specs
        .iter()
        .map(|s| {
            s.t.evaluate_in(&lib, &s.values, &s.inputs, None, ctxs[s.storey])
                .unwrap()
        })
        .collect();
    let hosts: Vec<_> = walls.iter().map(|w| w.provides().unwrap()).collect();
    // Indices: 0 south kitchen, 1 east, 2 north, 3 west, 4 living partition, 5 bathroom
    // partition, 6 south F, 7 east F, 8 north F, 9 west F, 10 bedroom partition.

    // ---- Doors and windows -----------------------------------------------------------------
    macro_rules! on {
        ($t:expr, $wall:expr, $values:expr) => {
            $t.evaluate_in(
                &lib,
                &map($values),
                &none,
                Some(&hosts[$wall]),
                ctxs[specs[$wall].storey],
            )
            .unwrap()
        };
    }
    let entrance = on!(door_t, 0, json!({}));
    let kitchen_door = on!(door_t, 4, json!({}));
    let bathroom_door = on!(door_t, 5, json!({}));
    let patio = on!(double_t, 1, json!({}));
    let win_kitchen = on!(casement_t, 0, json!({}));
    let win_east = on!(fixed_t, 1, json!({"width": 1.0}));
    let win_bath = on!(
        casement_t,
        2,
        json!({"width": 0.8, "sill_height": 1.2, "height": 0.8})
    );
    let win_living = on!(casement_t, 2, json!({}));
    let win_west = on!(casement_t, 3, json!({}));
    let f_south1 = on!(casement_t, 6, json!({}));
    let f_south2 = on!(casement_t, 6, json!({}));
    let f_north1 = on!(casement_t, 8, json!({}));
    let f_north2 = on!(casement_t, 8, json!({}));
    let f_west = on!(casement_t, 9, json!({}));
    let f_door1 = on!(door_t, 10, json!({}));
    let placed: Vec<(&opo_engine::Evaluated<'_>, usize, f64, &str)> = vec![
        (&entrance, 0, 1.2, "Entrance door"),
        (&win_kitchen, 0, 3.8, "Kitchen window"),
        (&patio, 1, 1.4, "Patio door"),
        (&win_east, 1, 5.2, "Bathroom side window"),
        (&win_bath, 2, 1.8, "Bathroom window"),
        (&win_living, 2, 7.4, "Living room window"),
        (&win_west, 3, 3.5, "West window"),
        (&kitchen_door, 4, 2.0, "Kitchen door"),
        (&bathroom_door, 5, 2.5, "Bathroom door"),
        (&f_south1, 6, 2.5, "Bedroom 1 window"),
        (&f_south2, 6, 7.5, "Bedroom 2 window"),
        (&f_north1, 8, 2.5, "Bedroom 2 window, north"),
        (&f_north2, 8, 7.5, "Bedroom 1 window, north"),
        (&f_west, 9, 3.5, "Gable window"),
        (&f_door1, 10, 2.0, "Bedroom door"),
    ];
    let hosted: Vec<Hosted> = placed
        .iter()
        .map(|(e, w, at, name)| Hosted {
            info: named(name),
            ..Hosted::new(Placement::new(e, *w, *at))
        })
        .collect();

    // ---- Slabs, roof, stair, curtain wall --------------------------------------------------
    let foot = json!([[0, 0], [10, 0], [10, 7], [0, 7]]);
    let slab_ground = slab_t
        .evaluate_in(&lib, &none, &map(json!({"boundary": foot})), None, &ground)
        .unwrap();
    // The stair rises along the north wall of the living room; the upper slab is open above it.
    let hole = json!([[0.4, 5.6], [4.85, 5.6], [4.85, 6.6], [0.4, 6.6]]);
    let slab_first = slab_t
        .evaluate_in(
            &lib,
            &none,
            &map(json!({"boundary": foot, "holes": [hole]})),
            None,
            &first,
        )
        .unwrap();
    let stair = stair_t
        .evaluate_in(
            &lib,
            &map(json!({"going_mode": "fixed", "going": 0.26})),
            &none,
            None,
            &ground,
        )
        .unwrap();
    let roof_outline = json!([
        [-OVERHANG, -OVERHANG],
        [10.0 + OVERHANG, -OVERHANG],
        [10.0 + OVERHANG, 7.0 + OVERHANG],
        [-OVERHANG, 7.0 + OVERHANG]
    ]);
    let roof = roof_t
        .evaluate_in(
            &lib,
            &none,
            &map(json!({"boundary": roof_outline})),
            None,
            &level(6.0),
        )
        .unwrap();
    let curtain = curtain_t
        .evaluate_in(
            &lib,
            &none,
            &map(json!({"surface": {"baseline": [[0, 0], [5, 0]], "base": 0, "top": 3}})),
            None,
            &ground,
        )
        .unwrap();

    // ---- Kitchen, bathroom, bedroom -------------------------------------------------------
    let kitchen = kitchen_t
        .evaluate_in(&lib, &map(json!({"run_length": 3.0})), &none, None, &ground)
        .unwrap();
    let wc = wc_t.evaluate_in(&lib, &none, &none, None, &ground).unwrap();
    let basin = basin_t
        .evaluate_in(&lib, &none, &none, None, &ground)
        .unwrap();
    let bath = bath_t
        .evaluate_in(&lib, &none, &none, None, &ground)
        .unwrap();
    let bed = bed_t.evaluate_in(&lib, &none, &none, None, &first).unwrap();
    let sofa = sofa_t
        .evaluate_in(&lib, &none, &none, None, &ground)
        .unwrap();
    let table = table_t
        .evaluate_in(&lib, &none, &none, None, &ground)
        .unwrap();

    let at = |o, x, y, rot, storey, name: &str| Free {
        rotation: rot,
        storey,
        info: named(name),
        ..Free::new(o, [x, y])
    };
    let free = vec![
        Free {
            info: named("Ground floor slab"),
            ..Free::new(&slab_ground, [0.0, 0.0])
        },
        Free {
            storey: 1,
            info: named("First floor slab"),
            ..Free::new(&slab_first, [0.0, 0.0])
        },
        Free {
            storey: 1,
            height: 3.0,
            info: named("Roof"),
            ..Free::new(&roof, [0.0, 0.0])
        },
        at(&stair, 0.5, 6.1, 0.0, 0, "Stair"),
        at(&curtain, 0.0, 0.0, 0.0, 0, "Curtain wall, living room"),
        at(&kitchen, 5.2, 0.15, 0.0, 0, "Kitchen"),
        at(&wc, 9.2, 6.85, 180.0, 0, "WC"),
        at(&basin, 7.2, 6.85, 180.0, 0, "Washbasin"),
        at(&bath, 5.9, 4.15, 0.0, 0, "Bath"),
        at(&sofa, 2.5, 1.2, 0.0, 0, "Sofa"),
        at(&table, 2.5, 3.5, 0.0, 0, "Dining table"),
        at(&bed, 3.0, 3.0, 0.0, 1, "Bed"),
    ];

    // ---- Rooms ------------------------------------------------------------------------------
    let square =
        |x: f64, y: f64, w: f64, h: f64| vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    let room = |name: &str, long: &str, outline, storey: usize, kind: &str| Room {
        outline,
        height: 2.7,
        storey,
        predefined_type: Some(kind.into()),
        long_name: Some(long.into()),
        info: named(name),
        ..Room::default()
    };
    let rooms = vec![
        room(
            "G01",
            "Living room",
            square(0.1, 0.1, 4.8, 6.8),
            0,
            "INTERNAL",
        ),
        room("G02", "Kitchen", square(5.1, 0.1, 4.8, 3.8), 0, "INTERNAL"),
        room("G03", "Bathroom", square(5.1, 4.1, 4.8, 2.8), 0, "INTERNAL"),
        Room {
            // The stair opening is not part of the room.
            holes: vec![vec![[0.4, 5.6], [4.85, 5.6], [4.85, 6.6], [0.4, 6.6]]],
            ..room(
                "F01",
                "Bedroom 1",
                square(0.1, 0.1, 4.8, 6.8),
                1,
                "INTERNAL",
            )
        },
        room(
            "F02",
            "Bedroom 2",
            square(5.1, 0.1, 4.8, 6.8),
            1,
            "INTERNAL",
        ),
    ];

    let wall_list: Vec<Wall> = walls
        .iter()
        .zip(&specs)
        .map(|(w, s)| Wall {
            storey: s.storey,
            info: Info {
                name: Some(s.name.into()),
                ..Info::default()
            },
            ..Wall::new(w)
        })
        .collect();
    let options = Options {
        project: "Example house".into(),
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
