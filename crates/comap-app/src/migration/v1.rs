//! Format version 1, as stored by the frontend before the server owned the
//! format

use std::collections::HashMap;

use serde::{Deserialize, Deserializer, de::Error as _};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mapping {
    pub meta: DataMeta,
    pub start: Option<Start>,
    #[serde(default)]
    pub vocabularies: HashMap<String, Vocabulary>,
    #[serde(default)]
    pub concepts: HashMap<String, Concept>,
    #[serde(default)]
    pub codes: HashMap<String, HashMap<String, Code>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataMeta {
    pub format_version: u32,
    pub umls_version: Option<String>,
    pub allowed_tags: Option<Vec<String>>,
    pub ignore_term_types: Option<Vec<String>>,
    pub ignore_semantic_types: Option<Vec<String>>,
    pub include_descendants: Option<bool>,
}

/// Untyped in older data, where the kind is inferred from the fields
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Start {
    #[serde(rename = "type")]
    pub kind: Option<StartKind>,
    pub text: Option<String>,
    pub spans: Option<Vec<Span>>,
    pub concepts: Option<Vec<Concept>>,
    pub selected: Option<Vec<String>>,
    pub csv_content: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StartKind {
    Indexing,
    CsvImport,
    Empty,
}

impl<'de> Deserialize<'de> for StartKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Number(u64),
            Name(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Number(0) => Ok(StartKind::Indexing),
            Raw::Number(1) => Ok(StartKind::CsvImport),
            Raw::Number(2) => Ok(StartKind::Empty),
            Raw::Name(name) if name == "indexing" => Ok(StartKind::Indexing),
            Raw::Name(name) if name == "csvImport" => Ok(StartKind::CsvImport),
            Raw::Name(name) if name == "empty" => Ok(StartKind::Empty),
            Raw::Number(n) => Err(D::Error::custom(format!("unknown start type {n}"))),
            Raw::Name(name) => Err(D::Error::custom(format!("unknown start type {name}"))),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub start: i32,
    pub end: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vocabulary {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    #[serde(default)]
    pub custom: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Concept {
    pub id: String,
    pub name: Option<String>,
    pub definition: Option<String>,
    #[serde(default)]
    pub codes: HashMap<String, Vec<String>>,
    pub tag: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Code {
    pub id: String,
    #[serde(default)]
    pub term: String,
    #[serde(default)]
    pub custom: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub tag: Option<String>,
    pub tags: Option<Vec<String>>,
}

fn default_true() -> bool {
    true
}
