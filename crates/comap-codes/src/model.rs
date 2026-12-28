use std::{fmt::Display, str::FromStr};

use comap_shared::{SeriesName, VocabularyVersion};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct CodeId(pub i32);

impl From<i32> for CodeId {
    fn from(value: i32) -> Self {
        Self(value)
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Hash, strum::EnumString, sqlx::Type)]
#[sqlx(type_name = "relation_type")]
pub enum RelationType {
    PC,
}

#[derive(Debug, Clone, Copy, sqlx::Type)]
#[sqlx(transparent)]
pub struct ConceptId(pub i32);

impl From<i32> for ConceptId {
    fn from(value: i32) -> Self {
        Self(value)
    }
}

pub enum Primary {
    Concept { concept_id: ConceptId, cui: String },
    Tied,
}

impl Primary {
    pub fn concept_id(&self) -> Option<ConceptId> {
        match self {
            Primary::Concept { concept_id, .. } => Some(*concept_id),
            Primary::Tied => None,
        }
    }
}

#[derive(Debug, Clone, Copy, sqlx::Type)]
#[sqlx(transparent)]
pub struct TermId(pub i32);

impl From<i32> for TermId {
    fn from(value: i32) -> Self {
        Self(value)
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, sqlx::Type, strum::EnumString)]
#[sqlx(type_name = "term_type", rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum TermType {
    Abbreviation,
    Attribute,
    EntryTerm,
    Expanded,
    Hierarchical,
    Obsolete,
    Other,
    Preferred,
    Synonym,
}

#[derive(
    Debug,
    Copy,
    Clone,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    sqlx::Type,
    strum::VariantArray,
    strum::EnumString,
    strum::Display,
)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
#[sqlx(type_name = "semantic_relation", rename_all = "camelCase")]
#[strum(serialize_all = "camelCase")]
pub enum SemanticRelation {
    Exact,
    Broader,
    Narrower,
    Related,
    Disjoint,
}

/// As `codes_status`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeStatus {
    Active,
    Suppressible,
    Obsolete,
}

#[derive(
    Debug,
    Clone,
    Ord,
    PartialOrd,
    Eq,
    PartialEq,
    Hash,
    sqlx::Type,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct Vocabulary {
    pub series: SeriesName,
    pub version: VocabularyVersion,
}

impl Vocabulary {
    pub fn new(series: impl ToString, version: impl ToString) -> Self {
        Self {
            series: SeriesName(series.to_string()),
            version: VocabularyVersion(version.to_string()),
        }
    }
}

impl Display for Vocabulary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}@{}", &self.series, &self.version)
    }
}

impl TryFrom<String> for Vocabulary {
    type Error = anyhow::Error;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl FromStr for Vocabulary {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (series, version) = s
            .split_once('@')
            .ok_or(anyhow::anyhow!("vocabulary must contain version after @"))?;
        Ok(Self::new(series, version))
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct VocabularyId(pub i32);

/// One version of a requested series
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesVocabulary {
    pub vocabulary_id: VocabularyId,
    pub series: SeriesName,
    pub description: Option<String>,
    pub version: VocabularyVersion,
    pub origin: VocabularyOrigin,
}

/// Origin of a vocabulary, stored as JSON in the `vocabularies.origin` column.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "origin", rename_all = "kebab-case")]
pub enum VocabularyOrigin {
    /// Imported from a UMLS release of the given version (e.g. `2025AB`).
    Umls { version: String },
    /// Aligned by its script, or with fixed tables
    NonUmls {
        /// the revision in `vocabularies/non-umls.csv`, 0 for vocabularies not
        /// imported from it
        revision: u32,
        /// the vocabularies the alignment assigns to with their fingerprints, as
        /// `NAME@VERSION:FINGERPRINT` separated by commas
        targets: String,
    },
}

impl VocabularyOrigin {
    /// Changes when a vocabulary is imported again: the UMLS release (`2025AB`), or
    /// the revision (`r1`).
    pub fn fingerprint(&self) -> String {
        match self {
            Self::Umls { version } => version.clone(),
            Self::NonUmls { revision, .. } => format!("r{revision}"),
        }
    }
}

impl Display for VocabularyOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Umls { version } => write!(f, "umls:version={version}"),
            Self::NonUmls { revision, targets } => {
                write!(f, "non-umls:revision={revision};targets={targets}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_json_roundtrip() {
        for (origin, json) in [
            (
                VocabularyOrigin::Umls {
                    version: "2025AB".to_string(),
                },
                serde_json::json!({"origin": "umls", "version": "2025AB"}),
            ),
            (
                VocabularyOrigin::NonUmls {
                    revision: 2,
                    targets: "ICD10@2019:r1,MDR@27.0:2024AB".to_string(),
                },
                serde_json::json!({
                    "origin": "non-umls",
                    "revision": 2,
                    "targets": "ICD10@2019:r1,MDR@27.0:2024AB",
                }),
            ),
        ] {
            assert_eq!(serde_json::to_value(&origin).unwrap(), json);
            assert_eq!(
                serde_json::from_value::<VocabularyOrigin>(json).unwrap(),
                origin
            );
        }
    }
}
