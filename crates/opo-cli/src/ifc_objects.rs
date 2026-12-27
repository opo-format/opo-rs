//! `opo ifc-objects BUILT_ROOT -o OUT_DIR [--schema ifc4|ifc4x3] [--lod low|medium|high] [--variants] [--free] [ID...]`:
//! every built library object (or the ones named) written as IFC, to test the writer against the
//! library. Each object is written at its defaults; `--variants` also once for every other
//! option of each choice and every switch turned over. An object that is hosted is put in a
//! wall, the others stand free (`--free` stands hosted ones free too, their parts then listed
//! below them as for a free object). Each wall type is written with a door and a window.
//! `FILE.vol` beside each file holds the engine's volume of the object, to compare with the
//! IFC volume. Prints `OK` or `FAIL` for each file; fails when one cannot be written.

use std::path::PathBuf;

use opo_engine::{Context, Library, Placement};
use opo_ifc::{Free, Hosted, Wall};
use serde_json::{Map, Value, json};

pub fn run(args: &[String]) -> Result<bool, String> {
    let (mut build, mut out, mut ids) = (None::<PathBuf>, None::<PathBuf>, Vec::<String>::new());
    let (mut schema, mut all, mut free_all) = (opo_ifc::Schema::default(), false, false);
    let mut lod = opo_ifc::Options::default().lod;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-o" => out = Some(it.next().ok_or("-o needs a folder")?.into()),
            "--schema" => {
                schema = match it.next().map(String::as_str) {
                    Some("ifc4x3") => opo_ifc::Schema::Ifc4x3,
                    Some("ifc4") => opo_ifc::Schema::Ifc4,
                    _ => return Err("--schema must be ifc4x3 or ifc4".into()),
                }
            }
            "--lod" => {
                lod = match it.next().map(String::as_str) {
                    Some("low") => opo_model::Lod::Low,
                    Some("medium") => opo_model::Lod::Medium,
                    Some("high") => opo_model::Lod::High,
                    _ => return Err("--lod must be low, medium or high".into()),
                }
            }
            "--variants" => all = true,
            "--free" => free_all = true,
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if build.is_none() => build = Some(s.into()),
            s => ids.push(s.to_owned()),
        }
    }
    let build = build.ok_or("ifc-objects needs the built library folder")?;
    let out = out.ok_or("ifc-objects needs -o OUT_DIR")?;
    let options = || opo_ifc::Options::new().with_schema(schema).with_lod(lod);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let lib = Library::new(&build);
    let objects = build.join("library/objects");
    if ids.is_empty() {
        ids = std::fs::read_dir(&objects)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        ids.sort();
    }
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
        match opo_ifc::write_all(&ws, &hs, &[], &options()) {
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
        let hosted = t.definition().host.is_some() && !free_all;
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
                let opts = options();
                let vol: f64 = ev
                    .model(opts.lod)
                    .map(|p| {
                        // Parts set into each other share space: counted once, as the file's
                        // quantities count it.
                        let bodies: Vec<&opo_recipe::exact::Body> =
                            p.iter().map(|x| &x.body).collect();
                        opo_recipe::exact::union_shares(&bodies)
                            .map(|s| s.iter().sum())
                            .unwrap_or_else(|| bodies.iter().map(|b| b.volume()).sum())
                    })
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
    Ok(!failed)
}
