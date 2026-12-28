//! Models for the codemapper endpoints
use std::collections::{BTreeMap, HashMap};

use comap_app::model::{
    Code, CodeMeaning, CodeTerm, CodeVersions, Codes, Concept, ConceptLink, ConceptLinks, Concepts,
    DataMeta, Mapping, TermType, Vocabularies, VocabularyVersionOrigin,
};

use comap_codes::db::lookup;
use comap_shared::{CodeId, ConceptId, VocabularyId, VocabularyVersion};
use serde::Serialize;
use ts_rs::TS;

/// A code to add, with all versions of the codes database grouped by meaning
#[derive(Debug, Clone, Serialize, TS, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportedCode {
    pub code: Code,
    /// Latest first, each latest first
    pub server_meanings: Vec<Vec<VocabularyVersion>>,
}

/// The versions of the code by meaning of the codes database, in the order of
/// `versions`
fn server_meanings(versions: &[lookup::CodeVersionCuis]) -> Vec<Vec<VocabularyVersion>> {
    let mut meanings: Vec<(i32, Vec<VocabularyVersion>)> = vec![];
    for v in versions {
        match meanings.iter_mut().find(|(m, _)| *m == v.meaning) {
            Some((_, vs)) => vs.push(v.version.clone()),
            None => meanings.push((v.meaning, vec![v.version.clone()])),
        }
    }
    meanings.into_iter().map(|(_, vs)| vs).collect()
}

/// Concepts with the codes they link, to add to a mapping
#[derive(Debug, Clone, Default, Serialize, TS, utoipa::ToSchema)]
pub struct ConceptsCodes {
    pub concepts: Concepts,
    pub codes: BTreeMap<VocabularyId, BTreeMap<CodeId, ImportedCode>>,
}

impl ConceptsCodes {
    /// The concepts of `concept_codes` and their codes in the linked versions.
    /// Concepts whose semantic types are all in `ignore_semantic_types` drop
    /// out. `code_versions` are all versions of the codes, latest first.
    pub fn new(
        concept_codes: Vec<lookup::ConceptCode>,
        code_versions: &HashMap<VocabularyId, HashMap<String, Vec<lookup::CodeVersionCuis>>>,
        names: &HashMap<String, String>,
        vocabularies: Vocabularies,
        ignore_semantic_types: Option<&[String]>,
    ) -> anyhow::Result<Self> {
        let mut concepts = Concepts::default();
        let mut linked: BTreeMap<
            (VocabularyId, CodeId),
            BTreeMap<VocabularyVersion, lookup::VersionTerm>,
        > = BTreeMap::new();
        for cc in concept_codes {
            if let Some(ignored) = ignore_semantic_types
                && cc.semantic_types.iter().all(|t| ignored.contains(t))
            {
                continue;
            }
            let voc_id = VocabularyId(cc.series.0.clone());
            let Some(voc) = vocabularies.get(&voc_id) else {
                anyhow::bail!(
                    "concept {}: code of the unknown vocabulary {voc_id}",
                    cc.cui
                );
            };
            let order = voc.version_ids();
            if cc.versions.len() != cc.links.len() {
                anyhow::bail!(
                    "concept {}: code {voc_id} {}: versions without links",
                    cc.cui,
                    cc.code
                );
            }
            let code_id = CodeId(cc.code);
            let concept = concepts
                .entry(ConceptId(cc.cui.clone()))
                .or_insert_with(|| Concept {
                    name: names.get(&cc.cui).cloned(),
                    codes: ConceptLinks::default(),
                });
            for link in cc.links {
                let link = ConceptLink {
                    versions: vec![link.version],
                    term: link.term,
                    term_type: link.term_type.map(TermType::from),
                    retired: link.retired,
                };
                concept.codes.add(&voc_id, &code_id, link, &order);
            }
            let versions = linked.entry((voc_id, code_id)).or_default();
            for v in cc.versions {
                versions.insert(v.version.clone(), v);
            }
        }
        let mut codes = Codes::default();
        for ((voc_id, code_id), versions) in linked {
            let order = vocabularies[&voc_id].version_ids();
            let meanings = versions.into_values().map(|v| {
                let term = CodeTerm {
                    versions: vec![v.version],
                    term: v.term,
                    status: v.status.into(),
                    term_type: v.term_type.map(TermType::from),
                };
                (v.meaning, CodeMeaning::new(term))
            });
            let code = Code::grouped(meanings, &order);
            codes.entry(voc_id).or_default().insert(code_id, code);
        }
        let mapping = checked(vocabularies, codes, concepts, CodeVersions::default())?;
        Ok(ConceptsCodes {
            codes: imported_codes(mapping.codes, code_versions)?,
            concepts: mapping.concepts,
        })
    }
}

/// The codes, each in all versions of the codes database that have it, and the
/// concepts of the versions that are in a concept
#[derive(Debug, Clone, Default, Serialize, TS, utoipa::ToSchema)]
pub struct DatabaseCodes {
    pub codes: BTreeMap<CodeId, ImportedCode>,
    /// None for a code that is in no concept
    pub cuis: BTreeMap<CodeId, BTreeMap<VocabularyVersion, Vec<ConceptId>>>,
}

impl DatabaseCodes {
    /// `code_versions` are all versions of the codes, latest first
    pub fn new(
        voc_id: &VocabularyId,
        code_versions: HashMap<String, Vec<lookup::CodeVersionCuis>>,
        vocabularies: Vocabularies,
    ) -> anyhow::Result<Self> {
        if code_versions.is_empty() {
            return Ok(DatabaseCodes::default());
        }
        let Some(voc) = vocabularies.get(voc_id) else {
            anyhow::bail!("unknown vocabulary {voc_id}");
        };
        let order = voc.version_ids();
        let mut codes = Codes::default();
        let mut unassigned = CodeVersions::default();
        let mut cuis = BTreeMap::new();
        for (code_id, versions) in &code_versions {
            let code_id = CodeId(code_id.clone());
            let mut code_cuis = BTreeMap::new();
            for v in versions.iter().filter(|v| !v.cuis.is_empty()) {
                let concepts = v.cuis.iter().cloned().map(ConceptId).collect();
                code_cuis.insert(v.version.clone(), concepts);
            }
            if !code_cuis.is_empty() {
                cuis.insert(code_id.clone(), code_cuis);
            }
            let meanings = versions.iter().map(|v| {
                let term = CodeTerm {
                    versions: vec![v.version.clone()],
                    term: v.term.clone(),
                    status: v.status.into(),
                    term_type: v.term_type.map(TermType::from),
                };
                (v.meaning, CodeMeaning::new(term))
            });
            let code = Code::grouped(meanings, &order);
            let versions: Vec<VocabularyVersion> = code.versions().cloned().collect();
            unassigned.add(voc_id, &code_id, versions, &order);
            codes
                .entry(voc_id.clone())
                .or_default()
                .insert(code_id, code);
        }
        let mapping = checked(vocabularies, codes, Concepts::default(), unassigned)?;
        let by_voc = HashMap::from([(voc_id.clone(), code_versions)]);
        let mut codes = imported_codes(mapping.codes, &by_voc)?;
        Ok(DatabaseCodes {
            codes: codes.remove(voc_id).unwrap_or_default(),
            cuis,
        })
    }
}

/// The parts as a mapping that satisfies the invariants of the format
fn checked(
    vocabularies: Vocabularies,
    codes: Codes,
    concepts: Concepts,
    unassigned: CodeVersions,
) -> anyhow::Result<Mapping> {
    let mapping = Mapping {
        format_version: Default::default(),
        meta: DataMeta {
            allowed_tags: vec![],
            ignore_term_types: vec![],
            ignore_semantic_types: vec![],
            include_descendants: false,
        },
        vocabularies,
        codes,
        concepts,
        unassigned,
    };
    mapping.check()?;
    Ok(mapping)
}

/// The codes with their versions in the codes database by meaning, which
/// include all versions of the code
fn imported_codes(
    codes: Codes,
    code_versions: &HashMap<VocabularyId, HashMap<String, Vec<lookup::CodeVersionCuis>>>,
) -> anyhow::Result<BTreeMap<VocabularyId, BTreeMap<CodeId, ImportedCode>>> {
    let mut result = BTreeMap::new();
    for (voc_id, voc_codes) in codes.0 {
        let mut imported = BTreeMap::new();
        for (code_id, code) in voc_codes {
            let versions = code_versions
                .get(&voc_id)
                .and_then(|c| c.get(code_id.as_str()))
                .map_or(&[][..], Vec::as_slice);
            let server_meanings = server_meanings(versions);
            let server: Vec<&VocabularyVersion> = server_meanings.iter().flatten().collect();
            if let Some(x) = code.versions().find(|x| !server.contains(x)) {
                anyhow::bail!("code {voc_id} {code_id}: version {x} not in the codes database");
            }
            let code = ImportedCode {
                code,
                server_meanings,
            };
            imported.insert(code_id, code);
        }
        result.insert(voc_id, imported);
    }
    Ok(result)
}

/// A standard vocabulary on the server
#[derive(Debug, Clone, Serialize, TS, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerVocabulary {
    pub description: Option<String>,
    /// Latest first
    pub versions: Vec<VocabularyVersionOrigin>,
}

#[cfg(test)]
mod tests {
    use comap_app::model::{MeaningState, Vocabulary, VocabularyOrigin};
    use comap_shared::SeriesName;

    use super::*;

    const ICD10: &str = "ICD10";

    fn version(x: &str) -> VocabularyVersion {
        VocabularyVersion(x.into())
    }

    fn vocabularies() -> Vocabularies {
        let versions = ["2019", "1998"]
            .into_iter()
            .map(|x| VocabularyVersionOrigin {
                version: version(x),
                origin: VocabularyOrigin::Umls {
                    release: "2025AB".into(),
                },
            })
            .collect();
        let voc = Vocabulary {
            description: None,
            custom: false,
            versions,
        };
        Vocabularies(BTreeMap::from([(VocabularyId(ICD10.into()), voc)]))
    }

    /// The code in the concept in `versions`, each `(version, term, meaning)`
    fn concept_code(cui: &str, code: &str, versions: &[(&str, &str, i32)]) -> lookup::ConceptCode {
        lookup::ConceptCode {
            cui: cui.into(),
            series: SeriesName(ICD10.into()),
            code: code.into(),
            versions: versions
                .iter()
                .map(|(x, term, meaning)| lookup::VersionTerm {
                    version: version(x),
                    term: term.to_string(),
                    meaning: *meaning,
                    status: comap_codes::CodeStatus::Active,
                    term_type: None,
                })
                .collect(),
            links: versions
                .iter()
                .map(|(x, term, _)| lookup::LinkVersion {
                    version: version(x),
                    term: Some(term.to_string()),
                    term_type: Some(comap_codes::TermType::Preferred),
                    retired: false,
                })
                .collect(),
            semantic_types: vec!["T047".into()],
        }
    }

    /// The versions of the code in the codes database, `(version, meaning)`
    fn code_versions(
        codes: &[(&str, &[(&str, i32)])],
    ) -> HashMap<VocabularyId, HashMap<String, Vec<lookup::CodeVersionCuis>>> {
        let codes = codes
            .iter()
            .map(|(code, versions)| {
                let versions = versions
                    .iter()
                    .map(|(x, meaning)| lookup::CodeVersionCuis {
                        version: version(x),
                        term: String::new(),
                        meaning: *meaning,
                        status: comap_codes::CodeStatus::Active,
                        term_type: None,
                        cuis: vec![],
                    })
                    .collect();
                (code.to_string(), versions)
            })
            .collect();
        HashMap::from([(VocabularyId(ICD10.into()), codes)])
    }

    fn imported<'a>(result: &'a ConceptsCodes, code: &str) -> &'a ImportedCode {
        &result.codes[ICD10][code]
    }

    #[test]
    fn code_in_two_concepts() {
        let concept_codes = vec![
            concept_code("C1", "A00", &[("2019", "cholera", 0)]),
            concept_code("C2", "A00", &[("1998", "cholera", 0)]),
        ];
        let versions = code_versions(&[("A00", &[("2019", 0), ("1998", 0)])]);
        let names = HashMap::from([("C1".to_string(), "Cholera".to_string())]);
        let result =
            ConceptsCodes::new(concept_codes, &versions, &names, vocabularies(), None).unwrap();
        assert_eq!(result.concepts["C1"].name.as_deref(), Some("Cholera"));
        assert_eq!(result.concepts["C2"].name, None);
        assert_eq!(
            result.concepts["C1"].codes.get_versions(ICD10, "A00"),
            [&version("2019")]
        );
        assert_eq!(
            result.concepts["C2"].codes.get_versions(ICD10, "A00"),
            [&version("1998")]
        );
        let code = &imported(&result, "A00").code;
        assert_eq!(code.meanings.len(), 1);
        assert_eq!(code.meanings[0].state, MeaningState::default());
        assert_eq!(
            code.meanings[0].terms[0].versions,
            [version("2019"), version("1998")]
        );
        assert_eq!(code.custom, None);
    }

    #[test]
    fn server_meanings_with_unlinked_versions() {
        let concept_codes = vec![concept_code("C1", "A00", &[("2019", "cholera", 1)])];
        let versions = code_versions(&[("A00", &[("2019", 1), ("1998", 0)])]);
        let result = ConceptsCodes::new(
            concept_codes,
            &versions,
            &HashMap::new(),
            vocabularies(),
            None,
        )
        .unwrap();
        let imported = imported(&result, "A00");
        assert_eq!(
            imported.code.versions().collect::<Vec<_>>(),
            [&version("2019")]
        );
        assert_eq!(
            imported.server_meanings,
            [vec![version("2019")], vec![version("1998")]]
        );
    }

    #[test]
    fn ignored_semantic_types() {
        let concept_codes = vec![concept_code("C1", "A00", &[("2019", "cholera", 0)])];
        let versions = code_versions(&[("A00", &[("2019", 0)])]);
        let ignored = ["T047".to_string()];
        let result = ConceptsCodes::new(
            concept_codes,
            &versions,
            &HashMap::new(),
            vocabularies(),
            Some(&ignored),
        )
        .unwrap();
        assert!(result.concepts.is_empty());
        assert!(result.codes.is_empty());
    }

    #[test]
    fn version_not_in_the_codes_database() {
        let concept_codes = vec![concept_code("C1", "A00", &[("2019", "cholera", 0)])];
        let versions = code_versions(&[("A00", &[("1998", 0)])]);
        let err = ConceptsCodes::new(
            concept_codes,
            &versions,
            &HashMap::new(),
            vocabularies(),
            None,
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("not in the codes database"),
            "{err}"
        );
    }

    #[test]
    fn database_codes() {
        let mut versions = code_versions(&[
            ("A00", &[("2019", 1), ("1998", 0)]),
            ("B00", &[("1998", 0)]),
        ]);
        let voc_id = VocabularyId(ICD10.into());
        versions.get_mut(&voc_id).unwrap().get_mut("A00").unwrap()[1].cuis = vec!["C1".into()];
        let versions = versions.remove(&voc_id).unwrap();
        let result = DatabaseCodes::new(&voc_id, versions, vocabularies()).unwrap();
        let a00 = &result.codes["A00"];
        assert_eq!(a00.code.meanings.len(), 2);
        assert_eq!(
            a00.server_meanings,
            [vec![version("2019")], vec![version("1998")]]
        );
        assert_eq!(
            result.codes["B00"].code.versions().collect::<Vec<_>>(),
            [&version("1998")]
        );
        let cuis = BTreeMap::from([(version("1998"), vec![ConceptId("C1".into())])]);
        assert_eq!(result.cuis, BTreeMap::from([(CodeId("A00".into()), cuis)]));
    }

    #[test]
    fn invalid_links() {
        let mut code = concept_code("C1", "A00", &[("2019", "cholera", 0)]);
        code.links[0].term_type = None;
        let versions = code_versions(&[("A00", &[("2019", 0)])]);
        let err = ConceptsCodes::new(vec![code], &versions, &HashMap::new(), vocabularies(), None)
            .unwrap_err();
        assert!(err.to_string().contains("(L5)"), "{err}");
    }
}
