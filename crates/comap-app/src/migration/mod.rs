//! Migration of stored mapping data to the latest format

mod from_legacy;
mod from_v1;
pub mod legacy;
pub mod v1;

use serde::{Serialize, de::DeserializeOwned};
use ts_rs::TS;

use crate::model::{CodeVersions, Mapping, Revision, RevisionInfo, format_code_ids};
use comap_shared::{CodeId, ConceptId, VocabularyId, VocabularyVersion};

/// The version of a standard vocabulary that a migrated mapping does not name
pub const UNKNOWN_VERSION: &str = "unknown";

/// Stored mapping data by its [`Version`]
#[derive(Debug)]
pub enum Versioned {
    Legacy(legacy::State),
    V1(v1::Mapping),
    V2(Mapping),
}

/// A revision with its mapping in the stored format
pub struct StoredRevision {
    pub info: RevisionInfo,
    pub data: Versioned,
}

impl StoredRevision {
    pub fn into_latest(self) -> anyhow::Result<Revision> {
        let mut migration = Report::default();
        let mapping = self.data.into_latest(&mut migration)?;
        Ok(Revision {
            info: self.info,
            mapping,
            migration,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    Legacy,
    V1,
    V2,
}

impl Version {
    pub const LATEST: Self = Self::V2;

    /// The `formatVersion` of stored data
    pub const fn id(&self) -> Option<&'static str> {
        match self {
            Self::Legacy => None,
            Self::V1 => Some("1"),
            Self::V2 => Some("2"),
        }
    }

    /// From the `mapping ->> 'formatVersion'` and, in v1 data, the
    /// `mapping #>> '{meta,formatVersion}'` of a stored revision. Legacy data is
    /// only in the state of mappings of the old CodeMapper.
    pub fn detect(format_version: Option<&str>, version_v1: Option<&str>) -> anyhow::Result<Self> {
        match (format_version, version_v1) {
            (Some(version), None) if Some(version) == Self::V2.id() => Ok(Self::V2),
            (Some(version), _) => anyhow::bail!("unknown mapping data format version {version}"),
            (None, Some(version)) if Some(version) == Self::V1.id() => Ok(Self::V1),
            (None, Some(version)) => {
                anyhow::bail!("unknown mapping data format version {version}")
            }
            (None, None) => anyhow::bail!("mapping data without version"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum MetaField {
    AllowedTags,
    IgnoreTermTypes,
    IgnoreSemanticTypes,
}

impl std::fmt::Display for MetaField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::AllowedTags => "allowed tags",
            Self::IgnoreTermTypes => "ignored term types",
            Self::IgnoreSemanticTypes => "ignored semantic types",
        })
    }
}

/// A change of a migration to the meaning of the data. `String` IDs are
/// those of the format migrated from.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Change {
    /// A legacy code without coding system or id
    CodeDropped {
        concept_id: String,
    },
    /// A legacy indexed concept without CUI
    ConceptDropped,
    ConceptFirstTag {
        concept_id: String,
        tags: Vec<String>,
    },
    CodeFirstTag {
        voc_id: String,
        code_id: String,
        tags: Vec<String>,
    },
    DefaultMeta {
        field: MetaField,
    },
    NoVocabularyVersion {
        voc_id: String,
    },
    VocabularyRenamed {
        voc_id: String,
        series: VocabularyId,
        version: VocabularyVersion,
    },
    VocabulariesMerged {
        voc_ids: Vec<String>,
        series: VocabularyId,
    },
    CustomConceptDissolved {
        count: usize,
    },
    /// Codes in no concept, now codes without concept
    CodesWithoutConcept {
        codes: CodeVersions,
    },
    CustomTermUnified {
        voc_id: VocabularyId,
        code_id: CodeId,
        versions: Vec<VocabularyVersion>,
        term: String,
    },
    CustomVersionsLinked {
        voc_id: VocabularyId,
        code_id: CodeId,
        concept_id: ConceptId,
    },
    FallbackUmlsVersion {
        version: String,
    },
    ConceptTagMoved {
        concept_id: String,
        tag: String,
    },
    TagsCombined {
        voc_id: String,
        code_id: String,
        tag: String,
    },
    UnknownLinksDropped {
        codes: CodeVersions,
    },
    VocabularyDropped {
        voc_id: String,
        codes: usize,
    },
}

fn join_versions(versions: &[VocabularyVersion]) -> String {
    let versions: Vec<&str> = versions.iter().map(|v| v.as_str()).collect();
    versions.join(", ")
}

impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CodeDropped { concept_id } => write!(
                f,
                "concept {concept_id}: dropped a code without coding system or id"
            ),
            Self::ConceptDropped => write!(f, "dropped an indexed concept without CUI"),
            Self::ConceptFirstTag { concept_id, tags } => write!(
                f,
                "concept {concept_id}: took only the first of the tags {tags:?}"
            ),
            Self::CodeFirstTag {
                voc_id,
                code_id,
                tags,
            } => write!(
                f,
                "code {voc_id} {code_id}: took only the first of the tags {tags:?}"
            ),
            Self::DefaultMeta { field } => write!(f, "no {field}, using the defaults"),
            Self::NoVocabularyVersion { voc_id } => {
                write!(
                    f,
                    "vocabulary {voc_id}: no version, using {UNKNOWN_VERSION}"
                )
            }
            Self::VocabularyRenamed {
                voc_id,
                series,
                version,
            } => write!(f, "vocabulary {voc_id} is now {series} {version}"),
            Self::VocabulariesMerged { voc_ids, series } => {
                write!(f, "vocabularies {} are now {series}", voc_ids.join(", "))
            }
            Self::CustomConceptDissolved { count } => write!(
                f,
                "{count} codes of the custom concept are now codes without concept"
            ),
            Self::CodesWithoutConcept { codes } => write!(
                f,
                "codes in no concept are now codes without concept: {}",
                format_code_ids(codes)
            ),
            Self::CustomTermUnified {
                voc_id,
                code_id,
                versions,
                term,
            } => write!(
                f,
                "code {voc_id} {code_id}: the custom versions {} have the term {term:?} of the latest",
                join_versions(versions)
            ),
            Self::CustomVersionsLinked {
                voc_id,
                code_id,
                concept_id,
            } => write!(
                f,
                "code {voc_id} {code_id}: linked all its custom versions to concept {concept_id}"
            ),
            Self::FallbackUmlsVersion { version } => {
                write!(
                    f,
                    "no UMLS version, using {version} for the UMLS vocabularies"
                )
            }
            Self::ConceptTagMoved { concept_id, tag } => {
                write!(f, "concept {concept_id}: moved the tag {tag} to its codes")
            }
            Self::TagsCombined {
                voc_id,
                code_id,
                tag,
            } => write!(f, "code {voc_id} {code_id}: combined the tags to {tag}"),
            Self::UnknownLinksDropped { codes } => write!(
                f,
                "dropped the links to unknown codes: {}",
                format_code_ids(codes)
            ),
            Self::VocabularyDropped { voc_id, codes } => {
                write!(f, "dropped the vocabulary {voc_id} with {codes} codes")
            }
        }
    }
}

/// Changes a migration made to the meaning of the data
#[derive(Debug, Default, Clone, PartialEq, Serialize, TS)]
pub struct Report(Vec<Change>);

impl Report {
    pub fn add(&mut self, change: Change) {
        self.0.push(change);
    }

    pub fn messages(&self) -> Vec<String> {
        self.0.iter().map(|c| c.to_string()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn log(&self, shortkey: &str) {
        for change in &self.0 {
            tracing::info!("{shortkey}: migration: {change}");
        }
    }
}

/// A step from a stored format to the next one
pub trait Migrate {
    type Next;
    fn migrate(self, report: &mut Report) -> anyhow::Result<Self::Next>;
}

/// Migration to the latest format through all steps
pub trait IntoLatest {
    fn into_latest(self, report: &mut Report) -> anyhow::Result<Mapping>;
}

impl IntoLatest for Mapping {
    fn into_latest(self, _report: &mut Report) -> anyhow::Result<Mapping> {
        Ok(self)
    }
}

impl<T: Migrate<Next: IntoLatest>> IntoLatest for T {
    fn into_latest(self, report: &mut Report) -> anyhow::Result<Mapping> {
        self.migrate(report)?.into_latest(report)
    }
}

impl IntoLatest for Versioned {
    fn into_latest(self, report: &mut Report) -> anyhow::Result<Mapping> {
        match self {
            Versioned::Legacy(state) => state.into_latest(report),
            Versioned::V1(mapping) => mapping.into_latest(report),
            Versioned::V2(mapping) => Ok(mapping),
        }
    }
}

/// Parses again with the slower `serde_path_to_error` only to locate an error
fn deserialize<T: DeserializeOwned>(json: &str) -> anyhow::Result<T> {
    let err = match serde_json::from_str(json) {
        Ok(value) => return Ok(value),
        Err(err) => err,
    };
    match serde_path_to_error::deserialize::<_, T>(&mut serde_json::Deserializer::from_str(json)) {
        Err(e) => Err(anyhow::anyhow!("{}: {}", e.path(), e.inner())),
        Ok(_) => Err(err.into()),
    }
}

impl Versioned {
    pub fn parse(version: Version, json: &str) -> anyhow::Result<Self> {
        Ok(match version {
            Version::Legacy => Versioned::Legacy(deserialize(json)?),
            Version::V1 => Versioned::V1(deserialize(json)?),
            Version::V2 => Versioned::V2(deserialize(json)?),
        })
    }
}

/// Parse stored mapping data of `version` and migrate it to the latest
pub fn migrate(version: Version, json: &str) -> anyhow::Result<(Mapping, Report)> {
    let mut report = Report::default();
    let mapping = Versioned::parse(version, json)?.into_latest(&mut report)?;
    Ok((mapping, report))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use std::collections::BTreeMap as Map;

    use crate::model::{
        Code, CodeMeaning, CodeTerm, CodeVersions, Concept, ConceptLink, ConceptLinks,
        CustomMeaning, DataMeta, MeaningState, Tag, Vocabulary, VocabularyOrigin,
        VocabularyVersionOrigin,
    };

    fn migrate_json(
        version: Version,
        json: serde_json::Value,
    ) -> anyhow::Result<(Mapping, Report)> {
        migrate(version, &json.to_string())
    }

    fn vv(versions: &[&str]) -> Vec<VocabularyVersion> {
        versions
            .iter()
            .map(|v| VocabularyVersion(v.to_string()))
            .collect()
    }

    fn code_meaning(
        versions: &[&str],
        term: &str,
        enabled: bool,
        tag: Option<&str>,
    ) -> CodeMeaning {
        CodeMeaning {
            state: MeaningState {
                enabled,
                tag: tag.map(|t| Tag(t.into())),
            },
            terms: vec![CodeTerm::new(term.into(), vv(versions))],
        }
    }

    fn code(id: &str, version: &str, enabled: bool, tag: Option<&str>) -> Code {
        Code {
            meanings: vec![code_meaning(
                &[version],
                &format!("term {id}"),
                enabled,
                tag,
            )],
            custom: None,
        }
    }

    fn code_links(voc_id: &str, codes: &[(&str, &[&str])]) -> CodeVersions {
        CodeVersions(Map::from([(
            VocabularyId(voc_id.into()),
            codes
                .iter()
                .map(|(id, versions)| (CodeId(id.to_string()), vv(versions)))
                .collect(),
        )]))
    }

    /// Each code in one group, without term type
    fn concept_links(voc_id: &str, codes: &[(&str, &[&str])]) -> ConceptLinks {
        ConceptLinks(Map::from([(
            VocabularyId(voc_id.into()),
            codes
                .iter()
                .map(|(id, versions)| {
                    let link = ConceptLink {
                        versions: vv(versions),
                        term: None,
                        term_type: None,
                        retired: false,
                    };
                    (CodeId(id.to_string()), vec![link])
                })
                .collect(),
        )]))
    }

    fn umls(version: &str, release: &str) -> VocabularyVersionOrigin {
        VocabularyVersionOrigin {
            version: VocabularyVersion(version.into()),
            origin: VocabularyOrigin::Umls {
                release: release.into(),
            },
        }
    }

    fn sorted(report: &Report) -> Vec<String> {
        let mut messages = report.messages();
        messages.sort();
        messages
    }

    #[test]
    fn v1_with_meta() {
        let json = json!({
            "meta": {
                "formatVersion": 1,
                "umlsVersion": "2024AA",
                "allowedTags": ["narrow"],
                "ignoreTermTypes": ["B", "A"],
                "ignoreSemanticTypes": ["T079"],
            },
            "start": {"type": 0, "text": "text", "spans": [{"id": "s", "label": "l", "start": 0, "end": 4}], "concepts": [], "selected": ["C1"]},
            "vocabularies": {"ICD10CM": {"id": "ICD10CM", "name": "ICD-10-CM", "version": "2024", "custom": false}},
            "concepts": {
                "C1": {"id": "C1", "name": "one", "definition": "def", "codes": {"ICD10CM": ["A00", "A01"]}, "tag": "narrow"},
                "C2": {"id": "C2", "name": "two", "definition": null, "codes": {"ICD10CM": ["A01"]}, "tags": ["possible", "exclude"]},
            },
            "codes": {"ICD10CM": {
                "A00": {"id": "A00", "term": "term A00", "custom": false, "enabled": true, "tag": null},
                "A01": {"id": "A01", "term": "term A01", "custom": false, "enabled": false, "tags": []},
            }},
        });
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert_eq!(
            sorted(&report),
            [
                "code ICD10CM A01: combined the tags to multiple:narrow+possible",
                "concept C1: moved the tag narrow to its codes",
                "concept C2: moved the tag possible to its codes",
                "concept C2: took only the first of the tags [\"possible\", \"exclude\"]",
            ]
        );
        assert_eq!(
            mapping.meta,
            DataMeta {
                allowed_tags: vec!["narrow".into()],
                ignore_term_types: vec!["A".into(), "B".into()],
                ignore_semantic_types: vec!["T079".into()],
                include_descendants: false,
            }
        );
        assert_eq!(
            mapping.vocabularies["ICD10CM"],
            Vocabulary {
                description: None,
                custom: false,
                versions: vec![umls("2024", "2024AA")],
            }
        );
        assert_eq!(
            mapping.concepts["C1"],
            Concept {
                name: Some("one".into()),
                codes: concept_links("ICD10CM", &[("A00", &["2024"]), ("A01", &["2024"])]),
            }
        );
        let codes = &mapping.codes["ICD10CM"];
        assert_eq!(codes["A00"], code("A00", "2024", true, Some("narrow")));
        assert_eq!(
            codes["A01"],
            code("A01", "2024", false, Some("multiple:narrow+possible"))
        );
        mapping.check().unwrap();
    }

    #[test]
    fn v1_without_umls_version() {
        let json = json!({
            "meta": {"formatVersion": 1, "allowedTags": [], "ignoreTermTypes": [], "ignoreSemanticTypes": []},
            "vocabularies": {
                "ICD10CM": {"id": "ICD10CM", "name": "ICD-10-CM", "version": "2024"},
                "MEDCODEID": {"id": "MEDCODEID", "name": "MedCodeId", "version": "202506"},
            },
        });
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert_eq!(
            report.messages(),
            ["no UMLS version, using 2015AB for the UMLS vocabularies"]
        );
        assert_eq!(
            mapping.vocabularies["ICD10CM"].versions,
            [umls("2024", "2015AB")]
        );
        assert_eq!(
            mapping.vocabularies["MEDCODEID"].versions[0].origin,
            VocabularyOrigin::NonUmls { revision: 0 }
        );
    }

    #[test]
    fn series_versions() {
        let json = json!({
            "meta": v1_meta(),
            "vocabularies": {
                "ICD10": {"id": "ICD10", "name": "ICD-10", "version": null},
                "ICD10CM": {"id": "ICD10CM", "name": "ICD-10-CM", "version": "2024"},
            },
            "concepts": {"C1": {"id": "C1", "name": null, "definition": null, "codes": {"ICD10": ["A00"]}}},
            "codes": {"ICD10": {"A00": {"id": "A00", "term": "t", "custom": false, "enabled": true}}},
        });
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert_eq!(report.messages(), ["vocabulary ICD10 is now ICD10 1998"]);
        assert_eq!(
            mapping.vocabularies["ICD10"].versions,
            [umls("1998", "2020AA")]
        );
        assert_eq!(
            mapping.vocabularies["ICD10CM"].versions,
            [umls("2024", "2020AA")]
        );
        assert_eq!(
            mapping.codes["ICD10"]["A00"].meanings,
            [code_meaning(&["1998"], "t", true, None)]
        );
        assert_eq!(
            mapping.concepts["C1"].codes.code_versions(),
            code_links("ICD10", &[("A00", &["1998"])])
        );
        mapping.check().unwrap();
    }

    #[test]
    fn merged_series() {
        let codes = |a01: serde_json::Value, x: &str| {
            json!({
                "A00": {"id": "A00", "term": "t", "custom": false, "enabled": true},
                "A01": a01,
                "A02": {"id": "A02", "term": "t", "custom": false, "enabled": true},
                "X": {"id": "X", "term": x, "custom": true, "enabled": true},
            })
        };
        let json = json!({
            "meta": v1_meta(),
            "vocabularies": {
                "ICD10": {"id": "ICD10", "name": "ICD-10", "version": null},
                "ICD10_2019": {"id": "ICD10_2019", "name": "ICD-10 2019", "version": "20250406"},
            },
            "concepts": {"C1": {"id": "C1", "name": null, "definition": null, "codes": {
                "ICD10": ["A00", "A01"],
                "ICD10_2019": ["A00", "A01", "A02"],
            }}},
            "codes": {
                "ICD10": codes(json!({"id": "A01", "term": "t", "custom": false, "enabled": false, "tag": "narrow"}), "x old"),
                "ICD10_2019": codes(json!({"id": "A01", "term": "t", "custom": false, "enabled": true, "tag": "possible"}), "x new"),
            },
        });
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert_eq!(
            sorted(&report),
            [
                "code ICD10 X: the custom versions 2019, 1998 have the term \"x new\" of the latest",
                "codes in no concept are now codes without concept: ICD10 A02 (1998), X (2019, 1998)",
                "vocabularies ICD10, ICD10_2019 are now ICD10",
            ]
        );
        let voc = &mapping.vocabularies["ICD10"];
        assert_eq!(voc.version_ids(), vv(&["2019", "1998"]));
        assert_eq!(
            voc.versions[0].origin,
            VocabularyOrigin::NonUmls { revision: 0 }
        );
        let codes = &mapping.codes["ICD10"];
        assert_eq!(
            codes["A00"].meanings,
            [
                code_meaning(&["2019"], "t", true, None),
                code_meaning(&["1998"], "t", true, None),
            ]
        );
        assert_eq!(
            codes["A01"].meanings,
            [
                code_meaning(&["2019"], "t", true, Some("possible")),
                code_meaning(&["1998"], "t", false, Some("narrow")),
            ]
        );
        assert_eq!(
            codes["X"],
            Code {
                meanings: vec![],
                custom: Some(CustomMeaning::new("x new".into(), vv(&["2019", "1998"]))),
            }
        );
        assert_eq!(
            mapping.concepts["C1"].codes.code_versions(),
            code_links(
                "ICD10",
                &[
                    ("A00", &["2019", "1998"]),
                    ("A01", &["2019", "1998"]),
                    ("A02", &["2019"]),
                ]
            )
        );
        assert_eq!(
            mapping.unassigned,
            code_links("ICD10", &[("A02", &["1998"]), ("X", &["2019", "1998"])])
        );
        mapping.check().unwrap();
    }

    #[test]
    fn without_version_and_custom() {
        let json = json!({
            "meta": v1_meta(),
            "vocabularies": {
                "SNOMEDCT_US": {"id": "SNOMEDCT_US", "name": "SNOMED CT", "version": null},
                "LOCAL": {"id": "LOCAL", "name": "Local", "version": "v7", "custom": true},
            },
            "codes": {"LOCAL": {"L1": {"id": "L1", "term": "t", "custom": false, "enabled": true}}},
        });
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert_eq!(
            sorted(&report),
            [
                "codes in no concept are now codes without concept: LOCAL L1 (1)",
                "vocabulary SNOMEDCT_US: no version, using unknown",
            ]
        );
        assert_eq!(
            mapping.vocabularies["SNOMEDCT_US"].version_ids(),
            vv(&["unknown"])
        );
        assert_eq!(mapping.vocabularies["SNOMEDCT_US"].description, None);
        let local = &mapping.vocabularies["LOCAL"];
        assert_eq!(local.description.as_deref(), Some("Local"));
        assert_eq!(
            local.versions,
            [VocabularyVersionOrigin {
                version: VocabularyVersion("1".into()),
                origin: VocabularyOrigin::Custom,
            }]
        );
        assert!(mapping.codes["LOCAL"]["L1"].custom.is_some());
        assert_eq!(mapping.unassigned, code_links("LOCAL", &[("L1", &["1"])]));
        mapping.check().unwrap();
    }

    #[test]
    fn custom_vocabularies_normalized() {
        let code = json!({"id": "L1", "term": "t", "custom": true, "enabled": true});
        let json = json!({
            "meta": v1_meta(),
            "vocabularies": {
                "ICD10/CM": {"id": "ICD10/CM", "name": "", "custom": true},
                "OPCS - 4.10 version ": {"id": "OPCS - 4.10 version ", "name": "", "custom": true},
            },
            "concepts": {"C1": {"id": "C1", "name": "one", "codes": {
                "OPCS - 4.10 version ": ["L1"], "ICD10/CM": ["L1"],
            }}},
            "codes": {
                "OPCS - 4.10 version ": {"L1": code},
                "ICD10/CM": {"L1": code},
            },
        });
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert_eq!(
            sorted(&report),
            [
                "vocabulary ICD10/CM is now ICD10_CM 1",
                "vocabulary OPCS - 4.10 version  is now OPCS_4.10_VERSION 1",
            ]
        );
        let voc_ids: Vec<&str> = mapping.vocabularies.keys().map(|v| v.as_str()).collect();
        assert_eq!(voc_ids, ["ICD10_CM", "OPCS_4.10_VERSION"]);
        assert_eq!(
            mapping.vocabularies["ICD10_CM"].description.as_deref(),
            Some("ICD10 and ICD10CM codes together, from UMLS 2015. Old versions of CodeMapper offered it.")
        );
        assert_eq!(
            mapping.concepts["C1"].codes,
            ConceptLinks(Map::from([
                concept_links("ICD10_CM", &[("L1", &["1"])])
                    .0
                    .pop_first()
                    .unwrap(),
                concept_links("OPCS_4.10_VERSION", &[("L1", &["1"])])
                    .0
                    .pop_first()
                    .unwrap(),
            ]))
        );
        mapping.check().unwrap();
    }

    #[test]
    fn legacy_vocabulary_kept() {
        let json = json!({
            "codingSystems": ["ICD10CM", "ICD10/CM"],
            "cuiAssignment": {"C1": "include"},
            "indexing": {"caseDefinition": "", "spans": [], "concepts": []},
            "mapping": {"concepts": [{"cui": "C1", "preferredName": "one", "sourceConcepts": [
                {"cui": "C1", "codingSystem": "ICD10CM", "id": "E78.6", "preferredTerm": "t", "selected": true},
                {"cui": "C1", "codingSystem": "ICD10/CM", "id": "E78.6", "preferredTerm": "t", "selected": true},
            ]}]},
            "meta": {"umlsVersion": "2016AA"},
        });
        let (mapping, report) = migrate_json(Version::Legacy, json).unwrap();
        assert!(sorted(&report).contains(&"vocabulary ICD10/CM is now ICD10_CM unknown".into()));
        let voc_ids: Vec<&str> = mapping.vocabularies.keys().map(|v| v.as_str()).collect();
        assert_eq!(voc_ids, ["ICD10CM", "ICD10_CM"]);
        assert!(mapping.vocabularies["ICD10_CM"].description.is_some());
        mapping.check().unwrap();
    }

    #[test]
    fn non_umls_unknown_version() {
        let json = json!({
            "meta": v1_meta(),
            "vocabularies": {"ICDO3": {"id": "ICDO3", "name": "ICD-O", "version": "3.1"}},
        });
        assert!(migrate_json(Version::V1, json).is_err());
    }

    #[test]
    fn standard_vocabulary_normalized() {
        let json = json!({
            "meta": v1_meta(),
            "vocabularies": {"icd10-cm": {"id": "icd10-cm", "name": "", "version": "2024"}},
        });
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert_eq!(
            report.messages(),
            ["vocabulary icd10-cm is now ICD10_CM 2024"]
        );
        assert_eq!(
            mapping.vocabularies["ICD10_CM"].version_ids(),
            vv(&["2024"])
        );
    }

    #[test]
    fn standard_vocabularies_same_normalized_name() {
        let json = json!({
            "meta": v1_meta(),
            "vocabularies": {
                "ICD10CM": {"id": "ICD10CM", "name": "", "version": "2024"},
                "icd10cm": {"id": "icd10cm", "name": "", "version": "2023"},
            },
        });
        assert!(migrate_json(Version::V1, json).is_err());
    }

    #[test]
    fn vocabularies_same_normalized_name() {
        let json = json!({
            "meta": v1_meta(),
            "vocabularies": {
                "free_text": {"id": "free_text", "name": "", "custom": true},
                "Free-Text": {"id": "Free-Text", "name": "", "custom": true},
            },
        });
        assert!(migrate_json(Version::V1, json).is_err());
    }

    #[test]
    fn vocabulary_without_normalized_name() {
        let json = json!({
            "meta": v1_meta(),
            "vocabularies": {"1st": {"id": "1st", "name": "", "custom": true}},
        });
        assert!(migrate_json(Version::V1, json).is_err());
    }

    #[test]
    fn v1_other_format_version() {
        let json = json!({"meta": {"formatVersion": 7}, "concepts": {}, "codes": {}});
        assert!(migrate_json(Version::V1, json).is_err());
    }

    #[test]
    fn legacy() {
        let json = json!({
            "codingSystems": ["ICD10CM"],
            "cuiAssignment": {"C1": "include", "C2": "exclude"},
            "indexing": {
                "caseDefinition": "text",
                "spans": [{"id": "s", "label": "l", "start": 0, "end": 4, "text": "text"}],
                "concepts": [{"cui": "C1", "preferredName": "one"}],
            },
            "mapping": {"concepts": [{
                "cui": "C1",
                "preferredName": "one",
                "definition": "def",
                "tags": ["narrow"],
                "sourceConcepts": [
                    {"cui": "C1", "codingSystem": "ICD10CM", "id": "A00", "preferredTerm": "term A00", "selected": true},
                    {"cui": "C1", "codingSystem": "ICD10CM", "id": "A01", "preferredTerm": "term A01", "selected": false},
                ],
            }]},
            "meta": {"umlsVersion": "2016AA"},
        });
        let (mapping, report) = migrate_json(Version::Legacy, json).unwrap();
        assert_eq!(
            report.messages(),
            [
                "no allowed tags, using the defaults",
                "no ignored term types, using the defaults",
                "no ignored semantic types, using the defaults",
                "concept C1: moved the tag narrow to its codes",
            ]
        );
        assert_eq!(
            mapping.vocabularies["ICD10CM"].versions,
            [umls("unknown", "2016AA")]
        );
        assert_eq!(
            mapping.concepts["C1"].codes.code_versions(),
            code_links("ICD10CM", &[("A00", &["unknown"]), ("A01", &["unknown"])])
        );
        let codes = &mapping.codes["ICD10CM"];
        assert_eq!(codes["A00"], code("A00", "unknown", true, Some("narrow")));
        assert_eq!(codes["A01"], code("A01", "unknown", false, Some("narrow")));
        mapping.check().unwrap();
    }

    #[test]
    fn latest_round_trip() {
        let (mapping, _) =
            migrate_json(Version::V1, v1(json!({"C1": concept_json("C1", &["A00"])}))).unwrap();
        let stored = serde_json::to_value(&mapping).unwrap();
        assert_eq!(stored["formatVersion"], "2");
        assert_eq!(stored.get("start"), None);
        let (loaded, report) = migrate_json(Version::V2, stored).unwrap();
        assert_eq!(loaded, mapping);
        assert!(report.is_empty());
    }

    #[test]
    fn v2_other_version() {
        let (mapping, _) = migrate_json(Version::V1, json!({"meta": v1_meta()})).unwrap();
        let mut stored = serde_json::to_value(&mapping).unwrap();
        stored["formatVersion"] = json!("1");
        let err = migrate_json(Version::V2, stored).unwrap_err().to_string();
        assert!(err.contains("formatVersion"), "{err}");
    }

    #[test]
    fn detect_v1_path() {
        assert_eq!(Version::detect(None, Some("1")).unwrap(), Version::V1);
    }

    #[test]
    fn detect_v2_path() {
        assert_eq!(Version::detect(Some("2"), None).unwrap(), Version::V2);
    }

    #[test]
    fn detect_unknown_version() {
        assert!(Version::detect(Some("1"), None).is_err());
        assert!(Version::detect(Some("3"), None).is_err());
        assert!(Version::detect(None, Some("7")).is_err());
        assert!(Version::detect(None, None).is_err());
    }

    #[test]
    fn error_path() {
        let (mapping, _) = migrate_json(Version::V1, json!({"meta": v1_meta()})).unwrap();
        let mut stored = serde_json::to_value(&mapping).unwrap();
        stored["meta"]["includeDescendants"] = json!("yes");
        let err = migrate_json(Version::V2, stored).unwrap_err().to_string();
        assert!(err.contains("includeDescendants"), "{err}");
    }

    fn v1_meta() -> serde_json::Value {
        json!({
            "formatVersion": 1,
            "umlsVersion": "2020AA",
            "allowedTags": [],
            "ignoreTermTypes": [],
            "ignoreSemanticTypes": [],
        })
    }

    fn v1(concepts: serde_json::Value) -> serde_json::Value {
        json!({
            "meta": v1_meta(),
            "vocabularies": {"ICD10CM": {"id": "ICD10CM", "name": "ICD-10-CM", "version": "2024"}},
            "concepts": concepts,
            "codes": {"ICD10CM": {
                "A00": {"id": "A00", "term": "t", "custom": false, "enabled": true},
                "A01": {"id": "A01", "term": "t", "custom": true, "enabled": true},
                "A02": {"id": "A02", "term": "t", "custom": false, "enabled": true},
            }},
        })
    }

    fn concept_json(id: &str, codes: &[&str]) -> serde_json::Value {
        json!({"id": id, "name": null, "definition": null, "codes": {"ICD10CM": codes}})
    }

    #[test]
    fn all_codes_in_concepts() {
        let json = v1(json!({"C1": concept_json("C1", &["A00", "A01", "A02"])}));
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert!(report.is_empty(), "{report:?}");
        assert!(mapping.unassigned.is_empty());
        mapping.check().unwrap();
    }

    #[test]
    fn missing_vocabulary() {
        let mut json = v1(json!({"C1": concept_json("C1", &["A00", "A01", "A02"])}));
        json["vocabularies"] = json!({});
        assert!(migrate_json(Version::V1, json).is_err());
    }

    #[test]
    fn custom_concept_dissolved() {
        let json = v1(json!({
            "C1": concept_json("C1", &["A00", "A02"]),
            "C0000000": concept_json("C0000000", &["A00", "A01"]),
        }));
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert_eq!(
            report.messages(),
            ["1 codes of the custom concept are now codes without concept"]
        );
        assert!(!mapping.concepts.contains_key("C0000000"));
        assert_eq!(
            mapping.unassigned,
            code_links("ICD10CM", &[("A01", &["2024"])])
        );
        mapping.check().unwrap();
    }

    #[test]
    fn orphans_moved() {
        let json = v1(json!({"C1": concept_json("C1", &["A00"])}));
        let (mapping, report) = migrate_json(Version::V1, json).unwrap();
        assert_eq!(
            report.messages(),
            ["codes in no concept are now codes without concept: ICD10CM A01 (2024), A02 (2024)"]
        );
        assert_eq!(
            mapping.unassigned,
            code_links("ICD10CM", &[("A01", &["2024"]), ("A02", &["2024"])])
        );
        mapping.check().unwrap();
    }

    #[test]
    fn legacy_reaches_unassigned() {
        let (mapping, _) = migrate_json(Version::Legacy, json!({
            "codingSystems": ["ICD10CM"],
            "cuiAssignment": {},
            "mapping": {"concepts": [{
                "cui": "C0000000",
                "preferredName": "custom",
                "sourceConcepts": [
                    {"cui": "C0000000", "codingSystem": "ICD10CM", "id": "X1", "preferredTerm": "x", "selected": true},
                ],
            }]},
            "meta": {"umlsVersion": "2016AA"},
        }))
        .unwrap();
        assert!(mapping.concepts.is_empty());
        assert_eq!(
            mapping.unassigned,
            code_links("ICD10CM", &[("X1", &["unknown"])])
        );
        mapping.check().unwrap();
    }

    #[test]
    fn check() {
        let (mut mapping, _) = migrate_json(
            Version::V1,
            v1(json!({"C1": concept_json("C1", &["A00", "A01"])})),
        )
        .unwrap();
        mapping.check().unwrap();
        let unassigned = mapping.unassigned.get_mut("ICD10CM").unwrap();
        unassigned.remove("A02");
        unassigned.insert(CodeId("A01".into()), vv(&["2024"]));
        let err = mapping.check().unwrap_err().to_string();
        assert!(
            err.contains("code ICD10CM A02: neither in a concept nor without concept in 2024"),
            "{err}"
        );
        assert!(
            err.contains("code ICD10CM A01: both in a concept and without concept in 2024"),
            "{err}"
        );
    }
}
