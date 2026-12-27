//! Validate OPO objects.
//!
//! [`check_dir`] checks an unpacked object folder (`object.ifcx` + `layers/*.ifcx`):
//!
//! 1. **Structure**: every `opo::` attribute is declared by the schema and reads into its type;
//!    the type definition passes [`TypeDefinition::validate`]; no dangling links; layers do not
//!    overlap (spec §5.2); rule-set nodes match the declared rule sets.
//! 2. **Names**: every formula parses and uses only names that exist where it is evaluated
//!    (parameters, slots, earlier derived values, context, earlier recipe steps, `for_each`
//!    variables, operations).
//! 3. **IFC**: property and quantity names are in the IFC 4.3 templates of the class (when
//!    [`IfcTemplates`] are given).
//! 4. **Evaluation**: the object is run at its defaults, for every predefined type, every
//!    option of every choice, every boolean flipped, and every variant in its layers. In each
//!    case the recipe runs, error checks pass (warnings too at the defaults), `model.medium` is
//!    not empty (an opening has a void), IFC properties and quantities evaluate, active ports
//!    are not null, materials exist, and the mesh volume is within 2 % of `GrossVolume`.
//! 5. **Baked geometry**: the baked meshes match the recipe solids at the defaults.

mod compare;

pub use compare::{CompareOptions, compare_dirs};

use std::collections::{HashMap, HashSet};
use std::path::Path;

use opo_feel::{Value, free_names, parse};
use opo_ifcx::{Composition, Document, compose, layer_overlaps, load_object_dir};
use opo_model::{ATTRIBUTE_NAMES, Op, ParameterType, RuleSetNode, TypeDefinition};
use opo_recipe::{Evaluation, Input, Resolver, run};
use serde_json::{Map, Value as Json};

/// Names every formula may use: the context roots (spec §4.4, §4.7).
pub const CONTEXT_ROOTS: [&str; 5] = ["host", "level", "view", "rules", "flip"];

/// IFC 4.3 property and quantity set templates per class: class → set name → property names.
#[derive(Debug, Clone, Default)]
pub struct IfcTemplates {
    by_class: HashMap<String, HashMap<String, HashSet<String>>>,
}

impl IfcTemplates {
    /// Read the extracted template table (`{class: [{name, props: [{name}]}]}`, as
    /// the psets.json written by `opo ifc`).
    pub fn from_json(json: &Json) -> Self {
        let mut by_class = HashMap::new();
        for (class, sets) in json.as_object().into_iter().flatten() {
            let mut m = HashMap::new();
            for s in sets.as_array().into_iter().flatten() {
                let name = s["name"].as_str().unwrap_or_default().to_owned();
                let props = s["props"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["name"].as_str().map(str::to_owned))
                    .collect();
                m.insert(name, props);
            }
            by_class.insert(class.clone(), m);
        }
        IfcTemplates { by_class }
    }

    /// Read the table from a file.
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let json: Json =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self::from_json(&json))
    }

    fn has(&self, class: &str, set: &str, prop: &str) -> bool {
        self.by_class
            .get(class)
            .and_then(|m| m.get(set))
            .is_some_and(|p| p.contains(prop))
    }
}

pub use opo_recipe::load::{DirResolver, load_type, load_type_json};

/// What [`check_dir`] needs besides the folder.
#[non_exhaustive]
pub struct Options<'a> {
    /// Finds nested objects.
    pub resolver: &'a dyn Resolver,
    /// IFC templates for the property-name check; `None` skips it.
    pub ifc: Option<&'a IfcTemplates>,
}

impl<'a> Options<'a> {
    /// Options that find nested objects with `resolver` and skip the property-name check.
    pub fn new(resolver: &'a dyn Resolver) -> Self {
        Options {
            resolver,
            ifc: None,
        }
    }

    /// Check property names against these IFC templates.
    #[must_use]
    pub fn with_ifc(mut self, ifc: &'a IfcTemplates) -> Self {
        self.ifc = Some(ifc);
        self
    }
}

/// The result of checking one object.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Report {
    /// The object id (or the folder when it cannot be read).
    pub object: String,
    /// Every problem found; empty means the object is valid.
    pub errors: Vec<String>,
    /// Number of evaluation cases run.
    pub cases: usize,
    /// Number of cases whose mesh volume was compared with `GrossVolume`.
    pub volume_checks: usize,
    /// Values marked `to_verify` in `opo::provenance` (`file: node: path`); not errors, but
    /// they block a stable release (decision 0017).
    pub to_verify: Vec<String>,
    /// Warnings that do not make the object invalid: a name of `opo::ifc.property_sets` with
    /// no source, or with a key and a parameter whose values differ (proposal 0022); and a
    /// nested object given a value or input it does not declare.
    pub warnings: Vec<String>,
}

impl Report {
    /// True if no problem was found.
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

/// A sample custom outline (an arched opening) for polygon slots that start empty.
fn sample_arch() -> Json {
    let mut p = vec![
        serde_json::json!([-0.5, 0.9]),
        serde_json::json!([0.5, 0.9]),
        serde_json::json!([0.5, 1.9]),
    ];
    for a in (15..180).step_by(15) {
        let t = (a as f64).to_radians();
        p.push(serde_json::json!([0.5 * t.cos(), 1.9 + 0.5 * t.sin()]));
    }
    p.push(serde_json::json!([-0.5, 1.9]));
    Json::Array(p)
}

/// A sample custom outline for closed-curve slots that start empty: the same arched opening,
/// its top a true arc (proposal 0012).
fn sample_arch_curve() -> Json {
    serde_json::json!({
        "start": [-0.5, 0.9],
        "segments": [
            {"line": {"to": [0.5, 0.9]}},
            {"line": {"to": [0.5, 1.9]}},
            {"arc": {"through": [0.0, 2.4], "to": [-0.5, 1.9]}}
        ],
        "closed": true
    })
}

/// Check an unpacked object folder (see the crate documentation).
pub fn check_dir(dir: &Path, opts: &Options) -> Report {
    let mut r = Report {
        object: dir.display().to_string(),
        ..Report::default()
    };
    let obj = match load_object_dir(dir) {
        Ok(o) => o,
        Err(e) => {
            r.errors.push(e.to_string());
            return r;
        }
    };
    let mut docs: Vec<(String, &Document)> = vec![("object.ifcx".into(), &obj.base)];
    docs.extend(obj.layers.iter().map(|(n, d)| (format!("layers/{n}"), d)));
    let all: Vec<Document> = docs.iter().map(|(_, d)| (*d).clone()).collect();
    let comp = match compose(&all) {
        Ok(c) => c,
        Err(e) => {
            r.errors.push(e.to_string());
            return r;
        }
    };
    let base = compose(std::slice::from_ref(&obj.base)).expect("base composes");
    let Some(type_path) = base.type_node().map(str::to_owned) else {
        r.errors
            .push("object.ifcx: no type node (a node with opo::object)".into());
        return r;
    };
    let def =
        match TypeDefinition::from_attributes(&base.node(&type_path).expect("exists").attributes) {
            Ok(d) => d,
            Err(e) => {
                r.errors.push(format!("object.ifcx: {e}"));
                return r;
            }
        };
    r.object = def.object.id.clone();

    structure(&docs, &comp, &obj.layers, &def, &mut r.errors);
    r.to_verify = to_verify(&docs);
    names(&def, &mut r.errors);
    property_sources(&def, &mut r.warnings);
    never_filled_in(&def, &mut r.errors);
    components(&def, opts, &mut r.errors);
    if let Some(t) = opts.ifc {
        ifc_names(&def, t, &mut r.errors);
    }
    evaluation(&docs, &comp, &def, opts, &mut r);
    baked(&obj.base, &def, opts, &mut r.errors);
    r
}

/// The sources of a name listed in `opo::ifc.property_sets` (proposal 0022): the expression at
/// `bsi::ifc::prop::<name>` of `opo::ifc.properties` first, else the parameter of that name.
/// Warns about each listed name that has neither.
fn property_sources(def: &TypeDefinition, warnings: &mut Vec<String>) {
    let Some(Json::Object(sets)) = &def.ifc.property_sets else {
        return;
    };
    for (set, names) in sets {
        for name in names
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
        {
            let key = format!("bsi::ifc::prop::{name}");
            let in_keys = def.ifc.properties.iter().flatten().any(|(k, _)| *k == key);
            let in_params = def.parameters.iter().any(|p| p.name == name);
            if !in_keys && !in_params {
                warnings.push(format!(
                    "opo::ifc.property_sets: {set}.{name} has no source (no {key} in opo::ifc.properties and no parameter {name})"
                ));
            }
        }
    }
}

/// The IFC properties OPO never fills in by itself (proposal 0070): a rating, a status or a
/// reference is written only from what a person typed, in the project or in a text parameter
/// that is empty by default.
pub const NEVER_FILLED_IN: &[&str] = &[
    "FireRating",
    "AcousticRating",
    "ThermalTransmittance",
    "SecurityRating",
    "Status",
    "Reference",
    "SmokeStop",
    "FireExit",
    "CombustionBehaviour",
    "SurfaceSpreadOfFlame",
    "Compartmentation",
    "HandicapAccessible",
    "WaterproofingRating",
    "ThermalResistance",
];

/// Whether a JSON value, or a FEEL literal, says something (empty text and `null` do not).
fn says_something(v: &Json) -> bool {
    match v {
        Json::Null => false,
        Json::String(s) => {
            let t = s.trim();
            !(t.is_empty() || t == "null" || t == "\"\"")
        }
        _ => true,
    }
}

/// Errors for an object that gives one of [`NEVER_FILLED_IN`] a default value: in
/// `opo::ifc.properties` (`bsi::ifc::prop::<name>` or `<Set>.<name>`), or in a parameter of that
/// name that feeds a listed property (proposal 0070).
fn never_filled_in(def: &TypeDefinition, errs: &mut Vec<String>) {
    for (key, expr) in def.ifc.properties.iter().flatten() {
        let name = key.rsplit([':', '.']).next().unwrap_or(key);
        if !NEVER_FILLED_IN.contains(&name) {
            continue;
        }
        // A formula that is a parameter name takes that parameter's default.
        let value = match expr {
            Json::String(s) => def
                .parameters
                .iter()
                .find(|p| p.name == s.trim())
                .map_or(expr.clone(), |p| p.default.clone()),
            lit => lit.clone(),
        };
        if says_something(&value) {
            errs.push(format!(
                "opo::ifc.properties: {key} gives {name} a value; OPO never fills it in (proposal 0070). Leave it out, or take it from a text parameter that is empty by default"
            ));
        }
    }
    let Some(Json::Object(sets)) = &def.ifc.property_sets else {
        return;
    };
    for (set, names) in sets {
        for name in names
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .filter(|n| NEVER_FILLED_IN.contains(n))
        {
            if let Some(p) = def.parameters.iter().find(|p| p.name == name)
                && says_something(&p.default)
            {
                errs.push(format!(
                    "opo::ifc.property_sets: {set}.{name} takes its value from parameter {name}, whose default is not empty; OPO never fills it in (proposal 0070)"
                ));
            }
        }
    }
}

/// Warns about a listed property that has both a key and a parameter whose values differ in
/// this evaluation: the key's value is used (proposal 0022).
fn shadowed_properties(
    def: &TypeDefinition,
    ev: &opo_recipe::Evaluation,
    warnings: &mut Vec<String>,
) {
    let Some(Json::Object(sets)) = &def.ifc.property_sets else {
        return;
    };
    for (set, names) in sets {
        for name in names
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
        {
            let key = format!("bsi::ifc::prop::{name}");
            let Some(expr) = def
                .ifc
                .properties
                .iter()
                .flatten()
                .find(|(k, _)| **k == key)
                .map(|(_, e)| e)
            else {
                continue;
            };
            let Some(param) = opo_feel::Env::get(&ev.env, name).map(Value::to_json) else {
                continue;
            };
            let from_key = match expr {
                Json::String(s) => ev.eval(s).map(|v| v.to_json()).ok(),
                lit => Some(lit.clone()),
            };
            if from_key.is_some_and(|k| k != param) {
                warnings.push(format!(
                    "opo::ifc.property_sets: {set}.{name} is both a parameter and the key {key}, and the values differ; the key's value is used"
                ));
            }
        }
    }
}

/// Every object a component parameter names resolves, declares the parameter's interface
/// and is one the parameter allows (proposal 0001 §3).
fn components(def: &TypeDefinition, opts: &Options, errs: &mut Vec<String>) {
    for p in &def.parameters {
        if p.kind != opo_model::ParameterType::Component {
            continue;
        }
        let want = p.interface.as_deref().unwrap_or_default();
        let ids = p
            .default
            .as_str()
            .into_iter()
            .chain(p.classes.iter().flatten().filter_map(|(_, v)| v.as_str()));
        for id in ids {
            let at = format!("parameter {}: {id}", p.name);
            let Some(sub) = opts.resolver.resolve(id) else {
                errs.push(format!("{at}: cannot resolve the object"));
                continue;
            };
            match &sub.interface {
                Some(i) if i.name == want => {}
                Some(i) => errs.push(format!("{at}: declares interface {}, not {want}", i.name)),
                None => errs.push(format!("{at}: declares no interface (needs {want})")),
            }
            match &p.allowed {
                Some(Json::Object(a)) => {
                    if let Some(c) = a.get("ifc_class").and_then(Json::as_str) {
                        if sub.ifc.class != c {
                            errs.push(format!(
                                "{at}: is {}, the parameter allows {c}",
                                sub.ifc.class
                            ));
                        }
                    }
                }
                Some(Json::Array(list)) if !list.iter().any(|x| x.as_str() == Some(id)) => {
                    errs.push(format!("{at}: is not in the allowed list"));
                }
                _ => {}
            }
        }
    }
}

// ------------------------------------------------------------------ 1. structure

fn structure(
    docs: &[(String, &Document)],
    comp: &Composition,
    layers: &[(String, Document)],
    def: &TypeDefinition,
    errs: &mut Vec<String>,
) {
    for (rel, d) in docs {
        for n in &d.data {
            for (k, v) in n.attributes.iter().flatten() {
                if !k.starts_with("opo::") {
                    continue;
                }
                if !ATTRIBUTE_NAMES.contains(&k.as_str()) {
                    errs.push(format!(
                        "{rel}: attribute {k} is not declared in the schema"
                    ));
                } else if let Err(e) = parse_attribute(k, v) {
                    errs.push(format!("{rel}: {k} on {}: {e}", n.path));
                }
                if k == "opo::provenance" {
                    if let Ok(p) = serde_json::from_value::<opo_model::Provenance>(v.clone()) {
                        for e in opo_model::check_provenance(&p) {
                            errs.push(format!("{rel}: {} on {}: {e}", k, n.path));
                        }
                        for path in p.keys() {
                            // A malformed path is already reported by `check_provenance`.
                            if opo_model::check_provenance_path(path).is_ok()
                                && !comp
                                    .node(&n.path)
                                    .is_some_and(|c| provenance_names_value(&c.attributes, path))
                            {
                                errs.push(format!(
                                    "{rel}: provenance '{path}' on {} names no value",
                                    n.path
                                ));
                            }
                        }
                    }
                }
                if k == "opo::ruleset" {
                    if let Ok(node) = serde_json::from_value::<RuleSetNode>(v.clone()) {
                        errs.extend(
                            def.check_rule_set(&node)
                                .into_iter()
                                .map(|e| format!("{rel}: {e}")),
                        );
                    }
                }
            }
        }
    }
    for i in def.validate() {
        errs.push(format!("object.ifcx: {i}"));
    }
    for (from, to) in comp.dangling() {
        errs.push(format!("dangling reference {to} from {from}"));
    }
    for o in layer_overlaps(layers) {
        errs.push(format!(
            "layers {} and {} both set {} on {}",
            o.layers.0, o.layers.1, o.attribute, o.path
        ));
    }
}

/// True if a provenance path names a value of the node (proposals 0002 and 0042).
///
/// The path is `<attribute>.<key>…`: the first part is the attribute without `opo::`, objects
/// are entered by key, lists by the `name` or `id` of an element, and a list of strings (the
/// `options` of a choice) by the string itself.
pub fn provenance_names_value(attrs: &Map<String, Json>, path: &str) -> bool {
    // Of a material only the density, the thermal conductivity and the colour take a source
    // (proposal 0071): `materials.<id>.<field>`.
    if let Some(rest) = path.strip_prefix("materials.") {
        let field = rest.rsplit('.').next().unwrap_or_default();
        if rest.matches('.').count() != 1
            || !["density", "thermal_conductivity", "colour"].contains(&field)
        {
            return false;
        }
    }
    opo_model::check_provenance_path(path).is_ok() && provenance_target(attrs, path).is_some()
}

fn provenance_target<'a>(attrs: &'a Map<String, Json>, path: &str) -> Option<&'a Json> {
    let mut parts = path.split('.');
    let mut v = attrs.get(&format!("opo::{}", parts.next()?))?;
    for p in parts {
        v = match v {
            Json::Object(m) => m.get(p)?,
            Json::Array(a) => a.iter().find(|e| match e {
                Json::String(s) => s == p,
                _ => {
                    e.get("name").and_then(Json::as_str) == Some(p)
                        || e.get("id").and_then(Json::as_str) == Some(p)
                }
            })?,
            _ => return None,
        };
    }
    Some(v)
}

/// Every `to_verify` entry of `opo::provenance` in the documents.
fn to_verify(docs: &[(String, &Document)]) -> Vec<String> {
    let mut out = Vec::new();
    for (rel, d) in docs {
        for n in &d.data {
            let Some(v) = n.attributes.as_ref().and_then(|a| a.get("opo::provenance")) else {
                continue;
            };
            if let Ok(p) = serde_json::from_value::<opo_model::Provenance>(v.clone()) {
                for (path, e) in p {
                    if e.status == opo_model::ProvenanceStatus::ToVerify {
                        out.push(format!("{rel}: {}: {path}", n.path));
                    }
                }
            }
        }
    }
    out
}

fn parse_attribute(name: &str, v: &Json) -> Result<(), String> {
    fn p<T: serde::de::DeserializeOwned>(v: &Json) -> Result<(), String> {
        serde_json::from_value::<T>(v.clone())
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    use opo_model as m;
    match name {
        "opo::object" => p::<m::Object>(v),
        "opo::parameters" => p::<Vec<m::Parameter>>(v),
        "opo::slots" => p::<Vec<m::Slot>>(v),
        "opo::rules" => p::<m::Rules>(v),
        "opo::recipe" => p::<Vec<m::RecipeStep>>(v),
        "opo::representations" => p::<Vec<m::Representation>>(v),
        "opo::host" => p::<m::Host>(v),
        "opo::handles" => p::<Vec<m::Handle>>(v),
        "opo::materials" => p::<HashMap<String, m::Material>>(v),
        "opo::hatches" => p::<HashMap<String, m::Hatch>>(v),
        "opo::ports" => p::<Vec<m::Port>>(v),
        "opo::interface" => p::<m::Interface>(v),
        "opo::ifc" => p::<m::Ifc>(v),
        "opo::values" | "opo::inputs" => p::<Map<String, Json>>(v),
        "opo::representation" | "opo::note" => p::<String>(v),
        "opo::line_class" => p::<m::LineClass>(v),
        "opo::kind" => p::<m::Kind>(v),
        "opo::ruleset" => p::<m::RuleSetNode>(v),
        "opo::provenance" => p::<m::Provenance>(v),
        _ => Ok(()),
    }
}

// ------------------------------------------------------------------ 2. names

struct Names<'a> {
    known: HashSet<String>,
    errs: &'a mut Vec<String>,
}

impl Names<'_> {
    fn need(&mut self, expr: Option<&Json>, at: &str, extra: &HashSet<String>) {
        let Some(Json::String(src)) = expr else {
            return;
        };
        match parse(src) {
            Err(e) => self.errs.push(format!("{at}: does not parse: {e}")),
            Ok(e) => {
                let mut miss: Vec<String> = free_names(&e)
                    .into_iter()
                    .filter(|n| !self.known.contains(n) && !extra.contains(n))
                    .collect();
                if !miss.is_empty() {
                    miss.sort();
                    self.errs
                        .push(format!("{at}: unknown names {miss:?} in {src:?}"));
                }
            }
        }
    }

    fn need_str(&mut self, expr: Option<&str>, at: &str, extra: &HashSet<String>) {
        self.need(expr.map(|s| Json::String(s.into())).as_ref(), at, extra);
    }
}

fn names(def: &TypeDefinition, errs: &mut Vec<String>) {
    let mut known: HashSet<String> = def.parameters.iter().map(|p| p.name.clone()).collect();
    known.extend(def.slots.iter().flatten().map(|s| s.name.clone()));
    // Named constants of the type node (proposal 0042).
    known.extend(def.values.iter().flat_map(|v| v.keys().cloned()));
    // The inputs an object accepts through its interface (they may be null).
    known.extend(def.interface.iter().flat_map(|i| i.inputs.iter().cloned()));
    known.extend(CONTEXT_ROOTS.iter().map(|s| s.to_string()));
    // An object that can be hosted in two walls also sees the second wall and the corner
    // (proposal 0072).
    if def
        .host
        .as_ref()
        .is_some_and(|h| h.extra.contains_key("hosts2"))
    {
        known.extend(["host2".to_string(), "corner".to_string()]);
    }
    known.extend(Op::ALL.iter().map(|o| o.name().to_string()));
    let mut n = Names { known, errs };
    let none = HashSet::new();

    // Derived values see the ones before them.
    for d in def.derived() {
        n.need_str(Some(&d.expr), &format!("derived {}", d.name), &none);
        n.known.insert(d.name.clone());
    }
    for p in &def.parameters {
        n.need_str(
            p.visible.as_deref(),
            &format!("parameter {}.visible", p.name),
            &none,
        );
        for pr in p.properties.iter().flatten() {
            n.need_str(
                pr.value.as_deref(),
                &format!("{}.{}", p.name, pr.name),
                &none,
            );
        }
    }
    for c in def.checks() {
        n.need_str(Some(&c.expr), &format!("check {}", c.id), &none);
    }
    let mut done = HashSet::new();
    for s in &def.recipe {
        let mut avail = done.clone();
        if s.op == Op::ForEach {
            for (key, default) in [("as", "item"), ("index", "i")] {
                avail.insert(
                    s.args
                        .get(key)
                        .and_then(Json::as_str)
                        .unwrap_or(default)
                        .to_owned(),
                );
            }
        }
        n.need_str(s.when.as_deref(), &format!("step {}.when", s.id), &done);
        for (k, v) in &s.args {
            if s.op == Op::ForEach && (k == "as" || k == "index") {
                continue;
            }
            if s.op == Op::Instance && k == "representation" {
                continue;
            }
            // Grid class rules are FEEL over the member being classed.
            if s.op == Op::Grid && k == "classes" {
                if let Json::Object(rules) = v {
                    for (who, expr) in rules {
                        let mut local = avail.clone();
                        local.insert(who.clone());
                        n.need(Some(expr), &format!("step {}.classes.{who}", s.id), &local);
                    }
                }
                continue;
            }
            n.need(Some(v), &format!("step {}.{k}", s.id), &avail);
        }
        done.insert(s.id.clone());
    }
    for r in &def.representations {
        for it in r.items.iter().chain(r.overlay.iter()).flatten() {
            for (k, v) in [("material", &it.material), ("hatch", &it.hatch)] {
                if let Some(v) = v.as_deref().filter(|v| !v.starts_with("each.")) {
                    n.need_str(Some(v), &format!("representation {}.{k}", r.id), &none);
                }
            }
        }
    }
    for p in def.ports.iter().flatten() {
        for (k, v) in [
            ("nominal_size", Some(&p.nominal_size)),
            ("position", Some(&p.position)),
            ("direction", Some(&p.direction)),
            ("when", p.when.as_ref()),
            ("shape", p.shape.as_ref()),
            ("diameter", p.diameter.as_ref()),
            ("width", p.width.as_ref()),
            ("height", p.height.as_ref()),
            ("up", p.up.as_ref()),
        ] {
            n.need_str(
                v.map(String::as_str),
                &format!("port {}.{k}", p.name),
                &none,
            );
        }
    }
    for (k, v) in def.ifc.properties.iter().flatten() {
        n.need(Some(v), &format!("ifc property {k}"), &none);
    }
    for (q, qs) in def.ifc.quantity_sets().unwrap_or_default() {
        for (k, v) in &qs.values {
            n.need(Some(v), &format!("quantity {q}.{k}"), &none);
        }
    }
    if let Some(Json::Object(mls)) = def.ifc.extra.get("material_layer_set") {
        for (k, v) in mls.iter().filter(|(k, _)| *k != "note") {
            n.need(Some(v), &format!("material_layer_set.{k}"), &none);
        }
    }
    if let Some(Json::Object(pd)) = def.ifc.extra.get("profile_def") {
        for (kind, v) in pd {
            match v {
                Json::Object(fields) => {
                    for (k, x) in fields.iter().filter(|(k, _)| *k != "entity") {
                        n.need(Some(x), &format!("profile_def.{kind}.{k}"), &none);
                    }
                }
                other => n.need(Some(other), &format!("profile_def.{kind}"), &none),
            }
        }
    }
    for (k, v) in def.host.iter().flat_map(|h| h.provides.iter().flatten()) {
        n.need(Some(v), &format!("host.provides.{k}"), &none);
    }
}

// ------------------------------------------------------------------ 3. IFC names

fn ifc_names(def: &TypeDefinition, t: &IfcTemplates, errs: &mut Vec<String>) {
    let class = &def.ifc.class;
    // Keys `bsi::ifc::prop::<Attribute>` are IFC entity attributes (OverallWidth…), not
    // property-set entries; only `Pset_….<Property>` keys are looked up.
    for key in def
        .ifc
        .properties
        .iter()
        .flatten()
        .map(|(k, _)| k)
        .filter(|k| !k.starts_with("bsi::ifc::prop::"))
    {
        let (set, prop) = key.split_once('.').unwrap_or((key, ""));
        if !t.has(class, set, prop) {
            errs.push(format!(
                "ifc property {key} is not in the IFC 4.3 templates for {class}"
            ));
        }
    }
    for (q, qs) in def.ifc.quantity_sets().unwrap_or_default() {
        for k in qs.values.keys() {
            if !t.has(class, &q, k) {
                errs.push(format!("quantity {q}.{k} is not in the IFC 4.3 templates"));
            }
        }
    }
}

// ------------------------------------------------------------------ 4. evaluation

fn cases(
    docs: &[(String, &Document)],
    comp: &Composition,
    def: &TypeDefinition,
) -> Vec<(String, Map<String, Json>)> {
    let one = |k: &str, v: Json| {
        let mut m = Map::new();
        m.insert(k.into(), v);
        m
    };
    let mut out = vec![("default".to_owned(), Map::new())];
    for p in &def.parameters {
        let Some(opo_model::Options::List(opts)) = &p.options else {
            if p.kind == ParameterType::Boolean {
                let flipped = !p.default.as_bool().unwrap_or(false);
                out.push((
                    format!("{} = {flipped}", p.name),
                    one(&p.name, Json::Bool(flipped)),
                ));
            }
            continue;
        };
        if p.kind != ParameterType::Choice {
            continue;
        }
        for o in opts {
            // Every predefined type, including the default; other choices skip the default.
            if p.name == "predefined_type" || p.default.as_str() != Some(o) {
                let label = if p.name == "predefined_type" {
                    format!("type {o}")
                } else {
                    format!("{} = {o}", p.name)
                };
                out.push((label, one(&p.name, Json::String(o.clone()))));
            }
        }
    }
    for (rel, d) in docs.iter().skip(1) {
        for n in &d.data {
            if let Some(Json::String(type_name)) = n
                .attributes
                .as_ref()
                .and_then(|a| a.get("bsi::ifc::prop::TypeName"))
            {
                out.push((
                    format!("{rel}: {type_name}"),
                    comp.merged_attribute(&n.path, "opo::values"),
                ));
            }
        }
    }
    out
}

fn materials_in(def: &TypeDefinition, values: &Map<String, Json>) -> HashSet<String> {
    let mut out = HashSet::new();
    for p in &def.parameters {
        let v = values.get(&p.name).unwrap_or(&p.default);
        if let Json::Array(items) = v {
            out.extend(
                items
                    .iter()
                    .filter_map(|l| l.get("material").and_then(Json::as_str))
                    .map(str::to_owned),
            );
        }
        if p.kind == ParameterType::Material {
            if let Some(m) = v.as_str() {
                out.insert(m.to_owned());
            }
        }
    }
    out
}

fn solids_of(ev: &Evaluation, step: &str) -> Vec<opo_recipe::Solid> {
    ev.items(step)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|g| g.solid().cloned())
        .collect()
}

/// The meshes of the model's items: solids, and faces (proposal 0033), which have no volume.
fn model_meshes(def: &TypeDefinition, ev: &Evaluation) -> Vec<opo_recipe::Solid> {
    def.representation("model.medium")
        .into_iter()
        .flat_map(|r| r.items.iter().flatten())
        .filter(|it| it.role.as_deref() != Some("layer_solid"))
        .flat_map(|it| {
            ev.items(&it.geometry)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|g| match g.shape {
                    opo_recipe::Shape::Solid(s) | opo_recipe::Shape::Face(s) => Some(s),
                    _ => None,
                })
        })
        .collect()
}

fn model_solids(def: &TypeDefinition, ev: &Evaluation) -> Vec<opo_recipe::Solid> {
    def.representation("model.medium")
        .into_iter()
        .flat_map(|r| r.items.iter().flatten())
        .filter(|it| it.role.as_deref() != Some("layer_solid"))
        .flat_map(|it| solids_of(ev, &it.geometry))
        .collect()
}

fn evaluation(
    docs: &[(String, &Document)],
    comp: &Composition,
    def: &TypeDefinition,
    opts: &Options,
    r: &mut Report,
) {
    let opening = def.ifc.class == "IfcOpeningElement";
    let materials: HashSet<&str> = def
        .materials
        .iter()
        .flatten()
        .map(|(k, _)| k.as_str())
        .collect();
    let mut sample = Map::new();
    for s in def.slots.iter().flatten() {
        if s.default.is_none() && s.kind == opo_model::SlotType::Polygon {
            sample.insert(s.name.clone(), sample_arch());
        } else if s.default.is_none() && s.kind == opo_model::SlotType::CurveLoop {
            sample.insert(s.name.clone(), sample_arch_curve());
        }
    }
    let qsets = def.ifc.quantity_sets().unwrap_or_default();
    let all = cases(docs, comp, def);
    r.cases = all.len();
    for (label, values) in all {
        let input = Input::new()
            .with_values(values.clone())
            .with_inputs(sample.clone());
        let ev = match run(def, &input, opts.resolver) {
            Ok(ev) => ev,
            Err(e) => {
                r.errors.push(format!("{label}: recipe failed: {e}"));
                continue;
            }
        };
        if def.materials.is_some() {
            let mut merged: Map<String, Json> = def
                .parameters
                .iter()
                .map(|p| (p.name.clone(), p.default.clone()))
                .collect();
            merged.extend(values.clone());
            let mut missing: Vec<_> = materials_in(def, &merged)
                .into_iter()
                .filter(|m| !materials.contains(m.as_str()))
                .collect();
            missing.sort();
            for m in missing {
                r.errors
                    .push(format!("{label}: material {m} not in opo::materials"));
            }
        }
        for w in &ev.warnings {
            if !r.warnings.contains(w) {
                r.warnings.push(w.clone());
            }
        }
        if label == "default" {
            shadowed_properties(def, &ev, &mut r.warnings);
        }
        let mut failed = Vec::new();
        for c in def.checks() {
            let ok = matches!(ev.eval(&c.expr), Ok(Value::Bool(true)));
            let warning = c.severity == opo_model::Severity::Warning;
            if !ok && !(label != "default" && warning) {
                failed.push(format!("{} ({:?})", c.id, c.severity).to_lowercase());
            }
        }
        if !failed.is_empty()
            && (label == "default" || failed.iter().any(|f| f.contains("(error)")))
        {
            r.errors
                .push(format!("{label}: checks not passing: {failed:?}"));
        }
        let solids = if opening {
            solids_of(&ev, "void")
        } else {
            model_solids(def, &ev)
        };
        let empty = if opening {
            solids.is_empty()
        } else {
            model_meshes(def, &ev).is_empty()
        };
        if empty {
            r.errors.push(format!(
                "{label}: {}",
                if opening {
                    "no void"
                } else {
                    "model.medium is empty"
                }
            ));
        }
        for (k, v) in def.ifc.properties.iter().flatten() {
            if let Json::String(e) = v {
                if let Err(e) = ev.eval(e) {
                    r.errors.push(format!("{label}: ifc {k}: {e}"));
                }
            }
        }
        let mut gross = None;
        for (q, qs) in &qsets {
            for (k, v) in &qs.values {
                let Json::String(e) = v else { continue };
                match ev.eval(e) {
                    Ok(Value::Number(x)) if k == "GrossVolume" && gross.is_none() => {
                        gross = Some(x)
                    }
                    Ok(_) => {}
                    Err(e) => r.errors.push(format!("{label}: quantity {q}.{k}: {e}")),
                }
            }
        }
        for p in def.ports.iter().flatten() {
            if let Some(w) = &p.when {
                if !matches!(ev.eval(w), Ok(Value::Bool(true))) {
                    continue;
                }
            }
            for (k, e) in [
                ("nominal_size", &p.nominal_size),
                ("position", &p.position),
                ("direction", &p.direction),
            ] {
                if matches!(ev.eval(e), Ok(Value::Null) | Err(_)) {
                    r.errors
                        .push(format!("{label}: port {}.{k} is null", p.name));
                }
            }
        }
        if let Some(g) = gross.filter(|g| *g != 0.0) {
            r.volume_checks += 1;
            let vol: f64 = solids.iter().map(opo_recipe::Solid::volume).sum();
            let dev = (vol - g).abs() / g;
            if dev > 0.02 {
                r.errors.push(format!(
                    "{label}: mesh volume {vol:.4} m³ vs quantity GrossVolume {g:.4} m³ ({:.1} %)",
                    dev * 100.0
                ));
            }
        }
    }
}

// ------------------------------------------------------------------ 5. baked geometry

fn baked(base: &Document, def: &TypeDefinition, opts: &Options, errs: &mut Vec<String>) {
    let ev = match run(def, &Input::default(), opts.resolver) {
        Ok(ev) => ev,
        Err(e) => {
            errs.push(format!(
                "defaults without sample inputs: recipe failed: {e}"
            ));
            return;
        }
    };
    let expect: Vec<[f64; 3]> = model_meshes(def, &ev)
        .into_iter()
        .flat_map(|s| s.points)
        .collect();
    let baked: Vec<[f64; 3]> = base
        .data
        .iter()
        .filter_map(|n| {
            n.attributes
                .as_ref()
                .and_then(|a| a.get("usd::usdgeom::mesh"))
        })
        .flat_map(|m| m["points"].as_array().cloned().unwrap_or_default())
        .map(|p| {
            let c: Vec<f64> = p
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_f64)
                .collect();
            [
                c.first().copied().unwrap_or(f64::NAN),
                c.get(1).copied().unwrap_or(f64::NAN),
                c.get(2).copied().unwrap_or(f64::NAN),
            ]
        })
        .collect();
    if !same_points(&baked, &expect) {
        errs.push(format!(
            "baked mesh differs from the recipe ({} baked points, {} recipe points)",
            baked.len(),
            expect.len()
        ));
    }
}

/// The same distinct points within 1e-6 m, in any order and grouping. Baked meshes may group
/// solids (one mesh per part) or repeat corners per face, and polygon libraries start rings
/// at different vertices, so the check compares sets of points rather than meshes.
fn same_points(a: &[[f64; 3]], b: &[[f64; 3]]) -> bool {
    use std::collections::HashMap;
    const TOL: f64 = 1e-6;
    let cell = |p: &[f64; 3]| p.map(|x| (x / TOL).floor() as i64);
    let close = |p: &[f64; 3], q: &[f64; 3]| p.iter().zip(q).all(|(x, y)| (x - y).abs() <= TOL);
    // Points in cells of one tolerance: one with a point within the tolerance is in the same
    // cell or the next (a sort along one axis would miss points that interleave).
    type Grid = HashMap<[i64; 3], Vec<[f64; 3]>>;
    let near = |grid: &Grid, p: &[f64; 3]| {
        let c = cell(p);
        (-1..=1).any(|i| {
            (-1..=1).any(|j| {
                (-1..=1).any(|k| {
                    grid.get(&[c[0] + i, c[1] + j, c[2] + k])
                        .is_some_and(|v| v.iter().any(|q| close(p, q)))
                })
            })
        })
    };
    let distinct = |v: &[[f64; 3]]| -> (Grid, usize) {
        let mut grid = Grid::new();
        let mut n = 0;
        for p in v {
            if !near(&grid, p) {
                grid.entry(cell(p)).or_default().push(*p);
                n += 1;
            }
        }
        (grid, n)
    };
    let (ga, na) = distinct(a);
    let (gb, nb) = distinct(b);
    na == nb && ga.values().flatten().all(|p| near(&gb, p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ifc_templates_lookup() {
        let t = IfcTemplates::from_json(
            &json!({"IfcWall": [{"name": "Pset_WallCommon", "props": [{"name": "IsExternal"}]}]}),
        );
        assert!(t.has("IfcWall", "Pset_WallCommon", "IsExternal"));
        assert!(!t.has("IfcWall", "Pset_WallCommon", "Colour"));
        assert!(!t.has("IfcSlab", "Pset_WallCommon", "IsExternal"));
    }

    #[test]
    fn sample_arch_curve_is_a_closed_curve_with_an_arc() {
        let a = sample_arch_curve();
        assert_eq!(a["segments"].as_array().unwrap().len(), 3);
        assert_eq!(a["closed"], json!(true));
    }

    #[test]
    fn sample_arch_is_closed_enough() {
        let a = sample_arch();
        assert_eq!(a.as_array().unwrap().len(), 15);
    }

    #[test]
    fn points_within_a_micrometre_of_each_other_are_one_point_wherever_they_sort() {
        // Points that lie within the tolerance across a rounding boundary of the sort key, with
        // others between them in the sort order, were counted twice.
        let a = vec![
            [1.0000004, 0.0, 0.0],
            [1.0000001, 5.0, 0.0],
            [0.9999999, 0.0, 0.0],
            [1.0000001, 3.0, 0.0],
        ];
        let b = vec![[1.0, 0.0, 0.0], [1.0, 5.0, 0.0], [1.0, 3.0, 0.0]];
        assert!(same_points(&a, &b));
        let c = vec![[1.0, 0.0, 0.0], [1.0, 5.0, 0.0]];
        assert!(!same_points(&a, &c));
    }

    #[test]
    fn points_compare_in_any_order() {
        let a = vec![[0.0, 0.0, 0.0], [1.0, 2.0, 3.0]];
        let b = vec![[1.0, 2.0, 3.0 + 1e-9], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]];
        assert!(
            same_points(&a, &b),
            "order and repeated corners do not matter"
        );
        let c = vec![[1.0, 2.0, 3.1], [0.0, 0.0, 0.0]];
        assert!(!same_points(&a, &c));
        assert!(!same_points(&a, &[[0.0, 0.0, 0.0]]));
    }

    #[test]
    fn constants_are_known_names() {
        let spec = std::env::var_os("OPO_SPEC_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec")
            });
        let dir = spec.join("conformance/fixtures/library/templates/IfcOpeningElement");
        let mut def = load_type(&dir).unwrap();
        def.rules
            .get_or_insert_with(Default::default)
            .derived
            .get_or_insert_with(Vec::new)
            .push(opo_model::Derived::new("pitched", "tube_pitch * 2"));
        let mut errs = Vec::new();
        names(&def, &mut errs);
        assert!(errs.iter().any(|e| e.contains("tube_pitch")), "{errs:?}");
        def.values = Some(json!({"tube_pitch": 0.046}).as_object().unwrap().clone());
        let mut errs = Vec::new();
        names(&def, &mut errs);
        assert!(!errs.iter().any(|e| e.contains("tube_pitch")), "{errs:?}");
    }

    #[test]
    fn interface_inputs_are_known_names() {
        let spec = std::env::var_os("OPO_SPEC_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec")
            });
        let dir = spec.join("conformance/fixtures/library/templates/IfcOpeningElement");
        let mut def = load_type(&dir).unwrap();
        def.rules
            .get_or_insert_with(Default::default)
            .derived
            .get_or_insert_with(Vec::new)
            .push(opo_model::Derived::new("corner", "left_cell != null"));
        let mut errs = Vec::new();
        names(&def, &mut errs);
        assert!(errs.iter().any(|e| e.contains("left_cell")), "{errs:?}");
        def.interface = Some(opo_model::Interface::new("frame").with_inputs(["left_cell"]));
        let mut errs = Vec::new();
        names(&def, &mut errs);
        assert!(!errs.iter().any(|e| e.contains("left_cell")), "{errs:?}");
    }

    #[test]
    fn missing_folder_is_reported() {
        let r = check_dir(
            Path::new("/nonexistent/object"),
            &Options::new(&opo_recipe::NoNesting),
        );
        assert!(!r.ok());
    }
}
