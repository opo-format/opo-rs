//! Old names of a setting keep working (proposal 0074): where values arrive from outside the
//! object, a former name is read as the current one; formulas never read it.

use std::path::PathBuf;

use opo_feel::{Env, Value};
use opo_ifcx::{compose, load_object_dir};
use opo_model::TypeDefinition;
use opo_recipe::{Evaluation, Input, NoNesting, Renamed, Resolver, run, unknown_names};
use serde_json::{Map, Value as Json, json};

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn map(v: Json) -> Map<String, Json> {
    v.as_object().unwrap().clone()
}

/// A box whose thickness is `sheet_thickness` (formerly `wall_thickness`, before that `wall_t`)
/// and whose `finish` was `shiny` before it was `gloss`. `extra` is merged into the thickness
/// parameter, `finish_extra` into the choice.
fn sheet(extra: Json, finish_extra: Json, recipe_arg: &str) -> TypeDefinition {
    let mut thickness = json!({"name": "sheet_thickness", "type": "length", "default": 1.0,
        "label": "Thickness", "group": "G", "aliases": ["wall_thickness", "wall_t"]});
    thickness
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let mut finish = json!({"name": "finish", "type": "choice", "default": "matt",
        "options": ["matt", "gloss"], "label": "Finish", "group": "G",
        "option_aliases": {"shiny": "gloss"}});
    finish
        .as_object_mut()
        .unwrap()
        .extend(finish_extra.as_object().unwrap().clone());
    let a = json!({
        "opo::object": {"id": "opo-format.org/test/sheet", "name": "Sheet", "version": "0.1.0",
            "opo": "0.1", "license": "CC0-1.0", "author": "a", "description": "d", "references": []},
        "opo::parameters": [thickness, finish],
        "opo::rules": {"derived": [{"name": "double", "expr": "sheet_thickness * 2"}]},
        "opo::recipe": [{"id": "body", "op": "box", "args": {"min": "[0, 0, 0]", "max": recipe_arg}}],
        "opo::representations": [{"id": "model.medium", "context": "model", "lod": "medium",
            "source": "authored", "ifc": {"context": "Body", "targetView": "MODEL_VIEW"},
            "items": [{"geometry": "body", "material": "\"oak\""}]}],
        "opo::ifc": {"class": "IfcFurniture"}
    });
    TypeDefinition::from_attributes(a.as_object().unwrap()).unwrap()
}

fn plain() -> TypeDefinition {
    sheet(json!({}), json!({}), "[1, 1, sheet_thickness]")
}

fn with(def: &TypeDefinition, values: Json) -> Evaluation {
    let mut input = Input::default();
    input.values = map(values);
    run(def, &input, &NoNesting).unwrap()
}

fn number(ev: &Evaluation, expr: &str) -> f64 {
    match ev.eval(expr).unwrap() {
        Value::Number(n) => n,
        other => panic!("{other:?}"),
    }
}

fn name_pair(alias: &str, name: &str) -> Renamed {
    Renamed::Name {
        alias: alias.into(),
        name: name.into(),
        object: None,
    }
}

#[test]
fn a_value_under_a_former_name_is_the_value_of_the_setting() {
    let ev = with(&plain(), json!({"wall_thickness": 0.25}));
    assert_eq!(number(&ev, "sheet_thickness"), 0.25);
    assert_eq!(number(&ev, "double"), 0.5);
    assert_eq!(
        ev.renamed,
        vec![name_pair("wall_thickness", "sheet_thickness")]
    );
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
    // The alias does not stay in the environment as a name of its own.
    assert!(
        !ev.env
            .get("wall_thickness")
            .is_some_and(|v| *v != Value::Null)
    );
}

#[test]
fn the_renamed_pairs_serialise_as_alias_and_name() {
    let ev = with(&plain(), json!({"wall_t": 2.0, "finish": "shiny"}));
    let out = serde_json::to_value(&ev.renamed).unwrap();
    assert_eq!(
        out,
        json!([
            {"alias": "wall_t", "name": "sheet_thickness"},
            {"option_alias": "shiny", "option": "gloss", "name": "finish"}
        ])
    );
}

#[test]
fn the_current_name_wins_and_a_different_alias_value_is_one_warning() {
    let ev = with(
        &plain(),
        json!({"sheet_thickness": 0.5, "wall_thickness": 0.9}),
    );
    assert_eq!(number(&ev, "sheet_thickness"), 0.5);
    assert!(ev.renamed.is_empty(), "nothing was translated");
    assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
    let w = &ev.warnings[0];
    assert!(w.starts_with("alias_ignored:"), "{w}");
    assert!(
        w.contains("`wall_thickness`") && w.contains("`sheet_thickness`") && w.contains("wins"),
        "{w}"
    );
}

#[test]
fn equal_values_under_both_names_say_nothing() {
    let ev = with(
        &plain(),
        json!({"sheet_thickness": 0.5, "wall_thickness": 0.5}),
    );
    assert_eq!(number(&ev, "sheet_thickness"), 0.5);
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
}

#[test]
fn of_two_aliases_the_one_listed_first_wins() {
    let ev = with(&plain(), json!({"wall_t": 0.7, "wall_thickness": 0.3}));
    assert_eq!(number(&ev, "sheet_thickness"), 0.3);
    assert_eq!(
        ev.renamed,
        vec![name_pair("wall_thickness", "sheet_thickness")]
    );
    assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
    assert!(ev.warnings[0].starts_with("alias_ignored:"));
    // The warning names both the one that was ignored and the one that won.
    assert!(
        ev.warnings[0].contains("`wall_t`") && ev.warnings[0].contains("`wall_thickness`"),
        "{:?}",
        ev.warnings
    );
    // Equal values: no warning.
    let ev = with(&plain(), json!({"wall_t": 0.3, "wall_thickness": 0.3}));
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
}

#[test]
fn a_former_option_is_read_as_the_current_one() {
    let def = sheet(json!({}), json!({}), "[1, 1, sheet_thickness]");
    let ev = with(&def, json!({"finish": "shiny"}));
    assert_eq!(ev.eval("finish").unwrap(), Value::String("gloss".into()));
    assert_eq!(
        ev.renamed,
        vec![Renamed::Option {
            option_alias: "shiny".into(),
            option: "gloss".into(),
            name: "finish".into(),
            object: None
        }]
    );
    // A current option is left alone, and an option that is neither is still refused.
    let ev = with(&def, json!({"finish": "gloss"}));
    assert!(ev.renamed.is_empty());
    let mut input = Input::default();
    input.values = map(json!({"finish": "satin"}));
    assert!(run(&def, &input, &NoNesting).is_err());
}

#[test]
fn an_option_alias_works_under_a_former_name_of_the_choice_too() {
    let def = sheet(json!({}), json!({"aliases": ["surface"]}), "[1, 1, 1]");
    let ev = with(&def, json!({"surface": "shiny"}));
    assert_eq!(ev.eval("finish").unwrap(), Value::String("gloss".into()));
    assert_eq!(ev.renamed.len(), 2, "{:?}", ev.renamed);
}

#[test]
fn a_formula_that_uses_an_alias_still_has_an_unknown_name() {
    // The value is given under the alias and is read for the setting, but a formula of the
    // object that says `wall_thickness` fails as an unknown name, as it did before.
    let mut d = plain();
    let a = serde_json::to_value(&d.rules).unwrap();
    let mut a = a;
    a["derived"] = json!([{"name": "through_alias", "expr": "wall_thickness"}]);
    d.rules = serde_json::from_value(a).unwrap();
    let mut input = Input::default();
    input.values = map(json!({"wall_thickness": 0.25}));
    let err = run(&d, &input, &NoNesting).unwrap_err();
    assert!(
        format!("{err:?}").contains("UnknownName(\"wall_thickness\")"),
        "{err:?}"
    );
}

#[test]
fn a_retired_name_is_ignored_and_the_warning_says_so() {
    // `retired_names` sits on the object, not on a parameter.
    let mut def = plain();
    def.object.retired_names = Some(vec!["fall".into()]);
    let ev = with(&def, json!({"fall": 0.05, "sheet_thickness": 0.4}));
    assert_eq!(number(&ev, "sheet_thickness"), 0.4);
    assert!(ev.env.get("fall").is_none());
    assert_eq!(ev.warnings.len(), 1, "{:?}", ev.warnings);
    assert!(ev.warnings[0].contains("`fall`") && ev.warnings[0].contains("retired"));
}

#[test]
fn unknown_names_does_not_call_a_former_name_unknown() {
    let d = plain();
    let said = unknown_names(
        &d,
        &map(json!({"wall_thickness": 1.0, "wall_thicknes": 1.0})),
        &Map::new(),
    );
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("wall_thicknes`"), "{said:?}");
}

#[test]
fn an_object_without_aliases_reads_values_as_they_are() {
    let d = {
        let mut p = plain();
        for q in &mut p.parameters {
            q.aliases = None;
            q.option_aliases = None;
        }
        p.object.retired_names = None;
        p
    };
    let given = map(json!({"wall_thickness": 0.25, "finish": "shiny"}));
    let r = opo_recipe::aliases::read_values(&d, &given);
    assert_eq!(r.values, given);
    assert!(r.renamed.is_empty() && r.warnings.is_empty());
    assert!(!opo_recipe::aliases::uses_aliases(&d));
}

// ---- nesting

struct Sheets;
impl Resolver for Sheets {
    fn resolve(&self, id: &str) -> Option<TypeDefinition> {
        (id == "opo-format.org/test/sheet").then(plain)
    }
}

fn parent(recipe: Json) -> TypeDefinition {
    let a = json!({
        "opo::object": {"id": "opo-format.org/test/parent", "name": "Parent", "version": "0.1.0",
            "opo": "0.1", "license": "CC0-1.0", "author": "a", "description": "d", "references": []},
        "opo::parameters": [],
        "opo::recipe": recipe,
        "opo::representations": [{"id": "model.medium", "context": "model", "lod": "medium",
            "source": "authored", "ifc": {"context": "Body", "targetView": "MODEL_VIEW"},
            "items": [{"geometry": "inner", "material": "\"oak\""}]}],
        "opo::ifc": {"class": "IfcFurniture"}
    });
    TypeDefinition::from_attributes(a.as_object().unwrap()).unwrap()
}

#[test]
fn a_nesting_object_may_pass_a_value_under_the_nested_objects_alias() {
    let d = parent(json!([{"id": "inner", "op": "instance", "args": {
        "object": "\"opo-format.org/test/sheet\"",
        "values": "{wall_thickness: 0.4, finish: \"shiny\"}"}}]));
    let ev = run(&d, &Input::default(), &Sheets).unwrap();
    assert!(ev.warnings.is_empty(), "{:?}", ev.warnings);
    // The nested box is 0.4 thick, not the default 1.
    let volume: f64 = ev
        .items("inner")
        .unwrap()
        .iter()
        .filter_map(|g| g.solid().map(opo_recipe::Solid::volume))
        .sum();
    assert!((volume - 0.4).abs() < 1e-9, "{volume}");
    // The pairs name the nested object.
    assert!(ev.renamed.contains(&Renamed::Name {
        alias: "wall_thickness".into(),
        name: "sheet_thickness".into(),
        object: Some("opo-format.org/test/sheet".into())
    }));
    assert_eq!(ev.renamed.len(), 2, "{:?}", ev.renamed);
}

#[test]
fn the_same_alias_met_again_is_listed_once() {
    let d = parent(json!([{"id": "inner", "op": "for_each", "args": {
        "items": "[1, 2, 3]", "as": "i",
        "do": "instance(\"opo-format.org/test/sheet\", {wall_thickness: 0.4 * i})"}}]));
    let ev = run(&d, &Input::default(), &Sheets).unwrap();
    assert_eq!(ev.renamed.len(), 1, "{:?}", ev.renamed);
}

// ---- grid overrides

/// The stick wall of the conformance suite with `panel_thickness` renamed from `panel_depth`.
struct Fixtures;
impl Resolver for Fixtures {
    fn resolve(&self, id: &str) -> Option<TypeDefinition> {
        let rest = id.strip_prefix("opo-format.org/")?;
        let dir = spec_dir().join("conformance/fixtures").join(rest);
        let obj = load_object_dir(&dir).ok()?;
        let c = compose(std::slice::from_ref(&obj.base)).ok()?;
        let mut d = TypeDefinition::from_attributes(&c.node(c.type_node()?)?.attributes).ok()?;
        if id.ends_with("/panel") {
            for p in &mut d.parameters {
                if p.name == "panel_thickness" {
                    p.aliases = Some(vec!["panel_depth".into()]);
                }
            }
        }
        Some(d)
    }
}

fn stick_wall(overrides: Json) -> Evaluation {
    let d = Fixtures
        .resolve("opo-format.org/examples/grid/stick-wall")
        .unwrap();
    let mut input = Input::default();
    input.inputs = map(json!({
        "surface": {"baseline": [[0, 0], [6, 0]], "base": 0, "top": 3.3},
        "overrides": overrides, "holes": [], "supports": []
    }));
    run(&d, &input, &Fixtures).unwrap()
}

fn panel_volume(ev: &Evaluation) -> f64 {
    ev.items("panels")
        .unwrap()
        .iter()
        .filter_map(|g| g.solid().map(opo_recipe::Solid::volume))
        .sum()
}

#[test]
fn the_values_of_a_grid_override_are_read_under_a_former_name() {
    let now = stick_wall(json!([{"cell": "c1.1", "values": {"panel_thickness": 0.09}}]));
    let old = stick_wall(json!([{"cell": "c1.1", "values": {"panel_depth": 0.09}}]));
    assert!(now.renamed.is_empty());
    assert!(
        (panel_volume(&now) - panel_volume(&old)).abs() < 1e-9,
        "{} {}",
        panel_volume(&now),
        panel_volume(&old)
    );
    let plain = stick_wall(json!([]));
    assert!(
        panel_volume(&old) > panel_volume(&plain) + 1e-6,
        "the thicker panel counts"
    );
    assert_eq!(
        old.renamed,
        vec![Renamed::Name {
            alias: "panel_depth".into(),
            name: "panel_thickness".into(),
            object: Some("opo-format.org/examples/grid/panel".into())
        }]
    );
}
