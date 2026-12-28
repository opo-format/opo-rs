//! The `opo` command.

mod audit;
mod changes;
mod hosting;
mod ifc_objects;
mod sheet;
mod slab_cut;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use opo_check::{DirResolver, IfcTemplates, Options, check_dir};
use opo_ifcx::Document;

const USAGE: &str = "\
opo — tools for OPO objects (Open Parametric Object)

Usage:
  opo check [--root DIR] [--ifc FILE] [--sources] FOLDER...
  opo bake [--root DIR] [--base PATH] FOLDER...
  opo pack FOLDER [-o FILE]
  opo unpack FILE [-o FOLDER]
  opo build SOURCE... --library ROOT [--base PATH] [-o OUT] [--timestamp DATE] [--package]
  opo export FOLDER --base PATH --library ROOT -o SOURCE
  opo generate --library ROOT [--ifc DIR] [-o OUT] [--timestamp DATE] [CLASS...]
  opo ifc UML_DIR [-o OUT]
  opo catalogue --library ROOT [-o FILE.md]
  opo coverage --library ROOT --ifc DIR [-o FILE.md]
  opo compare FOLDER_A FOLDER_B [--ignore-generator]
  opo render FOLDER [--root DIR] [--view plan|model|elevation|section] [--axis x|y] [--representation ID]
             [--side front|back] [--scale N] [--values JSON] [--inputs JSON] [-o FILE.svg]
             [--in HOST_FOLDER [--at X] [--host-values JSON] [--host-inputs JSON]]
  opo scene SPEC.json [--view plan|ceiling|above|roof] [--cut-height M] [--beams] [-o FILE.svg]
  opo section SPEC.json [--axis x|y] [--at N | --side north|south|east|west|DEGREES] [--ground Z] [-o FILE.svg]
  opo exact SPEC.json [-o FILE.json|FILE.ifc] [--schema ifc4x3|ifc4]
  opo ifc-objects BUILT_ROOT -o OUT_DIR [--schema ifc4x3|ifc4] [--lod low|medium|high] [--variants] [--free] [ID...]
  opo fingerprint BUILT_ROOT [-o FILE.json] [OBJECT...]
  opo changes BEFORE.json AFTER.json [-o FILE.md]
  opo audit [--plans] [--sizes] [--pairs] [--drawings] [--lines] [--sections] [--plan-cuts] [--scenes] [--known FILE] BUILT_ROOT [OBJECT...]
  opo audit --floor SPEC.json

Commands:
  check   Validate unpacked object folders (object.ifcx + layers/): schema, names,
          evaluation of every type, option and variant, IFC names, baked geometry.
  bake    Run each object's recipe at its defaults and rewrite the baked fallback
          geometry in its object.ifcx (meshes, plan curves, void).
  pack    Write the .opo package of an object folder (default: <folder>.opo).
  unpack  Extract a .opo package (default: a folder named after the file).
  build   Compile YAML object sources (object.yaml + layers/*.yaml, proposal 0002) with the
          library's registries, bake the fallback geometry, and write
          <OUT>/<base>/object.ifcx + layers (or a .opo package with --package).
          The base defaults to library/<source path relative to ROOT>; OUT defaults
          to <ROOT>/build. Nested objects resolve under OUT.
  export  Convert an object folder (IFCX) into YAML sources; registry entries are
          merged into the library's references.yaml and styles/.
  generate
          Generate class templates from <ROOT>/templates/archetypes/*.yaml,
          <ROOT>/templates/classes.yaml and the IFC data in DIR (elements.json and
          psets.json, as written by 'opo ifc'; default <ROOT>/ifc), then build them
          like 'opo build' into <OUT>/library/templates/<Class> (default: every class).
  ifc     Read the IFC 4.3 element classes and property set templates from
          buildingSMART's UML sources (schemas/*.uml of IFC4.x-development) and write
          OUT/elements.json and OUT/psets.json (default OUT: .).
  catalogue
          Write the object catalogue (Markdown) from <ROOT>/objects/*/object.yaml,
          planned entries included, and report problems in the entries (exit 1).
  coverage
          Write the IFC coverage table (Markdown): every concrete IFC element class with
          its archetype, template, predefined types and library objects, from the IFC
          data in DIR, <ROOT>/templates/classes.yaml and <ROOT>/objects; exit 1 if the
          per-class table names a class that is not a concrete element class.
  ifc-objects
          Write every built library object (or the ones named) as an IFC file in OUT_DIR, with the
          engine's volume beside it (FILE.vol), at its defaults, or at every option with --variants.
          Prints OK or FAIL for each file; exits 1 when one cannot be written. Check the files
          with ci/validate_library_ifc.py.
  fingerprint
          Measure every built object at its defaults and at each option alone (3D volume,
          box and parts; plan box and lines) and write JSON. Quick: no overlap measuring.
  changes Compare two fingerprints (before and after a library change or an engine
          change) and list the existing objects that changed and by how much, as
          Markdown. Always exits 0 unless a file cannot be read; it ends with
          a last line CHANGED n (existing objects changed or removed).
  compare Compare two object folders (type node attributes, parameter order, baked
          parts, layer nodes); exit 1 on any difference.
  render  Draw an object as SVG: a hatched plan (default plan.medium at 1:50) or a
          shaded 3D view (model.medium). Values and inputs are JSON objects.
  scene   Draw the plan of a test scene: walls joined (decision 0026) with doors and
          windows placed in them (proposal 0004). SPEC.json:
          {\"root\": DIR, \"lod\": \"low|medium|high\", \"scale\": N,
           \"walls\": [{\"folder\": DIR, \"values\": {...}, \"inputs\": {\"path\": [...]}}, ...],
           \"objects\": [{\"folder\": DIR, \"values\": {...}, \"wall\": INDEX, \"at\": METRES}, ...]}
          An object's \"values\" may flip it: {\"flip\": {\"x\": \"right\", \"y\": \"back\"}}
          mirrors a door to hinge on the other side and swing to the back.
          An object with no \"wall\" and no \"element\" but \"at\": [x, y] (and \"angle\", degrees) stands
          on the floor, a fixture or a piece of furniture: the floor plan draws it where it stands.
          ('opo walls' is the same command.)
  exact   Build the same scene with the engine for applications and write its exact
          geometry as JSON: walls as one solid each with openings cut, layer areas, and
          each object's parts and plan symbols, all as NURBS curves and extrusions.
          SPEC.json as for 'scene' (each object may also give \"height\" above its wall's
          bottom and \"offset\" across it, in metres), plus an optional storey and plan cut:
          {\"context\": {\"level_elevation\": M, \"level_height\": M, \"cut_height\": M}}
          (default: a 3 m storey at 0, cut at 1.2 m). With -o FILE.ifc, write the scene as
          an IFC 4.3 file instead (walls, openings and objects, exact solids, property sets);
          --schema ifc4 writes IFC 4 (the same content, another schema name).
          \"elements\" (slabs, coverings, roofs: folder, values, inputs) may be added, and objects
          with \"element\" (a position in elements), \"at\": [x, y] and \"angle\" in degrees are
          placed in them and cut them by their void (proposal 0048; JSON output only).

Options:
  --root DIR   Folder that object ids 'opo-format.org/<path>' resolve under (default: .)
  --base PATH  Repository path of the object, used for baked node ids
               (default: the folder relative to --root)
  -o PATH      Output file or folder
  --ifc FILE   IFC 4.3 property template table (psets.json written by 'opo ifc'); without
               it the IFC name check is skipped
  -h, --help   Show this help
";

struct CheckArgs {
    root: PathBuf,
    ifc: Option<PathBuf>,
    /// `--sources`: list every value still to verify.
    sources: bool,
    folders: Vec<PathBuf>,
}

fn parse_check(args: &[String]) -> Result<CheckArgs, String> {
    let mut a = CheckArgs {
        root: PathBuf::from("."),
        ifc: None,
        sources: false,
        folders: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--root" => a.root = it.next().ok_or("--root needs a folder")?.into(),
            "--ifc" => a.ifc = Some(it.next().ok_or("--ifc needs a file")?.into()),
            "--sources" => a.sources = true,
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => a.folders.push(s.into()),
        }
    }
    if a.folders.is_empty() {
        return Err("check needs at least one object folder".into());
    }
    Ok(a)
}

fn check(args: &[String]) -> Result<bool, String> {
    let a = parse_check(args)?;
    let ifc = a.ifc.as_deref().map(IfcTemplates::read).transpose()?;
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: a.root.clone(),
    };
    let mut opts = Options::new(&resolver);
    if let Some(ifc) = ifc.as_ref() {
        opts = opts.with_ifc(ifc);
    }
    let mut all_ok = true;
    for f in &a.folders {
        let r = check_dir(Path::new(f), &opts);
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| f.display().to_string());
        let vols = if r.volume_checks > 0 {
            format!("; volume check {} cases", r.volume_checks)
        } else {
            String::new()
        };
        let verify = if r.to_verify.is_empty() {
            String::new()
        } else {
            format!(" ({} values to verify)", r.to_verify.len())
        };
        let warn = if r.warnings.is_empty() {
            String::new()
        } else {
            format!(" ({} warning(s))", r.warnings.len())
        };
        if r.ok() {
            println!("{name:<20} {:>3} cases{vols}: OK{verify}{warn}", r.cases);
        } else {
            all_ok = false;
            println!(
                "{name:<20} {:>3} cases{vols}: {} problem(s){verify}",
                r.cases,
                r.errors.len()
            );
            for e in &r.errors {
                println!("  - {e}");
            }
        }
        for w in &r.warnings {
            println!("  warning: {w}");
        }
        if a.sources {
            for v in &r.to_verify {
                println!("  to verify: {v}");
            }
        }
    }
    if ifc.is_none() {
        eprintln!("note: no IFC template table; IFC property names were not checked");
    }
    Ok(all_ok)
}

fn bake(args: &[String]) -> Result<bool, String> {
    let (mut root, mut base, mut folders) =
        (PathBuf::from("."), None::<String>, Vec::<PathBuf>::new());
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--root" => root = it.next().ok_or("--root needs a folder")?.into(),
            "--base" => base = Some(it.next().ok_or("--base needs a path")?.clone()),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => folders.push(s.into()),
        }
    }
    if folders.is_empty() {
        return Err("bake needs at least one object folder".into());
    }
    if base.is_some() && folders.len() > 1 {
        return Err("--base applies to one folder only".into());
    }
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: root.clone(),
    };
    let root_abs = root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()))?;
    for f in &folders {
        let file = f.join("object.ifcx");
        let mut doc = Document::read(&file).map_err(|e| e.to_string())?;
        let base = match &base {
            Some(b) => b.clone(),
            None => {
                let abs = f
                    .canonicalize()
                    .map_err(|e| format!("{}: {e}", f.display()))?;
                abs.strip_prefix(&root_abs)
                    .map_err(|_| {
                        format!(
                            "{} is not under --root {}; give --base",
                            f.display(),
                            root.display()
                        )
                    })?
                    .to_string_lossy()
                    .replace('\\', "/")
            }
        };
        let r = opo_build::bake(&mut doc, &resolver, &base)
            .map_err(|e| format!("{}: {e}", f.display()))?;
        std::fs::write(&file, doc.to_json()).map_err(|e| format!("{}: {e}", file.display()))?;
        println!(
            "{}: {} meshes, {} curves (replaced {} nodes)",
            f.display(),
            r.meshes,
            r.curves,
            r.removed
        );
    }
    Ok(true)
}

/// `FOLDER [-o FILE]` or `FILE [-o FOLDER]`.
fn in_out(args: &[String], what: &str) -> Result<(PathBuf, Option<PathBuf>), String> {
    let (mut input, mut out) = (None::<PathBuf>, None);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-o" => out = Some(it.next().ok_or("-o needs a path")?.into()),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if input.is_none() => input = Some(s.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    Ok((input.ok_or(format!("{what} needs an input"))?, out))
}

fn pack(args: &[String]) -> Result<bool, String> {
    let (dir, out) = in_out(args, "pack")?;
    let out = out.unwrap_or_else(|| {
        let name = dir
            .canonicalize()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_owned()))
            .unwrap_or_else(|| "object".into());
        PathBuf::from(name).with_extension("opo")
    });
    let n = opo_build::pack(&dir, &out).map_err(|e| e.to_string())?;
    println!("{}: {n} files", out.display());
    Ok(true)
}

fn unpack(args: &[String]) -> Result<bool, String> {
    let (file, out) = in_out(args, "unpack")?;
    let out = out.unwrap_or_else(|| file.with_extension(""));
    let n = opo_build::unpack(&file, &out).map_err(|e| e.to_string())?;
    println!("{}: {n} files", out.display());
    Ok(true)
}

fn render(args: &[String]) -> Result<bool, String> {
    let (mut root, mut view, mut rep, mut scale) =
        (PathBuf::from("."), "plan".to_owned(), None::<String>, 50.0);
    let (mut values, mut inputs, mut out, mut folder) = (
        None::<String>,
        None::<String>,
        None::<PathBuf>,
        None::<PathBuf>,
    );
    let (mut host, mut host_values, mut host_inputs, mut at) =
        (None::<PathBuf>, None::<String>, None::<String>, 0.0);
    let mut side = opo_render::Side::Front;
    let mut axis = 'x';
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = |what: &str| it.next().cloned().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "--root" => root = next("a folder")?.into(),
            "--view" => view = next("plan, model, elevation or section")?,
            "--axis" => {
                axis = match next("x or y")?.as_str() {
                    "x" => 'x',
                    "y" => 'y',
                    other => return Err(format!("--axis must be x or y, not {other}")),
                }
            }
            "--representation" => rep = Some(next("an id")?),
            "--side" => {
                side = match next("front or back")?.as_str() {
                    "front" => opo_render::Side::Front,
                    "back" => opo_render::Side::Back,
                    other => return Err(format!("--side must be front or back, not {other}")),
                }
            }
            "--scale" => {
                scale = next("a number")?
                    .parse()
                    .map_err(|_| "--scale needs a number".to_owned())?
            }
            "--values" => values = Some(next("a JSON object")?),
            "--inputs" => inputs = Some(next("a JSON object")?),
            "-o" => out = Some(next("a file")?.into()),
            "--in" => host = Some(next("a host object folder")?.into()),
            "--host-values" => host_values = Some(next("a JSON object")?),
            "--host-inputs" => host_inputs = Some(next("a JSON object")?),
            "--at" => {
                at = next("a number")?
                    .parse()
                    .map_err(|_| "--at needs a number".to_owned())?
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if folder.is_none() => folder = Some(s.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    let folder = folder.ok_or("render needs an object folder")?;
    let json_map = |s: Option<String>,
                    what: &str|
     -> Result<serde_json::Map<String, serde_json::Value>, String> {
        match s {
            None => Ok(Default::default()),
            Some(s) => match serde_json::from_str(&s) {
                Ok(serde_json::Value::Object(m)) => Ok(m),
                _ => Err(format!("{what} must be a JSON object")),
            },
        }
    };
    let mut input = opo_recipe::Input::new()
        .with_values(json_map(values, "--values")?)
        .with_inputs(json_map(inputs, "--inputs")?);
    let def = opo_check::load_type(&folder)?;
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root,
    };
    // In a host (proposal 0004): run the host, pass its values to the object, draw both.
    if let Some(hf) = host {
        let hdef = opo_check::load_type(&hf)?;
        let hin = opo_recipe::Input::new()
            .with_values(json_map(host_values, "--host-values")?)
            .with_inputs(json_map(host_inputs, "--host-inputs")?);
        let hev = opo_recipe::run(&hdef, &hin, &resolver).map_err(|e| e.to_string())?;
        let provided = opo_recipe::host::provides(&hdef, &hev).map_err(|e| e.to_string())?;
        input.context = opo_recipe::host::hosted_context(&provided);
        let ev = opo_recipe::run(&def, &input, &resolver).map_err(|e| e.to_string())?;
        let svg = match view.as_str() {
            "plan" => opo_render::hosted_plan_svg(
                &opo_render::HostedInput::new(
                    &hdef,
                    &hev,
                    &def,
                    &ev,
                    rep.as_deref().unwrap_or("plan.medium"),
                )
                .with_x(at),
                &opo_render::SvgOptions::new(scale),
            ),
            v => {
                let kind = match v {
                    "model" => opo_render::HostedView::Model,
                    "elevation" => opo_render::HostedView::Elevation,
                    "section" => opo_render::HostedView::Section,
                    other => {
                        return Err(format!(
                            "--view must be plan, model, elevation or section, not {other}"
                        ));
                    }
                };
                opo_render::hosted_view_svg(
                    &opo_render::HostedInput::new(
                        &hdef,
                        &hev,
                        &def,
                        &ev,
                        rep.as_deref().unwrap_or("model.medium"),
                    )
                    .with_x(at),
                    kind,
                    &opo_render::SvgOptions::new(scale).with_side(side),
                )
            }
        }
        .map_err(|e| e.to_string())?;
        match out {
            Some(f) => std::fs::write(&f, svg).map_err(|e| format!("{}: {e}", f.display()))?,
            None => print!("{svg}"),
        }
        return Ok(true);
    }
    let ev = opo_recipe::run(&def, &input, &resolver).map_err(|e| e.to_string())?;
    let svg = match view.as_str() {
        "plan" => opo_render::plan_svg(&def, &ev, rep.as_deref().unwrap_or("plan.medium"), scale),
        "model" => {
            opo_render::model_svg_side(&def, &ev, rep.as_deref().unwrap_or("model.medium"), side)
        }
        "elevation" => {
            // The 3D model seen from the front, with the first elevation representation that
            // has 2D items (opening symbols) drawn over it.
            let overlay = [
                "elevation",
                "elevation.medium",
                "elevation.low",
                "elevation.high",
            ]
            .into_iter()
            .find(|id| {
                def.representation(id)
                    .is_some_and(|r| r.items.as_ref().is_some_and(|i| !i.is_empty()))
            });
            let mut options = opo_render::SvgOptions::new(scale).with_side(side);
            if let Some(id) = overlay {
                options = options.with_overlay(id);
            }
            opo_render::elevation_svg(
                &def,
                &ev,
                rep.as_deref().unwrap_or("model.medium"),
                &options,
            )
        }
        "section" => opo_render::section_svg(
            &def,
            &ev,
            rep.as_deref().unwrap_or("model.medium"),
            &opo_render::SvgOptions::new(scale).with_section(axis, at),
        ),
        other => {
            return Err(format!(
                "--view must be plan, model, elevation or section, not {other}"
            ));
        }
    }
    .map_err(|e| e.to_string())?;
    match out {
        Some(f) => std::fs::write(&f, svg).map_err(|e| format!("{}: {e}", f.display()))?,
        None => print!("{svg}"),
    }
    Ok(true)
}

/// `opo scene SPEC.json [--view plan|ceiling|above|roof] [--cut-height M] [--beams] [-o FILE.svg]`: the plan
/// of a scene. A scene with slabs, coverings or objects placed in them, or `--view ceiling`, is
/// drawn as a sheet (see [`sheet`]); any other scene as `opo walls`.
fn scene(args: &[String]) -> Result<bool, String> {
    let mut o = sheet::Options::default();
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--view" => match it.next().map(String::as_str) {
                Some("plan") => o.ceiling = false,
                Some("ceiling") => o.ceiling = true,
                Some("above") => o.above = true,
                Some("roof") => o.roof = true,
                _ => return Err("--view of a scene is plan, ceiling, above or roof".into()),
            },
            "--cut-height" => {
                o.cut_height = Some(
                    it.next()
                        .and_then(|v| v.parse().ok())
                        .ok_or("--cut-height needs a number (metres above the storey)")?,
                )
            }
            "--beams" => o.beams = true,
            _ => rest.push(arg.clone()),
        }
    }
    let file = rest
        .iter()
        .find(|a| !a.starts_with('-') && !rest_is_out(&rest, a));
    let spec_json = match file {
        Some(f) => {
            let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
            let mut j = serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|e| format!("{f}: {e}"))?;
            hosting::resolve(&mut j)?;
            slab_cut::resolve(&mut j)?;
            Some(j)
        }
        None => None,
    };
    let Some(spec_json) = spec_json.filter(|j| sheet::wants_sheet(j, &o)) else {
        if o.cut_height.is_some() || o.beams {
            return Err(
                "--cut-height and --beams apply to scenes with elements or --view ceiling".into(),
            );
        }
        return walls(&rest);
    };
    let out = rest
        .iter()
        .position(|a| a == "-o")
        .and_then(|i| rest.get(i + 1));
    let svg = sheet::scene_sheet(&spec_json, &o)?;
    match out {
        Some(f) => std::fs::write(f, svg).map_err(|e| format!("{f}: {e}"))?,
        None => print!("{svg}"),
    }
    Ok(true)
}

/// Whether `arg` is the file after `-o` in `args`.
fn rest_is_out(args: &[String], arg: &String) -> bool {
    args.iter()
        .position(|a| a == "-o")
        .and_then(|i| args.get(i + 1))
        .is_some_and(|f| std::ptr::eq(f, arg))
}

/// `opo walls SPEC.json [-o FILE]`: several walls joined in plan.
fn walls(args: &[String]) -> Result<bool, String> {
    let (mut spec, mut out) = (None::<PathBuf>, None::<PathBuf>);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-o" => out = Some(it.next().ok_or("-o needs a file")?.into()),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if spec.is_none() => spec = Some(s.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    let spec = spec.ok_or("walls needs a SPEC.json")?;
    let text = std::fs::read_to_string(&spec).map_err(|e| format!("{}: {e}", spec.display()))?;
    let mut j: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", spec.display()))?;
    hosting::resolve(&mut j)?;
    slab_cut::resolve(&mut j)?;
    let root = PathBuf::from(j.get("root").and_then(|v| v.as_str()).unwrap_or("."));
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: root.clone(),
    };
    let lod = match j.get("lod").and_then(|v| v.as_str()).unwrap_or("medium") {
        "low" => opo_model::Lod::Low,
        "high" => opo_model::Lod::High,
        _ => opo_model::Lod::Medium,
    };
    let scale = j.get("scale").and_then(|v| v.as_f64()).unwrap_or(50.0);
    let obj = |v: Option<&serde_json::Value>| match v {
        Some(serde_json::Value::Object(m)) => m.clone(),
        _ => Default::default(),
    };
    // Each object type is read from disk once, however many walls and objects use it.
    let mut types: std::collections::HashMap<String, opo_model::TypeDefinition> =
        std::collections::HashMap::new();
    let mut type_of = |folder: &str| -> Result<opo_model::TypeDefinition, String> {
        if let Some(t) = types.get(folder) {
            return Ok(t.clone());
        }
        let t = opo_check::load_type(&root.join(folder))?;
        types.insert(folder.to_owned(), t.clone());
        Ok(t)
    };
    let mut loaded = Vec::new();
    for w in j
        .get("walls")
        .and_then(|v| v.as_array())
        .ok_or("SPEC.json needs a walls list")?
    {
        let folder = w
            .get("folder")
            .and_then(|v| v.as_str())
            .ok_or("each wall needs a folder")?;
        let def = type_of(folder)?;
        let input = opo_recipe::Input::new()
            .with_values(obj(w.get("values")))
            .with_inputs(obj(w.get("inputs")));
        let ev = opo_recipe::run(&def, &input, &resolver).map_err(|e| e.to_string())?;
        loaded.push((def, ev));
    }
    // Hosted objects: each runs with its wall's values as host (proposal 0004).
    let mut hosted = Vec::new();
    let mut distinct: Vec<(opo_model::TypeDefinition, opo_recipe::Evaluation)> = Vec::new();
    let mut same: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for o in j
        .get("objects")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        let folder = o
            .get("folder")
            .and_then(|v| v.as_str())
            .ok_or("each object needs a folder")?;
        let wall = o
            .get("wall")
            .and_then(|v| v.as_u64())
            .ok_or("each object needs a wall (its index in walls)")? as usize;
        let (wdef, wev) = loaded
            .get(wall)
            .ok_or_else(|| format!("an object names wall {wall}, which is not in the scene"))?;
        let provided = opo_recipe::host::provides(wdef, wev).map_err(|e| e.to_string())?;
        // An object in two walls (proposal 0072) gets the values of the corner.
        let wall2 = o.get("wall2").and_then(|v| v.as_u64()).map(|w| w as usize);
        let provided = if let Some(w2) = wall2 {
            let (wdef2, wev2) = loaded
                .get(w2)
                .ok_or_else(|| format!("an object names wall {w2}, which is not in the scene"))?;
            if w2 == wall {
                return Err("a corner object needs two different walls".into());
            }
            let plan = |e: &opo_recipe::Evaluation| {
                opo_recipe::joins::WallPlan::from_evaluation(e).map_err(|e| e.to_string())
            };
            let (p1, p2) = (plan(wev)?, plan(wev2)?);
            let others: Vec<opo_recipe::joins::WallPlan> = loaded
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != wall && *i != w2)
                .map(|(_, (_, e))| plan(e))
                .collect::<Result<_, _>>()?;
            let refs: Vec<&opo_recipe::joins::WallPlan> = others.iter().collect();
            let facing_back = provided.get("exterior").and_then(|v| v.as_str()) == Some("back");
            let c = opo_recipe::corner::find(&p1, &p2, facing_back, &refs)
                .map_err(|e| e.to_string())?;
            let h2 = opo_recipe::host::provides(wdef2, wev2).map_err(|e| e.to_string())?;
            opo_recipe::corner::hosts(&provided, &h2, &c, facing_back)
        } else {
            // The wall's curvature where the object stands (proposal 0073).
            let plan =
                opo_recipe::joins::WallPlan::from_evaluation(wev).map_err(|e| e.to_string())?;
            let at = o.get("at").and_then(|v| v.as_f64()).unwrap_or(0.0);
            opo_recipe::chord::with_curvature(&provided, plan.curve.as_ref(), at)
        };
        let def = type_of(folder)?;
        let values = obj(o.get("values"));
        let input = opo_recipe::Input::new()
            .with_context(opo_recipe::host::hosted_context_for(
                &def, &values, &provided,
            ))
            .with_values(values)
            .with_inputs(obj(o.get("inputs")));
        // Objects of one type with the same values, inputs and host context are one evaluation.
        let key = format!("{folder}|{input:?}");
        let slot = match same.get(&key) {
            Some(&k) => k,
            None => {
                let ev = opo_recipe::run(&def, &input, &resolver).map_err(|e| e.to_string())?;
                distinct.push((def, ev));
                same.insert(key, distinct.len() - 1);
                distinct.len() - 1
            }
        };
        let at = o.get("at").and_then(|v| v.as_f64()).unwrap_or(0.0);
        hosted.push((slot, wall, at, wall2));
    }
    let refs: Vec<_> = loaded.iter().map(|(d, e)| (d, e)).collect();
    let placed: Vec<_> = hosted
        .iter()
        .map(|(slot, wall, at, wall2)| {
            let p =
                opo_render::PlacedObject::new(&distinct[*slot].0, &distinct[*slot].1, *wall, *at);
            match wall2 {
                Some(w2) => p.with_second_wall(*w2),
                None => p,
            }
        })
        .collect();
    let svg = opo_render::scene_plan_svg(&refs, &placed, lod, scale).map_err(|e| e.to_string())?;
    match out {
        Some(f) => std::fs::write(&f, svg).map_err(|e| format!("{}: {e}", f.display()))?,
        None => print!("{svg}"),
    }
    Ok(true)
}

/// The cut of a closed solid of flat faces by the plane `n . p = c`, seen as the view does: each
/// face gives a segment where it meets the plane; the segments are chained into rings, and a
/// ring inside an odd number of others is a hole.
fn polyhedron_section(
    faces: &[opo_recipe::exact::PolyFace],
    n: [f64; 3],
    c: f64,
    looking_x: bool,
) -> opo_recipe::MultiPolygon<f64> {
    let view = |p: [f64; 3]| -> [f64; 2] {
        if looking_x {
            [-p[1], p[2]]
        } else {
            [p[0], p[2]]
        }
    };
    let key = |q: [f64; 2]| ((q[0] * 1e6).round() as i64, (q[1] * 1e6).round() as i64);
    let mut segs: Vec<([f64; 2], [f64; 2])> = Vec::new();
    // Each loop of a face, the outer one and the holes, meets the plane in its own segments.
    for f in faces
        .iter()
        .flat_map(|face| std::iter::once(&face.outer).chain(face.inner.iter()))
    {
        let d: Vec<f64> = f
            .iter()
            .map(|p| n[0] * p[0] + n[1] * p[1] + n[2] * p[2] - c)
            .collect();
        let mut hits: Vec<[f64; 2]> = Vec::new();
        for i in 0..f.len() {
            let j = (i + 1) % f.len();
            if d[i].abs() < 1e-9 {
                hits.push(view(f[i]));
            } else if d[i] * d[j] < 0.0 {
                let t = d[i] / (d[i] - d[j]);
                hits.push(view([
                    f[i][0] + t * (f[j][0] - f[i][0]),
                    f[i][1] + t * (f[j][1] - f[i][1]),
                    f[i][2] + t * (f[j][2] - f[i][2]),
                ]));
            }
        }
        hits.dedup_by(|a, b| key(*a) == key(*b));
        // A face in the plane itself, or one that only touches it, gives no wall of the cut.
        if hits.len() == 2 && d.iter().any(|v| v.abs() >= 1e-9) && key(hits[0]) != key(hits[1]) {
            segs.push((hits[0], hits[1]));
        }
    }
    let mut used = vec![false; segs.len()];
    let mut rings: Vec<Vec<[f64; 2]>> = Vec::new();
    for start in 0..segs.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut ring = vec![segs[start].0, segs[start].1];
        loop {
            let end = key(*ring.last().unwrap());
            if end == key(ring[0]) {
                break;
            }
            let next = (0..segs.len())
                .find(|&i| !used[i] && (key(segs[i].0) == end || key(segs[i].1) == end));
            let Some(i) = next else { break };
            used[i] = true;
            ring.push(if key(segs[i].0) == end {
                segs[i].1
            } else {
                segs[i].0
            });
        }
        if ring.len() >= 4 && key(*ring.last().unwrap()) == key(ring[0]) {
            ring.pop();
            rings.push(ring);
        }
    }
    let area = |r: &[[f64; 2]]| {
        (0..r.len())
            .map(|i| {
                let j = (i + 1) % r.len();
                r[i][0] * r[j][1] - r[j][0] * r[i][1]
            })
            .sum::<f64>()
            .abs()
            / 2.0
    };
    let inside = |p: [f64; 2], r: &[[f64; 2]]| {
        let mut yes = false;
        for i in 0..r.len() {
            let j = (i + 1) % r.len();
            if (r[i][1] > p[1]) != (r[j][1] > p[1])
                && p[0] < (r[j][0] - r[i][0]) * (p[1] - r[i][1]) / (r[j][1] - r[i][1]) + r[i][0]
            {
                yes = !yes;
            }
        }
        yes
    };
    rings.sort_by(|a, b| area(b).total_cmp(&area(a)));
    let line = |r: &[[f64; 2]]| {
        opo_recipe::LineString::from(r.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>())
    };
    let depth: Vec<usize> = (0..rings.len())
        .map(|i| (0..i).filter(|&j| inside(rings[i][0], &rings[j])).count())
        .collect();
    let mut out = opo_recipe::MultiPolygon(Vec::new());
    for i in 0..rings.len() {
        if depth[i] % 2 == 0 {
            let holes = (0..rings.len())
                .filter(|&j| depth[j] == depth[i] + 1 && inside(rings[j][0], &rings[i]))
                .map(|j| line(&rings[j]))
                .collect();
            out.0.push(opo_recipe::Polygon::new(line(&rings[i]), holes));
        }
    }
    out
}

/// A turned profile with holes as quads: each edge of the outline and of every hole, turned in
/// steps of 5 degrees (a drawing, not a measure).
fn revolution_faces(b: &opo_recipe::exact::Body) -> Option<Vec<Vec<[f64; 3]>>> {
    let opo_recipe::exact::Body::Revolution {
        outer,
        holes,
        center,
        axis,
        angle,
        rise,
    } = b
    else {
        return None;
    };
    let l = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let a = [axis[0] / l, axis[1] / l, axis[2] / l];
    let steps = ((angle.abs() / 5.0).ceil() as usize).max(2);
    let at = |p: [f64; 3], f: f64| {
        let th = angle.to_radians() * f;
        let d = [p[0] - center[0], p[1] - center[1], p[2] - center[2]];
        let k = [
            a[1] * d[2] - a[2] * d[1],
            a[2] * d[0] - a[0] * d[2],
            a[0] * d[1] - a[1] * d[0],
        ];
        let dot = a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        let (s, c) = th.sin_cos();
        [
            center[0] + d[0] * c + k[0] * s + a[0] * dot * (1.0 - c) + a[0] * rise * f,
            center[1] + d[1] * c + k[1] * s + a[1] * dot * (1.0 - c) + a[1] * rise * f,
            center[2] + d[2] * c + k[2] * s + a[2] * dot * (1.0 - c) + a[2] * rise * f,
        ]
    };
    let mut faces = Vec::new();
    for lp in std::iter::once(outer).chain(holes.iter()) {
        let pts: Vec<[f64; 3]> = lp
            .faceted(24)
            .0
            .iter()
            .flat_map(|c| c.points.iter().copied())
            .collect();
        for i in 0..pts.len() {
            let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
            for k in 0..steps {
                let (f0, f1) = (k as f64 / steps as f64, (k + 1) as f64 / steps as f64);
                faces.push(vec![at(p, f0), at(q, f0), at(q, f1), at(p, f1)]);
            }
        }
    }
    Some(faces)
}

/// What the plane `n · p = c` cuts of a body, in view coordinates (for the x view, (-y, z), else
/// (x, z)): curved edges as small chords, a revolution as small straight pieces, a union as the
/// union of its members and a difference as the first body less the others' sections. `None`
/// when some part cannot be made of straight-edged solids, so that nothing is left out unseen.
/// The parts of one object cut by a plane, joined by material. Pieces of one solid meet along
/// edges that differ in the last digits, and a corner of one piece often lies on the middle of
/// the edge of the next (the wedge above a step on the slope of the waist); both are put right
/// before the union, so no line is drawn between the pieces (proposal 0011).
fn join_by_material(
    parts: Vec<(Option<String>, opo_recipe::MultiPolygon<f64>)>,
) -> Vec<(Option<String>, opo_recipe::MultiPolygon<f64>)> {
    const NEAR: f64 = 3e-6;
    let mut groups: Vec<(Option<String>, Vec<opo_recipe::MultiPolygon<f64>>)> = Vec::new();
    for (m, shape) in parts {
        match groups.iter_mut().find(|g| g.0 == m) {
            Some(g) => g.1.push(shape),
            None => groups.push((m, vec![shape])),
        }
    }
    groups
        .into_iter()
        .map(|(m, shapes)| {
            let corners: Vec<(f64, f64)> = shapes
                .iter()
                .flat_map(|s| s.0.iter())
                .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
                .flat_map(|r| r.0.iter().map(|c| (c.x, c.y)))
                .collect();
            // Every corner that lies on an edge of a ring (within NEAR) becomes a corner of it.
            let noded = |r: &opo_recipe::LineString<f64>| {
                let mut out: Vec<(f64, f64)> = Vec::new();
                for w in r.0.windows(2) {
                    let (a, b) = ((w[0].x, w[0].y), (w[1].x, w[1].y));
                    out.push(a);
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let len2 = dx * dx + dy * dy;
                    if len2 < 1e-18 {
                        continue;
                    }
                    let mut on: Vec<(f64, (f64, f64))> = corners
                        .iter()
                        .filter_map(|&q| {
                            let t = ((q.0 - a.0) * dx + (q.1 - a.1) * dy) / len2;
                            let (px, py) = (a.0 + t * dx, a.1 + t * dy);
                            let ends = (q.0 - a.0).hypot(q.1 - a.1) <= NEAR
                                || (q.0 - b.0).hypot(q.1 - b.1) <= NEAR;
                            (t > 0.0 && t < 1.0 && !ends && (q.0 - px).hypot(q.1 - py) <= NEAR)
                                .then_some((t, q))
                        })
                        .collect();
                    on.sort_by(|x, y| x.0.total_cmp(&y.0));
                    out.extend(on.into_iter().map(|(_, q)| q));
                }
                if let Some(l) = r.0.last() {
                    out.push((l.x, l.y));
                }
                opo_recipe::LineString::from(out)
            };
            let noded_shapes: Vec<opo_recipe::MultiPolygon<f64>> = shapes
                .iter()
                .map(|s| {
                    opo_recipe::MultiPolygon(
                        s.0.iter()
                            .map(|p| {
                                opo_recipe::Polygon::new(
                                    noded(p.exterior()),
                                    p.interiors().iter().map(noded).collect(),
                                )
                            })
                            .collect(),
                    )
                })
                .collect();
            (m, opo_recipe::cuts::union_welded(noded_shapes.iter()))
        })
        .collect()
}

fn body_section(
    body: &opo_recipe::exact::Body,
    n: [f64; 3],
    c: f64,
    looking_x: bool,
) -> Option<opo_recipe::MultiPolygon<f64>> {
    use opo_recipe::exact::Body;
    use opo_recipe::joins::{difference_exact, union_exact};
    match body {
        Body::Union { of } => {
            let mut out = opo_recipe::MultiPolygon(Vec::new());
            for b in of {
                out = union_exact(&out, &body_section(b, n, c, looking_x)?);
            }
            Some(out)
        }
        Body::Difference { from, minus } => {
            let mut out = body_section(from, n, c, looking_x)?;
            for m in minus {
                out = difference_exact(&out, &body_section(m, n, c, looking_x)?);
            }
            Some(out)
        }
        // A hollow profile turned about an axis (a bend of a pipe), as small flat faces.
        Body::Revolution { holes, .. } if !holes.is_empty() => Some(polyhedron_section(
            &revolution_faces(body)?
                .into_iter()
                .map(opo_recipe::exact::PolyFace::new)
                .collect::<Vec<_>>(),
            n,
            c,
            looking_x,
        )),
        // A closed solid of flat faces (a swept hollow pipe): the plane's cut through every face,
        // joined into rings.
        Body::Polyhedron { faces } if opo_recipe::convex::from_body(body).is_none() => {
            let faces: Vec<_> = faces
                .iter()
                .cloned()
                .map(opo_recipe::exact::PolyFace::new)
                .collect();
            Some(polyhedron_section(&faces, n, c, looking_x))
        }
        Body::FlatSolid { faces } if opo_recipe::convex::from_body(body).is_none() => {
            Some(polyhedron_section(faces, n, c, looking_x))
        }
        _ => {
            let pieces = opo_recipe::convex::from_body(body)
                .or_else(|| audit::revolution_pieces(body))
                .or_else(|| opo_recipe::convex::from_body(&body.faceted(96)))
                // A loft or a spiral, cut into small convex pieces as the overlap check does.
                .or_else(|| audit::pieces(body))?;
            let mut out = opo_recipe::MultiPolygon(Vec::new());
            for piece in &pieces {
                let Some(corners) = piece.section(n, c) else {
                    continue;
                };
                let mut pts: Vec<[f64; 2]> = corners
                    .iter()
                    .map(|p| {
                        if looking_x {
                            [-p[1], p[2]]
                        } else {
                            [p[0], p[2]]
                        }
                    })
                    .collect();
                let (cx, cy) = (
                    pts.iter().map(|p| p[0]).sum::<f64>() / pts.len() as f64,
                    pts.iter().map(|p| p[1]).sum::<f64>() / pts.len() as f64,
                );
                pts.sort_by(|a, b| {
                    (a[1] - cy)
                        .atan2(a[0] - cx)
                        .total_cmp(&(b[1] - cy).atan2(b[0] - cx))
                });
                let ring: Vec<(f64, f64)> = pts.iter().map(|p| (p[0], p[1])).collect();
                let poly = opo_recipe::Polygon::new(opo_recipe::LineString::from(ring), vec![]);
                out = union_exact(&out, &opo_recipe::MultiPolygon(vec![poly]));
            }
            Some(out)
        }
    }
}

/// `opo section SPEC.json [--axis x|y] [--at N | --side SIDE] [-o FILE.svg]`: a vertical section through a
/// scene of walls and other layered elements (slabs, roofs…), at the plane x = N (seen looking
/// towards +x) or y = N (seen looking towards +y). The spec is that of `opo exact`, with an
/// optional `elements` list (`folder`, `values`, `inputs`). Every layer is cut by the rules
/// between elements (proposal 0011) and hatched with the cut hatch of its material. Layers
/// that are not straight-edged solids are left out and named on stderr.
fn scene_section(args: &[String]) -> Result<bool, String> {
    let (mut spec, mut out) = (None::<PathBuf>, None::<PathBuf>);
    let (mut axis, mut at, mut scale) = ('x', 0.0f64, 50.0f64);
    let mut side: Option<[f64; 2]> = None;
    let mut ground: Option<f64> = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = |what: &str| it.next().cloned().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "-o" => out = Some(next("a file")?.into()),
            "--ground" => {
                ground = Some(
                    next("a height in metres")?
                        .parse()
                        .map_err(|_| "--ground needs a number".to_owned())?,
                )
            }
            "--axis" => {
                axis = match next("x or y")?.as_str() {
                    "x" => 'x',
                    "y" => 'y',
                    other => return Err(format!("--axis must be x or y, not {other}")),
                }
            }
            "--at" => {
                at = next("a number")?
                    .parse()
                    .map_err(|_| "--at needs a number".to_owned())?
            }
            "--scale" => {
                scale = next("a number")?
                    .parse()
                    .map_err(|_| "--scale needs a number".to_owned())?
            }
            "--side" => {
                let v = next("north, south, east, west or an angle in degrees")?;
                // The way the face looks, counter-clockwise from +x: east 0, north 90.
                let degrees: f64 = match v.as_str() {
                    "east" => 0.0,
                    "north" => 90.0,
                    "west" => 180.0,
                    "south" => 270.0,
                    n => n.parse().map_err(|_| {
                        "--side is north, south, east, west or an angle in degrees".to_owned()
                    })?,
                };
                side = Some([degrees.to_radians().cos(), degrees.to_radians().sin()]);
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if spec.is_none() => spec = Some(s.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    // An elevation is a section whose plane is far outside the scene: nothing is cut, and the
    // view is of the outside from the side asked for.
    if side.is_some() {
        axis = 'x';
        at = 1.0e7;
    }
    let spec = spec.ok_or("section needs a SPEC.json")?;
    let text = std::fs::read_to_string(&spec).map_err(|e| format!("{}: {e}", spec.display()))?;
    let mut j: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", spec.display()))?;
    hosting::resolve(&mut j)?;
    slab_cut::resolve(&mut j)?;
    let root = PathBuf::from(j.get("root").and_then(|v| v.as_str()).unwrap_or("."));
    let lib = opo_engine::Library::new(&root);
    let lod = match j.get("lod").and_then(|v| v.as_str()).unwrap_or("medium") {
        "low" => opo_model::Lod::Low,
        "high" => opo_model::Lod::High,
        _ => opo_model::Lod::Medium,
    };
    let list = |k: &str| {
        j.get(k)
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let context: opo_engine::Context = match j.get("context") {
        Some(c) => serde_json::from_value(c.clone()).map_err(|e| format!("context: {e}"))?,
        None => Default::default(),
    };
    let load = |kind: &str| -> Result<Vec<(opo_engine::Object, serde_json::Value)>, String> {
        list(kind)
            .into_iter()
            .map(|e| {
                let folder = e
                    .get("folder")
                    .and_then(|v| v.as_str())
                    .ok_or("each entry needs a folder")?;
                let o = lib.load(&root.join(folder)).map_err(|e| e.to_string())?;
                Ok((o, e))
            })
            .collect()
    };
    let wall_types = load("walls")?;
    let element_types = load("elements")?;
    let objects = list("objects");
    fn eval<'a>(
        lib: &opo_engine::Library,
        context: &opo_engine::Context,
        t: &'a (opo_engine::Object, serde_json::Value),
    ) -> Result<opo_engine::Evaluated<'a>, String> {
        let obj = |v: Option<&serde_json::Value>| match v {
            Some(serde_json::Value::Object(m)) => m.clone(),
            _ => Default::default(),
        };
        t.0.evaluate_in(
            lib,
            &obj(t.1.get("values")),
            &obj(t.1.get("inputs")),
            None,
            context,
        )
        .map_err(|e| e.to_string())
    }
    let walls = wall_types
        .iter()
        .map(|t| eval(&lib, &context, t))
        .collect::<Result<Vec<_>, _>>()?;
    let elements = element_types
        .iter()
        .map(|t| eval(&lib, &context, t))
        .collect::<Result<Vec<_>, _>>()?;
    // Objects in walls (doors, windows…): each runs with its wall's values as host and cuts its
    // opening in the wall, as in `opo exact`.
    let obj = |v: Option<&serde_json::Value>| match v {
        Some(serde_json::Value::Object(m)) => m.clone(),
        _ => Default::default(),
    };
    let hosted_specs: Vec<&serde_json::Value> = objects
        .iter()
        .filter(|o| o.get("wall").is_some_and(|w| w.is_u64()))
        .collect();
    let hosted_types = hosted_specs
        .iter()
        .map(|o| {
            let folder = o
                .get("folder")
                .and_then(|v| v.as_str())
                .ok_or("each object needs a folder")?;
            lib.load(&root.join(folder)).map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut hosted_evaluated = Vec::new();
    let mut hosted_at = Vec::new();
    for (o, t) in hosted_specs.iter().zip(&hosted_types) {
        let wall = o["wall"].as_u64().unwrap_or(0) as usize;
        let (host, wall2) = hosting::wall_host(&walls, o, wall)?;
        hosted_evaluated.push(
            t.evaluate_in(
                &lib,
                &obj(o.get("values")),
                &obj(o.get("inputs")),
                Some(&host),
                &context,
            )
            .map_err(|e| e.to_string())?,
        );
        let f = |k: &str| o.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let from = match o.get("from").and_then(|v| v.as_str()) {
            Some("end") => opo_engine::Anchor::End,
            Some("vertex") => opo_engine::Anchor::Vertex(
                o.get("vertex").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
            ),
            _ => opo_engine::Anchor::Start,
        };
        hosted_at.push((wall, f("at"), f("height"), f("offset"), from, wall2));
    }
    let placements: Vec<_> = hosted_evaluated
        .iter()
        .zip(&hosted_at)
        .map(|(e, (wall, at, height, offset, from, wall2))| {
            let p = opo_engine::Placement::new(e, *wall, *at)
                .with_from(*from)
                .with_height(*height)
                .with_offset(*offset);
            match wall2 {
                Some(w2) => p.with_second_wall(*w2),
                None => p,
            }
        })
        .collect();
    // Objects in a roof, slab or covering (proposals 0048 and 0061): they cut their host.
    let area_specs: Vec<&serde_json::Value> = objects
        .iter()
        .filter(|o| o.get("element").is_some_and(|w| w.is_u64()))
        .collect();
    let mut area_evaluated = Vec::new();
    let mut area_frames = Vec::new();
    let mut area_meta = Vec::new();
    let area_types = area_specs
        .iter()
        .map(|o| {
            let folder = o
                .get("folder")
                .and_then(|v| v.as_str())
                .ok_or("each object needs a folder")?;
            lib.load(&root.join(folder)).map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, String>>()?;
    for (o, t) in area_specs.iter().zip(&area_types) {
        let element = o["element"].as_u64().unwrap_or(0) as usize;
        let roof = elements.get(element).ok_or_else(|| {
            format!("an object names element {element}, which is not in the scene")
        })?;
        let mut host = roof.provides().map_err(|e| e.to_string())?;
        let frame = sheet::area_frame(o, roof, t)?;
        if let Some(f) = &frame {
            host.extend(f.provides());
        }
        area_evaluated.push(sheet::evaluate_in_element(
            &lib,
            t,
            o,
            roof,
            &host,
            frame.is_some(),
            &context,
        )?);
        let at = match o.get("at").and_then(|v| v.as_array()).map(Vec::as_slice) {
            Some([x, y]) => [x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)],
            _ => [0.0, 0.0],
        };
        area_meta.push((
            element,
            at,
            o.get("angle").and_then(|v| v.as_f64()).unwrap_or(0.0),
        ));
        area_frames.push(frame);
    }
    let area_placements: Vec<_> = area_evaluated
        .iter()
        .zip(&area_meta)
        .zip(&area_frames)
        .map(|((e, (element, at, angle)), frame)| match frame {
            Some(f) => {
                opo_engine::AreaPlacement::in_roof(e, *element, f.clone()).with_angle(*angle)
            }
            None => opo_engine::AreaPlacement::new(e, *element, *at).with_angle(*angle),
        })
        .collect();
    let wall_refs: Vec<_> = walls.iter().collect();
    let element_refs: Vec<_> = elements.iter().collect();
    let scene = opo_engine::build_scene_with(
        &opo_engine::SceneInput::new(lod)
            .with_walls(&wall_refs)
            .with_objects(&placements)
            .with_others(&element_refs)
            .with_area_objects(&area_placements),
    )
    .map_err(|e| e.to_string())?;
    for (i, w) in scene.walls.iter().enumerate() {
        for n in &w.notes {
            let kind = if n.ends_with("does not fit") {
                "warning"
            } else {
                "note"
            };
            eprintln!("{kind}: wall {}: {n}", i + 1);
        }
    }
    // The view: for x, (u, v) = (-y, z) looking towards +x; for y, (x, z).
    let (n, c) = if axis == 'x' {
        ([1.0, 0.0, 0.0], at)
    } else {
        ([0.0, 1.0, 0.0], at)
    };
    let mut regions: Vec<opo_render::SectionRegion<'_>> = Vec::new();
    // Where parts of different elements overlap and both stay whole, the overlap is drawn as
    // part of one only (proposal 0023): a core layer before a finish layer, then the element
    // listed first. The one drawn last is on top, so the others come first.
    let core_flags = |ev: &opo_engine::Evaluated<'_>| -> Vec<bool> {
        match ev.value("layers") {
            Ok(serde_json::Value::Array(ls)) => ls
                .iter()
                .map(|l| {
                    l.get("core").and_then(|c| c.as_bool()) == Some(true)
                        || l.get("function").and_then(|f| f.as_str()) == Some("structure")
                })
                .collect(),
            _ => Vec::new(),
        }
    };
    // What the section draws of a layer: its pieces as straight-edged convex solids, or the
    // reason it cannot be drawn.
    struct Part<'a> {
        core: bool,
        listed: usize,
        material: Option<String>,
        layer: usize,
        volume: f64,
        pieces: Result<Vec<opo_recipe::convex::Convex>, String>,
        // The solid itself, for the layers whose pieces cannot be made (cut by the exact section).
        body: Option<opo_recipe::exact::Body>,
        def: &'a opo_model::TypeDefinition,
    }
    // Curved edges are drawn as small chords (a drawing, not a measure: volumes stay exact).
    const CHORDS: usize = 96;
    let pieces_of = |part: &opo_engine::CutPart| {
        part.trimmed
            .clone()
            .or_else(|| opo_recipe::convex::from_body(&part.body))
            // A cone of a curved roof, drawn as small straight pieces.
            .or_else(|| audit::revolution_pieces(&part.body))
            // A round slab or wall: the outline as chords.
            .or_else(|| opo_recipe::convex::from_body(&part.body.faceted(CHORDS)))
            // A solid cut by others (tiles with holes, a grid of openings), cut into pieces as
            // the overlap check does.
            .or_else(|| audit::pieces(&part.body))
            .ok_or_else(|| "it is not made of straight-edged solids".to_owned())
    };
    let mut parts: Vec<Part<'_>> = Vec::new();
    let mut listed = 0usize;
    for (w, ev) in scene.walls.iter().zip(&walls) {
        let core = core_flags(ev);
        // A plane across a straight wall cuts what the wall's own section gives: the layers with
        // the openings passed through (the wall above a lintel and under a sill stays cut), and
        // the wrap of the layers round the frames.
        if w.cut.is_empty() {
            if let Some((distance, normal, point)) = w
                .section
                .as_ref()
                .and_then(|ws| crossing(&ws.path, axis, at))
            {
                for (profile, material) in w.section(distance) {
                    let Some(shape) = profile.to_polygons().filter(|s| !s.0.is_empty()) else {
                        continue;
                    };
                    // (height, offset from the path) to the view: for x, (-y, z); else (x, z).
                    let view = |c: (f64, f64)| {
                        let q = [point[0] + c.1 * normal[0], point[1] + c.1 * normal[1]];
                        let u = if axis == 'x' { -q[1] } else { q[0] };
                        (u, c.0)
                    };
                    let mapped: Vec<opo_recipe::Polygon<f64>> = shape
                        .iter()
                        .map(|poly| {
                            let ring = |r: &opo_recipe::LineString<f64>| {
                                opo_recipe::LineString::from(
                                    r.coords().map(|c| view((c.x, c.y))).collect::<Vec<_>>(),
                                )
                            };
                            opo_recipe::Polygon::new(
                                ring(poly.exterior()),
                                poly.interiors().iter().map(ring).collect(),
                            )
                        })
                        .collect();
                    regions.push(opo_render::SectionRegion::new(
                        opo_recipe::MultiPolygon(mapped),
                        ev.object().definition(),
                        material,
                    ));
                }
                listed += 1;
                continue;
            }
        }
        if w.cut.is_empty() {
            // The engine cuts the layers of a wall against other elements only where the wall is
            // straight and the scene has another element. Otherwise each layer is drawn whole,
            // as its plan area from the wall's bottom to its top.
            let num = |k: &str| ev.value(k).ok().and_then(|v| v.as_f64());
            let (bottom, top) = (num("bottom"), num("top"));
            for (k, (profile, material)) in w.layers.iter().enumerate() {
                let body = bottom
                    .zip(top)
                    .and_then(|(b, t)| profile.extruded(opo_recipe::Plane::Xy, b, t));
                let pieces = match body {
                    Some(b) => opo_recipe::convex::from_body(&b)
                        .or_else(|| opo_recipe::convex::from_body(&b.faceted(CHORDS)))
                        .ok_or_else(|| "it is not made of straight-edged solids".to_owned()),
                    None => Err("the wall has no height to draw".to_owned()),
                };
                parts.push(Part {
                    core: core.get(k).copied().unwrap_or(false),
                    listed,
                    material: material.clone(),
                    layer: k,
                    volume: 1.0,
                    pieces,
                    body: None,
                    def: ev.object().definition(),
                });
            }
        }
        for p in &w.cut {
            parts.push(Part {
                core: core.get(p.layer).copied().unwrap_or(false),
                listed,
                material: p.material.clone(),
                layer: p.layer,
                volume: p.volume,
                pieces: pieces_of(p),
                body: Some(p.body.clone()),
                def: ev.object().definition(),
            });
        }
        listed += 1;
    }
    for (e, ev) in scene.elements.iter().zip(&elements) {
        let core = core_flags(ev);
        for p in &e.layers {
            parts.push(Part {
                core: core.get(p.layer).copied().unwrap_or(false),
                listed,
                material: p.material.clone(),
                layer: p.layer,
                volume: p.volume,
                pieces: pieces_of(p),
                body: Some(p.body.clone()),
                def: ev.object().definition(),
            });
        }
        listed += 1;
    }
    parts.sort_by(|a, b| a.core.cmp(&b.core).then(b.listed.cmp(&a.listed)));
    // A layer of a roof is made of many solids (a plane for each slope, a cone for each rounded
    // corner); the pieces of one layer of one element are one area, with no line between them.
    // Which layer a piece belongs to is told by the element, never guessed from its material,
    // so two equal layers side by side keep the line between them.
    let mut cut = Vec::new();
    let mut defs = std::collections::HashMap::new();
    for part in parts {
        if part.volume <= 0.0 {
            continue;
        }
        let (listed, def) = (part.listed, part.def);
        let pieces = match part.pieces {
            Ok(p) => p,
            Err(why) => {
                // The exact section of the solid, as for an object: no pieces, but the plane's
                // cut through it is the same.
                if let Some(shape) = part
                    .body
                    .as_ref()
                    .and_then(|b| body_section(b, n, c, axis == 'x'))
                {
                    if !shape.0.is_empty() {
                        cut.push((part.material.clone(), listed, part.layer, shape));
                        defs.insert(listed, def);
                    }
                    continue;
                }
                eprintln!(
                    "a {} layer is left out of the section: {why}",
                    part.material.as_deref().unwrap_or("?")
                );
                continue;
            }
        };
        let mut polys: Vec<opo_recipe::Polygon<f64>> = Vec::new();
        for piece in &pieces {
            let Some(corners) = piece.section(n, c) else {
                continue;
            };
            let mut pts: Vec<[f64; 2]> = corners
                .iter()
                .map(|p| {
                    if axis == 'x' {
                        [-p[1], p[2]]
                    } else {
                        [p[0], p[2]]
                    }
                })
                .collect();
            let (cx, cy) = (
                pts.iter().map(|p| p[0]).sum::<f64>() / pts.len() as f64,
                pts.iter().map(|p| p[1]).sum::<f64>() / pts.len() as f64,
            );
            pts.sort_by(|a, b| {
                (a[1] - cy)
                    .atan2(a[0] - cx)
                    .total_cmp(&(b[1] - cy).atan2(b[0] - cx))
            });
            // Pieces of one solid meet along edges that differ in the last digits; snapping to
            // a 0.1 micrometre grid lets the union dissolve those edges instead of drawing
            // them as a layer line.
            let snap = |v: f64| (v * 1e7).round() / 1e7;
            let ring: Vec<(f64, f64)> = pts.iter().map(|p| (snap(p[0]), snap(p[1]))).collect();
            let poly = opo_recipe::Polygon::new(opo_recipe::LineString::from(ring), vec![]);
            polys.push(poly);
        }
        // The pieces are joined when the areas are made, in one pass (`merge_by_layer`).
        let shape = opo_recipe::MultiPolygon(polys);
        cut.push((part.material.clone(), listed, part.layer, shape));
        defs.insert(listed, def);
    }
    // One area for each layer, joined with the same material of other elements, never with
    // another layer of its own element (decision 0032).
    for (material, element, shape) in opo_recipe::cuts::merge_by_layer(cut) {
        regions.push(opo_render::SectionRegion::new(
            shape,
            defs[&element],
            material,
        ));
    }
    // Free objects (furniture, fittings): what the plane cuts of their 3D model, turned about
    // `at` by `angle` and set on the floor, hatched by their own materials. A solid the plane
    // does not reach is not drawn, as for every other element.
    let free_specs: Vec<&serde_json::Value> = objects
        .iter()
        .filter(|o| {
            o.get("wall").is_none()
                && (o.get("at").is_some_and(|a| a.is_array())
                    || o.get("face").is_some()
                    || o.get("face_at").is_some())
        })
        .collect();
    let free_types = free_specs
        .iter()
        .map(|o| {
            let folder = o
                .get("folder")
                .and_then(|v| v.as_str())
                .ok_or("each object needs a folder")?;
            let t = lib.load(&root.join(folder)).map_err(|e| e.to_string())?;
            Ok((t, (*o).clone()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    // An object that names its host (`element`, the position of a ceiling or slab in `elements`)
    // runs with that element's values as its host, so a light or a diffuser sits in the underside
    // of the ceiling it is placed in (proposal 0048), as in the ceiling plan.
    // An object in a face of a pitched roof (`face`, `face_at`, `up`, `along`) stands in that
    // face's frame (proposal 0061).
    let mut free_frames: Vec<Option<opo_engine::RoofFrame>> = Vec::new();
    let mut free_evals = Vec::new();
    for t in &free_types {
        match t.1.get("element").and_then(|v| v.as_u64()) {
            None => {
                free_frames.push(None);
                free_evals.push(eval(&lib, &context, t)?);
            }
            Some(i) => {
                let roof = elements.get(i as usize).ok_or_else(|| {
                    format!("an object names element {i}, which is not in the scene")
                })?;
                let mut host = roof.provides().map_err(|e| e.to_string())?;
                let frame = sheet::area_frame(&t.1, roof, &t.0)?;
                if let Some(f) = &frame {
                    host.extend(f.provides());
                }
                let framed = frame.is_some();
                free_frames.push(frame);
                free_evals.push(sheet::evaluate_in_element(
                    &lib, &t.0, &t.1, roof, &host, framed, &context,
                )?);
            }
        }
    }
    let mut free_regions = Vec::new();
    for (fi, (spec, ev)) in free_types.iter().map(|t| &t.1).zip(&free_evals).enumerate() {
        let frame = free_frames[fi].as_ref();
        let at: Vec<f64> = spec["at"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_f64()).collect())
            .unwrap_or_default();
        if at.len() < 2 && frame.is_none() {
            return Err("an object's `at` needs [x, y]".to_owned());
        }
        let angle = spec.get("angle").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let (sin, cos) = angle.to_radians().sin_cos();
        // `elevation`: metres above the level, for an object that stands on a floor above.
        let lift = spec
            .get("elevation")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let flat = |q: [f64; 3]| match frame {
            Some(f) => {
                let m = f.matrix(angle);
                std::array::from_fn(|i| m[i][0] * q[0] + m[i][1] * q[1] + m[i][2] * q[2] + m[i][3])
            }
            None => [
                at[0] + q[0] * cos - q[1] * sin,
                at[1] + q[0] * sin + q[1] * cos,
                q[2] + lift,
            ],
        };
        // Parts of one object in the same material are one area, as in a wall: no line between
        // the waist and the steps of a stair (proposal 0011).
        let mut cut_parts: Vec<(Option<String>, opo_recipe::MultiPolygon<f64>)> = Vec::new();
        for part in ev.model(lod).map_err(|e| e.to_string())? {
            let body = part.body.mapped(&flat);
            let Some(shape) = body_section(&body, n, c, axis == 'x') else {
                eprintln!(
                    "{}: the part {} ({}) is left out of the section: it is not made of straight-edged solids",
                    spec.get("folder").and_then(|v| v.as_str()).unwrap_or("?"),
                    part.part.as_deref().unwrap_or("?"),
                    part.material.as_deref().unwrap_or("?")
                );
                continue;
            };
            if !shape.0.is_empty() {
                cut_parts.push((part.material.clone(), shape));
            }
        }
        for (material, shape) in join_by_material(cut_parts) {
            free_regions.push(opo_render::SectionRegion::new(
                shape,
                ev.object().definition(),
                material,
            ));
        }
    }
    regions.extend(free_regions);
    // The named parts of an element that are not its layers (the parapet and the upstand of a
    // flat roof): cut like any other part and hatched by their own material (opo-rs#521).
    let mut element_bodies: Vec<opo_recipe::exact::Body> = Vec::new();
    for ev in &elements {
        let mut cut_parts: Vec<(Option<String>, opo_recipe::MultiPolygon<f64>)> = Vec::new();
        for part in ev.model(lod).map_err(|e| e.to_string())? {
            // The body of the element, and the layers a generic template lists as parts, are cut
            // above as the element's layers.
            if part.part.as_deref().is_none_or(|p| p == "Layer") {
                continue;
            }
            element_bodies.push(part.body.clone());
            let Some(shape) = body_section(&part.body, n, c, axis == 'x') else {
                continue;
            };
            if !shape.0.is_empty() {
                cut_parts.push((part.material.clone(), shape));
            }
        }
        for (material, shape) in join_by_material(cut_parts) {
            regions.push(opo_render::SectionRegion::new(
                shape,
                ev.object().definition(),
                material,
            ));
        }
    }
    // What the plane cuts of the objects in walls, hatched by their own materials.
    let mut every_body: Vec<opo_recipe::exact::Body> = Vec::new();
    for (so, ev) in scene.objects.iter().zip(&hosted_evaluated) {
        let mut cut_parts: Vec<(Option<String>, opo_recipe::MultiPolygon<f64>)> = Vec::new();
        for part in &so.parts {
            every_body.push(part.body.clone());
            let Some(shape) = body_section(&part.body, n, c, axis == 'x') else {
                eprintln!(
                    "a {} part of an object in a wall is left out of the section: it is not made of straight-edged solids",
                    part.material.as_deref().unwrap_or("?")
                );
                continue;
            };
            if !shape.0.is_empty() {
                cut_parts.push((part.material.clone(), shape));
            }
        }
        for (material, shape) in join_by_material(cut_parts) {
            regions.push(opo_render::SectionRegion::new(
                shape,
                ev.object().definition(),
                material,
            ));
        }
    }
    // What lies beyond the cut, in thin lines with the hidden ones removed: every wall, slab and
    // object, seen from the plane (the same lines as the section of one object).
    every_body.extend(scene.walls.iter().map(|w| w.body.clone()));
    every_body.extend(scene.elements.iter().map(|e| e.body.clone()));
    every_body.extend(element_bodies);
    for (fi, (spec, ev)) in free_types.iter().map(|t| &t.1).zip(&free_evals).enumerate() {
        let frame = free_frames[fi].as_ref();
        let at: Vec<f64> = spec["at"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_f64()).collect())
            .unwrap_or_default();
        let angle = spec.get("angle").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let (sin, cos) = angle.to_radians().sin_cos();
        // `elevation`: metres above the level, for an object that stands on a floor above.
        let lift = spec
            .get("elevation")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let flat = |q: [f64; 3]| match frame {
            Some(f) => {
                let m = f.matrix(angle);
                std::array::from_fn(|i| m[i][0] * q[0] + m[i][1] * q[1] + m[i][2] * q[2] + m[i][3])
            }
            None => [
                at[0] + q[0] * cos - q[1] * sin,
                at[1] + q[0] * sin + q[1] * cos,
                q[2] + lift,
            ],
        };
        for part in ev.model(lod).map_err(|e| e.to_string())? {
            every_body.push(part.body.mapped(&flat));
        }
    }
    let meshes: Vec<opo_recipe::Solid> = every_body
        .iter()
        .filter_map(|b| {
            let pieces = beyond_pieces(b)?;
            if pieces.len() > 5000 {
                eprintln!(
                    "warning: a body of {} convex pieces is drawn from loose faces: its lines beyond the cut may show gaps or seams",
                    pieces.len()
                );
            }
            opo_recipe::solids::drawing_mesh(&pieces)
        })
        .collect();
    let turned: Vec<opo_recipe::Solid> = meshes
        .iter()
        .map(|s| {
            if let Some([nx, ny]) = side {
                // The face seen from outside: right is (-ny, nx), up is z, towards the viewer is
                // the way the face looks.
                opo_recipe::Solid::new(
                    s.points
                        .iter()
                        .map(|p| [-ny * p[0] + nx * p[1], p[2], nx * p[0] + ny * p[1]])
                        .collect(),
                    s.faces.clone(),
                )
            } else if axis == 'x' {
                opo_recipe::host::for_x_section(s)
            } else {
                opo_recipe::Solid::new(
                    s.points.iter().map(|p| [p[0], p[2], p[1]]).collect(),
                    s.faces.clone(),
                )
            }
        })
        .collect();
    let refs: Vec<&opo_recipe::Solid> = turned.iter().collect();
    let beyond = opo_recipe::derive::visible_edges_below(
        &refs,
        if side.is_some() {
            1.0e9
        } else if axis == 'x' {
            -at
        } else {
            at
        },
    );
    // The ground: what lies below it (a pit, a foundation) is not drawn.
    let beyond: Vec<[[f64; 2]; 2]> = match ground {
        None => beyond,
        Some(g) => beyond
            .into_iter()
            .filter_map(|[a, b]| {
                let (mut a, mut b) = (a, b);
                if a[1] < g && b[1] < g {
                    return None;
                }
                if a[1] < g || b[1] < g {
                    if a[1] < g {
                        std::mem::swap(&mut a, &mut b);
                    }
                    let t = (g - a[1]) / (b[1] - a[1]);
                    b = [a[0] + t * (b[0] - a[0]), g];
                }
                Some([a, b])
            })
            .collect(),
    };
    let svg = opo_render::regions_section_svg_beyond(
        &regions,
        &beyond,
        lod == opo_model::Lod::Low,
        scale,
    );
    match out {
        Some(f) => std::fs::write(&f, svg).map_err(|e| format!("{}: {e}", f.display()))?,
        None => print!("{svg}"),
    }
    Ok(true)
}

/// `opo exact SPEC.json [-o FILE]`: a scene's exact geometry as JSON.
fn exact(args: &[String]) -> Result<bool, String> {
    let (mut spec, mut out) = (None::<PathBuf>, None::<PathBuf>);
    let mut schema = opo_ifc::Schema::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-o" => out = Some(it.next().ok_or("-o needs a file")?.into()),
            "--schema" => {
                schema = match it.next().map(String::as_str) {
                    Some("ifc4x3") => opo_ifc::Schema::Ifc4x3,
                    Some("ifc4") => opo_ifc::Schema::Ifc4,
                    _ => return Err("--schema must be ifc4x3 or ifc4".into()),
                }
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if spec.is_none() => spec = Some(s.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    let spec = spec.ok_or("exact needs a SPEC.json")?;
    let text = std::fs::read_to_string(&spec).map_err(|e| format!("{}: {e}", spec.display()))?;
    let mut j: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", spec.display()))?;
    hosting::resolve(&mut j)?;
    slab_cut::resolve(&mut j)?;
    let root = PathBuf::from(j.get("root").and_then(|v| v.as_str()).unwrap_or("."));
    let lib = opo_engine::Library::new(&root);
    let lod = match j.get("lod").and_then(|v| v.as_str()).unwrap_or("medium") {
        "low" => opo_model::Lod::Low,
        "high" => opo_model::Lod::High,
        _ => opo_model::Lod::Medium,
    };
    let obj = |v: Option<&serde_json::Value>| match v {
        Some(serde_json::Value::Object(m)) => m.clone(),
        _ => Default::default(),
    };
    let list = |k: &str| {
        j.get(k)
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let folder = |w: &serde_json::Value| -> Result<PathBuf, String> {
        Ok(root.join(
            w.get("folder")
                .and_then(|v| v.as_str())
                .ok_or("each entry needs a folder")?,
        ))
    };
    let context: opo_engine::Context = match j.get("context") {
        Some(c) => serde_json::from_value(c.clone()).map_err(|e| format!("context: {e}"))?,
        None => Default::default(),
    };
    let wall_types = list("walls")
        .iter()
        .map(|w| lib.load(&folder(w)?).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let walls = list("walls")
        .iter()
        .zip(&wall_types)
        .map(|(w, t)| {
            t.evaluate_in(
                &lib,
                &obj(w.get("values")),
                &obj(w.get("inputs")),
                None,
                &context,
            )
            .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let (area_objects, objects): (Vec<_>, Vec<_>) = list("objects")
        .into_iter()
        .partition(|o| o.get("element").is_some());
    // An object with neither `wall` nor `element` stands free, at `at` as [x, y] (an object
    // that opens a slab: proposal 0068). It is written to IFC where it stands.
    let (objects, free_objects): (Vec<_>, Vec<_>) =
        objects.into_iter().partition(|o| o.get("wall").is_some());
    let object_types = objects
        .iter()
        .map(|o| lib.load(&folder(o)?).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut evaluated = Vec::new();
    let mut at = Vec::new();
    for (o, t) in objects.iter().zip(&object_types) {
        let wall = o
            .get("wall")
            .and_then(|v| v.as_u64())
            .ok_or("each object needs a wall")? as usize;
        let (host, wall2) = hosting::wall_host(&walls, o, wall)?;
        evaluated.push(
            t.evaluate_in(
                &lib,
                &obj(o.get("values")),
                &obj(o.get("inputs")),
                Some(&host),
                &context,
            )
            .map_err(|e| e.to_string())?,
        );
        let f = |k: &str| o.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let from = match o.get("from").and_then(|v| v.as_str()) {
            None | Some("start") => opo_engine::Anchor::Start,
            Some("end") => opo_engine::Anchor::End,
            Some("vertex") => opo_engine::Anchor::Vertex(
                o.get("vertex")
                    .and_then(|v| v.as_u64())
                    .ok_or("an object placed `from: vertex` needs `vertex` (its number)")?
                    as usize,
            ),
            Some(other) => {
                return Err(format!("`from` is start, end or vertex, not `{other}`"));
            }
        };
        at.push((wall, f("at"), f("height"), f("offset"), from, wall2));
    }
    let placements: Vec<_> = evaluated
        .iter()
        .zip(&at)
        .map(|(e, (wall, at, height, offset, from, wall2))| {
            let p = opo_engine::Placement::new(e, *wall, *at)
                .with_from(*from)
                .with_height(*height)
                .with_offset(*offset);
            match wall2 {
                Some(w2) => p.with_second_wall(*w2),
                None => p,
            }
        })
        .collect();
    let wall_refs: Vec<_> = walls.iter().collect();
    // Slabs, coverings and roofs, and the objects placed in them (proposal 0048): an object
    // with `element` (its position in `elements`), `at` as `[x, y]` and `angle` in degrees.
    let element_types = list("elements")
        .iter()
        .map(|w| lib.load(&folder(w)?).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    // An element may name the elements that cut it (`cut_by`: places in this list, from 0,
    // proposal 0062); they are evaluated first and warnings go to the element.
    let element_items: Vec<opo_engine::CutItem<'_>> = list("elements")
        .iter()
        .zip(&element_types)
        .map(|(w, t)| opo_engine::CutItem {
            object: t,
            values: obj(w.get("values")),
            inputs: obj(w.get("inputs")),
            cut_by: w
                .get("cut_by")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|n| n.as_u64().map(|n| n as usize))
                        .collect()
                })
                .unwrap_or_default(),
            context,
            z: 0.0,
        })
        .collect();
    let elements =
        opo_engine::evaluate_cut_items(&lib, &element_items).map_err(|e| e.to_string())?;
    let area_types = area_objects
        .iter()
        .map(|o| lib.load(&folder(o)?).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut area_evaluated = Vec::new();
    let mut area_at = Vec::new();
    let mut area_frames: Vec<Option<opo_engine::RoofFrame>> = Vec::new();
    let mut area_labels: Vec<Option<String>> = Vec::new();
    for (o, t) in area_objects.iter().zip(&area_types) {
        let element =
            o.get("element")
                .and_then(|v| v.as_u64())
                .ok_or("`element` is the position of the host in `elements`")? as usize;
        let roof = elements.get(element).ok_or_else(|| {
            format!("an object names element {element}, which is not in the scene")
        })?;
        let mut host = roof.provides().map_err(|e| e.to_string())?;
        let frame = sheet::area_frame(o, roof, t)?;
        if let Some(f) = &frame {
            for (k, v) in f.provides() {
                host.insert(k, v);
            }
        }
        area_evaluated.push(sheet::evaluate_in_element(
            &lib,
            t,
            o,
            roof,
            &host,
            frame.is_some(),
            &context,
        )?);
        let at = match o.get("at").and_then(|v| v.as_array()).map(Vec::as_slice) {
            Some([x, y]) => [x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)],
            None => [0.0, 0.0],
            _ => return Err("an object in an element has `at` as [x, y]".into()),
        };
        let angle = o.get("angle").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let lift = o.get("elevation").and_then(|v| v.as_f64()).unwrap_or(0.0);
        area_at.push((element, at, angle, lift));
        area_frames.push(frame);
        area_labels.push(o.get("name").and_then(|v| v.as_str()).map(str::to_owned));
    }
    let area_placements: Vec<_> = area_evaluated
        .iter()
        .zip(&area_at)
        .zip(area_frames.iter().zip(&area_labels))
        .map(|((e, (element, at, angle, lift)), (frame, label))| {
            let p = match frame {
                Some(f) => opo_engine::AreaPlacement::in_roof(e, *element, f.clone()),
                None => opo_engine::AreaPlacement::new(e, *element, *at).with_elevation(*lift),
            }
            .with_angle(*angle);
            match label {
                Some(l) => p.with_label(l),
                None => p,
            }
        })
        .collect();
    let element_refs: Vec<_> = elements.iter().collect();
    let free_types = free_objects
        .iter()
        .map(|o| lib.load(&folder(o)?).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let free_evaluated = free_objects
        .iter()
        .zip(&free_types)
        .map(|(o, t)| {
            t.evaluate_in(
                &lib,
                &obj(o.get("values")),
                &obj(o.get("inputs")),
                None,
                &context,
            )
            .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let text = if out
        .as_ref()
        .is_some_and(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("ifc")))
    {
        let options = opo_ifc::Options::new()
            .with_schema(schema)
            .with_context(context)
            .with_lod(lod);
        // The elements stand where they are drawn; an object in one is written with the
        // opening it cuts (proposal 0048).
        let walls: Vec<_> = wall_refs.iter().map(|w| opo_ifc::Wall::new(w)).collect();
        let hosted: Vec<_> = placements
            .iter()
            .map(|p| opo_ifc::Hosted::new(*p))
            .collect();
        let mut free: Vec<_> = elements
            .iter()
            .map(|e| opo_ifc::Free::new(e, [0.0, 0.0]))
            .collect();
        // Areas name their host by its place among the elements, so the free objects follow.
        for (o, e) in free_objects.iter().zip(&free_evaluated) {
            let at = match o.get("at").and_then(|v| v.as_array()).map(Vec::as_slice) {
                Some([x, y]) => [x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)],
                _ => return Err("an object that stands free needs `at` as [x, y]".into()),
            };
            let f = |k: &str| o.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
            let mut free_one = opo_ifc::Free::new(e, at).with_rotation(f("angle"));
            free_one.height = f("elevation");
            free.push(free_one);
        }
        let areas: Vec<_> = area_placements
            .iter()
            .map(|a| {
                let mut h = opo_ifc::AreaHosted::new(a.object, a.host, a.at);
                h.angle = a.angle;
                h.elevation = a.elevation;
                h.frame = a.frame.clone();
                h
            })
            .collect();
        opo_ifc::write_scene_with_areas(&walls, &hosted, &free, &[], &areas, &options)
            .map_err(|e| e.to_string())?
    } else {
        if !free_objects.is_empty() {
            return Err(
                "objects that stand free (no `wall`, no `element`) are written to IFC only: use -o FILE.ifc"
                    .into(),
            );
        }
        let scene = opo_engine::build_scene_with(
            &opo_engine::SceneInput::new(lod)
                .with_walls(&wall_refs)
                .with_objects(&placements)
                .with_others(&element_refs)
                .with_area_objects(&area_placements),
        )
        .map_err(|e| e.to_string())?;
        for w in scene.objects.iter().flat_map(|o| &o.warnings) {
            eprintln!("warning: {w}");
        }
        for (i, w) in scene.walls.iter().enumerate() {
            for n in &w.notes {
                let kind = if n.ends_with("does not fit") {
                    "warning"
                } else {
                    "note"
                };
                eprintln!("{kind}: wall {}: {n}", i + 1);
            }
        }

        serde_json::to_string_pretty(&scene).map_err(|e| e.to_string())?
    };
    match out {
        Some(f) => std::fs::write(&f, text).map_err(|e| format!("{}: {e}", f.display()))?,
        None => println!("{text}"),
    }
    Ok(true)
}

/// Today's date (UTC) as YYYY-MM-DD.
fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0) as i64;
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn build(args: &[String]) -> Result<bool, String> {
    let (mut library, mut base, mut out, mut timestamp, mut package) = (
        None::<PathBuf>,
        None::<String>,
        None::<PathBuf>,
        today(),
        false,
    );
    let mut sources = Vec::<PathBuf>::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = |what: &str| it.next().cloned().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "--library" => library = Some(next("a folder")?.into()),
            "--base" => base = Some(next("a path")?),
            "-o" => out = Some(next("a folder")?.into()),
            "--timestamp" => timestamp = next("a date")?,
            "--package" => package = true,
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => sources.push(s.into()),
        }
    }
    let library = library.ok_or("build needs --library ROOT")?;
    if sources.is_empty() {
        return Err("build needs at least one source folder".into());
    }
    if base.is_some() && sources.len() > 1 {
        return Err("--base applies to one source only".into());
    }
    let lib = opo_source::Library::load(&library).map_err(|e| e.to_string())?;
    let out = out.unwrap_or_else(|| library.join("build"));
    let root_abs = library
        .canonicalize()
        .map_err(|e| format!("{}: {e}", library.display()))?;
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: out.clone(),
    };
    for src in &sources {
        let base = match &base {
            Some(b) => b.clone(),
            None => {
                let abs = src
                    .canonicalize()
                    .map_err(|e| format!("{}: {e}", src.display()))?;
                let rel = abs.strip_prefix(&root_abs).map_err(|_| {
                    format!("{} is not under --library; give --base", src.display())
                })?;
                format!("library/{}", rel.to_string_lossy().replace('\\', "/"))
            }
        };
        let (object, _) = opo_source::read_source_dir(src).map_err(|e| e.to_string())?;
        if object.get("status").and_then(serde_json::Value::as_str) == Some("planned") {
            println!("{}: planned, not built", src.display());
            continue;
        }
        let built = opo_source::compile_dir(src, &lib, &base, &resolver, &timestamp)
            .map_err(|e| format!("{}: {e}", src.display()))?;
        for s in &built.skipped {
            println!(
                "{}: rule set {s} left out (values still to verify)",
                src.display()
            );
        }
        let mut doc = built.base;
        let r = opo_build::bake(&mut doc, &resolver, &base)
            .map_err(|e| format!("{}: {e}", src.display()))?;
        let dir = out.join(&base);
        std::fs::create_dir_all(dir.join("layers"))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(dir.join("object.ifcx"), doc.to_json()).map_err(|e| e.to_string())?;
        for (f, d) in &built.layers {
            std::fs::write(dir.join("layers").join(f), d.to_json()).map_err(|e| e.to_string())?;
        }
        if built.layers.is_empty() {
            let _ = std::fs::remove_dir(dir.join("layers"));
        }
        if package {
            let file = dir.with_extension("opo");
            opo_build::pack(&dir, &file).map_err(|e| e.to_string())?;
            println!(
                "{}: {} ({} meshes, {} curves)",
                src.display(),
                file.display(),
                r.meshes,
                r.curves
            );
        } else {
            println!(
                "{}: {} ({} meshes, {} curves, {} layers)",
                src.display(),
                dir.display(),
                r.meshes,
                r.curves,
                built.layers.len()
            );
        }
    }
    Ok(true)
}

fn export(args: &[String]) -> Result<bool, String> {
    let (mut library, mut base, mut out, mut folder) = (
        None::<PathBuf>,
        None::<String>,
        None::<PathBuf>,
        None::<PathBuf>,
    );
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = |what: &str| it.next().cloned().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "--library" => library = Some(next("a folder")?.into()),
            "--base" => base = Some(next("a path")?),
            "-o" => out = Some(next("a folder")?.into()),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if folder.is_none() => folder = Some(s.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    let (folder, library) = (
        folder.ok_or("export needs an object folder")?,
        library.ok_or("export needs --library ROOT")?,
    );
    let (base, out) = (
        base.ok_or("export needs --base PATH (the object's repository path)")?,
        out.ok_or("export needs -o SOURCE")?,
    );
    let ex = opo_source::export_dir(&folder, &base).map_err(|e| e.to_string())?;
    let mut lib = opo_source::Library::load(&library).map_err(|e| e.to_string())?;
    lib.merge(&ex.library).map_err(|e| e.to_string())?;
    lib.save(&library).map_err(|e| e.to_string())?;
    ex.write(&out).map_err(|e| e.to_string())?;
    println!(
        "{}: object.yaml and {} layers; registries in {}",
        out.display(),
        ex.layers.len(),
        library.display()
    );
    Ok(true)
}

/// Write a compiled object, baked, into `<out>/<base>`.
fn write_built(
    built: opo_source::Compiled,
    out: &Path,
    base: &str,
    resolver: &DirResolver,
) -> Result<(PathBuf, opo_build::BakeReport), String> {
    let mut doc = built.base;
    let r = opo_build::bake(&mut doc, resolver, base).map_err(|e| e.to_string())?;
    let dir = out.join(base);
    std::fs::create_dir_all(dir.join("layers")).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join("object.ifcx"), doc.to_json()).map_err(|e| e.to_string())?;
    for (f, d) in &built.layers {
        std::fs::write(dir.join("layers").join(f), d.to_json()).map_err(|e| e.to_string())?;
    }
    if built.layers.is_empty() {
        let _ = std::fs::remove_dir(dir.join("layers"));
    }
    Ok((dir, r))
}

fn generate(args: &[String]) -> Result<bool, String> {
    let (mut library, mut out, mut timestamp, mut only) = (
        None::<PathBuf>,
        None::<PathBuf>,
        today(),
        Vec::<String>::new(),
    );
    let mut ifc_dir = None::<PathBuf>;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = |what: &str| it.next().cloned().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "--library" => library = Some(next("a folder")?.into()),
            "-o" => out = Some(next("a folder")?.into()),
            "--ifc" => ifc_dir = Some(next("a folder")?.into()),
            "--timestamp" => timestamp = next("a date")?,
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => only.push(s.into()),
        }
    }
    let library = library.ok_or("generate needs --library ROOT")?;
    let out = out.unwrap_or_else(|| library.join("build"));
    let mut lib = opo_source::Library::load(&library).map_err(|e| e.to_string())?;
    let sources = opo_source::TemplateSources::load(&library).map_err(|e| e.to_string())?;
    let ifc_dir = ifc_dir.unwrap_or_else(|| library.join("ifc"));
    let ifc = opo_source::IfcData::load(&ifc_dir).map_err(|e| e.to_string())?;
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: out.clone(),
    };
    for c in &only {
        if !sources.classes.contains_key(c) {
            return Err(format!("{c} is not in templates/classes.yaml"));
        }
    }
    for (class, entry) in &sources.classes {
        if !only.is_empty() && !only.contains(class) {
            continue;
        }
        let (src, layers, refs) = opo_source::generate(
            class,
            entry,
            &sources,
            &ifc,
            &opo_source::GeneratorOptions::default(),
        )
        .map_err(|e| e.to_string())?;
        lib.merge(&refs).map_err(|e| e.to_string())?;
        let base = format!("library/templates/{class}");
        let built = opo_source::compile(&src, &layers, &lib, &base, &resolver, &timestamp)
            .map_err(|e| format!("{class}: {e}"))?;
        let (dir, r) =
            write_built(built, &out, &base, &resolver).map_err(|e| format!("{class}: {e}"))?;
        println!(
            "{class:<22} {} ({} meshes, {} curves)",
            dir.display(),
            r.meshes,
            r.curves
        );
    }
    Ok(true)
}

fn compare(args: &[String]) -> Result<bool, String> {
    let mut opts = opo_check::CompareOptions::default();
    let mut dirs = Vec::new();
    for a in args {
        match a.as_str() {
            "--ignore-generator" => opts.ignore_generator = true,
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => dirs.push(PathBuf::from(s)),
        }
    }
    let [a, b] = dirs.as_slice() else {
        return Err("compare needs two object folders".into());
    };
    let diffs = opo_check::compare_dirs(a, b, &opts)?;
    for d in &diffs {
        println!("  - {d}");
    }
    println!(
        "{}: {}",
        b.display(),
        if diffs.is_empty() {
            "same".to_owned()
        } else {
            format!("{} difference(s)", diffs.len())
        }
    );
    Ok(diffs.is_empty())
}

/// `opo ifc UML_DIR [-o OUT]`: write elements.json and psets.json from the IFC UML sources.
fn ifc(args: &[String]) -> Result<bool, String> {
    let (mut dir, mut out) = (None::<PathBuf>, PathBuf::from("."));
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-o" => out = it.next().ok_or("-o needs a folder")?.into(),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if dir.is_none() => dir = Some(s.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    let dir = dir.ok_or("ifc needs the folder of the .uml files")?;
    let (elements, psets) = opo_source::extract_ifc_uml(&dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    for (name, v) in [("elements.json", &elements), ("psets.json", &psets)] {
        let p = out.join(name);
        std::fs::write(
            &p,
            serde_json::to_string(v).map_err(|e| e.to_string())? + "\n",
        )
        .map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let sets: usize = psets.as_object().map_or(0, |m| {
        m.values()
            .filter_map(serde_json::Value::as_array)
            .map(Vec::len)
            .sum()
    });
    println!(
        "{} classes, {sets} property and quantity sets → {}",
        elements.as_array().map_or(0, Vec::len),
        out.display()
    );
    Ok(true)
}

/// `opo catalogue --library ROOT [-o FILE]`: the object catalogue as Markdown.
fn catalogue(args: &[String]) -> Result<bool, String> {
    let (mut library, mut out) = (None::<PathBuf>, None::<PathBuf>);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--library" => library = Some(it.next().ok_or("--library needs a folder")?.into()),
            "-o" => out = Some(it.next().ok_or("-o needs a file")?.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    let library = library.ok_or("catalogue needs --library ROOT")?;
    let cat = opo_source::catalogue(&library).map_err(|e| e.to_string())?;
    let md = cat.to_markdown();
    match out {
        Some(f) => {
            if let Some(d) = f.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&f, md).map_err(|e| format!("{}: {e}", f.display()))?;
            println!("{} objects → {}", cat.entries.len(), f.display());
        }
        None => print!("{md}"),
    }
    for p in &cat.problems {
        println!("  - {p}");
    }
    Ok(cat.problems.is_empty())
}

/// `opo coverage --library ROOT --ifc DIR [-o FILE]`: the IFC coverage table as Markdown.
fn coverage(args: &[String]) -> Result<bool, String> {
    let (mut library, mut ifc, mut out) = (None::<PathBuf>, None::<PathBuf>, None::<PathBuf>);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = |what: &str| it.next().cloned().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "--library" => library = Some(next("a folder")?.into()),
            "--ifc" => ifc = Some(next("a folder")?.into()),
            "-o" => out = Some(next("a file")?.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    let library = library.ok_or("coverage needs --library ROOT")?;
    let ifc = ifc.ok_or("coverage needs --ifc DIR (the output of opo ifc)")?;
    let cov = opo_source::coverage(&library, &ifc).map_err(|e| e.to_string())?;
    let md = cov.to_markdown();
    match out {
        Some(f) => {
            if let Some(d) = f.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&f, md).map_err(|e| format!("{}: {e}", f.display()))?;
            println!("{} classes → {}", cov.rows.len(), f.display());
        }
        None => print!("{md}"),
    }
    for c in &cov.unknown {
        println!("  - templates/classes.yaml: {c} is not a concrete IFC element class");
    }
    Ok(cov.unknown.is_empty())
}

/// `opo audit [--plans] [--sizes] [--pairs] [--drawings] [--lines] [--sections] [--plan-cuts] [--scenes] [--known FILE] BUILT_ROOT [OBJECT...]`: see [`audit::run`].
/// `opo fingerprint BUILT_ROOT [-o FILE.json] [OBJECT...]`.
fn fingerprint(args: &[String]) -> Result<bool, String> {
    let (mut out, mut rest) = (None::<PathBuf>, Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" => out = Some(it.next().ok_or("-o needs a file")?.into()),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => rest.push(s.to_string()),
        }
    }
    let root = rest
        .first()
        .ok_or("fingerprint needs the built library folder")?;
    let v = changes::fingerprint(Path::new(root), &rest[1..])?;
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    match out {
        Some(p) => std::fs::write(&p, text).map_err(|e| format!("{}: {e}", p.display()))?,
        None => println!("{text}"),
    }
    Ok(true)
}

/// `opo changes BEFORE.json AFTER.json [-o FILE.md]`.
fn changes(args: &[String]) -> Result<bool, String> {
    let (mut out, mut files) = (None::<PathBuf>, Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" => out = Some(it.next().ok_or("-o needs a file")?.into()),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => files.push(PathBuf::from(s)),
        }
    }
    let [a, b] = files.as_slice() else {
        return Err("changes needs two fingerprint files".into());
    };
    let read = |p: &PathBuf| -> Result<serde_json::Value, String> {
        serde_json::from_str(
            &std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
        )
        .map_err(|e| format!("{}: {e}", p.display()))
    };
    let (md, n) = changes::compare(&read(a)?, &read(b)?);
    let text = format!("{md}\nCHANGED {n}\n");
    match out {
        Some(p) => std::fs::write(&p, &text).map_err(|e| format!("{}: {e}", p.display()))?,
        None => print!("{text}"),
    }
    Ok(true)
}

fn audit(args: &[String]) -> Result<bool, String> {
    let plans = args.iter().any(|a| a == "--plans");
    let sizes = args.iter().any(|a| a == "--sizes");
    let ports = args.iter().any(|a| a == "--ports");
    let lods = args.iter().any(|a| a == "--lods");
    let pairs = args.iter().any(|a| a == "--pairs");
    let drawings = args.iter().any(|a| a == "--drawings");
    let lines = args.iter().any(|a| a == "--lines");
    let sections = args.iter().any(|a| a == "--sections");
    let plan_cuts = args.iter().any(|a| a == "--plan-cuts");
    let scenes = args.iter().any(|a| a == "--scenes");
    let args: Vec<String> = args
        .iter()
        .filter(|a| {
            *a != "--plans"
                && *a != "--sizes"
                && *a != "--ports"
                && *a != "--lods"
                && *a != "--pairs"
                && *a != "--drawings"
                && *a != "--lines"
                && *a != "--sections"
                && *a != "--plan-cuts"
                && *a != "--scenes"
        })
        .cloned()
        .collect();
    let known = args.iter().position(|a| a == "--known");
    let known_path = known.and_then(|i| args.get(i + 1)).cloned();
    if known.is_some() && known_path.is_none() {
        return Err("--known needs the file with the known overlaps".into());
    }
    let args: Vec<String> = match known {
        Some(i) => args
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i && *j != i + 1)
            .map(|(_, a)| a.clone())
            .collect(),
        None => args,
    };
    if let Some(i) = args.iter().position(|a| a == "--floor") {
        let spec = args.get(i + 1).ok_or("--floor needs a scene SPEC.json")?;
        return audit::floor(Path::new(spec));
    }
    let root = args.first().ok_or("audit needs the built library folder")?;
    audit::run(
        Path::new(root),
        &args[1..],
        audit::Checks {
            plans,
            sizes,
            ports,
            lods,
            pairs,
            drawings,
            lines,
            sections,
            plan_cuts,
        },
        scenes,
        known_path.as_deref().map(Path::new),
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        None | Some("-h") | Some("--help") => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some("check") => check(&args[1..]),
        Some("bake") => bake(&args[1..]),
        Some("pack") => pack(&args[1..]),
        Some("unpack") => unpack(&args[1..]),
        Some("render") => render(&args[1..]),
        Some("scene") => scene(&args[1..]),
        Some("walls") => walls(&args[1..]),
        Some("section") => scene_section(&args[1..]),
        Some("exact") => exact(&args[1..]),
        Some("ifc-objects") => ifc_objects::run(&args[1..]),
        Some("audit") => audit(&args[1..]),
        Some("fingerprint") => fingerprint(&args[1..]),
        Some("changes") => changes(&args[1..]),
        Some("build") => build(&args[1..]),
        Some("export") => export(&args[1..]),
        Some("generate") => generate(&args[1..]),
        Some("compare") => compare(&args[1..]),
        Some("ifc") => ifc(&args[1..]),
        Some("catalogue") => catalogue(&args[1..]),
        Some("coverage") => coverage(&args[1..]),
        Some(other) => Err(format!("unknown command '{other}'")),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("opo: {e}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// The convex pieces of a body to draw its edges beyond a cut: quick, and an approximation where
/// a part is curved (a cutter of a curved part is not taken off, a loft is left out), because
/// the lines beyond a cut are a background; the cut itself is exact as far as it is drawn.
fn beyond_pieces(body: &opo_recipe::exact::Body) -> Option<Vec<opo_recipe::convex::Convex>> {
    use opo_recipe::exact::Body;
    // A difference of a difference is one difference: the cutters of both come off the base.
    if let Body::Difference { from, minus } = body
        && let Body::Difference {
            from: inner,
            minus: inner_minus,
        } = &**from
    {
        let mut all = inner_minus.clone();
        all.extend(minus.iter().cloned());
        return beyond_pieces(&Body::Difference {
            from: inner.clone(),
            minus: all,
        });
    }
    // Straight-edged solids, and walls and slabs with straight openings, are exact.
    let straight = |b: &Body| opo_recipe::convex::from_body(b).is_some();
    let exact = match body {
        Body::Difference { from, minus } => {
            straight(from) && minus.iter().all(straight) && minus.len() <= 60
        }
        _ => true,
    };
    if exact {
        if let Ok(p) = opo_recipe::solids::pieces(body) {
            return Some(p);
        }
    }
    // A cutter that is curved (a corner cut) is left off, but the straight ones stay: a wall's
    // top face or top line must still end the wall under the roof.
    if let Body::Difference { from, minus } = body {
        // A curved cutter that facets into straight solids (a round window's opening) is taken
        // off as its facets.
        let kept: Vec<Body> = minus
            .iter()
            .filter_map(|b| {
                if straight(b) {
                    Some(b.clone())
                } else {
                    let f = b.faceted(24);
                    straight(&f).then_some(f)
                }
            })
            .collect();
        // A wall along an arc is faceted too.
        let base = if straight(from) {
            Some((**from).clone())
        } else {
            let f = from.faceted(48);
            straight(&f).then_some(f)
        };
        if let Some(base) = base
            && kept.len() <= minus.len()
            && !kept.is_empty()
            && kept.len() <= 60
        {
            let partial = Body::Difference {
                from: Box::new(base),
                minus: kept,
            };
            if let Ok(p) = opo_recipe::solids::pieces(&partial) {
                return Some(p);
            }
        }
    }
    if let Some(p) = opo_recipe::convex::from_body(&body.faceted(48)) {
        return Some(p);
    }
    match body {
        Body::Union { of } => Some(of.iter().filter_map(beyond_pieces).flatten().collect()),
        Body::Difference { from, .. } => beyond_pieces(from),
        Body::Revolution { .. } => audit::revolution_pieces(body),
        // A spiral step (proposal 0063), as the slices the overlap check uses.
        Body::SpiralStep { .. } => audit::spiral_step_pieces(body, 6.0, 1.5),
        _ => None,
    }
}

/// Where the plane `x = at` (for `x`) or `y = at` (else) crosses a straight wall path squarely:
/// the distance along the path, the unit normal to the left of the path, and the point.
fn crossing(path: &[[f64; 2]], axis: char, at: f64) -> Option<(f64, [f64; 2], [f64; 2])> {
    let k = if axis == 'x' { 0 } else { 1 };
    let mut done = 0.0;
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if len < 1e-9 {
            continue;
        }
        // Square to the plane: the path runs along its normal.
        if d[k].abs() / len > 0.9998 && (a[k] - at) * (b[k] - at) <= 0.0 {
            let t = (at - a[k]) / d[k];
            let point = [a[0] + d[0] * t, a[1] + d[1] * t];
            return Some((done + t * len, [-d[1] / len, d[0] / len], point));
        }
        done += len;
    }
    None
}
