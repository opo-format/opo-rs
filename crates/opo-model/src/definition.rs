use std::fmt;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value as Json};

use crate::attributes::*;

/// Every `opo::` attribute declared by schema 0.1 (`schema/opo@v0.1.ifcx`).
pub const ATTRIBUTE_NAMES: [&str; 21] = [
    "opo::object",
    "opo::parameters",
    "opo::slots",
    "opo::rules",
    "opo::recipe",
    "opo::representations",
    "opo::host",
    "opo::handles",
    "opo::materials",
    "opo::ifc",
    "opo::values",
    "opo::inputs",
    "opo::representation",
    "opo::hatches",
    "opo::ports",
    "opo::line_class",
    "opo::kind",
    "opo::note",
    "opo::ruleset",
    "opo::provenance",
    "opo::interface",
];

/// An attribute that does not match its schema.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ModelError {
    /// The attribute name, e.g. `opo::parameters`.
    pub attribute: String,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.attribute, self.message)
    }
}

impl std::error::Error for ModelError {}

/// The `opo::` definition carried by a type node (spec §5.1): everything needed to evaluate
/// the object.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TypeDefinition {
    /// `opo::object`.
    pub object: Object,
    /// `opo::parameters`.
    pub parameters: Vec<Parameter>,
    /// `opo::slots`.
    pub slots: Option<Vec<Slot>>,
    /// `opo::rules`.
    pub rules: Option<Rules>,
    /// `opo::recipe`.
    pub recipe: Vec<RecipeStep>,
    /// `opo::representations`.
    pub representations: Vec<Representation>,
    /// `opo::host`.
    pub host: Option<Host>,
    /// `opo::handles`.
    pub handles: Option<Vec<Handle>>,
    /// `opo::materials`, in file order.
    pub materials: Option<Vec<(String, Material)>>,
    /// `opo::hatches`, in file order.
    pub hatches: Option<Vec<(String, Hatch)>>,
    /// `opo::ports`.
    pub ports: Option<Vec<Port>>,
    /// `opo::interface` (objects that fill component slots).
    pub interface: Option<Interface>,
    /// `opo::values` of the type node: named constants that formulas and recipe arguments read
    /// by name (proposal 0042). A name may not be a parameter, slot or derived value.
    pub values: Option<Map<String, Json>>,
    /// `opo::ifc`.
    pub ifc: Ifc,
}

fn read<T: DeserializeOwned>(
    attrs: &Map<String, Json>,
    name: &str,
) -> Result<Option<T>, ModelError> {
    match attrs.get(name) {
        None | Some(Json::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone())
            .map(Some)
            .map_err(|e| ModelError {
                attribute: name.into(),
                message: e.to_string(),
            }),
    }
}

fn required<T: DeserializeOwned>(attrs: &Map<String, Json>, name: &str) -> Result<T, ModelError> {
    read(attrs, name)?.ok_or_else(|| ModelError {
        attribute: name.into(),
        message: "missing".into(),
    })
}

/// A map attribute (materials, hatches) as ordered (key, value) pairs.
fn read_map<T: DeserializeOwned>(
    attrs: &Map<String, Json>,
    name: &str,
) -> Result<Option<Vec<(String, T)>>, ModelError> {
    let Some(m) = read::<Map<String, Json>>(attrs, name)? else {
        return Ok(None);
    };
    m.into_iter()
        .map(|(k, v)| {
            serde_json::from_value(v)
                .map(|t| (k.clone(), t))
                .map_err(|e| ModelError {
                    attribute: name.into(),
                    message: format!("{k}: {e}"),
                })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn write_map<T: Serialize>(attrs: &mut Map<String, Json>, name: &str, entries: &[(String, T)]) {
    let m: Map<String, Json> = entries
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                serde_json::to_value(v).expect("model types serialise"),
            )
        })
        .collect();
    attrs.insert(name.into(), Json::Object(m));
}

fn write<T: Serialize>(attrs: &mut Map<String, Json>, name: &str, value: &T) {
    attrs.insert(
        name.into(),
        serde_json::to_value(value).expect("model types serialise"),
    );
}

impl TypeDefinition {
    /// Read the `opo::` attributes of a type node. `opo::object`, `opo::parameters`,
    /// `opo::recipe`, `opo::representations` and `opo::ifc` are required; the others may be
    /// absent. Attributes that are not `opo::` are ignored.
    pub fn from_attributes(attrs: &Map<String, Json>) -> Result<Self, ModelError> {
        Ok(TypeDefinition {
            object: required(attrs, "opo::object")?,
            parameters: required(attrs, "opo::parameters")?,
            slots: read(attrs, "opo::slots")?,
            rules: read(attrs, "opo::rules")?,
            recipe: required(attrs, "opo::recipe")?,
            representations: required(attrs, "opo::representations")?,
            host: read(attrs, "opo::host")?,
            handles: read(attrs, "opo::handles")?,
            materials: read_map(attrs, "opo::materials")?,
            hatches: read_map(attrs, "opo::hatches")?,
            ports: read(attrs, "opo::ports")?,
            interface: read(attrs, "opo::interface")?,
            values: read(attrs, "opo::values")?,
            ifc: required(attrs, "opo::ifc")?,
        })
    }

    /// Write the definition back as `opo::` attributes. Optional attributes are written only
    /// when present (an empty list stays an empty list).
    pub fn to_attributes(&self) -> Map<String, Json> {
        let mut a = Map::new();
        write(&mut a, "opo::object", &self.object);
        write(&mut a, "opo::parameters", &self.parameters);
        if let Some(v) = &self.slots {
            write(&mut a, "opo::slots", v);
        }
        if let Some(v) = &self.rules {
            write(&mut a, "opo::rules", v);
        }
        write(&mut a, "opo::recipe", &self.recipe);
        write(&mut a, "opo::representations", &self.representations);
        if let Some(v) = &self.host {
            write(&mut a, "opo::host", v);
        }
        if let Some(v) = &self.handles {
            write(&mut a, "opo::handles", v);
        }
        if let Some(v) = &self.materials {
            write_map(&mut a, "opo::materials", v);
        }
        if let Some(v) = &self.hatches {
            write_map(&mut a, "opo::hatches", v);
        }
        if let Some(v) = &self.ports {
            write(&mut a, "opo::ports", v);
        }
        if let Some(v) = &self.interface {
            write(&mut a, "opo::interface", v);
        }
        if let Some(v) = &self.values {
            write(&mut a, "opo::values", v);
        }
        write(&mut a, "opo::ifc", &self.ifc);
        a
    }

    /// The derived values, or none.
    pub fn derived(&self) -> &[Derived] {
        self.rules
            .as_ref()
            .and_then(|r| r.derived.as_deref())
            .unwrap_or_default()
    }

    /// The checks, or none.
    pub fn checks(&self) -> &[Check] {
        self.rules
            .as_ref()
            .and_then(|r| r.checks.as_deref())
            .unwrap_or_default()
    }

    /// Check a rule-set node against this definition: its id must be declared in
    /// `opo::rules.rulesets`, and every value must name a declared field (when fields are
    /// declared).
    pub fn check_rule_set(&self, node: &RuleSetNode) -> Vec<String> {
        let declared = self
            .rules
            .as_ref()
            .and_then(|r| r.rulesets.as_deref())
            .unwrap_or_default();
        let Some(decl) = declared.iter().find(|d| d.id == node.id) else {
            return vec![format!(
                "rule set '{}' is not declared by the object",
                node.id
            )];
        };
        match &decl.fields {
            Some(fields) => node
                .values
                .keys()
                .filter(|k| !fields.contains_key(*k))
                .map(|k| format!("rule set '{}': '{k}' is not a declared field", node.id))
                .collect(),
            None => Vec::new(),
        }
    }

    /// The parameter with this name.
    pub fn parameter(&self, name: &str) -> Option<&Parameter> {
        self.parameters.iter().find(|p| p.name == name)
    }

    /// The representation with this id.
    pub fn representation(&self, id: &str) -> Option<&Representation> {
        self.representations.iter().find(|r| r.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn minimal() -> Map<String, Json> {
        json!({
            "opo::object": {"id": "t", "name": "T", "version": "0.1.0", "opo": "0.1", "license": "CC0-1.0",
                            "author": "a", "description": "d", "references": []},
            "opo::parameters": [{"name": "width", "type": "length", "default": 0.9, "label": "Width", "group": "Size"}],
            "opo::recipe": [{"id": "body", "op": "box", "args": {"min": "[0, 0, 0]", "max": "[width, 1, 1]"}}],
            "opo::representations": [{"id": "model.medium", "context": "model", "lod": "medium", "source": "authored",
                                      "ifc": {"context": "Body", "targetView": "MODEL_VIEW"}, "items": [{"geometry": "body"}]}],
            "opo::ifc": {"class": "IfcFurniture"}
        })
        .as_object()
        .unwrap()
        .clone()
    }

    fn issues(edit: impl FnOnce(&mut Map<String, Json>)) -> Vec<String> {
        let mut a = minimal();
        edit(&mut a);
        TypeDefinition::from_attributes(&a)
            .unwrap()
            .validate()
            .into_iter()
            .map(|i| i.to_string())
            .collect()
    }

    #[test]
    fn minimal_definition_is_valid_and_round_trips() {
        let def = TypeDefinition::from_attributes(&minimal()).unwrap();
        assert!(def.validate().is_empty());
        assert_eq!(Json::Object(def.to_attributes()), Json::Object(minimal()));
        assert_eq!(def.parameter("width").unwrap().kind, ParameterType::Length);
        assert!(def.representation("model.medium").is_some());
        assert!(def.derived().is_empty() && def.checks().is_empty());
    }

    #[test]
    fn constants_need_free_snake_case_names() {
        assert!(
            issues(|a| {
                a.insert("opo::values".into(), json!({"tube_pitch": 0.046}));
            })
            .is_empty()
        );
        for bad in [
            json!({"Pitch": 1}),
            json!({"width": 1}),
            json!({"pitch": null}),
        ] {
            let got = issues(|a| {
                a.insert("opo::values".into(), bad.clone());
            });
            assert_eq!(got.len(), 1, "{bad}: {got:?}");
        }
    }

    #[test]
    fn missing_required_attribute() {
        let mut a = minimal();
        a.shift_remove("opo::ifc");
        let e = TypeDefinition::from_attributes(&a).unwrap_err();
        assert_eq!(e.attribute, "opo::ifc");
    }

    #[test]
    fn unknown_field_in_closed_object_is_rejected() {
        let mut a = minimal();
        a["opo::parameters"][0]["colour"] = json!("red");
        assert!(TypeDefinition::from_attributes(&a).is_err());
    }

    #[test]
    fn unknown_operation_is_rejected() {
        let mut a = minimal();
        a["opo::recipe"][0]["op"] = json!("fillet");
        assert!(TypeDefinition::from_attributes(&a).is_err());
    }

    #[test]
    fn wrong_recipe_arguments() {
        let v = issues(|a| a["opo::recipe"][0]["args"] = json!({"min": "[0, 0, 0]", "size": 1}));
        assert!(v.iter().any(|m| m.contains("needs argument 'max'")));
        assert!(v.iter().any(|m| m.contains("has no argument 'size'")));
    }

    #[test]
    fn default_must_fit_type() {
        let v = issues(|a| a["opo::parameters"][0]["default"] = json!("wide"));
        assert!(v[0].contains("default does not fit"));
    }

    #[test]
    fn choice_needs_options_containing_default() {
        let v = issues(|a| {
            a["opo::parameters"][0] = json!({"name": "side", "type": "choice", "default": "up", "label": "S", "group": "G",
                                             "options": ["left", "right"]})
        });
        assert!(v[0].contains("not one of the options"));
    }

    #[test]
    fn names_must_be_snake_case_and_unique() {
        let v = issues(|a| {
            let p = a["opo::parameters"][0].clone();
            let arr = a["opo::parameters"].as_array_mut().unwrap();
            arr.push(p);
            arr[0]["name"] = json!("Width");
        });
        assert!(v.iter().any(|m| m.contains("snake_case")));
        let v = issues(|a| {
            let p = a["opo::parameters"][0].clone();
            a["opo::parameters"].as_array_mut().unwrap().push(p);
        });
        assert!(v.iter().any(|m| m.contains("duplicate")));
    }

    #[test]
    fn representation_items_must_be_recipe_steps() {
        let v = issues(|a| a["opo::representations"][0]["items"][0]["geometry"] = json!("missing"));
        assert!(v[0].contains("not a recipe step"));
    }

    #[test]
    fn derived_representation_needs_derive() {
        let v = issues(|a| a["opo::representations"][0]["source"] = json!("derived"));
        assert!(v.iter().any(|m| m.contains("needs derive")));
    }

    #[test]
    fn handle_needs_exactly_one_target() {
        let v = issues(|a| {
            a.insert(
                "opo::handles".into(),
                json!([{"parameter": "width", "slot": "path"}]),
            );
        });
        assert!(v[0].contains("exactly one"));
    }

    #[test]
    fn lines_hatch_needs_lines_and_scale_mode() {
        let v = issues(|a| {
            a.insert(
                "opo::hatches".into(),
                json!({"steel": {"label": "Steel", "kind": "lines"}}),
            );
        });
        assert!(v[0].contains("lines and scale_mode"));
    }

    #[test]
    fn material_hatch_must_exist() {
        let v = issues(|a| {
            a.insert(
                "opo::hatches".into(),
                json!({"solid": {"label": "Solid", "kind": "solid"}}),
            );
            a.insert("opo::materials".into(), json!({"steel": {"label": "Steel", "category": "steel", "cut": {"hatch": "lines45"}}}));
        });
        assert!(v[0].contains("not in opo::hatches"));
    }

    #[test]
    fn ifc_class_and_versions_are_checked() {
        let v = issues(|a| {
            a["opo::ifc"]["class"] = json!("Door");
            a["opo::object"]["version"] = json!("1.0");
            a["opo::object"]["opo"] = json!("0.1.0");
        });
        assert_eq!(v.len(), 3);
    }

    #[test]
    fn ports_enumerations_are_checked() {
        let v = issues(|a| {
            a.insert("opo::ports".into(), json!([{"name": "inlet", "system_type": "DOMESTICCOLDWATER",
                "flow_direction": "IN", "port_type": "PIPE", "nominal_size": "0.02", "position": "[0,0,0]", "direction": "[0,0,1]"}]));
        });
        assert!(v[0].contains("flow_direction"));
    }

    #[test]
    fn empty_optional_attribute_is_kept() {
        let mut a = minimal();
        a.insert("opo::slots".into(), json!([]));
        let def = TypeDefinition::from_attributes(&a).unwrap();
        assert_eq!(def.to_attributes()["opo::slots"], json!([]));
    }

    #[test]
    fn rule_set_nodes_are_checked_against_declarations() {
        let mut a = minimal();
        a.insert("opo::rules".into(), json!({"rulesets": [{"id": "stairs", "default": null, "fields": {"riser_max": "length"}}]}));
        let def = TypeDefinition::from_attributes(&a).unwrap();
        let node = |id: &str, field: &str| -> RuleSetNode {
            serde_json::from_value(
                json!({"id": id, "source": "test", "values": {field: "mm(220)"}}),
            )
            .unwrap()
        };
        assert!(def.check_rule_set(&node("stairs", "riser_max")).is_empty());
        assert_eq!(def.check_rule_set(&node("guards", "riser_max")).len(), 1);
        assert_eq!(def.check_rule_set(&node("stairs", "going_min")).len(), 1);
    }

    #[test]
    fn rule_set_declaration_rejects_values() {
        let mut a = minimal();
        a.insert(
            "opo::rules".into(),
            json!({"rulesets": [{"id": "stairs", "values": {}}]}),
        );
        assert!(TypeDefinition::from_attributes(&a).is_err());
    }

    #[test]
    fn component_parameters_and_interfaces_are_checked() {
        let v = issues(|a| {
            a["opo::parameters"].as_array_mut().unwrap().push(json!(
                {"name": "mullion", "type": "component", "default": "x/m", "label": "M", "group": "G"}));
        });
        assert!(v.iter().any(|i| i.contains("names its interface")), "{v:?}");
        let v = issues(|a| {
            a["opo::parameters"].as_array_mut().unwrap().push(json!(
                {"name": "panels", "type": "component", "interface": "panel", "default": null,
                 "label": "P", "group": "G", "classes": {"main": "x/p"}}));
        });
        assert!(v.iter().any(|i| i.contains("`default`")), "{v:?}");
        let v = issues(|a| {
            a.insert(
                "opo::interface".into(),
                json!({"name": "frame", "inputs": ["path"], "reports": ["face_width"]}),
            );
        });
        assert!(v.iter().any(|i| i.contains("input 'normal'")), "{v:?}");
        assert!(v.iter().any(|i| i.contains("reports 'depth'")), "{v:?}");
        assert!(
            v.iter()
                .any(|i| i.contains("'face_width' is not a derived value")),
            "{v:?}"
        );
    }

    #[test]
    fn op_names_and_arguments() {
        for op in Op::ALL {
            assert_eq!(Op::from_name(op.name()), Some(op));
            assert!(!op.arguments().0.is_empty());
        }
        assert_eq!(Op::from_name("fillet"), None);
    }

    // ---- proposal 0074: aliases, option aliases and retired names

    /// The minimal object with a second setting, a choice and the given edits.
    fn with_aliases(edit: impl FnOnce(&mut Vec<Json>, &mut Map<String, Json>)) -> Vec<String> {
        issues(|a| {
            let mut params = vec![
                json!({"name": "width", "type": "length", "default": 0.9, "label": "Width",
                       "group": "Size", "aliases": ["w", "old_width"]}),
                json!({"name": "depth", "type": "length", "default": 0.1, "label": "Depth", "group": "Size"}),
                json!({"name": "finish", "type": "choice", "default": "matt", "options": ["matt", "gloss"],
                       "label": "Finish", "group": "Size", "option_aliases": {"shiny": "gloss"}}),
            ];
            edit(&mut params, a);
            a.insert("opo::parameters".into(), Json::Array(params));
        })
    }

    #[test]
    fn valid_aliases_and_old_files_without_them() {
        assert_eq!(with_aliases(|_, _| {}), Vec::<String>::new());
        // A parameter record without the new fields still reads (old files), and writes
        // without them.
        let def = TypeDefinition::from_attributes(&minimal()).unwrap();
        assert!(def.parameters[0].aliases.is_none() && def.object.retired_names.is_none());
        let back = serde_json::to_value(&def.parameters[0]).unwrap();
        assert!(back.get("aliases").is_none() && back.get("option_aliases").is_none());
        let back = serde_json::to_value(&def.object).unwrap();
        assert!(back.get("retired_names").is_none());
    }

    #[test]
    fn an_alias_is_not_the_name_of_anything_else_of_the_object() {
        let v = with_aliases(|p, _| p[0]["aliases"] = json!(["depth"]));
        assert!(
            v.iter()
                .any(|i| i.contains("alias `depth` of `width`") && i.contains("setting")),
            "{v:?}"
        );
        let v = with_aliases(|p, a| {
            p[0]["aliases"] = json!(["half"]);
            a.insert(
                "opo::rules".into(),
                json!({"derived": [{"name": "half", "expr": "width / 2"}]}),
            );
        });
        assert!(
            v.iter()
                .any(|i| i.contains("alias `half`") && i.contains("derived value")),
            "{v:?}"
        );
        let v = with_aliases(|p, a| {
            p[0]["aliases"] = json!(["path"]);
            a.insert(
                "opo::slots".into(),
                json!([{"name": "path", "type": "polyline"}]),
            );
        });
        assert!(
            v.iter()
                .any(|i| i.contains("alias `path`") && i.contains("slot")),
            "{v:?}"
        );
        let v = with_aliases(|p, a| {
            p[0]["aliases"] = json!(["edge"]);
            a.insert("opo::values".into(), json!({"edge": 0.2}));
        });
        assert!(
            v.iter()
                .any(|i| i.contains("alias `edge`") && i.contains("named value")),
            "{v:?}"
        );
        let v = with_aliases(|p, _| p[0]["aliases"] = json!(["flip"]));
        assert!(v.iter().any(|i| i.contains("alias `flip`")), "{v:?}");
    }

    #[test]
    fn an_alias_is_listed_once_and_under_one_setting() {
        let v = with_aliases(|p, _| p[0]["aliases"] = json!(["w", "w"]));
        assert!(
            v.iter()
                .any(|i| i.contains("alias `w` of `width` is listed twice")),
            "{v:?}"
        );
        let v = with_aliases(|p, _| p[1]["aliases"] = json!(["old_width"]));
        assert!(
            v.iter().any(
                |i| i.contains("alias `old_width` is listed under two settings")
                    && i.contains("`width`")
                    && i.contains("`depth`")
            ),
            "{v:?}"
        );
        let v = with_aliases(|p, _| p[0]["aliases"] = json!(["Not Snake"]));
        assert!(v.iter().any(|i| i.contains("snake_case")), "{v:?}");
    }

    #[test]
    fn an_option_alias_names_a_former_option_of_a_choice() {
        let v = with_aliases(|p, _| p[2]["option_aliases"] = json!({"matt": "gloss"}));
        assert!(
            v.iter()
                .any(|i| i.contains("option alias `matt`") && i.contains("current option")),
            "{v:?}"
        );
        let v = with_aliases(|p, _| p[2]["option_aliases"] = json!({"shiny": "satin"}));
        assert!(
            v.iter()
                .any(|i| i.contains("`satin`, which is not an option")),
            "{v:?}"
        );
        let v = with_aliases(|p, _| p[1]["option_aliases"] = json!({"a": "b"}));
        assert!(
            v.iter()
                .any(|i| i.contains("option_aliases are for a choice")),
            "{v:?}"
        );
    }

    #[test]
    fn a_retired_name_is_never_taken_again() {
        // The list sits on the object (`opo::object.retired_names`), item 10a.
        let retire = |names: Json| {
            move |_: &mut Vec<Json>, a: &mut Map<String, Json>| {
                a.get_mut("opo::object").unwrap()["retired_names"] = names.clone();
            }
        };
        assert!(with_aliases(retire(json!(["fall"]))).is_empty());
        let v = with_aliases(retire(json!(["width"])));
        assert!(
            v.iter()
                .any(|i| i.contains("retired name `width`") && i.contains("setting")),
            "{v:?}"
        );
        let v = with_aliases(retire(json!(["w"])));
        assert!(
            v.iter()
                .any(|i| i.contains("alias `w`") && i.contains("retired")),
            "{v:?}"
        );
        let v = with_aliases(|p, a| {
            retire(json!(["half", "edge"]))(p, a);
            a.insert(
                "opo::rules".into(),
                json!({"derived": [{"name": "half", "expr": "width / 2"}]}),
            );
            a.insert("opo::values".into(), json!({"edge": 0.2}));
        });
        assert!(
            v.iter()
                .any(|i| i.contains("`half`") && i.contains("derived value")),
            "{v:?}"
        );
        assert!(
            v.iter()
                .any(|i| i.contains("`edge`") && i.contains("named value")),
            "{v:?}"
        );
        let v = with_aliases(retire(json!(["fall", "fall"])));
        assert!(v.iter().any(|i| i.contains("listed twice")), "{v:?}");
        let v = with_aliases(retire(json!(["Not Snake"])));
        assert!(v.iter().any(|i| i.contains("snake_case")), "{v:?}");
    }
}
