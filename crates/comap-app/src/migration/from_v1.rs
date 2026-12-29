//! Migration of format version 1 to 2

use std::collections::{BTreeSet, HashMap};

use super::v1::{Code, Concept, DataMeta, Mapping, Vocabulary};
use super::{Change, MetaField, Migrate, Report, UNKNOWN_VERSION};
use crate::model::mapping::{
    self as v2, DEFAULT_CUSTOM_VERSION, Tag, VocabularyOrigin, VocabularyVersionOrigin,
    sort_versions,
};
use comap_shared::{CodeId, ConceptId, VocabularyId, VocabularyVersion};

/// The concept of the mapping v1 for codes without concept
const CUSTOM_CUI: &str = "C0000000";
const DEFAULT_ALLOWED_TAGS: &[&str] = &["narrow", "possible", "exclude", "ignore"];
const DEFAULT_IGNORE_TERM_TYPES: &[&str] = &[
    "AA", "AD", "AM", "AS", "AT", "CE", "EP", "ES", "ETAL", "ETCF", "ETCLIN", "ET", "EX", "GT",
    "IS", "IT", "LLTJKN1", "LLTJKN", "LLT", "LO", "MP", "MTH_ET", "MTH_IS", "MTH_LLT", "MTH_LO",
    "MTH_OAF", "MTH_OAP", "MTH_OAS", "MTH_OET", "MTH_OF", "MTH_OL", "MTH_OPN", "MTH_OP", "OAF",
    "OAM", "OAP", "OAS", "OA", "OET", "OF", "OLC", "OLG", "OLJKN1", "OLJKN", "OL", "OM", "ONP",
    "OOSN", "OPN", "OP", "PCE", "PEP", "PHENO_ET", "PQ", "PXQ", "SCALE", "TQ", "XQ",
];
const DEFAULT_IGNORE_SEMANTIC_TYPES: &[&str] =
    &["T079", "T080", "T081", "T169", "T170", "T185", "T089"];

/// Vocabulary IDs of the Java CodeMapper that are a version of another series
const SERIES_VERSIONS: &[(&str, &str, &str)] = &[
    ("ICD10", "ICD10", "1998"),
    ("ICD10_2019", "ICD10", "2019"),
    ("ICDO3", "ICDO3", "2"),
];

/// Vocabulary IDs of the Java CodeMapper that are not from the UMLS, with
/// the versions that v1 mappings name
const NON_UMLS_VOCABULARIES: &[(&str, &[&str])] = &[
    ("ICD10_2019", &["20250406"]),
    ("ICDO3", &["3.2-2024/a"]),
    ("MEDCODEID", &["20240101/b", "202506"]),
    ("RCD2", &["20160101-1"]),
    ("ICD10DA", &["20231214/a"]),
];

fn is_non_umls(voc_id: &str) -> bool {
    NON_UMLS_VOCABULARIES.iter().any(|(id, _)| *id == voc_id)
}

/// A standard non-UMLS vocabulary names one of the versions in
/// [`NON_UMLS_VOCABULARIES`], or [`UNKNOWN_VERSION`] if from a legacy mapping
fn check_non_umls_version(voc: &Vocabulary) -> anyhow::Result<()> {
    if !voc.custom
        && let Some((_, known)) = NON_UMLS_VOCABULARIES.iter().find(|(id, _)| *id == voc.id)
        && let Some(version) = voc.version.as_deref()
        && version != UNKNOWN_VERSION
        && !known.contains(&version)
    {
        anyhow::bail!("non-UMLS vocabulary {}: unknown version {version}", voc.id);
    }
    Ok(())
}

/// Vocabulary IDs with their normalized name
const VOCABULARY_SUBSTITUTIONS: &[(&str, &str)] = &[];

/// Vocabulary IDs with the description of their series
const VOCABULARY_DESCRIPTIONS: &[(&str, &str)] = &[(
    "ICD10/CM",
    "ICD10 and ICD10CM codes together, from UMLS 2015. Old versions of CodeMapper offered it.",
)];

/// Obsolete vocabulary IDs that the migration drops with their codes
const OBSOLETE_VOCABULARIES: &[&str] = &[];

/// The UMLS release of mappings without `umlsVersion`
const FALLBACK_UMLS_VERSION: &str = "2015AB";

fn strings(strs: &[&str]) -> Vec<String> {
    strs.iter().map(|s| s.to_string()).collect()
}

/// The single tag of a concept or code
fn get_tag(
    tag: Option<String>,
    tags: Option<Vec<String>>,
    first_only: impl FnOnce(Vec<String>) -> Change,
    report: &mut Report,
) -> Option<String> {
    if tag.is_some() {
        return tag;
    }
    let tags = tags?;
    if tags.len() > 1 {
        report.add(first_only(tags.clone()));
    }
    tags.into_iter().next()
}

fn format_tag(tag: Option<String>, tags: Option<&BTreeSet<String>>) -> Option<String> {
    let mut tags = tags.cloned().unwrap_or_default();
    tags.extend(tag);
    match tags.len() {
        0 => None,
        1 => tags.pop_first(),
        _ => Some(format!(
            "multiple:{}",
            tags.into_iter().collect::<Vec<_>>().join("+")
        )),
    }
}

impl MetaField {
    /// The default of the missing field, reported
    fn default_values(self, report: &mut Report) -> Vec<String> {
        report.add(Change::DefaultMeta { field: self });
        strings(match self {
            Self::AllowedTags => DEFAULT_ALLOWED_TAGS,
            Self::IgnoreTermTypes => DEFAULT_IGNORE_TERM_TYPES,
            Self::IgnoreSemanticTypes => DEFAULT_IGNORE_SEMANTIC_TYPES,
        })
    }
}

fn migrate_meta(meta: DataMeta, report: &mut Report) -> anyhow::Result<v2::DataMeta> {
    if meta.format_version != 1 {
        anyhow::bail!(
            "mapping data is in format version {}, expected 1",
            meta.format_version
        );
    }
    Ok(v2::DataMeta {
        allowed_tags: meta
            .allowed_tags
            .unwrap_or_else(|| MetaField::AllowedTags.default_values(report)),
        ignore_term_types: sorted(
            meta.ignore_term_types
                .unwrap_or_else(|| MetaField::IgnoreTermTypes.default_values(report)),
        ),
        ignore_semantic_types: meta
            .ignore_semantic_types
            .unwrap_or_else(|| MetaField::IgnoreSemanticTypes.default_values(report)),
        include_descendants: meta.include_descendants.unwrap_or(false),
    })
}

fn sorted(mut strings: Vec<String>) -> Vec<String> {
    strings.sort();
    strings
}

/// The vocabulary ID as a substitution, or else in upper case with other
/// characters than `A-Z0-9_.` as `_`. Only `[A-Z][A-Z0-9_.]*`.
fn normalize_vocabulary(id: &str) -> anyhow::Result<String> {
    if let Some((_, name)) = VOCABULARY_SUBSTITUTIONS.iter().find(|(old, _)| *old == id) {
        return Ok(name.to_string());
    }
    let upper = id
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .to_ascii_uppercase();
    let mut chars = upper.chars();
    let Some(head) = chars.next() else {
        anyhow::bail!("vocabulary {id:?}: empty, or no letters or digits");
    };
    if !head.is_ascii_uppercase() {
        anyhow::bail!("vocabulary {id:?}: no normalized name, add a substitution");
    }
    let mut name = String::from(head);
    for c in chars {
        if c.is_ascii_alphanumeric() || c == '.' {
            name.push(c);
        } else if !name.ends_with('_') {
            name.push('_');
        }
    }
    Ok(name.trim_end_matches('_').to_string())
}

/// A vocabulary of the v1 mapping as a version of a series
struct OldVocabulary {
    id: String,
    name: String,
    custom: bool,
    series: VocabularyId,
    version: VocabularyVersionOrigin,
}

/// The version of a vocabulary that is not in [`SERIES_VERSIONS`]
fn migrate_version(voc: &Vocabulary, report: &mut Report) -> String {
    if voc.custom {
        return DEFAULT_CUSTOM_VERSION.to_string();
    }
    if let Some(version) = voc.version.as_deref()
        && !version.is_empty()
    {
        version.to_string()
    } else {
        report.add(Change::NoVocabularyVersion {
            voc_id: voc.id.clone(),
        });
        UNKNOWN_VERSION.to_string()
    }
}

impl OldVocabulary {
    fn new(voc: Vocabulary, umls_release: &str, report: &mut Report) -> anyhow::Result<Self> {
        check_non_umls_version(&voc)?;
        let series_version = SERIES_VERSIONS
            .iter()
            .find(|(id, _, _)| !voc.custom && *id == voc.id);
        let (series, version) = if let Some((_, series, version)) = series_version {
            (series.to_string(), version.to_string())
        } else {
            (
                normalize_vocabulary(&voc.id)?,
                migrate_version(&voc, report),
            )
        };
        let origin = if voc.custom {
            VocabularyOrigin::Custom
        } else if is_non_umls(&voc.id) {
            VocabularyOrigin::NonUmls { revision: 0 }
        } else {
            VocabularyOrigin::Umls {
                release: umls_release.to_string(),
            }
        };
        Ok(OldVocabulary {
            id: voc.id,
            name: voc.name,
            custom: voc.custom,
            series: VocabularyId(series),
            version: VocabularyVersionOrigin {
                version: VocabularyVersion(version),
                origin,
            },
        })
    }

    fn version(&self) -> &VocabularyVersion {
        &self.version.version
    }
}

/// The vocabularies of the series, latest version first
fn migrate_vocabularies(
    old: &HashMap<String, OldVocabulary>,
    report: &mut Report,
) -> anyhow::Result<v2::Vocabularies> {
    let mut by_series: HashMap<&VocabularyId, Vec<&OldVocabulary>> = HashMap::new();
    for voc in old.values() {
        by_series.entry(&voc.series).or_default().push(voc);
    }
    let mut vocabularies = v2::Vocabularies::default();
    for (series, mut olds) in by_series {
        olds.sort_by(|a, b| b.version().cmp(a.version()).then(a.id.cmp(&b.id)));
        if olds.iter().any(|v| v.custom != olds[0].custom) {
            anyhow::bail!("custom and standard vocabularies in the series {series}");
        }
        let normalized = olds
            .iter()
            .filter(|v| v.custom || !SERIES_VERSIONS.iter().any(|(id, _, _)| *id == v.id))
            .count();
        if normalized > 1 {
            anyhow::bail!("several vocabularies with the normalized name {series}");
        }
        let mut ids: Vec<&str> = olds.iter().map(|v| v.id.as_str()).collect();
        ids.sort();
        match ids.as_slice() {
            [id] if *id == series.as_str()
                && !SERIES_VERSIONS.iter().any(|(old, _, _)| old == id) => {}
            [id] => report.add(Change::VocabularyRenamed {
                voc_id: id.to_string(),
                series: series.clone(),
                version: olds[0].version().clone(),
            }),
            _ => report.add(Change::VocabulariesMerged {
                voc_ids: strings(&ids),
                series: series.clone(),
            }),
        }
        let mut versions: Vec<VocabularyVersionOrigin> = vec![];
        for voc in &olds {
            if !versions.iter().any(|v| v.version == *voc.version()) {
                versions.push(voc.version.clone());
            }
        }
        let name = &olds[0].name;
        let description = if let Some((_, description)) = VOCABULARY_DESCRIPTIONS
            .iter()
            .find(|(id, _)| olds.iter().any(|v| v.id == *id))
        {
            Some(description.to_string())
        } else if !olds[0].custom || name.is_empty() || *name == olds[0].id {
            None
        } else {
            Some(name.clone())
        };
        let voc = v2::Vocabulary {
            description,
            custom: olds[0].custom,
            versions,
        };
        vocabularies.insert(series.clone(), voc);
    }
    Ok(vocabularies)
}

/// Codes of the dissolved custom concept and codes in no concept
fn report_unassigned(
    custom: Option<v2::Concept>,
    unassigned: &v2::CodeVersions,
    report: &mut Report,
) {
    let mut others = unassigned.clone();
    if let Some(custom) = custom {
        let mut num_codes = 0;
        for (voc_id, codes) in custom.codes.code_versions().iter() {
            let Some(others) = others.get_mut(voc_id) else {
                continue;
            };
            for (code_id, versions) in codes {
                if let Some(other) = others.get_mut(code_id) {
                    let len = other.len();
                    other.retain(|x| !versions.contains(x));
                    if other.len() != len {
                        num_codes += 1;
                    }
                }
            }
        }
        report.add(Change::CustomConceptDissolved { count: num_codes });
    }
    others.prune();
    if !others.is_empty() {
        report.add(Change::CodesWithoutConcept { codes: others });
    }
}

/// The custom versions of a code get the same concepts (C6). A code has
/// several custom versions only in series from several v1 vocabularies, i.e.
/// ICD10 from ICD10 and ICD10_2019.
fn unify_custom_versions(
    voc_id: &VocabularyId,
    code_id: &CodeId,
    code: &v2::Code,
    concepts: &mut v2::Concepts,
    order: &[VocabularyVersion],
    report: &mut Report,
) {
    let mut custom: Vec<VocabularyVersion> = code.custom_versions().cloned().collect();
    sort_versions(&mut custom, order);
    if custom.len() < 2 {
        return;
    }
    for (concept_id, concept) in concepts.iter_mut() {
        let linked = concept.codes.get_versions(voc_id, code_id);
        if linked.iter().any(|x| custom.contains(x)) && !custom.iter().all(|x| linked.contains(&x))
        {
            report.add(Change::CustomVersionsLinked {
                voc_id: voc_id.clone(),
                code_id: code_id.clone(),
                concept_id: concept_id.clone(),
            });
            let link = v2::ConceptLink {
                versions: custom.clone(),
                term: None,
                term_type: None,
                retired: false,
            };
            concept.codes.add(voc_id, code_id, link, order);
        }
    }
}

/// Removes the [`OBSOLETE_VOCABULARIES`], their codes and the links to them
fn drop_obsolete_vocabularies(mapping: &mut Mapping, report: &mut Report) {
    for voc_id in OBSOLETE_VOCABULARIES {
        let mut found = mapping.vocabularies.remove(*voc_id).is_some();
        let codes = mapping.codes.remove(*voc_id).map(|codes| codes.len());
        found |= codes.is_some();
        for concept in mapping.concepts.values_mut() {
            found |= concept.codes.remove(*voc_id).is_some();
        }
        if found {
            report.add(Change::VocabularyDropped {
                voc_id: voc_id.to_string(),
                codes: codes.unwrap_or(0),
            });
        }
    }
}

/// Concepts and codes reference only vocabularies of the mapping
fn check_referenced_vocabularies(mapping: &Mapping) -> anyhow::Result<()> {
    let referenced = mapping
        .concepts
        .values()
        .flat_map(|concept| concept.codes.keys())
        .chain(mapping.codes.keys());
    for id in referenced {
        if !mapping.vocabularies.contains_key(id) {
            anyhow::bail!("vocabulary {id}: referenced, but not in the vocabularies");
        }
    }
    Ok(())
}

/// The UMLS release of the mapping, or the fallback, reported if a vocabulary
/// is from the UMLS
fn umls_release(mapping: &Mapping, report: &mut Report) -> String {
    if let Some(release) = &mapping.meta.umls_version {
        return release.clone();
    }
    let uses_umls = mapping
        .vocabularies
        .values()
        .any(|voc| !voc.custom && !is_non_umls(&voc.id));
    if uses_umls {
        report.add(Change::FallbackUmlsVersion {
            version: FALLBACK_UMLS_VERSION.into(),
        });
    }
    FALLBACK_UMLS_VERSION.to_string()
}

/// The tags of codes by v1 vocabulary ID and code ID
type CodeTags = HashMap<String, HashMap<String, BTreeSet<String>>>;

/// A link of a concept to a code: concept ID, v1 vocabulary ID, code ID
type V1Link = (ConceptId, String, String);

/// The concepts without links, the tags of the concepts for their codes, and
/// the links
fn migrate_concepts(
    v1_concepts: HashMap<String, Concept>,
    report: &mut Report,
) -> (v2::Concepts, CodeTags, Vec<V1Link>) {
    let mut concepts = v2::Concepts::default();
    let mut concept_tags = CodeTags::new();
    let mut links = vec![];
    for mut concept in v1_concepts.into_values() {
        let tag = get_tag(
            concept.tag.take(),
            concept.tags.take(),
            |tags| Change::ConceptFirstTag {
                concept_id: concept.id.clone(),
                tags,
            },
            report,
        );
        if let Some(tag) = tag {
            report.add(Change::ConceptTagMoved {
                concept_id: concept.id.clone(),
                tag: tag.clone(),
            });
            for (voc_id, code_ids) in &concept.codes {
                for code_id in code_ids {
                    concept_tags
                        .entry(voc_id.clone())
                        .or_default()
                        .entry(code_id.clone())
                        .or_default()
                        .insert(tag.clone());
                }
            }
        }
        for (voc_id, code_ids) in concept.codes {
            for code_id in code_ids {
                links.push((ConceptId(concept.id.clone()), voc_id.clone(), code_id));
            }
        }
        let migrated = v2::Concept {
            name: concept.name,
            codes: v2::ConceptLinks::default(),
        };
        concepts.insert(ConceptId(concept.id), migrated);
    }
    (concepts, concept_tags, links)
}

/// The own tag of the code combined with the tags of its concepts
fn code_tag(
    voc_id: &str,
    code: &mut Code,
    concept_tags: &CodeTags,
    report: &mut Report,
) -> Option<String> {
    let own_tag = get_tag(
        code.tag.take(),
        code.tags.take(),
        |tags| Change::CodeFirstTag {
            voc_id: voc_id.to_string(),
            code_id: code.id.clone(),
            tags,
        },
        report,
    );
    let concepts_tags = concept_tags.get(voc_id).and_then(|t| t.get(&code.id));
    let tag = format_tag(own_tag, concepts_tags);
    if let Some(tag) = tag.as_ref().filter(|t| t.starts_with("multiple:"))
        && concepts_tags.is_some()
    {
        report.add(Change::TagsCombined {
            voc_id: voc_id.to_string(),
            code_id: code.id.clone(),
            tag: tag.clone(),
        });
    }
    tag
}

/// The codes by series, with a meaning for each version of a v1 vocabulary,
/// and one for all custom versions with the term of the latest
fn migrate_codes(
    v1_codes: HashMap<String, HashMap<String, Code>>,
    old: &HashMap<String, OldVocabulary>,
    vocabularies: &v2::Vocabularies,
    concept_tags: &CodeTags,
    report: &mut Report,
) -> v2::Codes {
    let mut codes = v2::Codes::default();
    let mut unified = BTreeSet::new();
    for (voc_id, voc_codes) in v1_codes {
        let voc = &old[&voc_id];
        let order = vocabularies[&voc.series].version_ids();
        let series_codes = codes.entry(voc.series.clone()).or_default();
        for mut code in voc_codes.into_values() {
            let tag = code_tag(&voc_id, &mut code, concept_tags, report);
            let state = v2::MeaningState {
                enabled: code.enabled,
                tag: tag.map(Tag),
            };
            let versions = vec![voc.version().clone()];
            let code_id = CodeId(code.id);
            let migrated = series_codes.entry(code_id.clone()).or_default();
            if code.custom || voc.custom {
                // the custom versions get the unified state, like in the remap
                if let Some(m) = &mut migrated.custom {
                    m.state.enabled |= state.enabled;
                    m.state.tag = Tag::combined(m.state.tag.iter().chain(&state.tag));
                    if m.term != code.term {
                        unified.insert((voc.series.clone(), code_id));
                    }
                }
                let added = v2::CustomMeaning {
                    state,
                    term: code.term,
                    versions,
                };
                migrated.add_custom(added, &order);
            } else {
                // every regular version is a meaning of its own, so that no
                // states are unified before the remap knows the meanings, see
                // `remap::settle_states`
                let meaning = v2::CodeMeaning {
                    state,
                    terms: vec![v2::CodeTerm::new(code.term, versions)],
                };
                migrated.add(meaning, &order);
            }
        }
    }
    for (voc_id, code_id) in unified {
        let custom = codes[&voc_id][&code_id]
            .custom
            .as_ref()
            .expect("unified custom versions");
        report.add(Change::CustomTermUnified {
            voc_id: voc_id.clone(),
            code_id: code_id.clone(),
            versions: custom.versions.clone(),
            term: custom.term.clone(),
        });
    }
    codes
}

/// Adds the links to codes of the mapping, and drops the others
fn link_codes(
    concepts: &mut v2::Concepts,
    codes: &v2::Codes,
    links: Vec<V1Link>,
    old: &HashMap<String, OldVocabulary>,
    vocabularies: &v2::Vocabularies,
    report: &mut Report,
) {
    let mut unknown = v2::CodeVersions::default();
    for (concept_id, voc_id, code_id) in links {
        let voc = &old[&voc_id];
        let code_id = CodeId(code_id);
        let versions = vec![voc.version().clone()];
        let has_code = codes
            .get(&voc.series)
            .and_then(|codes| codes.get(&code_id))
            .is_some_and(|code| code.versions().any(|x| x == voc.version()));
        let order = vocabularies[&voc.series].version_ids();
        if has_code {
            let link = v2::ConceptLink {
                versions,
                term: None,
                term_type: None,
                retired: false,
            };
            let concept = concepts.get_mut(&concept_id).unwrap();
            concept.codes.add(&voc.series, &code_id, link, &order);
        } else {
            unknown.add(&voc.series, &code_id, versions, &order);
        }
    }
    if !unknown.is_empty() {
        report.add(Change::UnknownLinksDropped { codes: unknown });
    }
}

impl Migrate for Mapping {
    type Next = v2::Mapping;

    fn migrate(mut self, report: &mut Report) -> anyhow::Result<v2::Mapping> {
        drop_obsolete_vocabularies(&mut self, report);
        check_referenced_vocabularies(&self)?;
        let umls_release = umls_release(&self, report);
        let meta = migrate_meta(self.meta, report)?;
        let old = self
            .vocabularies
            .into_iter()
            .map(|(id, voc)| Ok((id, OldVocabulary::new(voc, &umls_release, report)?)))
            .collect::<anyhow::Result<HashMap<_, _>>>()?;
        let vocabularies = migrate_vocabularies(&old, report)?;
        let (mut concepts, concept_tags, links) = migrate_concepts(self.concepts, report);
        let mut codes = migrate_codes(self.codes, &old, &vocabularies, &concept_tags, report);
        link_codes(&mut concepts, &codes, links, &old, &vocabularies, report);
        codes.retain(|_, codes| !codes.is_empty());
        let custom = concepts.remove(CUSTOM_CUI);
        let mut mapping = v2::Mapping {
            format_version: Default::default(),
            meta,
            vocabularies,
            codes,
            concepts,
            unassigned: v2::CodeVersions::default(),
        };
        for (voc_id, codes) in mapping.codes.iter_mut() {
            let order = mapping.vocabularies[voc_id].version_ids();
            for (code_id, code) in codes.iter_mut() {
                unify_custom_versions(voc_id, code_id, code, &mut mapping.concepts, &order, report);
            }
        }
        mapping.unassigned = mapping.orphans();
        report_unassigned(custom, &mapping.unassigned, report);
        Ok(mapping)
    }
}
