//! Migration of the state of the old CodeMapper to format version 1

use std::collections::HashMap;

use super::{Change, Migrate, Report, UNKNOWN_VERSION};
use super::{legacy::State, v1};

const UNKNOWN: &str = "unknown (imported mapping)";

impl Migrate for State {
    type Next = v1::Mapping;

    fn migrate(self, report: &mut Report) -> anyhow::Result<v1::Mapping> {
        let vocabularies = self
            .coding_systems
            .iter()
            .map(|id| {
                let voc = v1::Vocabulary {
                    id: id.clone(),
                    name: UNKNOWN.into(),
                    version: Some(UNKNOWN_VERSION.into()),
                    custom: false,
                };
                (id.clone(), voc)
            })
            .collect();

        let mut concepts = HashMap::new();
        let mut codes: HashMap<String, HashMap<String, v1::Code>> = HashMap::new();
        for concept in self.mapping.map(|m| m.concepts).unwrap_or_default() {
            let id = concept
                .cui
                .ok_or_else(|| anyhow::anyhow!("concept without CUI"))?;
            let mut concept_codes: HashMap<String, Vec<String>> = HashMap::new();
            for source in concept.source_concepts {
                let (Some(voc_id), Some(code_id)) = (source.coding_system, source.id) else {
                    report.add(Change::CodeDropped {
                        concept_id: id.clone(),
                    });
                    continue;
                };
                concept_codes
                    .entry(voc_id.clone())
                    .or_default()
                    .push(code_id.clone());
                let code = v1::Code {
                    id: code_id.clone(),
                    term: source.preferred_term.unwrap_or_default(),
                    custom: false,
                    enabled: source.selected,
                    tag: None,
                    tags: None,
                };
                codes.entry(voc_id).or_default().insert(code_id, code);
            }
            let concept = v1::Concept {
                id: id.clone(),
                name: concept.preferred_name,
                definition: concept.definition,
                codes: concept_codes,
                tag: concept.tag,
                tags: concept.tags,
            };
            concepts.insert(id, concept);
        }

        let start = self.indexing.map(|indexing| {
            let spans = indexing
                .spans
                .into_iter()
                .map(|s| v1::Span {
                    id: s.id.unwrap_or_default(),
                    label: s.label.unwrap_or_default(),
                    start: s.start,
                    end: s.end,
                })
                .collect();
            let concepts = indexing
                .concepts
                .into_iter()
                .filter_map(|c| {
                    if c.cui.is_none() {
                        report.add(Change::ConceptDropped);
                    }
                    Some(v1::Concept {
                        id: c.cui?,
                        name: c.preferred_name,
                        definition: None,
                        codes: HashMap::new(),
                        tag: None,
                        tags: None,
                    })
                })
                .collect();
            let mut selected: Vec<String> = self
                .cui_assignment
                .iter()
                .filter(|(_, assignment)| *assignment == "include")
                .map(|(cui, _)| cui.clone())
                .collect();
            selected.sort();
            v1::Start {
                kind: Some(v1::StartKind::Indexing),
                text: indexing.case_definition,
                spans: Some(spans),
                concepts: Some(concepts),
                selected: Some(selected),
                csv_content: None,
            }
        });

        Ok(v1::Mapping {
            meta: v1::DataMeta {
                format_version: 1,
                umls_version: self.meta.and_then(|meta| meta.umls_version),
                allowed_tags: None,
                ignore_term_types: None,
                ignore_semantic_types: None,
                include_descendants: None,
            },
            start,
            vocabularies,
            concepts,
            codes,
        })
    }
}
