//! An example house in one IFC file: `house_ifc BUILD_DIR HOUSE.json OUT.ifc [ifc4]`, with BUILD_DIR
//! the library's `build` folder and HOUSE.json the house (`examples/house/house.json`). The
//! file is IFC 4.3; a fourth argument `ifc4` writes IFC 4 instead.
//!
//! The house is a list of library objects, each at its own settings, and where each stands:
//! layered walls (one solid each, their layers hatches: decisions 0028 and 0031), doors and
//! windows in them, slabs (one with the stair opening), a pitched roof with the walls ending at
//! its underside, a stair, a curtain wall, a kitchen, a bathroom and named rooms. This file
//! reads the list and writes the IFC; it adds nothing of its own.

use std::path::PathBuf;

use opo_engine::{Context, Evaluated, Library, Object, Placement};
use opo_ifc::{Free, Hosted, Info, Options, Room, Storey, Wall};
use serde_json::{Map, Value};

fn obj(v: &Value, key: &str) -> Map<String, Value> {
    v.get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn named(v: &Value) -> Info {
    match v.get("name").and_then(Value::as_str) {
        Some(name) => Info::new().with_name(name),
        None => Info::new(),
    }
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn index(v: &Value, key: &str) -> usize {
    v.get(key).and_then(Value::as_u64).unwrap_or(0) as usize
}

fn point(v: &Value) -> [f64; 2] {
    let p = |i: usize| v.get(i).and_then(Value::as_f64).unwrap_or(0.0);
    [p(0), p(1)]
}

fn ring(v: &Value) -> Vec<[f64; 2]> {
    v.as_array()
        .map(|a| a.iter().map(point).collect())
        .unwrap_or_default()
}

/// A slab that names the objects that open it (`opened_by`: places in `free`, from 0) gets
/// the stair's own cut (proposal 0068): the engine's `resolve_slab_cuts` runs on a small scene
/// of the slab and its openers, and the holes it finds are written into the slab's `holes`.
fn cut_slabs(house: &mut Value, build: &std::path::Path) {
    let free = house["free"].as_array().cloned().unwrap_or_default();
    let storeys = house["storeys"].as_array().cloned().unwrap_or_default();
    for (i, slab) in free.iter().enumerate() {
        let Some(openers) = slab.get("opened_by").and_then(Value::as_array) else {
            continue;
        };
        let level = |e: &Value| {
            e.get("level")
                .and_then(Value::as_f64)
                .unwrap_or_else(|| storeys[index(e, "storey")]["elevation"].as_f64().unwrap())
        };
        let mut objects = Vec::new();
        let mut opened_by = Vec::new();
        for (n, o) in openers.iter().filter_map(Value::as_u64).enumerate() {
            let e = &free[o as usize];
            let mut object = serde_json::json!({
                "folder": e["folder"], "values": e.get("values").cloned().unwrap_or_default(),
                "at": e["at"], "angle": e.get("rotation").cloned().unwrap_or(0.0.into()),
                "elevation": 0.0,
                "slab_cut": {"upper": {"mode": "auto"}},
            });
            if let Some(extra) = e.get("slab_cut") {
                object["slab_cut"] = extra.clone();
            }
            objects.push(object);
            opened_by.push(serde_json::json!({"object": n, "level": "upper"}));
        }
        let mut scene = serde_json::json!({
            "root": build,
            "elements": [{"folder": slab["folder"], "inputs": slab["inputs"], "opened_by": opened_by}],
            "objects": objects,
            "context": {"level_elevation": level(&free[openers[0].as_u64().unwrap() as usize]), "level_height": 3.0},
        });
        let cuts = opo_engine::resolve_slab_cuts(&mut scene).unwrap_or_else(|e| panic!("{e}"));
        for w in &cuts.warnings {
            eprintln!("warning: {w}");
        }
        let holes = scene["elements"][0]["inputs"]["holes"].clone();
        house["free"][i]["inputs"]["holes"] = holes.clone();
        // The same holes as plain rings (straight edges), for the rooms and for the pictures.
        let rings: Vec<Value> = holes
            .as_array()
            .into_iter()
            .flatten()
            .map(|h| {
                let mut pts = vec![h["start"].clone()];
                for seg in h["segments"].as_array().into_iter().flatten() {
                    pts.push(seg["line"]["to"].clone());
                }
                pts.pop();
                Value::Array(pts)
            })
            .collect();
        if let Some(first) = rings.first() {
            house["free"][i]["opening"] = first.clone();
        }
        // A room that names the slab (`opening_of`) leaves out the same holes.
        for room in house["rooms"].as_array_mut().into_iter().flatten() {
            if room.get("opening_of").and_then(Value::as_u64) != Some(i as u64) {
                continue;
            }
            let rings = rings.clone();
            room["holes"] = Value::Array(rings);
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let build = PathBuf::from(&a[0]);
    let mut house: Value = serde_json::from_str(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    cut_slabs(&mut house, &build);
    // OPO_RESOLVED_HOUSE=FILE writes the house with its slab cuts worked out, for the pictures.
    if let Some(path) = std::env::var_os("OPO_RESOLVED_HOUSE") {
        std::fs::write(path, serde_json::to_string_pretty(&house).unwrap()).unwrap();
    }
    let lib = Library::new(&build);
    // Each object type is read once, however many times the building uses it.
    let loaded = std::cell::RefCell::new(std::collections::HashMap::<String, Object>::new());
    let load = |v: &Value| -> Object {
        let folder = v["folder"].as_str().unwrap();
        loaded
            .borrow_mut()
            .entry(folder.to_owned())
            .or_insert_with(|| lib.load(&build.join(folder)).unwrap())
            .clone()
    };
    let list = |k: &str| house[k].as_array().cloned().unwrap_or_default();
    let storeys: Vec<Storey> = list("storeys")
        .iter()
        .map(|s| Storey::new(s["name"].as_str().unwrap(), num(s, "elevation").unwrap()))
        .collect();
    let level = |z: f64| Context::new().with_level_elevation(z);
    let storey_level = |s: usize| level(storeys[s].elevation);
    // The storey a wall is evaluated and joined on: `join_storey` when it has one (an upper wall
    // that meets a wall running up through the floor), else its own.
    let join_of = |s: &Value| {
        s.get("join_storey")
            .map_or_else(|| index(s, "storey"), |_| index(s, "join_storey"))
    };

    // Walls.
    let wall_specs = list("walls");
    let wall_types: Vec<Object> = wall_specs.iter().map(load).collect();
    let walls: Vec<Evaluated<'_>> = wall_specs
        .iter()
        .zip(&wall_types)
        .map(|(s, t)| {
            t.evaluate_in(
                &lib,
                &obj(s, "values"),
                &obj(s, "inputs"),
                None,
                &storey_level(join_of(s)),
            )
            .unwrap_or_else(|e| panic!("wall {}: {e}", s["name"]))
        })
        .collect();
    let hosts: Vec<_> = walls.iter().map(|w| w.provides().unwrap()).collect();

    // Doors and windows.
    let hosted_specs = list("hosted");
    let hosted_types: Vec<Object> = hosted_specs.iter().map(load).collect();
    let hosted_evs: Vec<Evaluated<'_>> = hosted_specs
        .iter()
        .zip(&hosted_types)
        .map(|(s, t)| {
            let w = index(s, "wall");
            t.evaluate_in(
                &lib,
                &obj(s, "values"),
                &Map::new(),
                Some(&hosts[w]),
                &storey_level(join_of(&wall_specs[w])),
            )
            .unwrap_or_else(|e| panic!("{}: {e}", s["name"]))
        })
        .collect();
    let hosted: Vec<Hosted> = hosted_specs
        .iter()
        .zip(&hosted_evs)
        .map(|(s, e)| {
            Hosted::new(
                Placement::new(e, index(s, "wall"), num(s, "at").unwrap())
                    .with_height(num(s, "height").unwrap_or(0.0)),
            )
            .with_info(named(s))
        })
        .collect();

    // Everything that stands on its own.
    let free_specs = list("free");
    let free_types: Vec<Object> = free_specs.iter().map(load).collect();
    // An object may name the objects that cut it (`cut_by`: places in `free`, from 0, proposal
    // 0062): they are evaluated first.
    let free_items: Vec<opo_engine::CutItem<'_>> = free_specs
        .iter()
        .zip(&free_types)
        .map(|(s, t)| {
            let z = num(s, "level").unwrap_or(storeys[index(s, "storey")].elevation);
            opo_engine::CutItem {
                object: t,
                values: obj(s, "values"),
                inputs: obj(s, "inputs"),
                cut_by: s
                    .get("cut_by")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|n| n.as_u64().map(|n| n as usize))
                            .collect()
                    })
                    .unwrap_or_default(),
                context: level(z),
                z,
            }
        })
        .collect();
    let free_evs: Vec<Evaluated<'_>> =
        opo_engine::evaluate_cut_items(&lib, &free_items).unwrap_or_else(|e| panic!("{e}"));
    let free: Vec<Free> = free_specs
        .iter()
        .zip(&free_evs)
        .map(|(s, e)| {
            Free::new(e, s.get("at").map(point).unwrap_or([0.0, 0.0]))
                .with_rotation(num(s, "rotation").unwrap_or(0.0))
                .with_height(num(s, "height").unwrap_or(0.0))
                .with_storey(index(s, "storey"))
                .with_info(named(s))
        })
        .collect();

    // Objects placed in a slab, covering or roof of the free objects (ceiling lights,
    // diffusers, sprinklers): `host` is the host's place in `free`.
    let area_specs = list("area_hosted");
    let area_types: Vec<Object> = area_specs.iter().map(load).collect();
    let area_evs: Vec<Evaluated<'_>> = area_specs
        .iter()
        .zip(&area_types)
        .map(|(s, t)| {
            let h = index(s, "host");
            let z = num(&free_specs[h], "level")
                .unwrap_or(storeys[index(&free_specs[h], "storey")].elevation);
            t.evaluate_in(
                &lib,
                &obj(s, "values"),
                &Map::new(),
                Some(&free_evs[h].provides().unwrap()),
                &level(z),
            )
            .unwrap_or_else(|e| panic!("{}: {e}", s["name"]))
        })
        .collect();
    let areas: Vec<opo_ifc::AreaHosted> = area_specs
        .iter()
        .zip(&area_evs)
        .map(|(s, e)| opo_ifc::AreaHosted {
            angle: num(s, "angle").unwrap_or(0.0),
            info: named(s),
            ..opo_ifc::AreaHosted::new(e, index(s, "host"), point(&s["at"]))
        })
        .collect();

    // Rooms.
    let rooms: Vec<Room> = list("rooms")
        .iter()
        .map(|r| {
            let room = Room::new(ring(&r["outline"]), 2.7)
                .with_holes(
                    r["holes"]
                        .as_array()
                        .map(|h| h.iter().map(ring).collect())
                        .unwrap_or_default(),
                )
                .with_storey(index(r, "storey"))
                .with_predefined_type("INTERNAL")
                .with_info(named(r));
            match r["long_name"].as_str() {
                Some(long_name) => room.with_long_name(long_name),
                None => room,
            }
        })
        .collect();

    let wall_list: Vec<Wall> = walls
        .iter()
        .zip(&wall_specs)
        .map(|(w, s)| {
            let wall = Wall::new(w)
                .with_storey(index(s, "storey"))
                .with_info(named(s));
            match s.get("join_storey") {
                Some(_) => wall.with_join_storey(join_of(s)),
                None => wall,
            }
        })
        .collect();
    let options = Options::new()
        .with_project(house["name"].as_str().unwrap_or("House"))
        .with_storeys(storeys)
        .with_schema(if a.get(3).is_some_and(|s| s == "ifc4") {
            opo_ifc::Schema::Ifc4
        } else {
            opo_ifc::Schema::Ifc4x3
        });
    let file =
        opo_ifc::write_scene_with_areas(&wall_list, &hosted, &free, &rooms, &areas, &options)
            .unwrap();
    std::fs::write(&a[2], file).unwrap();
    println!("OK {}", a[2]);
}
