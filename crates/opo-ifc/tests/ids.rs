//! Ids that last: elements keep their GlobalIds when others are added, removed or reordered
//! (opo-rs#118).

use std::collections::BTreeMap;
use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Free, Hosted, Info, Options, Wall};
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

fn info(key: &str) -> Info {
    Info {
        name: Some(key.into()),
        key: Some(key.into()),
        ..Info::default()
    }
}

/// Three walls "W1".."W3", each with a door "D1".."D3", and a slab "S1". `order` lists the
/// walls to write, by number, in the order given.
fn written(order: &[usize]) -> String {
    let lib = Library::new(&fixtures());
    let ctx = Context::default();
    let wall_t = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door_t = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let slab_t = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    let none = Map::new();
    let paths = [[[0, 0], [5, 0]], [[0, 3], [5, 3]], [[0, 6], [5, 6]]];
    let evaluated: Vec<_> = paths
        .iter()
        .map(|p| {
            let wall = wall_t
                .evaluate_in(&lib, &none, &map(json!({ "path": p })), None, &ctx)
                .unwrap();
            let door = door_t
                .evaluate_in(&lib, &none, &none, Some(&wall.provides().unwrap()), &ctx)
                .unwrap();
            (wall, door)
        })
        .collect();
    let slab = slab_t.evaluate_in(&lib, &none, &none, None, &ctx).unwrap();
    let walls: Vec<Wall<'_, '_>> = order
        .iter()
        .map(|&n| Wall {
            info: info(&format!("W{}", n + 1)),
            ..Wall::new(&evaluated[n].0)
        })
        .collect();
    let doors: Vec<Hosted<'_, '_>> = order
        .iter()
        .enumerate()
        .map(|(at, &n)| Hosted {
            info: info(&format!("D{}", n + 1)),
            ..Hosted::new(Placement::new(&evaluated[n].1, at, 2.0))
        })
        .collect();
    let free = [Free {
        info: info("S1"),
        ..Free::new(&slab, [0.0, 0.0])
    }];
    opo_ifc::write_all(&walls, &doors, &free, &Options::default()).unwrap()
}

/// The GlobalId of every entity that has a name, by the name's class and text.
fn ids(f: &str) -> BTreeMap<String, String> {
    f.lines()
        .filter_map(|l| {
            let (_, rest) = l.split_once('=')?;
            let (class, args) = rest.split_once("('")?;
            let (gid, args) = args.split_once("',$,'")?;
            let name = args.split_once('\'')?.0;
            // Only the elements the test names (W1, D2, S1…); others share their names.
            let b = name.as_bytes();
            (b.len() == 2 && b[0].is_ascii_uppercase() && b[1].is_ascii_digit()).then_some(())?;
            Some((format!("{class} {name}"), gid.to_string()))
        })
        .collect()
}

/// Every GlobalId in the file (the first 22-character string of an entity followed by a
/// comma, in an entity that has one).
fn all_ids(f: &str) -> Vec<String> {
    let mut v: Vec<String> = f
        .lines()
        .filter_map(|l| {
            let (_, rest) = l.split_once("('")?;
            let gid = rest.get(..22)?;
            (rest[22..].starts_with("',") && !gid.contains([' ', '\'', ',']))
                .then(|| gid.to_string())
        })
        .collect();
    v.sort();
    v
}

#[test]
fn elements_keep_their_ids_when_walls_are_reordered() {
    let first = written(&[0, 1, 2]);
    let ids_first = ids(&first);
    for name in ["IFCWALL W1", "IFCDOOR D2", "IFCSLAB S1"] {
        assert!(ids_first.contains_key(name), "{name}: {ids_first:?}");
    }
    let again = written(&[2, 0, 1]);
    assert_eq!(ids(&again), ids_first, "every named element keeps its id");
    assert_eq!(
        all_ids(&again),
        all_ids(&first),
        "openings, relations and property sets keep theirs too"
    );
}

#[test]
fn the_others_keep_their_ids_when_the_first_wall_and_its_door_go() {
    let first = written(&[0, 1, 2]);
    let without = written(&[1, 2]);
    let (before, after) = (ids(&first), ids(&without));
    assert!(!after.contains_key("IFCWALL W1") && !after.contains_key("IFCDOOR D1"));
    for (name, id) in &after {
        assert_eq!(before.get(name), Some(id), "{name}");
    }
    assert!(after.contains_key("IFCWALL W3") && after.contains_key("IFCSLAB S1"));
    // Everything that is left was there before: nothing new appears.
    let before_all = all_ids(&first);
    assert!(all_ids(&without).iter().all(|id| before_all.contains(id)));
}

#[test]
fn without_keys_ids_follow_the_place_in_the_list() {
    // The old behaviour stays for callers that give no key.
    let lib = Library::new(&fixtures());
    let wall_t = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let wall = wall_t
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let f = opo_ifc::write(&[&wall], &[], &Options::default()).unwrap();
    let line = f.lines().find(|l| l.contains("=IFCWALL(")).unwrap();
    assert!(line.contains(&opo_ifc::global_id("opo", "wall/0")));
}

#[test]
fn two_elements_with_one_key_are_an_error() {
    let lib = Library::new(&fixtures());
    let slab_t = lib
        .load(&fixtures().join("library/templates/IfcSlab"))
        .unwrap();
    let slab = slab_t
        .evaluate_in(&lib, &Map::new(), &Map::new(), None, &Context::default())
        .unwrap();
    let twice = Free {
        info: info("S1"),
        ..Free::new(&slab, [0.0, 0.0])
    };
    let err =
        opo_ifc::write_all(&[], &[], &[twice.clone(), twice], &Options::default()).unwrap_err();
    assert!(err.0.contains("\"S1\""), "{err}");
}
