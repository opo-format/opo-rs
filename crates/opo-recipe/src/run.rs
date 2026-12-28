//! Running an object: environment, derived values, recipe steps, nested objects.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;

use opo_feel::{Env, Scope, Value, eval_str};
use opo_model::{Op, RepresentationItem, TypeDefinition};
use serde_json::{Map, Value as Json};

use crate::aliases::{self, Renamed};
use crate::geometry::{Geometry, Plane, flatten, list_value};
use crate::{Error, ops};

/// Finds nested objects by id (spec §4.9).
pub trait Resolver {
    /// The type definition of the object with this id, if known.
    fn resolve(&self, object_id: &str) -> Option<TypeDefinition>;
}

/// A resolver that knows no objects (for objects without nesting).
pub struct NoNesting;

impl Resolver for NoNesting {
    fn resolve(&self, _: &str) -> Option<TypeDefinition> {
        None
    }
}

/// What to run an object with.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Input {
    /// Parameter values on top of the defaults.
    pub values: Map<String, Json>,
    /// Drawn inputs (slots) on top of the defaults.
    pub inputs: Map<String, Json>,
    /// Host, level, view, rule-set and flip context on top of the defaults. A context value
    /// that is an object is merged into the default of the same name; others replace it.
    pub context: Map<String, Json>,
    /// The evaluation option `flat_solids` (proposal 0060). Default: as given.
    pub flat_solids: crate::flat::FlatSolids,
}

impl Input {
    /// An input that changes nothing: the defaults of the object.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the parameter values.
    #[must_use]
    pub fn with_values(mut self, values: Map<String, Json>) -> Self {
        self.values = values;
        self
    }

    /// Set the drawn inputs (slots).
    #[must_use]
    pub fn with_inputs(mut self, inputs: Map<String, Json>) -> Self {
        self.inputs = inputs;
        self
    }

    /// Set the context (host, level, view, rule set, flip).
    #[must_use]
    pub fn with_context(mut self, context: Map<String, Json>) -> Self {
        self.context = context;
        self
    }

    /// Set the evaluation option `flat_solids` (proposal 0060): with
    /// [`FlatSolids::Closed`](crate::flat::FlatSolids::Closed) a difference or union of solids
    /// with flat faces only is handed over as closed polyhedra. The default,
    /// [`FlatSolids::AsGiven`](crate::flat::FlatSolids::AsGiven), changes nothing.
    #[must_use]
    pub fn with_flat_solids(mut self, flat_solids: crate::flat::FlatSolids) -> Self {
        self.flat_solids = flat_solids;
        self
    }
}

/// The result of running an object.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Evaluation {
    /// Parameters, slots, context and derived values.
    pub env: Scope,
    /// Geometry of each recipe step by id (`null` for a step whose `when` was false).
    pub geometry: BTreeMap<String, Value>,
    /// Problems that do not stop the run: a nested object given a value or input it does not
    /// declare (`unknown_arguments`). Filled on the outermost evaluation only, and covers
    /// every nested object it ran.
    pub warnings: Vec<String>,
    /// Every name and option that was read through an alias (proposal 0074): `{alias, name}`
    /// and `{option_alias, option, name}`, in the order they were met, without repeats. An
    /// application may rewrite its saved values with the current names (see
    /// [`Renamed`]). Filled on the outermost evaluation only, and covers every nested object
    /// it ran (those pairs name their `object`).
    pub renamed: Vec<Renamed>,
    /// The option `flat_solids` this evaluation was made with.
    pub flat_solids: crate::flat::FlatSolids,
    /// With `flat_solids` `closed`: the bodies that replace the exact body of an item, by the
    /// recipe step and the position of the item in it (see [`Evaluation::flat_bodies`]).
    closed: BTreeMap<(String, usize), Vec<crate::exact::Body>>,
}

impl Evaluation {
    /// The exact bodies of item number `index` (from 0) of a recipe step, after the option
    /// `flat_solids` (proposal 0060): `body`, the exact body of the item, as it is with
    /// `as_given`, and with `closed` one closed polyhedron for each connected piece where the
    /// item is a difference or union of solids with flat faces only. Items are numbered as in
    /// [`Evaluation::items`].
    pub fn flat_bodies(
        &self,
        step: &str,
        index: usize,
        body: &crate::exact::Body,
    ) -> Vec<crate::exact::Body> {
        self.closed
            .get(&(step.to_string(), index))
            .cloned()
            .unwrap_or_else(|| vec![body.clone()])
    }

    /// Evaluate a FEEL expression against the parameters, context and derived values, and
    /// the result of each recipe step by its id (`g.cells` reads the cells of a `grid` step
    /// `g`). A parameter, slot or derived value of the same name comes first, so a step never
    /// hides one of them.
    pub fn eval(&self, expr: &str) -> Result<Value, Error> {
        // The names of the evaluation first, then the steps' results, looked up in place: a
        // copy of every value and solid for each expression made a long list of them slow.
        struct Layered<'a>(&'a Scope, &'a BTreeMap<String, Value>);
        impl Env for Layered<'_> {
            fn get(&self, name: &str) -> Option<&Value> {
                self.0.get(name).or_else(|| self.1.get(name))
            }
        }
        eval_str(expr, &Layered(&self.env, &self.geometry)).map_err(|e| Error::Feel {
            at: expr.into(),
            source: e,
        })
    }

    /// Every geometry of a step, flattened.
    pub fn items(&self, step: &str) -> Result<Vec<Geometry>, Error> {
        self.geometry
            .get(step)
            .map(flatten)
            .unwrap_or(Ok(Vec::new()))
    }
}

/// Maximum depth of nested objects.
pub const MAX_DEPTH: usize = 8;

/// Run an object's recipe (spec §4.5).
pub fn run(
    def: &TypeDefinition,
    input: &Input,
    resolver: &dyn Resolver,
) -> Result<Evaluation, Error> {
    let warnings = RefCell::new(Vec::new());
    let renamed = RefCell::new(Vec::new());
    let mut ev = Runner {
        resolver,
        context: &input.context,
        depth: 0,
        owner: &def.object.id,
        warnings: &warnings,
        renamed: &renamed,
    }
    .run(def, &input.values, &input.inputs)?;
    let mut found = warnings.into_inner();
    ev.renamed = renamed.into_inner();
    // What the caller gave this object itself and it does not declare: ignored, but said, so
    // a misspelt value (`top_shape` for `outline_mode`) does not pass without a word.
    let id = &def.object.id;
    found.extend(unknown_arguments(
        id,
        "the caller",
        id,
        def,
        &read_names(def, &input.values),
        &input.inputs,
    ));
    found.dedup();
    ev.warnings = found;
    ev.flat_solids = input.flat_solids;
    if input.flat_solids == crate::flat::FlatSolids::Closed {
        close_flat_solids(def, &mut ev)?;
    }
    Ok(ev)
}

/// The option `flat_solids: closed` (proposal 0060): every item of the 3D model that is a
/// difference or union of solids with flat faces only is worked out as closed polyhedra, and
/// the ones that cannot be are named in the warnings with the reason.
fn close_flat_solids(def: &TypeDefinition, ev: &mut Evaluation) -> Result<(), Error> {
    use crate::exact::{Body, Exact};
    use crate::flat::{Closing, close};
    let mut steps: Vec<&str> = Vec::new();
    for rep in def
        .representations
        .iter()
        .filter(|r| r.context == opo_model::Context::Model)
    {
        for item in rep.items.iter().flatten() {
            if !steps.contains(&item.geometry.as_str()) {
                steps.push(&item.geometry);
            }
        }
    }
    for step in steps {
        let items = ev.items(step)?;
        // The solids of a `union` step are one solid: they are worked out together (proposal
        // 0060); a collection made another way (a `for_each`) stays a list of separate parts.
        let is_union = def
            .recipe
            .iter()
            .any(|r| r.id == step && r.op == opo_model::Op::Union);
        if is_union {
            let bodies: Option<Vec<Body>> = items
                .iter()
                .map(|g| match &g.exact {
                    Some(Exact::Body { body }) if !matches!(body, Body::Face { .. }) => {
                        Some(body.clone())
                    }
                    _ => None,
                })
                .collect();
            if let Some(of) = bodies.filter(|b| b.len() > 1) {
                let at = format!("body \"{step}\"");
                let union = Body::Union { of };
                match close(&union).map_err(|e| Error::Op(format!("flat_solids: {at}: {e}")))? {
                    Closing::Closed(bodies) => {
                        // The first item carries the solids, the others are taken into them.
                        ev.closed.insert((step.to_string(), 0), bodies);
                        for i in 1..items.len() {
                            ev.closed.insert((step.to_string(), i), Vec::new());
                        }
                    }
                    Closing::Stays(why) => {
                        let w = format!("flat_solids: {at} stays a union: {why}");
                        if !ev.warnings.contains(&w) {
                            ev.warnings.push(w);
                        }
                    }
                    _ => {}
                }
                continue;
            }
        }
        let several = items.len() > 1;
        for (i, g) in items.iter().enumerate() {
            let Some(Exact::Body { body }) = &g.exact else {
                continue;
            };
            let kind = match body {
                Body::Difference { .. } => "difference",
                // Closed solids already (falls_solid): nothing to work out.
                Body::Union { of } if of.iter().all(|b| matches!(b, Body::FlatSolid { .. })) => {
                    continue;
                }
                Body::Union { of } if !of.is_empty() => "union",
                _ => continue,
            };
            let at = if several {
                format!("body \"{step}\" (item {})", i + 1)
            } else {
                format!("body \"{step}\"")
            };
            match close(body).map_err(|e| Error::Op(format!("flat_solids: {at}: {e}")))? {
                Closing::Closed(bodies) => {
                    ev.closed.insert((step.to_string(), i), bodies);
                }
                Closing::Empty => {}
                Closing::Stays(why) => {
                    let w = format!("flat_solids: {at} stays a {kind}: {why}");
                    if !ev.warnings.contains(&w) {
                        ev.warnings.push(w);
                    }
                }
                #[allow(unreachable_patterns)]
                _ => {}
            }
        }
    }
    Ok(())
}

/// The declared name closest to `name` (edit distance of at most 2, or one containing the
/// other), for a "did you mean" hint.
fn closest<'a>(name: &str, declared: &[&'a str]) -> Option<&'a str> {
    fn distance(a: &str, b: &str) -> usize {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.iter().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, cb) in b.iter().enumerate() {
                let next = (row[j + 1] + 1)
                    .min(row[j] + 1)
                    .min(prev + usize::from(ca != cb));
                prev = row[j + 1];
                row[j + 1] = next;
            }
        }
        row[b.len()]
    }
    declared
        .iter()
        .copied()
        .filter(|d| {
            distance(name, d) <= 2
                || (name.len() >= 2 && d.contains(name))
                || (d.len() >= 3 && name.contains(*d))
        })
        .min_by_key(|d| distance(name, d))
}

/// The values and inputs an application gives an object that it does not declare, one warning
/// for each, naming the object, the wrong name and the closest declared one (the same
/// warnings an evaluation of the object carries).
pub fn unknown_names(
    def: &TypeDefinition,
    values: &Map<String, Json>,
    inputs: &Map<String, Json>,
) -> Vec<String> {
    let id = &def.object.id;
    // A former name is read, not unknown (proposal 0074): look at the names after reading.
    unknown_arguments(id, "the caller", id, def, &read_names(def, values), inputs)
}

/// The values by the current names of `def`'s settings, without the warnings and pairs of
/// [`aliases::read_values`]; the values themselves when the object has no aliases.
fn read_names<'v>(
    def: &TypeDefinition,
    values: &'v Map<String, Json>,
) -> Cow<'v, Map<String, Json>> {
    if aliases::uses_aliases(def) {
        Cow::Owned(aliases::read_values(def, values).values)
    } else {
        Cow::Borrowed(values)
    }
}

/// The values and inputs given to a nested object that it does not declare: a value must be
/// a parameter (or `flip`); an input a slot or an input of its interface. One warning for
/// each, naming the object that makes the instance, the instance and a close declared name.
fn unknown_arguments(
    owner: &str,
    site: &str,
    id: &str,
    def: &TypeDefinition,
    values: &Map<String, Json>,
    inputs: &Map<String, Json>,
) -> Vec<String> {
    let mut parameters: Vec<&str> = def.parameters.iter().map(|p| p.name.as_str()).collect();
    parameters.push("flip");
    let mut slots: Vec<&str> = def
        .slots
        .iter()
        .flatten()
        .map(|s| s.name.as_str())
        .collect();
    slots.extend(
        def.interface
            .iter()
            .flat_map(|i| i.inputs.iter().map(String::as_str)),
    );
    let mut out = Vec::new();
    for (kind, given, declared, other) in [
        ("value", values, &parameters, &slots),
        ("input", inputs, &slots, &parameters),
    ] {
        for name in given.keys().filter(|k| !declared.contains(&k.as_str())) {
            let hint = if other.contains(&name.as_str()) {
                format!(
                    " (it is declared as a {}; did you mean to pass it there?)",
                    if kind == "value" {
                        "slot or input"
                    } else {
                        "parameter"
                    }
                )
            } else {
                match closest(name, declared) {
                    Some(c) => format!(" (did you mean `{c}`?)"),
                    None => {
                        let mut names: Vec<&str> = declared.to_vec();
                        names.truncate(12);
                        format!(" (declared: {})", names.join(", "))
                    }
                }
            };
            out.push(format!(
                "{owner}: {site} passes {kind} `{name}` that {id} does not declare; it is ignored{hint}"
            ));
        }
    }
    out
}

/// The plan coordinates of a slot's points, if they are all lists of numbers.
fn plan_points(p: &[Json]) -> Option<Vec<[f64; 2]>> {
    p.iter()
        .map(|q| {
            let c = q.as_array()?;
            Some([c.first()?.as_f64()?, c.get(1)?.as_f64()?])
        })
        .collect()
}

/// Whether a polyline (closed: back to its first point) crosses or touches itself away from
/// the corners its segments share (spec §4.5, slot rule `non_self_intersecting`).
fn crosses_itself(p: &[[f64; 2]], closed: bool) -> bool {
    let n = p.len();
    let segs: Vec<([f64; 2], [f64; 2])> = (0..n)
        .filter(|&i| closed || i + 1 < n)
        .map(|i| (p[i], p[(i + 1) % n]))
        .collect();
    let m = segs.len();
    let orient = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let on = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        orient(a, b, c).abs() < 1e-12
            && c[0] >= a[0].min(b[0]) - 1e-12
            && c[0] <= a[0].max(b[0]) + 1e-12
            && c[1] >= a[1].min(b[1]) - 1e-12
            && c[1] <= a[1].max(b[1]) + 1e-12
    };
    for i in 0..m {
        for j in i + 1..m {
            // Neighbouring segments share a corner; that is not a crossing.
            let neighbours = j == i + 1 || (closed && i == 0 && j == m - 1);
            let ((a, b), (c, d)) = (segs[i], segs[j]);
            if neighbours {
                // ...unless one folds back over the other.
                let shared = if j == i + 1 { b } else { a };
                let (other_i, other_j) = if j == i + 1 { (a, d) } else { (b, c) };
                if orient(other_i, shared, other_j).abs() < 1e-12
                    && (other_i[0] - shared[0]) * (other_j[0] - shared[0])
                        + (other_i[1] - shared[1]) * (other_j[1] - shared[1])
                        > 0.0
                {
                    return true;
                }
                continue;
            }
            let (o1, o2) = (orient(a, b, c), orient(a, b, d));
            let (o3, o4) = (orient(c, d, a), orient(c, d, b));
            if o1 * o2 < 0.0 && o3 * o4 < 0.0 {
                return true;
            }
            if on(a, b, c) || on(a, b, d) || on(c, d, a) || on(c, d, b) {
                return true;
            }
        }
    }
    false
}

/// The default context: a 0.2 m host of one structure layer from −0.1 to 0.1 m and 3 m high
/// (the proposal 0004 names, plus the older y_min, y_max, bottom and top), a 3 m storey, a 1.2 m
/// plan cut, no rule sets, each flip axis at its first declared value (conformance/README.md).
fn environment(
    def: &TypeDefinition,
    values: &Map<String, Json>,
    inputs: &Map<String, Json>,
    context: &Map<String, Json>,
) -> Result<Scope, Error> {
    let mut env: Map<String, Json> = Map::new();
    // Named constants of the type node (proposal 0042); the names are free of parameters,
    // slots and derived values, so nothing below hides them except a variant's own value.
    for (k, v) in def.values.iter().flatten() {
        env.insert(k.clone(), v.clone());
    }
    for p in &def.parameters {
        // A class map's value is its classes (`component_for` reads it).
        let v = match (&p.classes, &p.default) {
            (Some(c), Json::Null) => Json::Object(c.clone()),
            _ => p.default.clone(),
        };
        env.insert(p.name.clone(), v);
    }
    for s in def.slots.iter().flatten() {
        env.insert(s.name.clone(), s.default.clone().unwrap_or(Json::Null));
    }
    // Interface inputs that are not slots are null until a parent passes them.
    for i in def.interface.iter().flat_map(|i| i.inputs.iter()) {
        env.entry(i.clone()).or_insert(Json::Null);
    }
    // A value given for a `choice` parameter must be one of its options (opo#56).
    for p in &def.parameters {
        if let (opo_model::ParameterType::Choice, Some(opo_model::Options::List(options))) =
            (&p.kind, &p.options)
        {
            if let Some(Json::String(v)) = values.get(&p.name) {
                if !options.contains(v) {
                    return Err(Error::Op(format!(
                        "parameter {}: \"{v}\" is not one of {}",
                        p.name,
                        options.join(", ")
                    )));
                }
            }
        }
    }
    env.extend(values.iter().map(|(k, v)| (k.clone(), v.clone())));
    env.extend(inputs.iter().map(|(k, v)| (k.clone(), v.clone())));
    for s in def.slots.iter().flatten() {
        let crossing_banned = s.rules.as_ref().and_then(|r| r.non_self_intersecting) == Some(true);
        if crossing_banned {
            if let Some(Json::Array(p)) = env.get(&s.name) {
                let closed = matches!(
                    s.kind,
                    opo_model::SlotType::Polygon | opo_model::SlotType::CurveLoop
                ) || s.rules.as_ref().and_then(|r| r.closed) == Some(true);
                if let Some(pts) = plan_points(p) {
                    if crosses_itself(&pts, closed) {
                        return Err(Error::Op(format!("slot {} crosses itself", s.name)));
                    }
                }
            }
        }
        if let Some(v) = env.get(&s.name).filter(|v| !v.is_null()) {
            crate::slot_check::check(s, v, &|n| env.get(n).cloned())?;
        }
        if let (Some(n), Some(Json::Array(p))) = (s.count, env.get(&s.name)) {
            if p.len() != n as usize {
                return Err(Error::Op(format!(
                    "slot {} needs {n} points, got {}",
                    s.name,
                    p.len()
                )));
            }
        }
    }

    let mut host = crate::host::default_host();
    for (k, decl) in def
        .host
        .as_ref()
        .and_then(|h| h.inputs.as_ref())
        .into_iter()
        .flatten()
    {
        host[k] = decl.get("default").cloned().unwrap_or(Json::Null);
    }
    let mut flip = Map::new();
    for (axis, decl) in def
        .host
        .as_ref()
        .and_then(|h| h.flip.as_ref())
        .into_iter()
        .flatten()
    {
        if let Some(first) = decl
            .get("values")
            .and_then(Json::as_array)
            .and_then(|v| v.first())
        {
            flip.insert(axis.clone(), first.clone());
        }
    }
    if let Some(Json::Object(f)) = values.get("flip") {
        flip.extend(f.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    let mut ctx = serde_json::json!({
        "host": host, "level": {"elevation": 0.0, "height": 3.0}, "view": {"cut_height": 1.2}, "rules": {}, "flip": flip
    });
    // An object that can be hosted in two walls (proposal 0072) sees defaults for the second
    // wall and the corner when it is evaluated alone: a square outside corner, a second wall
    // like the first.
    if def
        .host
        .as_ref()
        .is_some_and(|h| h.extra.contains_key("hosts2"))
    {
        ctx["host2"] = ctx["host"].clone();
        ctx["corner"] = serde_json::json!({"angle": 90.0});
    }
    for (k, v) in context {
        match (ctx.get_mut(k), v) {
            (Some(Json::Object(base)), Json::Object(add)) => {
                base.extend(add.iter().map(|(a, b)| (a.clone(), b.clone())))
            }
            _ => {
                ctx[k] = v.clone();
            }
        }
    }
    env.extend(ctx.as_object().expect("context is an object").clone());

    let mut scope = Scope::from_context(&Value::from_json(&Json::Object(env)));
    for d in def.derived() {
        let v = eval_str(&d.expr, &scope).map_err(|e| Error::Feel {
            at: format!("derived {}", d.name),
            source: e,
        })?;
        scope.set(d.name.clone(), v);
    }
    Ok(scope)
}

struct Runner<'a> {
    resolver: &'a dyn Resolver,
    context: &'a Map<String, Json>,
    depth: usize,
    /// Id of the object whose recipe runs, for warnings.
    owner: &'a str,
    /// Warnings of the whole run, shared with nested runners.
    warnings: &'a RefCell<Vec<String>>,
    /// Names read through an alias in the whole run, shared with nested runners.
    renamed: &'a RefCell<Vec<Renamed>>,
}

impl Runner<'_> {
    /// Read the values given to `def` from outside by the current names of its settings
    /// (proposal 0074), noting the pairs and warnings of the whole run. Values of an object
    /// without aliases are returned as they are.
    fn read<'v>(
        &self,
        def: &TypeDefinition,
        values: &'v Map<String, Json>,
    ) -> Cow<'v, Map<String, Json>> {
        if !aliases::uses_aliases(def) {
            return Cow::Borrowed(values);
        }
        let read = aliases::read_values(def, values);
        let mut all = self.warnings.borrow_mut();
        for w in read.warnings {
            if !all.contains(&w) {
                all.push(w);
            }
        }
        let mut seen = self.renamed.borrow_mut();
        for r in read.renamed {
            let r = if self.depth > 0 {
                r.in_object(&def.object.id)
            } else {
                r
            };
            if !seen.contains(&r) {
                seen.push(r);
            }
        }
        Cow::Owned(read.values)
    }
}

/// Names visible to a recipe step: `for_each` variables, then step results, then the
/// environment. Calls go to the recipe operations.
struct StepEnv<'a> {
    env: &'a Scope,
    geometry: &'a BTreeMap<String, Value>,
    locals: Vec<(String, Value)>,
    plane: Plane,
    runner: &'a Runner<'a>,
}

impl Env for StepEnv<'_> {
    fn get(&self, name: &str) -> Option<&Value> {
        self.locals
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
            .or_else(|| self.geometry.get(name))
            .or_else(|| self.env.get(name))
    }

    fn call(&self, name: &str, args: Vec<Value>) -> Option<Result<Value, opo_feel::Error>> {
        let op = Op::from_name(name)?;
        let result = match op {
            Op::Instance => {
                let rep = match args.get(3) {
                    Some(Value::String(s)) => s.clone(),
                    _ => "model.medium".into(),
                };
                self.runner.instance(
                    "inline instance()",
                    args.first().unwrap_or(&Value::Null),
                    args.get(1).unwrap_or(&Value::Null),
                    args.get(2).unwrap_or(&Value::Null),
                    &rep,
                )
            }
            Op::ForEach | Op::Grid => Err(Error::Op(format!("{name} cannot be called inline"))),
            Op::Reported => self.runner.reported(
                args.first().unwrap_or(&Value::Null),
                args.get(1).unwrap_or(&Value::Null),
                args.get(2).unwrap_or(&Value::Null),
                args.get(3).unwrap_or(&Value::Null),
            ),
            _ => {
                self.runner.deprecated(op);
                let r = ops::apply(op, self.plane, &args);
                self.runner.step_warnings();
                r
            }
        };
        Some(result.map_err(|e| opo_feel::Error::Eval(e.to_string())))
    }
}

impl StepEnv<'_> {
    fn eval(&self, arg: &Json, at: &str) -> Result<Value, Error> {
        match arg {
            Json::String(src) => eval_str(src, self).map_err(|e| Error::Feel {
                at: at.into(),
                source: e,
            }),
            literal => Ok(Value::from_json(literal)),
        }
    }
}

fn to_json_map(v: &Value) -> Map<String, Json> {
    match v.to_json() {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

impl Runner<'_> {
    /// Notes in the warnings that a step is deprecated, once: `polyhedron(faces)` slipped into
    /// 0.6.0 and is not part of the standard; it still evaluates as released.
    fn deprecated(&self, op: Op) {
        if op == Op::Polyhedron {
            let w = format!(
                "{}: use evaluation option flat_solids: closed; the step polyhedron(faces) is \
                 deprecated and may be removed in a later release",
                self.owner
            );
            let mut all = self.warnings.borrow_mut();
            if !all.contains(&w) {
                all.push(w);
            }
        }
    }

    /// Takes the warnings the step just run left (`falls_solid`) into the evaluation's.
    fn step_warnings(&self) {
        for w in ops::take_step_warnings() {
            let w = format!("{}: {w}", self.owner);
            let mut all = self.warnings.borrow_mut();
            if !all.contains(&w) {
                all.push(w);
            }
        }
    }

    fn run(
        &self,
        def: &TypeDefinition,
        values: &Map<String, Json>,
        inputs: &Map<String, Json>,
    ) -> Result<Evaluation, Error> {
        if self.depth > MAX_DEPTH {
            return Err(Error::Op(format!("objects nested deeper than {MAX_DEPTH}")));
        }
        let values = self.read(def, values);
        let env = environment(def, &values, inputs, self.context)?;
        let mut geometry = BTreeMap::new();
        for step in &def.recipe {
            let plane = step.plane.map(plane_of).unwrap_or(Plane::Xy);
            let at = |what: &str| format!("recipe step {} {what}", step.id);
            let senv = StepEnv {
                env: &env,
                geometry: &geometry,
                locals: Vec::new(),
                plane,
                runner: self,
            };
            if let Some(cond) = &step.when {
                if !matches!(
                    senv.eval(&Json::String(cond.clone()), &at("when"))?,
                    Value::Bool(true)
                ) {
                    geometry.insert(step.id.clone(), Value::Null);
                    continue;
                }
            }
            let arg = |name: &str| step.args.get(name);
            let value = match step.op {
                Op::ForEach => {
                    let items = senv.eval(arg("items").unwrap_or(&Json::Null), &at("items"))?;
                    let items = match items {
                        Value::Null => Vec::new(),
                        Value::List(l) => l,
                        other => {
                            return Err(Error::Op(format!(
                                "{}: items is not a list ({other:?})",
                                at("")
                            )));
                        }
                    };
                    let name_of = |key: &str, default: &str| match arg(key) {
                        Some(Json::String(s)) => s.clone(),
                        _ => default.to_owned(),
                    };
                    let (as_name, index_name) = (name_of("as", "item"), name_of("index", "i"));
                    let body = arg("do").cloned().unwrap_or(Json::Null);
                    let mut out = Vec::new();
                    for (i, item) in items.into_iter().enumerate() {
                        let each = StepEnv {
                            env: &env,
                            geometry: &geometry,
                            locals: vec![
                                (as_name.clone(), item.clone()),
                                (index_name.clone(), Value::Number((i + 1) as f64)),
                            ],
                            plane,
                            runner: self,
                        };
                        for mut g in flatten(&each.eval(&body, &at("do"))?)? {
                            if g.each.is_none() {
                                // The item, or the item an item that is geometry kept (a layer
                                // band made by an earlier `for_each`).
                                g.each = match &item {
                                    Value::Context(_) => Some(item.clone()),
                                    Value::Foreign(f) => {
                                        f.downcast::<Geometry>().and_then(|x| x.each.clone())
                                    }
                                    _ => None,
                                };
                            }
                            g.index = Some(i + 1);
                            out.push(g);
                        }
                    }
                    list_value(out)
                }
                Op::Grid => self.grid(step, &senv, &at)?,
                Op::Reported => {
                    let get = |k: &str| match arg(k) {
                        Some(a) => senv.eval(a, &at(k)),
                        None => Ok(Value::Null),
                    };
                    self.reported(
                        &get("object")?,
                        &get("name")?,
                        &get("values")?,
                        &get("inputs")?,
                    )?
                }
                Op::Instance => {
                    let object = senv.eval(arg("object").unwrap_or(&Json::Null), &at("object"))?;
                    let vals = senv.eval(
                        arg("values").unwrap_or(&Json::String("{}".into())),
                        &at("values"),
                    )?;
                    let ins = senv.eval(
                        arg("inputs").unwrap_or(&Json::String("{}".into())),
                        &at("inputs"),
                    )?;
                    let rep = arg("representation")
                        .and_then(Json::as_str)
                        .unwrap_or("model.medium");
                    self.instance(&format!("step {}", step.id), &object, &vals, &ins, rep)?
                }
                op => {
                    let (required, optional) = op.arguments();
                    let mut values = Vec::new();
                    for name in required {
                        let a = arg(name).ok_or_else(|| {
                            Error::Op(format!("{}: missing argument '{name}'", at("")))
                        })?;
                        values.push(senv.eval(a, &at(name))?);
                    }
                    for name in optional {
                        values.push(match arg(name) {
                            Some(a) => senv.eval(a, &at(name))?,
                            None => Value::Null,
                        });
                    }
                    self.deprecated(op);
                    let made = ops::apply(op, plane, &values);
                    self.step_warnings();
                    made.map_err(|e| Error::Op(format!("{}: {e}", at(""))))?
                }
            };
            geometry.insert(step.id.clone(), value);
        }
        // Added and subtracted solids (proposal 0047): after the recipe, before anything reads
        // the geometry. An object without a list is left exactly as it is.
        let mut problems = Vec::new();
        crate::solids::apply(def, &env, &mut geometry, &mut problems);
        self.warnings.borrow_mut().extend(problems);
        Ok(Evaluation {
            env,
            geometry,
            warnings: Vec::new(),
            renamed: Vec::new(),
            flat_solids: crate::flat::FlatSolids::AsGiven,
            closed: BTreeMap::new(),
        })
    }

    /// Run a `grid` step (proposal 0001 §2): lay out, apply the class rules and the instance
    /// overrides, then trim members and inset panels by the class widths.
    fn grid(
        &self,
        step: &opo_model::RecipeStep,
        senv: &StepEnv<'_>,
        at: &dyn Fn(&str) -> String,
    ) -> Result<Value, Error> {
        let arg = |name: &str| step.args.get(name);
        let need = |name: &str| {
            arg(name).ok_or_else(|| Error::Op(format!("{}: missing argument '{name}'", at(""))))
        };
        let surface = senv.eval(need("surface")?, &at("surface"))?;
        let u = senv.eval(need("u")?, &at("u"))?;
        let v = senv.eval(need("v")?, &at("v"))?;
        // Grid lines driven by holes (proposal 0059): `hole_lines` is a context, or null for none.
        let hole_lines = match arg("hole_lines") {
            Some(a) => match senv.eval(a, &at("hole_lines"))? {
                Value::Null => None,
                v => Some(v),
            },
            None => None,
        };
        // Border lines moved in (proposal 0065): `inset` is a context, or null for none.
        let inset = match arg("inset") {
            Some(a) => match senv.eval(a, &at("inset"))? {
                Value::Null => None,
                v => Some(v),
            },
            None => None,
        };
        // The largest angle between the two panes that meet at a join with an arc that still takes
        // an ordinary post instead of a corner post, in degrees (proposal 0069); 0 by default.
        let smooth_angle = match arg("smooth_angle") {
            Some(a) => match senv.eval(a, &at("smooth_angle"))? {
                Value::Number(n) => n,
                _ => 0.0,
            },
            None => 0.0,
        };
        // How the panes follow an arc: flat (the default) or curved (proposal 0069).
        let curved = match arg("arc_panels") {
            Some(a) => match senv.eval(a, &at("arc_panels"))? {
                Value::String(m) if m == "curved" => true,
                Value::String(m) if m == "flat" => false,
                Value::Null => false,
                other => {
                    return Err(Error::Op(format!(
                        "{}: arc_panels is \"flat\" or \"curved\", not {other:?}",
                        at("")
                    )));
                }
            },
            None => false,
        };
        let mut g = crate::grid::Grid::build_arcs(
            &surface,
            &u,
            &v,
            hole_lines.as_ref(),
            inset.as_ref(),
            curved,
            smooth_angle,
        )
        .map_err(|e| Error::Op(format!("{}: {e}", at(""))))?;
        self.warnings.borrow_mut().extend(
            g.inset_warnings()
                .into_iter()
                .map(|w| format!("{}: {w}", at(""))),
        );
        // Class rules are FEEL expressions over `segment` and `cell`, evaluated per member.
        if let Some(Json::Object(rules)) = arg("classes") {
            let class = |expr: &Json, name: &str, item: Value| -> Result<Option<String>, Error> {
                let local = StepEnv {
                    env: senv.env,
                    geometry: senv.geometry,
                    locals: vec![(name.to_string(), item)],
                    plane: senv.plane,
                    runner: senv.runner,
                };
                Ok(match local.eval(expr, &at(&format!("classes.{name}")))? {
                    Value::String(s) => Some(s),
                    _ => None,
                })
            };
            if let Some(expr) = rules.get("segment") {
                for k in 0..g.segments.len() {
                    if let Some(c) = class(expr, "segment", g.segment_value(&g.segments[k]))? {
                        g.segments[k].cls = c;
                    }
                }
            }
            if let Some(expr) = rules.get("cell") {
                for k in 0..g.cells.len() {
                    if let Some(c) = class(expr, "cell", g.cell_value(&g.cells[k]))? {
                        g.cells[k].cls = c;
                    }
                }
            }
        }
        if let Some(sp) = arg("supports") {
            g.apply_supports(&senv.eval(sp, &at("supports"))?);
        }
        if let Some(o) = arg("overrides") {
            g.apply_overrides(&senv.eval(o, &at("overrides"))?);
        }
        // Holes are read after the edits, against the merged cells (proposal 0029 §3).
        if let Some(h) = arg("holes") {
            g.apply_holes(&senv.eval(h, &at("holes"))?)?;
        }
        let join = match arg("join") {
            Some(j) => match senv.eval(j, &at("join"))? {
                Value::String(s) => s,
                Value::Null => "u_continuous".into(),
                other => {
                    return Err(Error::Op(format!(
                        "{}: join is not text ({other:?})",
                        at("")
                    )));
                }
            },
            None => "u_continuous".into(),
        };
        let mut widths = BTreeMap::new();
        if let Some(w) = arg("widths") {
            if let Value::Context(m) = senv.eval(w, &at("widths"))? {
                for (k, x) in m {
                    if let Some(n) = x.as_number() {
                        widths.insert(k, n);
                    }
                }
            }
        }
        g.finish(&join, &widths)
            .map_err(|e| Error::Op(format!("{}: {e}", at(""))))?;
        Ok(g.value())
    }

    /// A derived value a nested object reports through its interface (proposal 0001 §3).
    fn reported(
        &self,
        object: &Value,
        name: &Value,
        values: &Value,
        inputs: &Value,
    ) -> Result<Value, Error> {
        let (Value::String(id), Value::String(name)) = (object, name) else {
            return Err(Error::Op(
                "reported(object, name, …): object and name are text".into(),
            ));
        };
        let def = self
            .resolver
            .resolve(id)
            .ok_or_else(|| Error::Resolve(format!("cannot resolve nested object {id}")))?;
        let declared = def
            .interface
            .as_ref()
            .is_some_and(|i| i.reports.iter().any(|r| r == name));
        if !declared {
            return Err(Error::Resolve(format!("{id} does not report '{name}'")));
        }
        if self.depth >= MAX_DEPTH {
            return Err(Error::Op(format!("objects nested deeper than {MAX_DEPTH}")));
        }
        // A value given under a former name is read as the current one (proposal 0074).
        let given = to_json_map(values);
        let deeper = Runner {
            resolver: self.resolver,
            context: self.context,
            depth: self.depth + 1,
            owner: self.owner,
            warnings: self.warnings,
            renamed: self.renamed,
        };
        let given = deeper.read(&def, &given);
        self.warnings.borrow_mut().extend(unknown_arguments(
            self.owner,
            &format!("reported({id}, {name})"),
            id,
            &def,
            &given,
            &to_json_map(inputs),
        ));
        // Reported values are derived values: the nested recipe does not run.
        let env = environment(&def, &given, &to_json_map(inputs), self.context)?;
        Ok(env.get(name).cloned().unwrap_or(Value::Null))
    }

    /// Place a nested object and return the items of one of its representations.
    fn instance(
        &self,
        site: &str,
        object: &Value,
        values: &Value,
        inputs: &Value,
        representation: &str,
    ) -> Result<Value, Error> {
        let id = match object {
            Value::String(s) => s.clone(),
            // No component: nothing is placed (an empty cell of a grid, proposal 0028).
            Value::Null => return Ok(list_value(Vec::new())),
            other => {
                return Err(Error::Resolve(format!(
                    "instance: object must be an id, got {other:?}"
                )));
            }
        };
        let def = self
            .resolver
            .resolve(&id)
            .ok_or_else(|| Error::Resolve(format!("cannot resolve nested object {id}")))?;
        // An object that fills a component slot needs every input of its interface.
        if let Some(i) = &def.interface {
            let given = to_json_map(inputs);
            if let Some(missing) = i.inputs.iter().find(|x| !given.contains_key(*x)) {
                return Err(Error::Resolve(format!(
                    "{id}: interface {} input '{missing}' is not passed",
                    i.name
                )));
            }
        }
        let sub = Runner {
            resolver: self.resolver,
            context: self.context,
            depth: self.depth + 1,
            owner: &def.object.id,
            warnings: self.warnings,
            renamed: self.renamed,
        };
        // A value given under a former name is read as the current one (proposal 0074).
        let given = to_json_map(values);
        let read = sub.read(&def, &given);
        self.warnings.borrow_mut().extend(unknown_arguments(
            self.owner,
            site,
            &id,
            &def,
            &read,
            &to_json_map(inputs),
        ));
        let sub = sub.run(&def, &read, &to_json_map(inputs))?;
        let rep = def.representation(representation).ok_or_else(|| {
            Error::Resolve(format!("{id} has no representation {representation}"))
        })?;
        let mut parts = Vec::new();
        for item in rep.items.iter().flatten() {
            // The nested object's void is the cut it would make in a host, not a body of it
            // (proposal 0067).
            if item.role.as_deref() == Some("void") {
                continue;
            }
            for mut g in sub.items(&item.geometry)? {
                g.material = resolve_material(item, &sub.env, &g)?;
                g.nested = Some(id.clone());
                parts.push(g);
            }
        }
        Ok(list_value(parts))
    }
}

fn plane_of(p: opo_model::Plane) -> Plane {
    match p {
        opo_model::Plane::Xy => Plane::Xy,
        opo_model::Plane::Xz => Plane::Xz,
        opo_model::Plane::Yz => Plane::Yz,
        opo_model::Plane::Profile => Plane::Profile,
    }
}

/// The material of a representation item for one geometry: a material resolved inside a
/// nested object wins; `each.<field>` reads the `for_each` item; otherwise the item's
/// `material` is a FEEL expression.
pub fn resolve_material(
    item: &RepresentationItem,
    env: &Scope,
    g: &Geometry,
) -> Result<Option<Value>, Error> {
    let Some(m) = &item.material else {
        return Ok(None);
    };
    if g.material.is_some() {
        return Ok(g.material.clone());
    }
    if let Some(field) = m.strip_prefix("each.") {
        return Ok(match &g.each {
            Some(Value::Context(c)) => c.get(field).cloned(),
            _ => None,
        });
    }
    eval_str(m, env).map(Some).map_err(|e| Error::Feel {
        at: format!("material of {}", item.geometry),
        source: e,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boundary_that_crosses_itself_is_found() {
        let bow = [[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]];
        assert!(crosses_itself(&bow, true));
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        assert!(!crosses_itself(&square, true));
        // A corner touching another edge, and a segment folding back on the one before.
        assert!(crosses_itself(
            &[[0.0, 0.0], [4.0, 0.0], [2.0, 2.0], [2.0, 0.0], [0.0, 2.0]],
            true
        ));
        assert!(crosses_itself(&[[0.0, 0.0], [4.0, 0.0], [2.0, 0.0]], false));
        // An open L does not cross itself; closed, its last edge is fine too.
        assert!(!crosses_itself(
            &[[0.0, 0.0], [4.0, 0.0], [4.0, 3.0]],
            false
        ));
        assert!(!crosses_itself(&[[0.0, 0.0], [4.0, 0.0], [4.0, 3.0]], true));
    }
    use serde_json::json;

    fn def(recipe: Json) -> TypeDefinition {
        let a = json!({
            "opo::object": {"id": "opo-format.org/test/box", "name": "Box", "version": "0.1.0", "opo": "0.1",
                            "license": "CC0-1.0", "author": "a", "description": "d", "references": []},
            "opo::parameters": [
                {"name": "size", "type": "length", "default": 1.0, "label": "Size", "group": "G"},
                {"name": "lid", "type": "boolean", "default": false, "label": "Lid", "group": "G"}
            ],
            "opo::rules": {"derived": [{"name": "half", "expr": "size / 2"}]},
            "opo::recipe": recipe,
            "opo::representations": [{"id": "model.medium", "context": "model", "lod": "medium", "source": "authored",
                "ifc": {"context": "Body", "targetView": "MODEL_VIEW"}, "items": [{"geometry": "body", "material": "\"oak\""}]}],
            "opo::ifc": {"class": "IfcFurniture"}
        });
        TypeDefinition::from_attributes(a.as_object().unwrap()).unwrap()
    }

    fn volume(ev: &Evaluation, step: &str) -> f64 {
        ev.items(step)
            .unwrap()
            .iter()
            .filter_map(|g| g.solid().map(crate::Solid::volume))
            .sum()
    }

    fn body() -> Json {
        json!({"id": "body", "op": "box", "args": {"min": "[0, 0, 0]", "max": "[size, size, size]"}})
    }

    #[test]
    fn the_released_polyhedron_step_still_runs_and_is_deprecated_in_the_warnings() {
        let cube = "[[[0,0,0],[0,1,0],[1,1,0],[1,0,0]], [[0,0,1],[1,0,1],[1,1,1],[0,1,1]], \
            [[0,0,0],[1,0,0],[1,0,1],[0,0,1]], [[1,0,0],[1,1,0],[1,1,1],[1,0,1]], \
            [[1,1,0],[0,1,0],[0,1,1],[1,1,1]], [[0,1,0],[0,0,0],[0,0,1],[0,1,1]]]";
        let d = def(json!([{"id": "p", "op": "polyhedron", "args": {"faces": cube}}]));
        let ev = run(&d, &Input::default(), &NoNesting).unwrap();
        assert!((volume(&ev, "p") - 1.0).abs() < 1e-12);
        assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
        assert!(
            ev.warnings[0].contains("use evaluation option flat_solids: closed")
                && ev.warnings[0].contains("polyhedron(faces) is deprecated")
                && ev.warnings[0].contains("may be removed in a later release"),
            "{:?}",
            ev.warnings
        );
        // The body is the released one.
        let g = ev.items("p").unwrap();
        assert!(matches!(
            g[0].exact,
            Some(crate::exact::Exact::Body {
                body: crate::exact::Body::Polyhedron { .. }
            })
        ));
    }

    #[test]
    fn derived_values_and_values() {
        let d = def(json!([body()]));
        let mut input = Input::default();
        input.values.insert("size".into(), json!(2.0));
        let ev = run(&d, &input, &NoNesting).unwrap();
        assert_eq!(ev.eval("half").unwrap(), Value::Number(1.0));
        assert!((volume(&ev, "body") - 8.0).abs() < 1e-12);
    }

    #[test]
    fn constants_of_the_type_node_are_read_by_name() {
        let mut d = def(json!([body()]));
        d.values = Some(json!({"edge": 0.25}).as_object().unwrap().clone());
        let mut input = Input::default();
        let ev = run(&d, &input, &NoNesting).unwrap();
        assert_eq!(ev.eval("edge * 2").unwrap(), Value::Number(0.5));
        // A value given for the instance wins over the constant.
        input.values.insert("edge".into(), json!(1.0));
        let ev = run(&d, &input, &NoNesting).unwrap();
        assert_eq!(ev.eval("edge").unwrap(), Value::Number(1.0));
    }

    struct BoxOnly;
    impl Resolver for BoxOnly {
        fn resolve(&self, id: &str) -> Option<TypeDefinition> {
            (id == "opo-format.org/test/box").then(|| def(json!([body()])))
        }
    }

    fn instance_with(values: &str, inputs: &str) -> Evaluation {
        let d = def(json!([{"id": "inner", "op": "instance", "args": {
            "object": "\"opo-format.org/test/box\"", "values": values, "inputs": inputs}}]));
        run(&d, &Input::default(), &BoxOnly).unwrap()
    }

    /// A hosted test object: a body, and a void item the size of its opening.
    struct WithVoid;
    impl Resolver for WithVoid {
        fn resolve(&self, id: &str) -> Option<TypeDefinition> {
            match id {
                "opo-format.org/test/hosted" => {
                    let mut d = def(json!([body(), {"id": "hole", "op": "box",
                        "args": {"min": "[-1, -1, -1]", "max": "[2, 2, 2]"}}]));
                    for rep in d.representations.iter_mut() {
                        let items = rep.items.get_or_insert_with(Vec::new);
                        items.push(RepresentationItem::new("hole").with_role("void"));
                    }
                    Some(d)
                }
                // An object that nests the hosted one: its own item is the nested result.
                "opo-format.org/test/outer" => Some(def(json!([{"id": "body", "op": "instance",
                    "args": {"object": "\"opo-format.org/test/hosted\""}}]))),
                _ => None,
            }
        }
    }

    #[test]
    fn a_nested_object_is_placed_without_its_void_at_every_depth() {
        for object in ["opo-format.org/test/hosted", "opo-format.org/test/outer"] {
            let d = def(json!([{"id": "inner", "op": "instance",
                "args": {"object": format!("\"{object}\"")}}]));
            let ev = run(&d, &Input::default(), &WithVoid).unwrap();
            let parts = ev.items("inner").unwrap();
            assert_eq!(parts.len(), 1, "{object}: only the body, no void box");
            let v = parts[0].solid().unwrap().volume();
            assert!((v - 1.0).abs() < 1e-12, "{object}: volume {v}");
        }
    }

    #[test]
    fn an_unknown_value_given_to_a_nested_object_is_a_warning() {
        let ev = instance_with("{sizee: 2}", "{}");
        assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
        let w = &ev.warnings[0];
        assert!(w.contains("opo-format.org/test/box: step inner passes value `sizee`"));
        assert!(w.contains("did you mean `size`?"), "{w}");
    }

    #[test]
    fn an_unknown_value_with_no_close_name_lists_the_declared_ones() {
        let ev = instance_with("{ow: 2}", "{}");
        assert!(
            ev.warnings[0].contains("declared: size, lid, flip"),
            "{:?}",
            ev.warnings
        );
    }

    #[test]
    fn an_unknown_input_is_a_warning_and_declared_names_are_not() {
        assert!(
            instance_with("{size: 2, lid: true}", "{}")
                .warnings
                .is_empty()
        );
        let ev = instance_with("{}", "{path: []}");
        assert!(ev.warnings[0].contains("input `path`"), "{:?}", ev.warnings);
        // The value still runs: a warning does not stop the evaluation.
        assert!(!ev.items("inner").unwrap().is_empty());
    }

    #[test]
    fn false_condition_produces_nothing() {
        let d = def(
            json!([body(), {"id": "top", "op": "box", "when": "lid", "args": {"min": "[0, 0, size]", "max": "[size, size, size + 0.1]"}}]),
        );
        let ev = run(&d, &Input::default(), &NoNesting).unwrap();
        assert_eq!(ev.geometry["top"], Value::Null);
        assert!(ev.items("top").unwrap().is_empty());
    }

    #[test]
    fn for_each_records_items_and_indices() {
        let d = def(json!([{"id": "posts", "op": "for_each",
            "args": {"items": "[{x: 0, m: \"oak\"}, {x: 2, m: \"ash\"}]", "as": "p",
                     "do": "box([p.x, 0, 0], [p.x + 0.1, 0.1, 1])"}}]));
        let ev = run(&d, &Input::default(), &NoNesting).unwrap();
        let items = ev.items("posts").unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].index, Some(2));
        let item = RepresentationItem::new("posts").with_material("each.m");
        assert_eq!(
            resolve_material(&item, &ev.env, &items[1]).unwrap(),
            Some(Value::String("ash".into()))
        );
    }

    #[test]
    fn inline_operations_use_the_step_plane() {
        let d = def(json!([{"id": "body", "op": "extrude", "plane": "xz",
            "args": {"profile": "rectangle([0, 0], [size, 2])", "from": 0, "to": 0.5}}]));
        let ev = run(&d, &Input::default(), &NoNesting).unwrap();
        let s = ev.items("body").unwrap()[0].solid().unwrap().clone();
        assert!(
            s.points.iter().any(|p| (p[2] - 2.0).abs() < 1e-12),
            "v maps to z in the xz plane"
        );
        assert!((s.volume() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn errors_name_the_step() {
        let d = def(
            json!([{"id": "body", "op": "box", "args": {"min": "[0, 0, 0]", "max": "missing_name"}}]),
        );
        let e = run(&d, &Input::default(), &NoNesting)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("recipe step body") && e.contains("missing_name"),
            "{e}"
        );
    }

    struct SelfNesting(TypeDefinition);
    impl Resolver for SelfNesting {
        fn resolve(&self, _: &str) -> Option<TypeDefinition> {
            Some(self.0.clone())
        }
    }

    #[test]
    fn nested_objects_and_their_materials() {
        let inner = def(json!([body()]));
        let outer = def(json!([{"id": "body", "op": "instance",
            "args": {"object": "\"opo-format.org/test/box\"", "values": "{size: 0.5}"}}]));
        let ev = run(&outer, &Input::default(), &SelfNesting(inner)).unwrap();
        let items = ev.items("body").unwrap();
        assert!((volume(&ev, "body") - 0.125).abs() < 1e-12);
        assert_eq!(items[0].material, Some(Value::String("oak".into())));
        assert_eq!(items[0].nested.as_deref(), Some("opo-format.org/test/box"));
        assert!(matches!(
            run(&outer, &Input::default(), &NoNesting),
            Err(Error::Resolve(_))
        ));
    }

    #[test]
    fn nesting_depth_is_limited() {
        let looping = def(
            json!([{"id": "body", "op": "instance", "args": {"object": "\"opo-format.org/test/box\""}}]),
        );
        let e = run(&looping, &Input::default(), &SelfNesting(looping.clone())).unwrap_err();
        assert!(e.to_string().contains("nested deeper"), "{e}");
    }

    #[test]
    fn context_merges_into_defaults() {
        let d = def(json!([body()]));
        let mut input = Input::default();
        input
            .context
            .insert("host".into(), json!({"thickness": 0.3}));
        let ev = run(&d, &input, &NoNesting).unwrap();
        assert_eq!(ev.eval("host.thickness").unwrap(), Value::Number(0.3));
        assert_eq!(ev.eval("host.top").unwrap(), Value::Number(3.0));
        assert_eq!(ev.eval("rules.accessibility").unwrap(), Value::Null);
    }
}
