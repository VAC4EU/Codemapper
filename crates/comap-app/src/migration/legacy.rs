//! State of a mapping in the old CodeMapper

use std::collections::HashMap;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub indexing: Option<Indexing>,
    pub mapping: Option<Mapping>,
    #[serde(default)]
    pub coding_systems: Vec<String>,
    #[serde(default)]
    pub cui_assignment: HashMap<String, String>,
    #[serde(default)]
    pub target_databases: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub show_vocabularies: HashMap<String, bool>,
    pub meta: Option<Meta>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    #[serde(default)]
    pub allowed_tags: Vec<String>,
    pub format_version: Option<usize>,
    #[serde(default)]
    pub ignore_semantic_types: Vec<String>,
    #[serde(default)]
    pub ignore_term_types: Vec<String>,
    #[serde(default)]
    pub include_descendants: bool,
    pub umls_version: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Indexing {
    pub case_definition: Option<String>,
    #[serde(default)]
    pub spans: Vec<Span>,
    #[serde(default)]
    pub concepts: Vec<Concept>,
    #[serde(default)]
    pub concepts_by_cui: HashMap<String, Concept>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mapping {
    #[serde(default)]
    pub concepts: Vec<Concept>,
    #[serde(default)]
    pub history: Vec<HistoryEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start: i32,
    pub end: i32,
    pub text: Option<String>,
    pub id: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortConcept {
    pub cui: Option<String>,
    pub preferred_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Semantic {
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub groups: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceConcept {
    pub cui: Option<String>,
    pub coding_system: Option<String>,
    pub id: Option<String>,
    pub preferred_term: Option<String>,
    #[serde(default)]
    pub selected: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Concept {
    pub cui: Option<String>,
    pub preferred_name: Option<String>,
    pub definition: Option<String>,
    #[serde(default)]
    pub semantic_types: Vec<String>,
    #[serde(default)]
    pub source_concepts: Vec<SourceConcept>,
    #[serde(default)]
    pub codes: HashMap<String, Vec<SourceConcept>>,
    #[serde(default)]
    pub source_concepts_count: i32,
    pub semantic: Option<Semantic>,
    pub origin: Option<Origin>,
    #[serde(default)]
    pub comments: Vec<serde_json::Value>,
    pub tag: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum Origin {
    #[serde(rename = "broader", alias = "hypernym")]
    Broader {
        root: Option<ShortConcept>,
        data: Option<ShortConcept>,
    },
    #[serde(rename = "narrower", alias = "hyponym")]
    Narrower {
        root: Option<ShortConcept>,
        data: Option<ShortConcept>,
    },
    #[serde(rename = "add")]
    Add {
        root: Option<ShortConcept>,
        data: Option<String>,
    },
    #[serde(rename = "search")]
    Search {
        root: Option<ShortConcept>,
        data: Option<String>,
    },
    #[serde(rename = "suggested")]
    Suggested {
        root: Option<ShortConcept>,
        data: Option<ShortConcept>,
    },
    #[serde(rename = "spans")]
    Spans {
        root: Option<ShortConcept>,
        data: Option<Span>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub operation: String,
    pub date: Option<String>,
    pub user: Option<String>,
    pub argument: Option<serde_json::Value>,
    pub result: Option<serde_json::Value>,
}
