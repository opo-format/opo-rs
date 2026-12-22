//! Write every built library object as IFC, to test the writer against the library:
//! `library_ifc BUILD_DIR OUT_DIR [ID...]`, with BUILD_DIR the library's `build` folder.
//! Each object is written at its defaults; with `OPO_IFC_ALL=1` also once for every other
//! option of each choice and every switch turned over. An object that is hosted is put in a
//! wall, the others stand free. Each wall type is written with a door and a window.
//! `OPO_FREE=1` stands every object free, hosted ones too (their parts are then listed below
//! them as for a free object). `FILE.vol` beside each file holds the engine's volume of the object, to compare. Prints
//! `OK` or `FAIL` for each file and exits 1 when one fails to be written.

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Free, Hosted, Wall};
use serde_json::{Map, Value, json};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let build = PathBuf::from(&a[0]);
    let out = PathBuf::from(&a[1]);
    std::fs::create_dir_all(&out).unwrap();
    let lib = Library::new(&build);
    let objects = build.join("library/objects");
    let mut ids: Vec<String> = a[2..].to_vec();
    if ids.is_empty() {
        ids = std::fs::read_dir(&objects)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        ids.sort();
    }
    let all = std::env::var_os("OPO_IFC_ALL").is_some();
    let mut failed = false;
    let wall_t = lib.load(&build.join("library/templates/IfcWall")).unwrap();
    let none = Map::new();
    let ctx = Context::default();
    let wall = wall_t
        .evaluate_in(
            &lib,
            &none,
            &json!({"path": [[0, 0], [8, 0]]})
                .as_object()
                .unwrap()
                .clone(),
            None,
            &ctx,
        )
        .unwrap();
    // Each wall type with a door and a window in it.
    for id in ids.iter().filter(|i| i.starts_with("wall-")) {
        let wt = lib.load(&objects.join(id)).unwrap();
        let w = wt
            .evaluate_in(
                &lib,
                &none,
                &json!({"path": [[0, 0], [8, 0]]})
                    .as_object()
                    .unwrap()
                    .clone(),
                None,
                &ctx,
            )
            .unwrap();
        let door = lib.load(&objects.join("door-single-swing")).unwrap();
        let win = lib.load(&objects.join("window-casement")).unwrap();
        let host = w.provides().unwrap();
        let d = door
            .evaluate_in(&lib, &none, &none, Some(&host), &ctx)
            .unwrap();
        let v = win
            .evaluate_in(&lib, &none, &none, Some(&host), &ctx)
            .unwrap();
        let ws = [Wall::new(&w)];
        let hs = [
            Hosted::new(Placement::new(&d, 0, 2.0)),
            Hosted::new(Placement::new(&v, 0, 5.5)),
        ];
        match opo_ifc::write_all(&ws, &hs, &[], &opo_ifc::Options::default()) {
            Ok(s) => {
                std::fs::write(out.join(format!("wallscene-{id}.ifc")), s).unwrap();
                println!("OK wallscene {id}");
            }
            Err(e) => {
                failed = true;
                println!("FAIL wallscene {id}: {e}");
            }
        }
    }
    for id in ids {
        let t = match lib.load(&objects.join(&id)) {
            Ok(t) => t,
            Err(e) => {
                failed = true;
                println!("FAIL {id} load: {e}");
                continue;
            }
        };
        let hosted = t.definition().host.is_some() && std::env::var_os("OPO_FREE").is_none();
        let mut variants: Vec<(String, Map<String, Value>)> = vec![("default".into(), Map::new())];
        for p in t.parameters().into_iter().filter(|_| all) {
            if p.kind == "choice" {
                for o in &p.options {
                    if p.default.as_str() != Some(o.as_str()) {
                        variants.push((
                            format!("{}={}", p.name, o),
                            json!({ p.name.clone(): o }).as_object().unwrap().clone(),
                        ));
                    }
                }
            } else if p.kind == "boolean" {
                if let Some(b) = p.default.as_bool() {
                    variants.push((
                        format!("{}={}", p.name, !b),
                        json!({ p.name.clone(): !b }).as_object().unwrap().clone(),
                    ));
                }
            }
        }
        for (n, (name, values)) in variants.iter().enumerate() {
            let file = out.join(format!("{id}__{n:02}.ifc"));
            let host = wall.provides().ok();
            let res = (|| -> Result<String, String> {
                let ev = t
                    .evaluate_in(
                        &lib,
                        values,
                        &none,
                        if hosted { host.as_ref() } else { None },
                        &ctx,
                    )
                    .map_err(|e| format!("evaluate: {e}"))?;
                let opts = opo_ifc::Options::default();
                let vol: f64 = ev
                    .model(opts.lod)
                    .map(|p| p.iter().map(|x| x.body.volume()).sum())
                    .unwrap_or(f64::NAN);
                std::fs::write(out.join(format!("{id}__{n:02}.vol")), format!("{vol}")).unwrap();
                if hosted {
                    let w = [Wall::new(&wall)];
                    let h = [Hosted::new(Placement::new(&ev, 0, 3.0))];
                    opo_ifc::write_all(&w, &h, &[], &opts)
                } else {
                    let f = [Free::new(&ev, [0.0, 0.0])];
                    opo_ifc::write_all(&[], &[], &f, &opts)
                }
                .map_err(|e| format!("write: {e}"))
            })();
            match res {
                Ok(s) => {
                    std::fs::write(&file, s).unwrap();
                    println!("OK {id} {n:02} {name} hosted={hosted}");
                }
                Err(e) => {
                    failed = true;
                    println!("FAIL {id} {n:02} {name}: {e}");
                }
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
