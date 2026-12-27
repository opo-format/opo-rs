//! Old names of a setting keep working (proposal 0074).
//!
//! A parameter may list `aliases` (its former names), a choice `option_aliases` (former option
//! values) and the object `retired_names` (names that must not be read again). Where values
//! arrive from outside the object by name, [`read_values`] turns what is stored under a former
//! name into the value of the current setting. Formulas, recipe arguments and provenance never
//! read an alias: they see the current names only, because the translated map is all that
//! the rest of the engine ever gets.

use opo_model::{Options, ParameterType, TypeDefinition};
use serde::Serialize;
use serde_json::{Map, Value as Json};

/// One name or option that [`read_values`] translated, so an application can rewrite its saved
/// values (proposal 0074 items 7 and 8).
///
/// Serialised as `{alias, name}` for a setting and `{option_alias, option, name}` for an
/// option; a pair that was found in a nested object also has `object`, the id of the object
/// that declares the setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum Renamed {
    /// A value stored under a former name of a setting.
    Name {
        /// The former name that was read.
        alias: String,
        /// The current name of the setting.
        name: String,
        /// The nested object that declares the setting; absent for the evaluated object.
        #[serde(skip_serializing_if = "Option::is_none")]
        object: Option<String>,
    },
    /// A choice value that was a former option.
    Option {
        /// The former option that was read.
        option_alias: String,
        /// The current option it was read as.
        option: String,
        /// The current name of the choice setting.
        name: String,
        /// The nested object that declares the setting; absent for the evaluated object.
        #[serde(skip_serializing_if = "Option::is_none")]
        object: Option<String>,
    },
}

impl Renamed {
    /// The pair with `object` set to the nested object that declares the setting.
    #[must_use]
    pub fn in_object(mut self, id: &str) -> Renamed {
        let (Renamed::Name { object, .. } | Renamed::Option { object, .. }) = &mut self;
        *object = Some(id.to_owned());
        self
    }
}

/// What [`read_values`] returns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReadValues {
    /// The values by current names and current options only.
    pub values: Map<String, Json>,
    /// Every alias and option alias that was translated.
    pub renamed: Vec<Renamed>,
    /// `alias_ignored` and retired-name warnings.
    pub warnings: Vec<String>,
}

/// Whether the object declares any alias, option alias or retired name. Objects that do not are
/// never touched by this module.
pub fn uses_aliases(def: &TypeDefinition) -> bool {
    def.parameters.iter().any(|p| {
        p.aliases.as_ref().is_some_and(|a| !a.is_empty())
            || p.option_aliases.as_ref().is_some_and(|a| !a.is_empty())
            || p.retired_names.as_ref().is_some_and(|a| !a.is_empty())
    })
}

/// Read the `values` that arrive from outside `def` (an instance, a variant, a nesting object,
/// a grid override, an application, `--values`) by the current names of its settings
/// (proposal 0074 items 3 to 6, 8 and 10a):
///
/// - a value under an alias becomes the value of its setting;
/// - the current name wins over an alias, and the first listed alias over a later one; each
///   value that is dropped although it differs from the winner gives one `alias_ignored`
///   warning that names both, and equal values give none;
/// - a choice value that is not an option but is an option alias is read as that option;
/// - a value under a retired name is dropped, with a warning that says the name is retired.
///
/// An object that declares none of these gets `values` back unchanged.
pub fn read_values(def: &TypeDefinition, values: &Map<String, Json>) -> ReadValues {
    let mut out = ReadValues {
        values: values.clone(),
        ..ReadValues::default()
    };
    if !uses_aliases(def) {
        return out;
    }
    let id = &def.object.id;
    // Retired names first: they are never read, whatever else the map holds.
    for retired in def
        .parameters
        .iter()
        .flat_map(|p| p.retired_names.iter().flatten())
    {
        if out.values.remove(retired).is_some() {
            out.warnings.push(format!(
                "retired_name: {id}: value `{retired}` is ignored; `{retired}` is a retired name (its meaning changed, so an old value is not read as the new setting)"
            ));
        }
    }
    for p in &def.parameters {
        // The names this setting is given under, the current one first, then the aliases in
        // the order listed.
        let mut winner: Option<(String, Json)> =
            out.values.get(&p.name).map(|v| (p.name.clone(), v.clone()));
        for a in p.aliases.iter().flatten() {
            let Some(v) = out.values.remove(a) else {
                continue;
            };
            match &winner {
                None => {
                    out.renamed.push(Renamed::Name {
                        alias: a.clone(),
                        name: p.name.clone(),
                        object: None,
                    });
                    winner = Some((a.clone(), v));
                }
                Some((won, wv)) => {
                    if *wv != v {
                        out.warnings.push(format!(
                            "alias_ignored: {id}: value `{a}` ({v}) is ignored; `{won}` ({wv}) is given for the same setting `{}` and wins",
                            p.name
                        ));
                    }
                }
            }
        }
        if let Some((_, v)) = winner {
            out.values.insert(p.name.clone(), v);
        }
        // Options of a choice.
        if let (ParameterType::Choice, Some(Options::List(options)), Some(map)) =
            (&p.kind, &p.options, &p.option_aliases)
        {
            if let Some(Json::String(v)) = out.values.get(&p.name) {
                if !options.contains(v) {
                    if let Some(current) = map.get(v) {
                        out.renamed.push(Renamed::Option {
                            option_alias: v.clone(),
                            option: current.clone(),
                            name: p.name.clone(),
                            object: None,
                        });
                        out.values
                            .insert(p.name.clone(), Json::String(current.clone()));
                    }
                }
            }
        }
    }
    out
}
