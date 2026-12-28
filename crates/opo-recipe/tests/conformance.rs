//! Runs `conformance/objects/*.json` of the pinned spec: for every case, the derived values,
//! checks, IFC properties, quantities, ports, and the solid count and volume of every item of
//! `model.medium`, `model.high` and `void`, and expressions over data steps (`steps`). A case may
//! expect a refusal (`expected.error`), a geometry item may ask for the volume of the exact solid
//! (`exact: true`), count the exact curves of a curve item (`exact_curves`) or give the exact areas
//! of a region item (`areas`), or count the planar and twisted faces of a loft body (`exact_faces`).

use std::path::{Path, PathBuf};

use opo_feel::Value;
use opo_ifcx::{compose, load_object_dir};
use opo_model::TypeDefinition;
use opo_recipe::{Evaluation, Input, Resolver, run};
use serde_json::{Map, Value as Json};

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn load(dir: &Path) -> TypeDefinition {
    let obj = load_object_dir(dir).unwrap_or_else(|e| panic!("{e}"));
    let c = compose(std::slice::from_ref(&obj.base)).unwrap();
    let t = c.type_node().expect("type node");
    TypeDefinition::from_attributes(&c.node(t).unwrap().attributes)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
}

/// Object ids `opo-format.org/<path>` are folders of the standard repository.
struct SpecResolver(PathBuf);

impl Resolver for SpecResolver {
    fn resolve(&self, id: &str) -> Option<TypeDefinition> {
        id.strip_prefix("opo-format.org/")
            .map(|p| load(&self.0.join(p)))
    }
}

/// Numbers within 1e-9 (relative 1e-9 above 1); lists and objects item by item.
fn close(got: &Json, want: &Json) -> bool {
    match (got, want) {
        (Json::Number(a), Json::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            (a - b).abs() <= 1e-9 * b.abs().max(1.0)
        }
        (Json::Array(a), Json::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| close(x, y))
        }
        (Json::Object(a), Json::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, x)| b.get(k).is_some_and(|y| close(x, y)))
        }
        _ => got == want,
    }
}

fn obj(v: Option<&Json>) -> Map<String, Json> {
    v.and_then(Json::as_object).cloned().unwrap_or_default()
}

fn cmp(out: &mut Vec<String>, what: String, got: Json, want: &Json) {
    if !close(&got, want) {
        out.push(format!("{what}: want {want}, got {got}"));
    }
}

/// Property sets (proposal 0022): each listed name takes the expression at
/// `bsi::ifc::prop::<name>` of `opo::ifc.properties` first, else the parameter of that name;
/// `null` is not written. Also the names with no source (`unsourced_properties`) and the names
/// with both whose values differ (`shadowed_properties`).
fn check_property_sets(
    def: &TypeDefinition,
    ev: &Evaluation,
    expected: &Json,
    out: &mut Vec<String>,
) {
    let listed: Vec<(String, String)> = match &def.ifc.property_sets {
        Some(Json::Object(m)) => m
            .iter()
            .flat_map(|(set, names)| {
                names
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Json::as_str)
                    .map(|n| (set.clone(), n.to_string()))
                    .collect::<Vec<_>>()
            })
            .collect(),
        _ => Vec::new(),
    };
    let key_value = |name: &str| -> Option<Json> {
        let expr = def
            .ifc
            .properties
            .as_ref()?
            .get(&format!("bsi::ifc::prop::{name}"))?;
        Some(match expr {
            Json::String(s) => ev
                .eval(s)
                .map(|v| v.to_json())
                .unwrap_or_else(|e| Json::String(e.to_string())),
            lit => lit.clone(),
        })
    };
    let param_value = |name: &str| opo_feel::Env::get(&ev.env, name).map(Value::to_json);
    let source = |name: &str| key_value(name).or_else(|| param_value(name));
    for (set, props) in obj(expected.get("ifc_property_sets")) {
        for (name, want) in obj(Some(&props)) {
            if !listed.contains(&(set.clone(), name.clone())) {
                out.push(format!(
                    "property set {set}.{name} is not listed in property_sets"
                ));
                continue;
            }
            let got = source(&name).unwrap_or(Json::Null);
            cmp(out, format!("property set {set}.{name}"), got, &want);
        }
    }
    if let Some(Json::Array(want)) = expected.get("unsourced_properties") {
        let got: Vec<Json> = listed
            .iter()
            .filter(|(_, n)| source(n).is_none())
            .map(|(_, n)| Json::String(n.clone()))
            .collect();
        if &got != want {
            out.push(format!("unsourced properties: want {want:?}, got {got:?}"));
        }
    }
    if let Some(Json::Array(want)) = expected.get("shadowed_properties") {
        let got: Vec<Json> = listed
            .iter()
            .filter(|(_, n)| matches!((key_value(n), param_value(n)), (Some(k), Some(p)) if !close(&k, &p)))
            .map(|(_, n)| Json::String(n.clone()))
            .collect();
        if &got != want {
            out.push(format!("shadowed properties: want {want:?}, got {got:?}"));
        }
    }
}

fn check_case(def: &TypeDefinition, ev: &Evaluation, expected: &Json, out: &mut Vec<String>) {
    for (name, want) in obj(expected.get("derived")) {
        let got = opo_feel::Env::get(&ev.env, &name)
            .map(Value::to_json)
            .unwrap_or(Json::Null);
        cmp(out, format!("derived {name}"), got, &want);
    }
    for c in def.checks() {
        let want = &expected["checks"][&c.id];
        let got = ev
            .eval(&c.expr)
            .map(|v| v.to_json())
            .unwrap_or_else(|e| Json::String(e.to_string()));
        cmp(out, format!("check {}", c.id), got, want);
    }
    for (k, want) in obj(expected.get("ifc_properties")) {
        let expr = &def.ifc.properties.as_ref().unwrap()[&k];
        let got = match expr {
            Json::String(s) => ev
                .eval(s)
                .map(|v| v.to_json())
                .unwrap_or_else(|e| Json::String(e.to_string())),
            lit => lit.clone(),
        };
        cmp(out, format!("property {k}"), got, &want);
    }
    check_property_sets(def, ev, expected, out);
    let qsets = def.ifc.quantity_sets().unwrap();
    for (k, want) in obj(expected.get("quantities")) {
        let (set, name) = k.split_once('.').unwrap();
        let qs = &qsets.iter().find(|(n, _)| n == set).unwrap().1;
        let got = ev
            .eval(qs.values[name].as_str().unwrap())
            .map(|v| v.to_json())
            .unwrap_or(Json::Null);
        cmp(out, format!("quantity {k}"), got, &want);
    }
    let want_ports = obj(expected.get("ports"));
    for p in def.ports.iter().flatten() {
        if let Some(w) = &p.when {
            if !matches!(ev.eval(w), Ok(Value::Bool(true))) {
                if want_ports.contains_key(&p.name) {
                    out.push(format!("port {} should be active", p.name));
                }
                continue;
            }
        }
        let Some(want) = want_ports.get(&p.name) else {
            out.push(format!("port {} should not be active", p.name));
            continue;
        };
        for (field, expr) in [
            ("nominal_size", &p.nominal_size),
            ("position", &p.position),
            ("direction", &p.direction),
        ] {
            let got = ev.eval(expr).map(|v| v.to_json()).unwrap_or(Json::Null);
            cmp(out, format!("port {}.{field}", p.name), got, &want[field]);
        }
    }
    // Data steps (a grid): FEEL expressions over the step results and the environment.
    if let Some(Json::Array(steps)) = expected.get("steps") {
        let mut scope = ev.env.clone();
        for (k, v) in &ev.geometry {
            scope.set(k.clone(), v.clone());
        }
        for st in steps {
            let expr = st["expr"].as_str().unwrap();
            let got = opo_feel::eval_str(expr, &scope)
                .map(|v| v.to_json())
                .unwrap_or_else(|e| Json::String(e.to_string()));
            cmp(out, format!("step expression {expr}"), got, &st["expected"]);
        }
    }
    // `warnings`: the problems the run reports without stopping (proposal 0047): one text for
    // each, which the warning contains, in order; an empty list means there are none.
    if let Some(Json::Array(want)) = expected.get("warnings") {
        let got = &ev.warnings;
        let ok = got.len() == want.len()
            && got
                .iter()
                .zip(want)
                .all(|(g, w)| g.contains(w.as_str().unwrap()));
        if !ok {
            out.push(format!("warnings {got:?}, want texts {want:?}"));
        }
    }
    // `renamed`: the names and options the run read through an alias (proposal 0074), as
    // `{alias, name}` and `{option_alias, option, name}` (a pair from a nested object also has
    // `object`); the same pairs in any order, none for an empty list.
    if let Some(Json::Array(want)) = expected.get("renamed") {
        let mut got: Vec<String> = ev
            .renamed
            .iter()
            .map(|r| serde_json::to_string(&serde_json::to_value(r).unwrap()).unwrap())
            .collect();
        let mut want: Vec<String> = want
            .iter()
            .map(|w| serde_json::to_string(w).unwrap())
            .collect();
        got.sort();
        want.sort();
        if got != want {
            out.push(format!("renamed {got:?}, want {want:?}"));
        }
    }
    for (rep, items) in obj(expected.get("geometry")) {
        for item in items.as_array().unwrap() {
            let step = item["geometry"].as_str().unwrap();
            // `flat` (proposal 0060): what the option `flat_solids` makes of the item's exact
            // bodies, in order: `parts` (kind, and for a polyhedron `faces`, `inner_loops`,
            // `corners` and `volume`) and `warnings`. The usual `solids` and `volume` of the item
            // stay those of the recipe, whatever the option.
            if let Some(want) = item.get("flat") {
                check_flat(ev, &rep, step, want, out);
            }
            // `exact_curves`: the exact curves of a curve item, counted by kind (proposal 0012):
            // `{"line": n, "arc": m}`, a line being degree 1 and an arc degree 2.
            if let Some(want) = item.get("exact_curves") {
                let curves: Vec<opo_recipe::exact::NurbsCurve> = match ev.items(step) {
                    Ok(g) => g
                        .into_iter()
                        .flat_map(|g| match g.exact {
                            Some(opo_recipe::exact::Exact::Curves { curves, .. }) => curves,
                            _ => Vec::new(),
                        })
                        .collect(),
                    Err(e) => {
                        out.push(format!("{rep} {step}: {e}"));
                        continue;
                    }
                };
                // Only the kinds the case names are counted: the case lists every kind present.
                let count = |d: usize| curves.iter().filter(|c| c.degree == d).count() as u64;
                let got = serde_json::json!({"line": count(1), "arc": count(2)});
                if &got != want {
                    out.push(format!("{rep} {step}: exact curves {got}, want {want}"));
                }
                continue;
            }
            // `areas`: the exact area of each region of a region item, in order (proposal 0013).
            if let Some(Json::Array(want)) = item.get("areas") {
                let got: Vec<f64> = match ev.items(step) {
                    Ok(g) => g
                        .into_iter()
                        .filter_map(|g| match g.exact {
                            Some(opo_recipe::exact::Exact::Profile { profile, .. }) => {
                                Some(profile.area())
                            }
                            _ => None,
                        })
                        .collect(),
                    Err(e) => {
                        out.push(format!("{rep} {step}: {e}"));
                        continue;
                    }
                };
                // Plan areas that went through the engine's polygon operations are good to a few
                // nanometres of coordinate; an item may say so with `tolerance` (relative).
                let tol = item.get("tolerance").and_then(Json::as_f64).unwrap_or(1e-9);
                let ok = got.len() == want.len()
                    && got.iter().zip(want).all(|(g, w)| {
                        (g - w.as_f64().unwrap()).abs() <= tol * w.as_f64().unwrap().abs().max(1.0)
                    });
                if !ok {
                    out.push(format!("{rep} {step}: areas {got:?}, want {want:?}"));
                }
                continue;
            }
            // `kind: "face"` (proposal 0033): the faces of a step, counted (`faces`), with the
            // sum of their exact areas (`area`, relative `tolerance`) and, if given, the unit
            // `normal` of the first (absolute 1e-9). A face is no solid and has no volume.
            if item.get("kind").and_then(Json::as_str) == Some("face") {
                let found = match ev.items(step) {
                    Ok(g) => g,
                    Err(e) => {
                        out.push(format!("{rep} {step}: {e}"));
                        continue;
                    }
                };
                let bodies: Vec<_> = found
                    .iter()
                    .filter_map(|g| match &g.exact {
                        Some(opo_recipe::exact::Exact::Body { body }) if body.is_face() => {
                            Some(body)
                        }
                        _ => None,
                    })
                    .collect();
                if found.iter().any(|g| g.solid().is_some()) {
                    out.push(format!("{rep} {step}: a face item holds a solid"));
                }
                if bodies.len() != found.len() {
                    out.push(format!("{rep} {step}: a part has no exact face"));
                }
                if let Some(want) = item.get("faces").and_then(Json::as_u64)
                    && bodies.len() as u64 != want
                {
                    out.push(format!("{rep} {step}: {} faces, want {want}", bodies.len()));
                }
                let area: f64 = bodies.iter().filter_map(|b| b.face_area()).sum();
                let want = item["area"].as_f64().unwrap();
                let tol = item["tolerance"].as_f64().unwrap();
                if (area - want).abs() > tol * want.abs() {
                    out.push(format!(
                        "{rep} {step}: area {area}, want {want} (±{tol} relative)"
                    ));
                }
                if let Some(Json::Array(n)) = item.get("normal") {
                    let got = bodies.first().and_then(|b| b.face_normal());
                    let ok = got.is_some_and(|g| {
                        g.iter()
                            .zip(n)
                            .all(|(a, b)| (a - b.as_f64().unwrap()).abs() < 1e-9)
                    });
                    if !ok {
                        out.push(format!("{rep} {step}: normal {got:?}, want {n:?}"));
                    }
                }
                continue;
            }
            let exact = item.get("exact").and_then(Json::as_bool) == Some(true);
            let found = match ev.items(step) {
                Ok(g) => g,
                Err(e) => {
                    out.push(format!("{rep} {step}: {e}"));
                    continue;
                }
            };
            // `exact: true`: the volume of the exact solids (proposal 0012), not of the mesh.
            let exact_volume: f64 = found
                .iter()
                .filter_map(|g| match &g.exact {
                    Some(opo_recipe::exact::Exact::Body { body }) => Some(body.volume()),
                    _ => None,
                })
                .sum();
            let exact_count = found
                .iter()
                .filter(|g| matches!(g.exact, Some(opo_recipe::exact::Exact::Body { .. })))
                .count();
            // `exact_faces`: the faces of the loft bodies, planar or twisted (proposal 0027).
            if let Some(want) = item.get("exact_faces") {
                let (mut planar, mut twisted) = (0u64, 0u64);
                for g in &found {
                    if let Some(opo_recipe::exact::Exact::Body {
                        body: opo_recipe::exact::Body::Loft { sections },
                    }) = &g.exact
                    {
                        for f in opo_recipe::exact::loft_faces(sections) {
                            match f {
                                opo_recipe::exact::LoftFace::Patch { planar: false, .. } => {
                                    twisted += 1
                                }
                                _ => planar += 1,
                            }
                        }
                    }
                }
                if want["planar"].as_u64() != Some(planar)
                    || want["twisted"].as_u64() != Some(twisted)
                {
                    out.push(format!(
                        "{rep} {step}: faces planar {planar}, twisted {twisted}, want {want}"
                    ));
                }
            }
            let solids: Vec<_> = found
                .into_iter()
                .filter_map(|g| g.solid().cloned())
                .collect();
            let (want_n, want_v, tol) = (
                item["solids"].as_u64().unwrap() as usize,
                item["volume"].as_f64().unwrap(),
                item["tolerance"].as_f64().unwrap(),
            );
            let got_v: f64 = if exact {
                exact_volume
            } else {
                solids.iter().map(|s| s.volume()).sum()
            };
            let got_n = if exact { exact_count } else { solids.len() };
            if got_n != want_n {
                out.push(format!("{rep} {step}: {got_n} solids, want {want_n}"));
            }
            let ok = if want_v == 0.0 {
                got_v.abs() < 1e-12
            } else {
                (got_v - want_v).abs() <= tol * want_v.abs()
            };
            if !ok {
                out.push(format!(
                    "{rep} {step}: volume {got_v}, want {want_v} (±{tol} relative)"
                ));
            }
        }
    }
}

/// The bodies of a step after the option `flat_solids`, and the `flat_solids` warnings of the
/// run, against what a case expects (proposal 0060).
fn check_flat(ev: &Evaluation, rep: &str, step: &str, want: &Json, out: &mut Vec<String>) {
    use opo_recipe::exact::{Body, Exact};
    let items = match ev.items(step) {
        Ok(g) => g,
        Err(e) => {
            out.push(format!("{rep} {step}: {e}"));
            return;
        }
    };
    let mut got: Vec<Body> = Vec::new();
    for (i, g) in items.iter().enumerate() {
        if let Some(Exact::Body { body }) = &g.exact {
            got.extend(ev.flat_bodies(step, i, body));
        }
    }
    if let Some(Json::Array(parts)) = want.get("parts") {
        if got.len() != parts.len() {
            out.push(format!(
                "{rep} {step}: {} parts, want {}",
                got.len(),
                parts.len()
            ));
        }
        for (k, (b, w)) in got.iter().zip(parts).enumerate() {
            let kind = match b {
                Body::FlatSolid { .. } => "polyhedron",
                Body::Difference { .. } => "difference",
                Body::Union { .. } => "union",
                Body::Extrusion { .. } => "extrusion",
                _ => "other",
            };
            if w["kind"].as_str() != Some(kind) {
                out.push(format!(
                    "{rep} {step} part {}: kind {kind}, want {}",
                    k + 1,
                    w["kind"]
                ));
            }
            if let Some(tol) = w.get("volume").and_then(Json::as_f64) {
                let v = b.volume();
                if (v - tol).abs() > 1e-9 * tol.abs().max(1.0) {
                    out.push(format!(
                        "{rep} {step} part {}: volume {v}, want {tol}",
                        k + 1
                    ));
                }
            }
            if let Body::FlatSolid { faces } = b {
                let loops: usize = faces.iter().map(|f| f.inner.len()).sum();
                let mut pts: Vec<[f64; 3]> = Vec::new();
                for p in faces.iter().flat_map(|f| f.loops().flatten()) {
                    if !pts
                        .iter()
                        .any(|q| (0..3).all(|i| (p[i] - q[i]).abs() < 1e-9))
                    {
                        pts.push(*p);
                    }
                }
                for (name, n) in [
                    ("faces", faces.len()),
                    ("inner_loops", loops),
                    ("corners", pts.len()),
                ] {
                    if let Some(w) = w.get(name).and_then(Json::as_u64)
                        && w != n as u64
                    {
                        out.push(format!("{rep} {step} part {}: {n} {name}, want {w}", k + 1));
                    }
                }
            }
        }
    }
    if let Some(Json::Array(texts)) = want.get("warnings") {
        let mine: Vec<&String> = ev
            .warnings
            .iter()
            .filter(|w| w.starts_with("flat_solids:") && w.contains(&format!("\"{step}\"")))
            .collect();
        let ok = mine.len() == texts.len()
            && mine
                .iter()
                .zip(texts)
                .all(|(g, w)| g.contains(w.as_str().unwrap()));
        if !ok {
            out.push(format!(
                "{rep} {step}: warnings {mine:?}, want texts {texts:?}"
            ));
        }
    }
}

#[test]
fn object_cases() {
    let spec = spec_dir();
    let suite = spec.join("conformance/objects");
    let mut fixtures: Vec<PathBuf> = std::fs::read_dir(&suite)
        .unwrap_or_else(|e| {
            panic!(
                "{}: {e}; run `git submodule update --init opo-spec`",
                suite.display()
            )
        })
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    fixtures.sort();
    let resolver = SpecResolver(spec.join("conformance/fixtures"));

    let (mut total, mut failed, mut report) = (0, 0, Vec::new());
    for fx in &fixtures {
        let file: Json = serde_json::from_str(&std::fs::read_to_string(fx).unwrap()).unwrap();
        let def = load(&suite.join(file["object"].as_str().unwrap()));
        let fname = fx.file_name().unwrap().to_string_lossy().into_owned();
        for case in file["cases"].as_array().unwrap() {
            total += 1;
            let input = Input::new()
                .with_values(obj(case.get("values")))
                .with_inputs(obj(case.get("inputs")))
                .with_context(obj(case.get("context")))
                .with_flat_solids(
                    case.get("options")
                        .and_then(|o| o.get("flat_solids"))
                        .and_then(Json::as_str)
                        .map(|n| {
                            opo_recipe::FlatSolids::from_name(n)
                                .unwrap_or_else(|| panic!("flat_solids: {n}"))
                        })
                        .unwrap_or_default(),
                );
            let mut problems = Vec::new();
            // A case may say the input is refused: `error: true`, or `error` as a text the message
            // contains.
            match (run(&def, &input, &resolver), case["expected"].get("error")) {
                (Err(e), Some(want)) => {
                    if let Some(want) = want.as_str()
                        && !e.to_string().contains(want)
                    {
                        problems.push(format!("refused with \"{e}\", want \"{want}\""));
                    }
                }
                (Ok(_), Some(want)) => problems.push(format!("should be refused: {want}")),
                (Ok(ev), None) => check_case(&def, &ev, &case["expected"], &mut problems),
                (Err(e), None) => problems.push(format!("run failed: {e}")),
            }
            if !problems.is_empty() {
                failed += 1;
                if report.len() < 40 {
                    report.push(format!(
                        "{fname} {}:\n    {}",
                        case["id"].as_str().unwrap(),
                        problems.join("\n    ")
                    ));
                }
            }
        }
    }
    assert!(
        failed == 0,
        "{failed} of {total} object cases fail:\n{}",
        report.join("\n")
    );
    assert!(total >= 265, "{total} cases: some suites are missing");
    println!("{total} object cases pass");
}
