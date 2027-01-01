// crates/blofish-server/src/cardigann/definition.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Parser for the Cardigann YAML indexer definition format.

//! The Cardigann YAML definition format (Prowlarr schema v11), as far as Blofish uses it.
//!
//! Parsing is deliberately lenient: unknown keys are ignored and scalars are accepted as
//! strings, numbers or booleans, because definitions are written by hand. Some keys are parsed
//! but not acted on yet (legacy links, date headers, `download.before`).
#![allow(dead_code)]

use serde::Deserialize;
use serde::de::{self, Deserializer};
use serde_yaml::Value;

#[derive(Debug, Clone, Deserialize)]
pub struct Definition {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub language: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub encoding: Option<String>,
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub legacylinks: Vec<String>,
    #[serde(rename = "requestDelay", default)]
    pub request_delay: Option<f64>,
    #[serde(default)]
    pub followredirect: bool,
    #[serde(default)]
    pub settings: Vec<Setting>,
    #[serde(default)]
    pub caps: Caps,
    #[serde(default)]
    pub login: Option<Value>,
    pub search: Search,
    #[serde(default)]
    pub download: Option<Download>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Setting {
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub defaults: Option<Vec<Value>>,
    /// value → label, in definition order
    #[serde(default, deserialize_with = "ordered_pairs")]
    pub options: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Caps {
    /// site category → Torznab category name (old style)
    #[serde(default, deserialize_with = "ordered_pairs")]
    pub categories: Vec<(String, String)>,
    #[serde(default)]
    pub categorymappings: Vec<CategoryMapping>,
    /// mode → supported params, e.g. "movie-search" → ["q", "imdbid"]
    #[serde(default, deserialize_with = "ordered_list_map")]
    pub modes: Vec<(String, Vec<String>)>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CategoryMapping {
    #[serde(deserialize_with = "scalar")]
    pub id: String,
    #[serde(default, deserialize_with = "opt_scalar")]
    pub cat: Option<String>,
    #[serde(default)]
    pub desc: Option<String>,
    #[serde(default)]
    pub default: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Search {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub paths: Vec<SearchPath>,
    #[serde(default, deserialize_with = "ordered_pairs")]
    pub inputs: Vec<(String, String)>,
    #[serde(default)]
    pub keywordsfilters: Vec<Filter>,
    #[serde(default, deserialize_with = "headers")]
    pub headers: Vec<(String, String)>,
    #[serde(rename = "allowEmptyInputs", default)]
    pub allow_empty_inputs: bool,
    #[serde(default)]
    pub error: Vec<ErrorBlock>,
    pub rows: Rows,
    #[serde(deserialize_with = "fields")]
    pub fields: Vec<(String, Field)>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchPath {
    pub path: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default, deserialize_with = "ordered_pairs")]
    pub inputs: Vec<(String, String)>,
    #[serde(default = "yes")]
    pub inheritinputs: bool,
    #[serde(default, deserialize_with = "scalar_list")]
    pub categories: Vec<String>,
    #[serde(default)]
    pub response: Option<Response>,
    #[serde(default)]
    pub followredirect: Option<bool>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Response {
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(rename = "noResultsMessage", default)]
    pub no_results_message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ErrorBlock {
    pub selector: String,
    #[serde(default)]
    pub message: Option<Selector>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Rows {
    pub selector: String,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub after: usize,
    #[serde(default)]
    pub attribute: Option<String>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(rename = "missingAttributeEqualsNoResults", default)]
    pub missing_attribute_equals_no_results: bool,
    #[serde(default)]
    pub count: Option<Selector>,
    #[serde(default)]
    pub dateheaders: Option<Selector>,
}

/// A selector block: either a selector (+ attribute) or a fixed `text` template, then filters.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Selector {
    #[serde(default)]
    pub selector: Option<String>,
    #[serde(default)]
    pub attribute: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub remove: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Field {
    #[serde(default)]
    pub selector: Option<String>,
    #[serde(default)]
    pub attribute: Option<String>,
    #[serde(default, deserialize_with = "opt_scalar")]
    pub text: Option<String>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub optional: bool,
    #[serde(default, deserialize_with = "opt_scalar")]
    pub default: Option<String>,
    #[serde(default)]
    pub remove: Option<String>,
    /// selector (or JSON value) → result, first match wins; "*" matches anything
    #[serde(default, deserialize_with = "ordered_pairs")]
    pub case: Vec<(String, String)>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Filter {
    pub name: String,
    #[serde(default)]
    pub args: Option<Value>,
}

impl Filter {
    /// Arguments as strings (a single scalar becomes one argument).
    pub fn args(&self) -> Vec<String> {
        match &self.args {
            None | Some(Value::Null) => vec![],
            Some(Value::Sequence(s)) => s.iter().map(value_to_string).collect(),
            Some(v) => vec![value_to_string(v)],
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Download {
    #[serde(default)]
    pub selectors: Vec<Selector>,
    #[serde(default)]
    pub infohash: Option<InfoHash>,
    #[serde(default)]
    pub before: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InfoHash {
    pub hash: Selector,
    pub title: Selector,
}

pub fn value_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
    }
}

// ---------------------------------------------------------------- lenient deserialisers

fn scalar<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(value_to_string(&Value::deserialize(d)?))
}

fn opt_scalar<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(match v {
        Value::Null => None,
        v => Some(value_to_string(&v)),
    })
}

fn scalar_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Sequence(s) => s.iter().map(value_to_string).collect(),
        Value::Null => vec![],
        v => vec![value_to_string(&v)],
    })
}

/// A YAML mapping of scalars, keeping definition order.
fn ordered_pairs<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, String)>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Mapping(m) => m.iter().map(|(k, v)| (value_to_string(k), value_to_string(v))).collect(),
        _ => vec![],
    })
}

fn ordered_list_map<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, Vec<String>)>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Mapping(m) => m
            .iter()
            .map(|(k, v)| {
                let list = match v {
                    Value::Sequence(s) => s.iter().map(value_to_string).collect(),
                    Value::Null => vec![],
                    other => vec![value_to_string(other)],
                };
                (value_to_string(k), list)
            })
            .collect(),
        _ => vec![],
    })
}

/// Headers map to a single value or a list of values; lists are joined with ", ".
fn headers<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, String)>, D::Error> {
    Ok(ordered_list_map(d)?.into_iter().map(|(k, v)| (k, v.join(", "))).collect())
}

fn fields<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, Field)>, D::Error> {
    let Value::Mapping(m) = Value::deserialize(d)? else {
        return Err(de::Error::custom("search.fields must be a mapping"));
    };
    m.into_iter()
        .map(|(k, v)| {
            let name = value_to_string(&k);
            let field = match v {
                // shorthand: `field: "selector"`
                Value::String(s) => Field { selector: Some(s), ..Default::default() },
                v => serde_yaml::from_value(v).map_err(|e| de::Error::custom(format!("field {name}: {e}")))?,
            };
            Ok((name, field))
        })
        .collect()
}

impl Definition {
    pub fn parse(yaml: &str) -> anyhow::Result<Definition> {
        let mut d: Definition = serde_yaml::from_str(yaml.trim_start_matches('\u{feff}'))?;
        if d.search.paths.is_empty()
            && let Some(p) = d.search.path.clone()
        {
            d.search.paths.push(SearchPath {
                path: p,
                method: None,
                inputs: vec![],
                inheritinputs: true,
                categories: vec![],
                response: None,
                followredirect: None,
            });
        }
        Ok(d)
    }

    /// Blofish can use this definition (public sites without a login step, for now).
    pub fn supported(&self) -> bool {
        self.kind == "public" && self.login.is_none()
    }

    pub fn mode(&self, name: &str) -> Option<&[String]> {
        self.caps.modes.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_slice())
    }
}
