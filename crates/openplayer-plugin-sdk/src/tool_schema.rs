//! A closed JSON Schema subset. No references, network resolution, regexes or code.
use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;
use serde_json::Value;

// Nesting, collection sizes and the whole encoded value are limited independently.
const MAX_ITEMS: usize = 512;
const MAX_TEXT: usize = 65_536;
pub(crate) const MAX_DATA_BYTES: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Schema {
    Object {
        properties: BTreeMap<String, Schema>,
        #[serde(default)]
        required: Vec<String>,
        additional_properties: bool,
    },
    Array {
        items: Box<Schema>,
        #[serde(default = "default_items")]
        max_items: usize,
    },
    String {
        #[serde(rename = "enum", default)]
        choices: Vec<String>,
        #[serde(default = "default_length")]
        max_length: usize,
    },
    Integer {},
    Number {},
    Boolean {},
}

fn default_items() -> usize {
    MAX_ITEMS
}

fn default_length() -> usize {
    MAX_TEXT
}

impl Schema {
    pub(crate) fn parse(json: &Value) -> Result<Self, String> {
        let schema = Self::deserialize(json).map_err(|e| format!("invalid tool schema: {e}"))?;
        if !matches!(schema, Self::Object { .. }) || !schema.valid(0) {
            return Err("expected a bounded, closed object schema".into());
        }
        Ok(schema)
    }

    fn valid(&self, depth: usize) -> bool {
        if depth > 8 {
            return false;
        }
        match self {
            Self::Object {
                properties,
                required,
                additional_properties,
            } => {
                !additional_properties
                    && properties.len() <= 64
                    && required.iter().collect::<HashSet<_>>().len() == required.len()
                    && required.iter().all(|name| properties.contains_key(name))
                    && properties.iter().all(|(name, schema)| {
                        !name.is_empty()
                            && name.len() <= 96
                            && name.as_bytes()[0].is_ascii_alphabetic()
                            && name
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                            && schema.valid(depth + 1)
                    })
            }
            Self::Array { items, max_items } => *max_items <= MAX_ITEMS && items.valid(depth + 1),
            Self::String {
                choices,
                max_length,
            } => {
                *max_length <= MAX_TEXT
                    && choices.len() <= 64
                    && choices.iter().collect::<HashSet<_>>().len() == choices.len()
                    && choices.iter().all(|v| valid_string(v, *max_length))
            }
            Self::Integer {} | Self::Number {} | Self::Boolean {} => true,
        }
    }

    pub(crate) fn validate(&self, data: &Value) -> Result<(), String> {
        if !self.accepts(data) {
            return Err("tool data does not match its schema".into());
        }
        if serde_json::to_vec(data).map_err(|e| e.to_string())?.len() > MAX_DATA_BYTES {
            return Err("tool data exceeds 256 KiB".into());
        }
        Ok(())
    }

    fn accepts(&self, data: &Value) -> bool {
        match self {
            Self::Object {
                properties,
                required,
                ..
            } => data.as_object().is_some_and(|obj| {
                required.iter().all(|name| obj.contains_key(name))
                    && obj.iter().all(|(name, value)| {
                        properties
                            .get(name)
                            .is_some_and(|child| child.accepts(value))
                    })
            }),
            Self::Array { items, max_items } => data.as_array().is_some_and(|array| {
                array.len() <= *max_items && array.iter().all(|item| items.accepts(item))
            }),
            Self::String {
                choices,
                max_length,
            } => data.as_str().is_some_and(|value| {
                valid_string(value, *max_length)
                    && (choices.is_empty() || choices.iter().any(|s| s == value))
            }),
            Self::Integer {} => data.is_u64() || data.is_i64(),
            Self::Number {} => data.is_number(),
            Self::Boolean {} => data.is_boolean(),
        }
    }
}

fn valid_string(value: &str, max_length: usize) -> bool {
    value.chars().count() <= max_length
        && !value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
}
