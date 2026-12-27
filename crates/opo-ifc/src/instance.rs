//! IFC properties that a project gives to one instance (proposal 0070).
//!
//! An [`IfcEntry`] names a property set and a property and gives a value (or removes the
//! object's own). [`resolve`] checks the entries of one element against the IFC property
//! templates ([`PsetTemplates`], read from the `psets.json` that `opo ifc` writes) and returns
//! what the writer puts into the element's property sets.

use std::collections::BTreeMap;

use serde_json::Value as Json;

use crate::{Error, real, text};

/// One property of a property set in the IFC templates.
#[derive(Debug, Clone, PartialEq)]
struct Template {
    /// `P_SINGLEVALUE`, `P_ENUMERATEDVALUE`, `P_LISTVALUE`, …
    template: String,
    /// The measure type, such as `IfcLabel` or `IfcThermalTransmittanceMeasure`.
    measure: String,
    /// The words of an enumeration.
    words: Option<Vec<String>>,
}

/// The IFC property templates of every class: which property sets it may have, and the
/// properties of each with their types. Read from the `psets.json` that `opo ifc` writes (IFC
/// data is not committed to the repository, decision 0016).
#[derive(Debug, Clone, Default)]
pub struct PsetTemplates {
    /// Class → set → property → template. Quantity sets are left out.
    by_class: BTreeMap<String, BTreeMap<String, BTreeMap<String, Template>>>,
}

impl PsetTemplates {
    /// Read the table (`{class: [{name, kind, props: [{name, template, measure, enum?}]}]}`).
    pub fn read(json: &Json) -> Result<PsetTemplates, Error> {
        let bad = || Error("the IFC property table is not in the form 'opo ifc' writes".into());
        let mut by_class = BTreeMap::new();
        for (class, sets) in json.as_object().ok_or_else(bad)? {
            let mut out: BTreeMap<String, BTreeMap<String, Template>> = BTreeMap::new();
            for set in sets.as_array().ok_or_else(bad)? {
                if set["kind"].as_str() == Some("qto") {
                    continue;
                }
                let name = set["name"].as_str().ok_or_else(bad)?;
                let mut props = BTreeMap::new();
                for p in set["props"].as_array().ok_or_else(bad)? {
                    props.insert(
                        p["name"].as_str().ok_or_else(bad)?.to_string(),
                        Template {
                            template: p["template"].as_str().unwrap_or("").into(),
                            measure: p["measure"].as_str().unwrap_or("").into(),
                            words: p["enum"].as_array().map(|a| {
                                a.iter()
                                    .filter_map(Json::as_str)
                                    .map(String::from)
                                    .collect()
                            }),
                        },
                    );
                }
                out.insert(name.to_string(), props);
            }
            by_class.insert(class.clone(), out);
        }
        Ok(PsetTemplates { by_class })
    }

    /// Read the table from the file `opo ifc` wrote (`psets.json`).
    pub fn read_file(path: &std::path::Path) -> Result<PsetTemplates, Error> {
        let s = std::fs::read_to_string(path)
            .map_err(|e| Error(format!("cannot read {}: {e}", path.display())))?;
        let json: Json = serde_json::from_str(&s)
            .map_err(|e| Error(format!("{} is not JSON: {e}", path.display())))?;
        PsetTemplates::read(&json)
    }
}

/// An entry of `ifc_properties` of an instance (proposal 0070).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct IfcEntry {
    /// The property set.
    pub set: String,
    /// The property.
    pub name: String,
    /// The value: text, a number, a boolean or a list of these. `None` with `remove`.
    pub value: Option<Json>,
    /// Leave the object's own property out.
    pub remove: bool,
    /// The IFC measure type of a property of a custom set (`IfcLengthMeasure`…).
    pub ty: Option<String>,
    /// Where the value comes from (a reference id or free text).
    pub source: Option<String>,
    /// Its status (a word of decision 0017, or `project`).
    pub status: Option<String>,
    /// A note.
    pub note: Option<String>,
}

impl IfcEntry {
    /// A value for `set`.`name`.
    pub fn value(set: impl Into<String>, name: impl Into<String>, value: Json) -> IfcEntry {
        IfcEntry {
            set: set.into(),
            name: name.into(),
            value: Some(value),
            remove: false,
            ty: None,
            source: None,
            status: None,
            note: None,
        }
    }

    /// An entry that leaves the object's property `set`.`name` out.
    pub fn removing(set: impl Into<String>, name: impl Into<String>) -> IfcEntry {
        IfcEntry {
            value: None,
            remove: true,
            ..IfcEntry::value(set, name, Json::Null)
        }
    }

    /// The same, with its source and status.
    pub fn with_source(mut self, source: &str, status: &str) -> IfcEntry {
        self.source = Some(source.into());
        self.status = Some(status.into());
        self
    }

    /// Read an entry from its JSON form `{set, name, value | remove, type?, source?, status?,
    /// note?}`.
    pub fn from_json(j: &Json) -> Result<IfcEntry, Error> {
        let s = |k: &str| j.get(k).and_then(Json::as_str).map(String::from);
        let (Some(set), Some(name)) = (s("set"), s("name")) else {
            return Err(Error(
                "an ifc_properties entry needs a set and a name".into(),
            ));
        };
        let remove = j.get("remove").and_then(Json::as_bool).unwrap_or(false);
        Ok(IfcEntry {
            value: j.get("value").cloned(),
            remove,
            ty: s("type"),
            source: s("source"),
            status: s("status"),
            note: s("note"),
            set,
            name,
        })
    }

    fn what(&self) -> String {
        format!("{}.{}", self.set, self.name)
    }

    /// `source: …; status: …`, or `None` when neither is given.
    fn description(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(s) = &self.source {
            parts.push(format!("source: {s}"));
        }
        if let Some(s) = &self.status {
            parts.push(format!("status: {s}"));
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

/// A property ready to write: the IFC entity text for its value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Written {
    /// `IFCLABEL('x')`, … for a single value; the word for an enumeration; the items of a list.
    pub value: Value,
    /// Its `Description`.
    pub description: Option<String>,
    /// Whether the file needs the derived unit W/(m²K).
    pub thermal: bool,
}

/// The value of a property to write.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Single(String),
    Enumerated(String),
    List(Vec<String>),
}

/// What an element's entries do to its property sets.
#[derive(Debug, Default)]
pub(crate) struct Resolved {
    /// Properties to set, replacing the object's of the same set and name.
    pub set: Vec<(String, String, Written)>,
    /// Properties of the object to leave out.
    pub remove: Vec<(String, String)>,
    /// A warning for the file's header.
    pub warnings: Vec<String>,
}

/// Check the entries of the element `element` (its description in messages), of IFC class
/// `class`, and turn them into what is written. Without `templates` a standard set cannot be
/// checked: its entries are typed by their JSON type and a warning says so.
pub(crate) fn resolve(
    entries: &[IfcEntry],
    templates: Option<&PsetTemplates>,
    class: &str,
    element: &str,
) -> Result<Resolved, Error> {
    let mut out = Resolved::default();
    let mut seen: Vec<(&str, &str)> = Vec::new();
    let mut unchecked = false;
    for e in entries {
        let at = format!("{element}: ifc_properties {}", e.what());
        if e.set == "OPO_Parameters" {
            return Err(Error(format!(
                "{at}: OPO_Parameters is written by OPO from the object's parameters and cannot be given"
            )));
        }
        if e.set.starts_with("Qto_") {
            return Err(Error(format!(
                "{at}: quantities are measured, never typed: a Qto_ set cannot be given"
            )));
        }
        if seen.contains(&(e.set.as_str(), e.name.as_str())) {
            return Err(Error(format!("{at} is given twice")));
        }
        seen.push((&e.set, &e.name));
        if e.remove {
            if e.value.is_some() {
                return Err(Error(format!("{at} has both a value and remove")));
            }
            out.remove.push((e.set.clone(), e.name.clone()));
            continue;
        }
        let value = match &e.value {
            None | Some(Json::Null) => {
                return Err(Error(format!(
                    "{at} has a null or missing value (use remove to leave the object's property out)"
                )));
            }
            Some(v) => v,
        };
        let template = if e.set.starts_with("Pset_") {
            match templates {
                Some(t) => Some(find(t, class, e, &at)?),
                None => {
                    unchecked = true;
                    None
                }
            }
        } else {
            None
        };
        let written = write_value(e, value, template, &at)?;
        out.set.push((e.set.clone(), e.name.clone(), written));
    }
    if unchecked {
        out.warnings.push(format!(
            "{element}: ifc_properties of standard sets were not checked against the IFC property templates (none given); typed by their JSON type"
        ));
    }
    Ok(out)
}

/// The template of a standard property, or the error naming what is wrong.
fn find<'t>(
    t: &'t PsetTemplates,
    class: &str,
    e: &IfcEntry,
    at: &str,
) -> Result<&'t Template, Error> {
    let sets = t.by_class.get(class);
    let Some(props) = sets.and_then(|s| s.get(&e.set)) else {
        let known: Vec<&str> = sets
            .map(|s| s.keys().map(String::as_str).collect())
            .unwrap_or_default();
        return Err(Error(format!(
            "{at}: {} is not a property set of {class} (it has: {})",
            e.set,
            known.join(", ")
        )));
    };
    props.get(&e.name).ok_or_else(|| {
        let near = nearest(&e.name, props.keys().map(String::as_str));
        Error(format!(
            "{at}: {} is not a property of {}{}",
            e.name,
            e.set,
            near.map(|n| format!(" (did you mean \"{n}\"?)"))
                .unwrap_or_default()
        ))
    })
}

/// The name closest to `name` (ignoring case), if it is close enough to be a typing slip.
fn nearest<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let lower = name.to_lowercase();
    names
        .map(|n| (distance(&lower, &n.to_lowercase()), n))
        .filter(|(d, _)| *d <= 2.max(name.len() / 4))
        .min_by_key(|(d, _)| *d)
        .map(|(_, n)| n)
}

/// Edit distance between two names.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// The kind of value an IFC measure type holds.
#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Text,
    Bool,
    Integer,
    Number,
    Angle,
}

fn kind_of(measure: &str) -> Option<Kind> {
    Some(match measure {
        "IfcLabel" | "IfcText" | "IfcIdentifier" | "IfcDescriptiveMeasure" => Kind::Text,
        "IfcBoolean" | "IfcLogical" => Kind::Bool,
        "IfcInteger" | "IfcCountMeasure" => Kind::Integer,
        "IfcPlaneAngleMeasure" => Kind::Angle,
        m if m.ends_with("Measure") || m == "IfcReal" => Kind::Number,
        _ => return None,
    })
}

fn a_word(k: Kind) -> &'static str {
    match k {
        Kind::Text => "text",
        Kind::Bool => "a boolean",
        Kind::Integer => "a whole number",
        Kind::Number | Kind::Angle => "a number",
    }
}

/// One typed value as IFC text, or the error.
fn item(measure: &str, k: Kind, v: &Json, at: &str) -> Result<String, Error> {
    let upper = measure.to_uppercase();
    let wrong = || {
        Error(format!(
            "{at}: {measure} is {}, but the value is {}",
            a_word(k),
            v
        ))
    };
    Ok(match (k, v) {
        (Kind::Text, Json::String(s)) => format!("{upper}({})", text(s)),
        (Kind::Bool, Json::Bool(b)) => format!("{upper}({})", if *b { ".T." } else { ".F." }),
        (Kind::Integer, Json::Number(n)) => match n.as_i64() {
            Some(i) => format!("{upper}({i})"),
            None => return Err(wrong()),
        },
        (Kind::Number, Json::Number(n)) => {
            format!("{upper}({})", real(n.as_f64().ok_or_else(wrong)?))
        }
        (Kind::Angle, Json::Number(n)) => format!(
            "{upper}({})",
            real(n.as_f64().ok_or_else(wrong)?.to_radians())
        ),
        _ => return Err(wrong()),
    })
}

fn write_value(
    e: &IfcEntry,
    value: &Json,
    template: Option<&Template>,
    at: &str,
) -> Result<Written, Error> {
    let description = e.description();
    // The measure: the template's, the entry's `type`, or the JSON type.
    let by_json = |v: &Json| match v {
        Json::String(_) => "IfcLabel",
        Json::Bool(_) => "IfcBoolean",
        _ => "IfcReal",
    };
    if let Some(t) = template {
        if let Some(ty) = &e.ty
            && *ty != t.measure
        {
            return Err(Error(format!("{at}: its type is {}, not {ty}", t.measure)));
        }
        let measure = t.measure.as_str();
        let Some(k) = kind_of(measure) else {
            return Err(Error(format!(
                "{at}: values of type {measure} are not supported yet"
            )));
        };
        let thermal = measure == "IfcThermalTransmittanceMeasure";
        let value = match t.template.as_str() {
            "P_ENUMERATEDVALUE" => {
                let words = t.words.as_deref().unwrap_or(&[]);
                match value.as_str() {
                    Some(w) if words.iter().any(|x| x == w) => Value::Enumerated(w.to_string()),
                    Some(w) => {
                        return Err(Error(format!(
                            "{at}: \"{w}\" is not one of {}",
                            words.join(", ")
                        )));
                    }
                    None => {
                        return Err(Error(format!(
                            "{at}: the value is one of {}",
                            words.join(", ")
                        )));
                    }
                }
            }
            "P_LISTVALUE" => {
                let Json::Array(a) = value else {
                    return Err(Error(format!("{at}: the value is a list")));
                };
                Value::List(
                    a.iter()
                        .map(|v| item(measure, k, v, at))
                        .collect::<Result<_, _>>()?,
                )
            }
            "P_SINGLEVALUE" | "" => Value::Single(item(measure, k, value, at)?),
            other => {
                return Err(Error(format!(
                    "{at}: properties of kind {other} are not supported yet"
                )));
            }
        };
        return Ok(Written {
            value,
            description,
            thermal,
        });
    }
    // A custom set (or an unchecked standard one): the entry's type, or the JSON type.
    let one = |v: &Json| -> Result<String, Error> {
        let measure = e.ty.as_deref().unwrap_or_else(|| by_json(v));
        let k = kind_of(measure)
            .ok_or_else(|| Error(format!("{at}: the type {measure} is not supported")))?;
        item(measure, k, v, at)
    };
    let thermal = e.ty.as_deref() == Some("IfcThermalTransmittanceMeasure");
    let value = match value {
        Json::Array(a) => Value::List(a.iter().map(one).collect::<Result<_, _>>()?),
        Json::Object(_) => {
            return Err(Error(format!(
                "{at}: the value is text, a number, a boolean or a list of these"
            )));
        }
        v => Value::Single(one(v)?),
    };
    Ok(Written {
        value,
        description,
        thermal,
    })
}
