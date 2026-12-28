//! A mapping, in the latest format (version 2)
//!
//! Newtype definitions for proper type declarations in TS.
//!
//! A vocabulary of a mapping is a series (`ICD10`) with the versions the
//! mapping covers (`2019`, `1998`). Codes and concept links hold the versions
//! they are valid in. [`Mapping::check`] verifies the invariants, which are
//! documented on the types and fields.
//!
//! ```text
//! Mapping
//! ├─ formatVersion: "2"
//! ├─ meta: DataMeta
//! │    allowedTags, ignoreTermTypes, ignoreSemanticTypes: [String]
//! │    includeDescendants: bool
//! │
//! ├─ vocabularies: VocabularyId ─► Vocabulary                 e.g. "ICD10"
//! │    ├─ description?       (custom only)
//! │    ├─ custom: bool
//! │    └─ versions: [VersionOrigin]  latest first (V1, V2)
//! │         ├─ version: VocabularyVersion                     "2019", "1998"
//! │         └─ origin:  Umls{release} │ NonUmls{revision} │ Custom   (V3)
//! │
//! ├─ codes: VocabularyId ─► CodeId ─► Code                    (C1, A5)
//! │    ├─ meanings: [CodeMeaning]    distinct, by latest version, none in a
//! │    │    │                        custom vocabulary (C0, C4, C5, O2)
//! │    │    ├─ enabled: bool
//! │    │    ├─ tag?: Tag             "narrow", "multiple:exclude+narrow"
//! │    │    └─ terms: [CodeTerm]     ≥1 (C0)
//! │    │         ├─ versions: [VocabularyVersion]   disjoint per code (C2, C3, O1)
//! │    │         ├─ term: String
//! │    │         ├─ status: Active │ Suppressible │ Obsolete
//! │    │         └─ termType?: TermType
//! │    └─ custom?: CustomMeaning     (C0)
//! │         ├─ enabled: bool
//! │         ├─ tag?: Tag
//! │         ├─ term: String
//! │         └─ versions: [VocabularyVersion]        disjoint per code (C2, C3, O1)
//! │
//! ├─ concepts: ConceptId ─► Concept                           e.g. "C0011849"
//! │    ├─ name?
//! │    └─ codes: VocabularyId ─► CodeId ─► [ConceptLink]      all or no custom versions (C6)
//! │         ├─ versions: [VocabularyVersion]   disjoint, ordered (L1, O2)
//! │         ├─ term?        none in custom versions (L3)
//! │         ├─ termType?    none exactly when term is none (L5)
//! │         └─ retired: bool                                   (L4)
//! │
//! └─ unassigned: VocabularyId ─► CodeId ─► [VocabularyVersion]   (CodeVersions)
//!      each version of a code is in a concept or here (A4)
//!
//! References between the parts:
//!   codes / concepts.codes / unassigned  ──VocabularyId──►  vocabularies
//!   concepts.codes / unassigned          ──CodeId──►        codes          (A1)
//!   every [VocabularyVersion]            ──────────►        that vocabulary's versions (A2)
//! ```
//!
//! # Invariants
//!
//! Vocabularies:
//! - V1: the versions of a vocabulary are distinct
//! - V2: a vocabulary has a version
//! - V3: a version has the origin `Custom` exactly if its vocabulary is custom
//!
//! Codes:
//! - C0: a code has regular meanings, a custom meaning, or both, and a regular
//!   meaning has terms
//! - C1: the vocabulary of the codes is in `vocabularies`
//! - C2: the versions of a code are disjoint: each is in one term or in the
//!   custom meaning
//! - C3: a term and the custom meaning have versions, all of the vocabulary
//! - C4: the terms of a meaning differ in more than their versions
//! - C5: a code of a custom vocabulary has no regular meanings
//! - C6: a concept link of a code has all custom versions of the code or none
//!
//! Concept links:
//! - L1: the groups of a link have disjoint versions
//! - L2: the groups of a link differ in more than their versions
//! - L3: a group with a custom version of the code has neither term nor term
//!   type, because the codes database does not have the version
//! - L4: a group is not retired in a version in which the code is obsolete or
//!   custom
//! - L5: a group has a term type exactly if it has a term
//!
//! Assignment of codes to concepts:
//! - A1: the codes of concept links and `unassigned` are in `codes`
//! - A2: their versions are versions of the code
//! - A3: their lists of versions are not empty
//! - A4: each version of a code is in a concept or in `unassigned`, not both
//! - A5: no map of codes of a vocabulary is empty
//!
//! Order:
//! - O1: lists of versions are in the order of the vocabulary, latest first
//! - O2: terms, regular meanings and link groups are ordered by their latest
//!   version

use std::borrow::Borrow;
use std::collections::{BTreeMap as Map, BTreeSet as Set};
use std::ops::{Deref, DerefMut};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use comap_shared::{CodeId, ConceptId, VocabularyId, VocabularyVersion};

/// The version of a custom vocabulary when it is created
pub const DEFAULT_CUSTOM_VERSION: &str = "1";

/////////////////////////////////////////////////////////////////////////////////
//                                  MAPPING                                    //
/////////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct Mapping {
    pub format_version: VersionV2,
    pub meta: DataMeta,
    pub vocabularies: Vocabularies,
    pub codes: Codes,
    pub concepts: Concepts,
    /// The codes in the versions in which they have no concept. Each version of
    /// a code is either in a concept or here (A4).
    pub unassigned: CodeVersions,
}

/// `formatVersion` of the stored data in this format
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum VersionV2 {
    #[default]
    #[serde(rename = "2")]
    V2,
}

/// Meta data that influences the generation of codes (one per revision)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct DataMeta {
    pub allowed_tags: Vec<String>,
    pub ignore_term_types: Vec<String>,
    pub ignore_semantic_types: Vec<String>,
    pub include_descendants: bool,
}

/////////////////////////////////////////////////////////////////////////////////
//                                 VOCABULARY                                  //
/////////////////////////////////////////////////////////////////////////////////

/// The vocabularies of the codes (C1)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Vocabularies(pub Map<VocabularyId, Vocabulary>);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct Vocabulary {
    /// Only of custom vocabularies, the server has the descriptions of the
    /// standard vocabularies
    #[serde(default)]
    pub description: Option<String>,
    pub custom: bool,
    /// Latest first, not empty (V2), without duplicates (V1). All have the
    /// origin `Custom` exactly if the vocabulary is custom (V3).
    pub versions: Vec<VocabularyVersionOrigin>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct VocabularyVersionOrigin {
    pub version: VocabularyVersion,
    #[serde(flatten)]
    pub origin: VocabularyOrigin,
}

/// Unlike `comap_codes::VocabularyOrigin`, without the alignment targets and
/// with custom vocabularies
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "origin", rename_all = "kebab-case")]
pub enum VocabularyOrigin {
    /// UMLS release, e.g. `2025AB`
    Umls { release: String },
    /// 0 in mappings from before revisions
    NonUmls { revision: u32 },
    /// A version of a custom vocabulary
    Custom,
}

/////////////////////////////////////////////////////////////////////////////////
//                                    CODE                                     //
/////////////////////////////////////////////////////////////////////////////////

/// The codes of each vocabulary of the mapping (C1), none empty (A5)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Codes(pub Map<VocabularyId, Map<CodeId, Code>>);

/// Not empty (C0)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct Code {
    /// Distinct (C4), none in a custom vocabulary (C5), ordered by their latest
    /// version (O2)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<CodeMeaning>>", optional)]
    pub meanings: Vec<CodeMeaning>,
    /// In versions the server lacks, or of a custom vocabulary
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub custom: Option<CustomMeaning>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct MeaningState {
    pub enabled: bool,
    pub tag: Option<Tag>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Tag(pub String);

/// The versions in which a code has the same meaning and the same
/// [`MeaningState`]. Versions of the same meaning in the codes database with
/// different states are different meanings of the mapping, so the mapping needs
/// no identifier of them; the remap compares the meanings of the codes database
/// between versions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct CodeMeaning {
    #[serde(flatten)]
    #[ts(flatten)]
    pub state: MeaningState,
    /// Not empty (C0), with distinct terms (C4), ordered by their latest
    /// version (O2). The versions of the terms of a code are disjoint (C2).
    pub terms: Vec<CodeTerm>,
}

/// The versions of a code that the server lacks, or of a custom vocabulary.
/// Active and without term type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct CustomMeaning {
    #[serde(flatten)]
    #[ts(flatten)]
    pub state: MeaningState,
    pub term: String,
    /// Versions of the vocabulary in its order, not empty (C3, O1), disjoint
    /// from the versions of the regular meanings (C2)
    pub versions: Vec<VocabularyVersion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct CodeTerm {
    /// Versions of the vocabulary in its order, not empty (C3, O1)
    pub versions: Vec<VocabularyVersion>,
    pub term: String,
    pub status: CodeStatus,
    /// The class of `term`, none if not yet known, as after the migration from
    /// version 1 before its remap
    pub term_type: Option<TermType>,
}

/// Of a code in a version, by the MRCONSO SUPPRESS of its atoms. A code of a
/// non-UMLS vocabulary is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "kebab-case")]
pub enum CodeStatus {
    Active,
    /// All atoms that are not obsolete are suppressible
    Suppressible,
    /// All atoms are obsolete
    Obsolete,
}

/// The class of a term, as `term_type` in the codes database
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "kebab-case")]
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

/////////////////////////////////////////////////////////////////////////////////
//                                  CONCEPT                                    //
/////////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Concepts(pub Map<ConceptId, Concept>);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct Concept {
    pub name: Option<String>,
    /// A link has all custom versions of the code or none (C6).
    /// Link by vocabulary version version because concepts can change within a meaning
    pub codes: ConceptLinks,
}

/// The links of a concept to the codes of each vocabulary, as [`CodeVersions`]
/// (A1, A2, A3, A5, O1) but in groups of versions
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConceptLinks(pub Map<VocabularyId, Map<CodeId, Vec<ConceptLink>>>);

/// The versions in which a code is in a concept the same way. The groups of a
/// code have disjoint versions (L1), differ in more than their versions (L2),
/// and are ordered by their latest version (O2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ConceptLink {
    /// Versions of the vocabulary in its order, not empty
    pub versions: Vec<VocabularyVersion>,
    /// The code's best term in the concept, or its preferred term if it is in
    /// the concept through a target code. None in the custom versions of the
    /// code (L3) and if the codes database does not link it.
    pub term: Option<String>,
    /// The class of `term`, none exactly when `term` is (L5)
    pub term_type: Option<TermType>,
    /// The code is in the concept only through obsolete terms, of its target
    /// if it has one, but not obsolete itself (L4)
    pub retired: bool,
}

impl ConceptLink {
    /// Differs at most in its versions
    pub fn same_link(&self, other: &ConceptLink) -> bool {
        self.term == other.term
            && self.term_type == other.term_type
            && self.retired == other.retired
    }
}

/// Versions of codes, e.g. those without concept
///
/// Every code is in [`Mapping::codes`] (A1), every list holds versions of the
/// code (A2) in the order of its vocabulary (O1) and is not empty (A3), and no
/// vocabulary has an empty map (A5).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CodeVersions(pub Map<VocabularyId, Map<CodeId, Vec<VocabularyVersion>>>);

/////////////////////////////////////////////////////////////////////////////////
//                              IMPLEMENTATIONS                                //
/////////////////////////////////////////////////////////////////////////////////

impl Deref for Tag {
    type Target = String;
    fn deref(&self) -> &String {
        &self.0
    }
}

impl Tag {
    /// E.g. `multiple:exclude+narrow`
    pub fn combined<'a>(tags: impl IntoIterator<Item = &'a Tag>) -> Option<Tag> {
        let mut parts: Set<&str> = tags
            .into_iter()
            .flat_map(|t| t.strip_prefix("multiple:").unwrap_or(t).split('+'))
            .collect();
        match parts.len() {
            0 => None,
            1 => parts.pop_first().map(|t| Tag(t.into())),
            _ => Some(Tag(format!(
                "multiple:{}",
                parts.into_iter().collect::<Vec<_>>().join("+")
            ))),
        }
    }
}

impl Borrow<str> for Tag {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl Deref for Vocabularies {
    type Target = Map<VocabularyId, Vocabulary>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Vocabularies {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Deref for Concepts {
    type Target = Map<ConceptId, Concept>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Concepts {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Deref for Codes {
    type Target = Map<VocabularyId, Map<CodeId, Code>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Codes {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Deref for CodeVersions {
    type Target = Map<VocabularyId, Map<CodeId, Vec<VocabularyVersion>>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for CodeVersions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Deref for ConceptLinks {
    type Target = Map<VocabularyId, Map<CodeId, Vec<ConceptLink>>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for ConceptLinks {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl ConceptLinks {
    /// The versions of all groups of the code
    pub fn get_versions(&self, voc_id: &str, code_id: &str) -> Vec<&VocabularyVersion> {
        self.get(voc_id)
            .and_then(|codes| codes.get(code_id))
            .map_or(vec![], |groups| {
                groups.iter().flat_map(|g| &g.versions).collect()
            })
    }

    /// Adds the link, merged into a group that differs only in its versions,
    /// with all groups in the order of `order` (L1, L2, O1, O2)
    pub fn add(
        &mut self,
        voc_id: &VocabularyId,
        code_id: &CodeId,
        link: ConceptLink,
        order: &[VocabularyVersion],
    ) {
        let groups = self
            .entry(voc_id.clone())
            .or_default()
            .entry(code_id.clone())
            .or_default();
        add_link(groups, link, order);
    }

    /// Removes the empty groups, lists and maps (A3, A5)
    pub fn prune(&mut self) {
        for codes in self.values_mut() {
            for groups in codes.values_mut() {
                groups.retain(|g| !g.versions.is_empty());
            }
            codes.retain(|_, groups| !groups.is_empty());
        }
        self.retain(|_, codes| !codes.is_empty());
    }

    /// The versions of each code, without the groups
    pub fn code_versions(&self) -> CodeVersions {
        CodeVersions(
            self.iter()
                .map(|(voc_id, codes)| {
                    let codes = codes
                        .iter()
                        .map(|(code_id, groups)| {
                            let versions = groups.iter().flat_map(|g| g.versions.clone()).collect();
                            (code_id.clone(), versions)
                        })
                        .collect();
                    (voc_id.clone(), codes)
                })
                .collect(),
        )
    }
}

/// Adds the link to the groups of a code, merged into a group that differs
/// only in its versions, with all groups in the order of `order` (L1, L2, O1,
/// O2)
pub fn add_link(groups: &mut Vec<ConceptLink>, link: ConceptLink, order: &[VocabularyVersion]) {
    for group in groups.iter_mut() {
        group.versions.retain(|x| !link.versions.contains(x));
    }
    match groups.iter_mut().find(|g| g.same_link(&link)) {
        Some(group) => group.versions.extend(link.versions),
        None => groups.push(link),
    }
    for group in groups.iter_mut() {
        sort_versions(&mut group.versions, order);
    }
    groups.retain(|g| !g.versions.is_empty());
    groups.sort_by_key(|g| order.iter().position(|y| *y == g.versions[0]));
}

impl CodeVersions {
    pub fn get_versions(&self, voc_id: &str, code_id: &str) -> &[VocabularyVersion] {
        self.get(voc_id)
            .and_then(|codes| codes.get(code_id))
            .map_or(&[], Vec::as_slice)
    }

    /// Adds the versions, and orders them like `order`
    pub fn add(
        &mut self,
        voc_id: &VocabularyId,
        code_id: &CodeId,
        versions: impl IntoIterator<Item = VocabularyVersion>,
        order: &[VocabularyVersion],
    ) {
        let list = self
            .entry(voc_id.clone())
            .or_default()
            .entry(code_id.clone())
            .or_default();
        list.extend(versions);
        sort_versions(list, order);
    }

    /// Removes the empty lists and maps (A3, A5)
    pub fn prune(&mut self) {
        for codes in self.values_mut() {
            codes.retain(|_, versions| !versions.is_empty());
        }
        self.retain(|_, codes| !codes.is_empty());
    }
}

/// Orders like `order`, latest first, without duplicates
pub fn sort_versions(versions: &mut Vec<VocabularyVersion>, order: &[VocabularyVersion]) {
    versions.sort_by_key(|x| order.iter().position(|y| y == x).unwrap_or(usize::MAX));
    versions.dedup();
}

impl Vocabulary {
    pub fn version_ids(&self) -> Vec<VocabularyVersion> {
        self.versions.iter().map(|v| v.version.clone()).collect()
    }

    fn position(&self, version: &VocabularyVersion) -> Option<usize> {
        self.versions.iter().position(|v| v.version == *version)
    }

    /// The versions are in the vocabulary, in its order and without duplicates
    fn is_ordered(&self, versions: &[VocabularyVersion]) -> bool {
        let mut last = None;
        for version in versions {
            let Some(pos) = self.position(version) else {
                return false;
            };
            if last.is_some_and(|last| last >= pos) {
                return false;
            }
            last = Some(pos);
        }
        true
    }
}

impl CodeTerm {
    /// Active, without term type
    pub fn new(term: String, versions: Vec<VocabularyVersion>) -> Self {
        CodeTerm {
            versions,
            term,
            status: CodeStatus::Active,
            term_type: None,
        }
    }

    /// Agrees with `other` in all but the versions
    fn same(&self, other: &CodeTerm) -> bool {
        self.term == other.term && self.status == other.status && self.term_type == other.term_type
    }
}

impl Default for MeaningState {
    /// Enabled, without tag
    fn default() -> Self {
        MeaningState {
            enabled: true,
            tag: None,
        }
    }
}

impl CodeMeaning {
    /// Enabled, without tag
    pub fn new(term: CodeTerm) -> Self {
        Self {
            state: MeaningState::default(),
            terms: vec![term],
        }
    }

    pub fn versions(&self) -> impl Iterator<Item = &VocabularyVersion> {
        self.terms.iter().flat_map(|t| &t.versions)
    }

    fn normalize(&mut self, order: &[VocabularyVersion]) {
        let mut terms: Vec<CodeTerm> = vec![];
        for mut term in std::mem::take(&mut self.terms) {
            match terms.iter_mut().find(|t| t.same(&term)) {
                Some(t) => t.versions.append(&mut term.versions),
                None => terms.push(term),
            }
        }
        for term in &mut terms {
            sort_versions(&mut term.versions, order);
        }
        terms.retain(|t| !t.versions.is_empty());
        terms.sort_by_key(|t| order.iter().position(|y| *y == t.versions[0]));
        self.terms = terms;
    }
}

impl CustomMeaning {
    /// Enabled, without tag
    pub fn new(term: String, versions: Vec<VocabularyVersion>) -> Self {
        Self {
            state: MeaningState::default(),
            term,
            versions,
        }
    }
}

impl Code {
    /// The versions in which the code is in the mapping
    pub fn versions(&self) -> impl Iterator<Item = &VocabularyVersion> {
        self.meanings
            .iter()
            .flat_map(CodeMeaning::versions)
            .chain(self.custom_versions())
    }

    /// The regular meaning
    pub fn meaning_at(&self, version: &VocabularyVersion) -> Option<&CodeMeaning> {
        self.meanings
            .iter()
            .find(|m| m.versions().any(|x| x == version))
    }

    /// The regular term
    pub fn term_at(&self, version: &VocabularyVersion) -> Option<&CodeTerm> {
        self.meanings
            .iter()
            .flat_map(|m| &m.terms)
            .find(|t| t.versions.contains(version))
    }

    /// The term of the regular or custom meaning
    pub fn term_text_at(&self, version: &VocabularyVersion) -> Option<&str> {
        match self.term_at(version) {
            Some(t) => Some(&t.term),
            None => self
                .custom
                .as_ref()
                .filter(|m| m.versions.contains(version))
                .map(|m| m.term.as_str()),
        }
    }

    /// The state and versions of each regular meaning and of the custom
    /// meaning
    pub fn meaning_versions(
        &self,
    ) -> impl Iterator<Item = (&MeaningState, Vec<&VocabularyVersion>)> {
        self.meanings
            .iter()
            .map(|m| (&m.state, m.versions().collect()))
            .chain(
                self.custom
                    .iter()
                    .map(|m| (&m.state, m.versions.iter().collect())),
            )
    }

    pub fn state_at(&self, version: &VocabularyVersion) -> Option<&MeaningState> {
        match self.meaning_at(version) {
            Some(m) => Some(&m.state),
            None => self
                .custom
                .as_ref()
                .filter(|m| m.versions.contains(version))
                .map(|m| &m.state),
        }
    }

    pub fn states(&self) -> impl Iterator<Item = &MeaningState> {
        self.meanings
            .iter()
            .map(|m| &m.state)
            .chain(self.custom.iter().map(|m| &m.state))
    }

    pub fn states_mut(&mut self) -> impl Iterator<Item = &mut MeaningState> {
        self.meanings
            .iter_mut()
            .map(|m| &mut m.state)
            .chain(self.custom.iter_mut().map(|m| &mut m.state))
    }

    pub fn custom_versions(&self) -> impl Iterator<Item = &VocabularyVersion> {
        self.custom.iter().flat_map(|m| &m.versions)
    }

    /// Adds the versions of `added` that the code does not have, as another
    /// meaning
    pub fn add(&mut self, added: CodeMeaning, order: &[VocabularyVersion]) {
        let present: Set<VocabularyVersion> = self.versions().cloned().collect();
        let mut added = added;
        for term in &mut added.terms {
            term.versions.retain(|x| !present.contains(x));
        }
        self.meanings.push(added);
        self.normalize(order);
    }

    /// Adds the versions of `added` that the code does not have to the custom
    /// meaning, which keeps its state. The custom meaning gets the term of its
    /// latest version.
    pub fn add_custom(&mut self, added: CustomMeaning, order: &[VocabularyVersion]) {
        let present: Set<VocabularyVersion> = self.versions().cloned().collect();
        let mut added = added;
        added.versions.retain(|x| !present.contains(x));
        match &mut self.custom {
            Some(m) => {
                let position = |m: &CustomMeaning| {
                    m.versions
                        .iter()
                        .filter_map(|x| order.iter().position(|y| y == x))
                        .min()
                };
                if position(&added).is_some_and(|a| position(m).is_none_or(|b| a < b)) {
                    m.term = added.term;
                }
                m.versions.extend(added.versions);
            }
            None => self.custom = Some(added),
        }
        self.normalize(order);
    }

    /// The code of the regular meanings, those with the same key as one, with
    /// the state of the first
    pub fn grouped<K: Ord>(
        meanings: impl IntoIterator<Item = (K, CodeMeaning)>,
        order: &[VocabularyVersion],
    ) -> Code {
        let mut groups: Map<K, CodeMeaning> = Map::new();
        for (key, meaning) in meanings {
            match groups.get_mut(&key) {
                Some(m) => m.terms.extend(meaning.terms),
                None => {
                    groups.insert(key, meaning);
                }
            }
        }
        let mut code = Code {
            meanings: groups.into_values().collect(),
            custom: None,
        };
        code.normalize(order);
        code
    }

    /// Merges the terms of a meaning that agree in all but their versions,
    /// and orders the versions, terms and meanings like `order`, latest first
    pub fn normalize(&mut self, order: &[VocabularyVersion]) {
        for meaning in &mut self.meanings {
            meaning.normalize(order);
        }
        self.meanings.retain(|m| !m.terms.is_empty());
        self.meanings
            .sort_by_key(|m| order.iter().position(|y| *y == m.terms[0].versions[0]));
        if let Some(m) = &mut self.custom {
            sort_versions(&mut m.versions, order);
        }
        if self.custom.as_ref().is_some_and(|m| m.versions.is_empty()) {
            self.custom = None;
        }
    }
}

pub type Links<'a> =
    Map<(&'a VocabularyId, &'a CodeId), Vec<(&'a ConceptId, &'a Vec<ConceptLink>)>>;

impl Mapping {
    /// The concept links of each code
    fn code_links(&self) -> Links<'_> {
        let mut links = Links::new();
        for (concept_id, concept) in self.concepts.iter() {
            for (voc_id, codes) in concept.codes.iter() {
                for (code_id, groups) in codes {
                    links
                        .entry((voc_id, code_id))
                        .or_default()
                        .push((concept_id, groups));
                }
            }
        }
        links
    }

    /// The versions of each code in some concept
    fn concept_code_ids(&self) -> Map<(&VocabularyId, &CodeId), Set<&VocabularyVersion>> {
        self.code_links()
            .into_iter()
            .map(|(key, links)| {
                let versions = links
                    .into_iter()
                    .flat_map(|(_, groups)| groups.iter().flat_map(|g| &g.versions))
                    .collect();
                (key, versions)
            })
            .collect()
    }

    /// The versions of codes that are neither in a concept nor in `unassigned`
    pub fn orphans(&self) -> CodeVersions {
        let assigned = self.concept_code_ids();
        let mut orphans = CodeVersions::default();
        for (voc_id, codes) in self.codes.iter() {
            for (code_id, code) in codes {
                let in_concept = assigned.get(&(voc_id, code_id));
                let unassigned = self.unassigned.get_versions(voc_id, code_id);
                let versions: Vec<_> = code
                    .versions()
                    .filter(|x| !in_concept.is_some_and(|vs| vs.contains(x)))
                    .filter(|x| !unassigned.contains(x))
                    .cloned()
                    .collect();
                if !versions.is_empty() {
                    let order = self.order(voc_id);
                    orphans.add(voc_id, code_id, versions, &order);
                }
            }
        }
        orphans
    }

    /// The versions of codes that are both in a concept and in `unassigned`
    pub fn assigned_unassigned(&self) -> CodeVersions {
        let assigned = self.concept_code_ids();
        let mut both = CodeVersions::default();
        for (voc_id, codes) in self.unassigned.iter() {
            for (code_id, versions) in codes {
                let Some(in_concept) = assigned.get(&(voc_id, code_id)) else {
                    continue;
                };
                let versions: Vec<_> = versions
                    .iter()
                    .filter(|x| in_concept.contains(x))
                    .cloned()
                    .collect();
                if !versions.is_empty() {
                    let order = self.order(voc_id);
                    both.add(voc_id, code_id, versions, &order);
                }
            }
        }
        both
    }

    /// The versions of the vocabulary, latest first
    pub fn order(&self, voc_id: &str) -> Vec<VocabularyVersion> {
        self.vocabularies
            .get(voc_id)
            .map(|v| v.version_ids())
            .unwrap_or_default()
    }

    /// Verifies the invariants of the format
    pub fn check(&self) -> anyhow::Result<()> {
        let mut errors = Vec::new();
        for (voc_id, voc) in self.vocabularies.iter() {
            let versions: Vec<_> = voc.version_ids();
            if versions.is_empty() {
                errors.push(format!("vocabulary {voc_id}: no versions (V2)"));
            }
            if versions.iter().collect::<Set<_>>().len() != versions.len() {
                errors.push(format!("vocabulary {voc_id}: duplicate versions (V1)"));
            }
            for version in &voc.versions {
                if (version.origin == VocabularyOrigin::Custom) != voc.custom {
                    errors.push(format!(
                        "vocabulary {voc_id}: version {} has the origin {:?} (V3)",
                        version.version, version.origin
                    ));
                }
            }
        }

        let links = self.code_links();
        for (voc_id, codes) in self.codes.iter() {
            let Some(voc) = self.vocabularies.get(voc_id) else {
                errors.push(format!("codes of the unknown vocabulary {voc_id} (C1)"));
                continue;
            };
            if codes.is_empty() {
                errors.push(format!("vocabulary {voc_id}: empty codes (A5)"));
            }
            for (code_id, code) in codes {
                let code_links = links.get(&(voc_id, code_id)).map_or(&[][..], Vec::as_slice);
                let unassigned = self.unassigned.get_versions(voc_id, code_id);
                check_code(
                    voc,
                    voc_id,
                    code_id,
                    code,
                    code_links,
                    unassigned,
                    &mut errors,
                );
            }
        }

        for (concept_id, concept) in self.concepts.iter() {
            check_code_versions(
                &format!("concept {concept_id}"),
                &concept.codes.code_versions(),
                &self.codes,
                &mut errors,
            );
        }
        check_code_versions("unassigned", &self.unassigned, &self.codes, &mut errors);

        if errors.is_empty() {
            Ok(())
        } else {
            anyhow::bail!("{}", errors.join("; "))
        }
    }
}

/// A code with errors, collected by [`Mapping::check`]
fn code_error(errors: &mut Vec<String>, voc_id: &str, code_id: &str, message: impl AsRef<str>) {
    errors.push(format!("code {voc_id} {code_id}: {}", message.as_ref()));
}

fn format_versions<'a>(versions: impl IntoIterator<Item = &'a VocabularyVersion>) -> String {
    versions
        .into_iter()
        .map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A1, A3 and A5 of concept links or unassigned entries
fn check_code_versions(
    what: &str,
    entries: &CodeVersions,
    codes: &Codes,
    errors: &mut Vec<String>,
) {
    for (voc_id, entries) in entries.iter() {
        if entries.is_empty() {
            errors.push(format!("{what}: no codes of {voc_id} (A5)"));
        }
        for (code_id, versions) in entries {
            if !codes.get(voc_id).is_some_and(|c| c.contains_key(code_id)) {
                errors.push(format!("{what}: unknown code {voc_id} {code_id} (A1)"));
            }
            if versions.is_empty() {
                errors.push(format!(
                    "{what}: code {voc_id} {code_id} without versions (A3)"
                ));
            }
        }
    }
}

/// C0–C6, L1–L5, A2, A4, O1 and O2 of a code
fn check_code(
    voc: &Vocabulary,
    voc_id: &str,
    code_id: &str,
    code: &Code,
    links: &[(&ConceptId, &Vec<ConceptLink>)],
    unassigned: &[VocabularyVersion],
    errors: &mut Vec<String>,
) {
    let mut error = |message: String| code_error(errors, voc_id, code_id, message);
    let increasing = |positions: Vec<Option<usize>>| !positions.windows(2).any(|p| p[0] >= p[1]);
    if code.meanings.is_empty() && code.custom.is_none() {
        error("no meanings (C0)".into());
    }
    if voc.custom && !code.meanings.is_empty() {
        error("a regular meaning in a custom vocabulary (C5)".into());
    }
    let mut seen = Set::new();
    for m in &code.meanings {
        if m.terms.is_empty() {
            error("a meaning without terms (C0)".into());
        }
        for (j, t) in m.terms.iter().enumerate() {
            if t.versions.is_empty() {
                error("a term without versions (C3)".into());
            }
            if !voc.is_ordered(&t.versions) {
                error(format!(
                    "term versions {} not ordered versions of the vocabulary (C3, O1)",
                    format_versions(&t.versions)
                ));
            }
            for version in &t.versions {
                if !seen.insert(version) {
                    error(format!("version {version} in several terms (C2)"));
                }
            }
            if m.terms[j + 1..].iter().any(|o| o.same(t)) {
                error("terms that differ only in their versions (C4)".into());
            }
        }
        let firsts = m.terms.iter().filter_map(|t| t.versions.first());
        if !increasing(firsts.map(|x| voc.position(x)).collect()) {
            error("terms not ordered by their latest version (O2)".into());
        }
    }
    if let Some(m) = &code.custom {
        if m.versions.is_empty() {
            error("a custom meaning without versions (C3)".into());
        }
        if !voc.is_ordered(&m.versions) {
            error(format!(
                "custom versions {} not ordered versions of the vocabulary (C3, O1)",
                format_versions(&m.versions)
            ));
        }
        for version in &m.versions {
            if !seen.insert(version) {
                error(format!("version {version} both regular and custom (C2)"));
            }
        }
    }
    let latest = |m: &CodeMeaning| m.versions().filter_map(|x| voc.position(x)).min();
    if !increasing(code.meanings.iter().map(latest).collect()) {
        error("meanings not ordered by their latest version (O2)".into());
    }

    let custom: Set<_> = code.custom_versions().collect();
    let check_list = |what: &str, l: &[VocabularyVersion], error: &mut dyn FnMut(String)| {
        if let Some(x) = l.iter().find(|x| !seen.contains(x)) {
            error(format!(
                "{what}: version {x} is not a version of the code (A2)"
            ));
        }
        if !voc.is_ordered(l) {
            error(format!(
                "{what}: versions {} not ordered versions of the vocabulary (O1)",
                format_versions(l)
            ));
        }
        let custom_in = l.iter().filter(|x| custom.contains(x)).count();
        if custom_in != 0 && custom_in != custom.len() {
            error(format!("{what}: some but not all custom versions (C6)"));
        }
    };
    let mut assigned = Set::new();
    for (concept_id, groups) in links {
        let what = format!("concept {concept_id}");
        let mut versions: Vec<VocabularyVersion> =
            groups.iter().flat_map(|g| g.versions.clone()).collect();
        sort_versions(&mut versions, &voc.version_ids());
        check_list(&what, &versions, &mut error);
        assigned.extend(groups.iter().flat_map(|g| &g.versions));
        check_groups(voc, code, &what, groups, &mut error);
    }
    check_list("unassigned", unassigned, &mut error);
    let both: Vec<_> = unassigned.iter().filter(|x| assigned.contains(x)).collect();
    if !both.is_empty() {
        error(format!(
            "both in a concept and without concept in {} (A4)",
            format_versions(both)
        ));
    }
    let neither: Vec<_> = code
        .versions()
        .filter(|x| !assigned.contains(x) && !unassigned.contains(x))
        .collect();
    if !neither.is_empty() {
        error(format!(
            "neither in a concept nor without concept in {} (A4)",
            format_versions(neither)
        ));
    }
}

/// L1–L5 and O1, O2 of the groups of a link
fn check_groups(
    voc: &Vocabulary,
    code: &Code,
    what: &str,
    groups: &[ConceptLink],
    error: &mut dyn FnMut(String),
) {
    let mut seen = Set::new();
    for (i, g) in groups.iter().enumerate() {
        if !voc.is_ordered(&g.versions) {
            error(format!(
                "{what}: versions {} not ordered versions of the vocabulary (O1)",
                format_versions(&g.versions)
            ));
        }
        for x in &g.versions {
            if !seen.insert(x) {
                error(format!("{what}: version {x} in several groups (L1)"));
            }
            let custom = code.custom_versions().any(|y| y == x);
            if custom && (g.term.is_some() || g.term_type.is_some()) {
                error(format!(
                    "{what}: custom version {x} with a term or term type (L3)"
                ));
            }
            let obsolete = code
                .term_at(x)
                .is_some_and(|t| t.status == CodeStatus::Obsolete);
            if g.retired && (obsolete || custom) {
                error(format!(
                    "{what}: version {x} retired, but the code is obsolete or custom (L4)"
                ));
            }
        }
        if g.term.is_some() != g.term_type.is_some() {
            error(format!(
                "{what}: a term without term type or vice versa (L5)"
            ));
        }
        if groups[i + 1..].iter().any(|o| o.same_link(g)) {
            error(format!(
                "{what}: groups that differ only in their versions (L2)"
            ));
        }
    }
    let firsts = groups
        .iter()
        .map(|g| g.versions.first().and_then(|x| voc.position(x)));
    let firsts: Vec<_> = firsts.collect();
    if firsts.windows(2).any(|p| p[0] >= p[1]) {
        error(format!(
            "{what}: groups not ordered by their latest version (O2)"
        ));
    }
}

/// E.g. `ICD10 A00 (2019, 1998), A01 (1998); ICPC2 X (1)`
pub fn format_code_ids(code_links: &CodeVersions) -> String {
    let mut vocs = code_links.iter().collect::<Vec<_>>();
    vocs.sort_by_key(|(voc_id, _)| *voc_id);
    vocs.into_iter()
        .map(|(voc_id, codes)| {
            let mut codes = codes.iter().collect::<Vec<_>>();
            codes.sort_by_key(|(id, _)| *id);
            let codes = codes
                .into_iter()
                .map(|(id, versions)| format!("{} ({})", id.as_str(), format_versions(versions)))
                .collect::<Vec<_>>();
            format!("{} {}", voc_id.as_str(), codes.join(", "))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/mapping-v2.json");

    fn fixture() -> Mapping {
        serde_json::from_str(FIXTURE).unwrap()
    }

    fn vv(versions: &[&str]) -> Vec<VocabularyVersion> {
        versions
            .iter()
            .map(|v| VocabularyVersion(v.to_string()))
            .collect()
    }

    fn term(versions: &[&str], term: &str) -> CodeTerm {
        CodeTerm {
            versions: vv(versions),
            term: term.into(),
            status: CodeStatus::Active,
            term_type: Some(TermType::Preferred),
        }
    }

    fn group(versions: &[&str]) -> ConceptLink {
        ConceptLink {
            versions: vv(versions),
            term: Some("Cholera".into()),
            term_type: Some(TermType::Preferred),
            retired: false,
        }
    }

    fn code_mut<'a>(mapping: &'a mut Mapping, voc_id: &str, code_id: &str) -> &'a mut Code {
        mapping
            .codes
            .get_mut(voc_id)
            .unwrap()
            .get_mut(code_id)
            .unwrap()
    }

    fn link_mut<'a>(
        mapping: &'a mut Mapping,
        concept_id: &str,
        code_id: &str,
    ) -> &'a mut Vec<ConceptLink> {
        mapping
            .concepts
            .get_mut(concept_id)
            .unwrap()
            .codes
            .get_mut("ICD10")
            .unwrap()
            .get_mut(code_id)
            .unwrap()
    }

    fn unassigned_mut<'a>(
        mapping: &'a mut Mapping,
        code_id: &str,
    ) -> &'a mut Vec<VocabularyVersion> {
        mapping
            .unassigned
            .get_mut("ICD10")
            .unwrap()
            .get_mut(code_id)
            .unwrap()
    }

    fn check_err(mapping: &Mapping, expected: &str) {
        let err = mapping.check().unwrap_err().to_string();
        assert!(err.contains(expected), "{err}");
    }

    #[test]
    fn fixture_round_trip() {
        let mapping = fixture();
        mapping.check().unwrap();
        let expected: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
        assert_eq!(serde_json::to_value(&mapping).unwrap(), expected);
    }

    #[test]
    fn unassigned_in_one_version_in_concept_in_another() {
        let mapping = fixture();
        assert_eq!(
            mapping.unassigned.get_versions("ICD10", "A00.9"),
            vv(&["1998"])
        );
        mapping.check().unwrap();
    }

    #[test]
    fn version_in_neither() {
        let mut mapping = fixture();
        unassigned_mut(&mut mapping, "A00.9").clear();
        mapping.unassigned.prune();
        check_err(
            &mapping,
            "code ICD10 A00.9: neither in a concept nor without concept in 1998",
        );
        assert_eq!(format_code_ids(&mapping.orphans()), "ICD10 A00.9 (1998)");
    }

    #[test]
    fn version_in_both() {
        let mut mapping = fixture();
        unassigned_mut(&mut mapping, "A00.9").insert(0, VocabularyVersion("2019".into()));
        check_err(
            &mapping,
            "code ICD10 A00.9: both in a concept and without concept in 2019",
        );
        assert_eq!(
            format_code_ids(&mapping.assigned_unassigned()),
            "ICD10 A00.9 (2019)"
        );
    }

    #[test]
    fn duplicates() {
        let mut mapping = fixture();
        let code = code_mut(&mut mapping, "ICD10", "H54.1");
        code.meanings[0].terms[1].term = code.meanings[0].terms[0].term.clone();
        check_err(&mapping, "terms that differ only in their versions");
    }

    #[test]
    fn terms_sharing_a_version() {
        let mut mapping = fixture();
        let code = code_mut(&mut mapping, "ICD10", "A00.9");
        code.meanings[1].terms[0].versions = vv(&["2019", "1998"]);
        check_err(&mapping, "version 2019 in several terms");
    }

    #[test]
    fn versions_out_of_order() {
        let mut mapping = fixture();
        code_mut(&mut mapping, "ICD10", "A00.0").meanings[0].terms[0].versions =
            vv(&["1998", "2019"]);
        check_err(&mapping, "term versions 1998, 2019 not ordered");

        let mut mapping = fixture();
        *unassigned_mut(&mut mapping, "H54.1") = vv(&["1998", "2019"]);
        check_err(&mapping, "unassigned: versions 1998, 2019 not ordered");

        let mut mapping = fixture();
        code_mut(&mut mapping, "ICD10", "H54.1").meanings[0]
            .terms
            .reverse();
        check_err(&mapping, "terms not ordered by their latest version");

        let mut mapping = fixture();
        code_mut(&mut mapping, "ICD10", "A00.9").meanings.reverse();
        check_err(&mapping, "meanings not ordered by their latest version");
    }

    #[test]
    fn add() {
        let order = vv(&["2024", "2019", "1998"]);
        let mut code = Code {
            meanings: vec![],
            custom: Some(CustomMeaning {
                state: MeaningState {
                    enabled: true,
                    tag: Some(Tag("narrow".into())),
                },
                ..CustomMeaning::new("t".into(), vv(&["2019"]))
            }),
        };
        code.add_custom(
            CustomMeaning::new("u".into(), vv(&["2024", "2019"])),
            &order,
        );
        code.add_custom(CustomMeaning::new("t".into(), vv(&["1998"])), &order);
        code.add(CodeMeaning::new(term(&["2019"], "v")), &order);
        assert_eq!(
            code,
            Code {
                meanings: vec![],
                custom: Some(CustomMeaning {
                    state: MeaningState {
                        enabled: true,
                        tag: Some(Tag("narrow".into())),
                    },
                    term: "u".into(),
                    versions: vv(&["2024", "2019", "1998"]),
                }),
            }
        );
        code.add(CodeMeaning::new(term(&["1998"], "w")), &order);
        assert!(code.meanings.is_empty(), "1998 is in the code already");
    }

    #[test]
    fn grouped() {
        let order = vv(&["2024", "2019", "1998"]);
        let regular = |versions: &[&str], t: &str| CodeMeaning::new(term(versions, t));
        let code = Code::grouped(
            [
                (0, regular(&["1998"], "t")),
                (1, regular(&["2024"], "u")),
                (0, regular(&["2019"], "t")),
            ],
            &order,
        );
        assert_eq!(
            code.meanings,
            [regular(&["2024"], "u"), regular(&["2019", "1998"], "t")]
        );
    }

    #[test]
    fn without_versions() {
        let mut mapping = fixture();
        mapping
            .vocabularies
            .get_mut("LOCAL")
            .unwrap()
            .versions
            .clear();
        check_err(&mapping, "vocabulary LOCAL: no versions");

        let mut mapping = fixture();
        code_mut(&mut mapping, "ICD10", "A00.0").meanings.clear();
        check_err(&mapping, "code ICD10 A00.0: no meanings");

        let mut mapping = fixture();
        code_mut(&mut mapping, "ICD10", "A00.9").meanings[1]
            .terms
            .clear();
        check_err(&mapping, "code ICD10 A00.9: a meaning without terms");

        let mut mapping = fixture();
        code_mut(&mut mapping, "ICD10", "A00.9").meanings[1].terms[0]
            .versions
            .clear();
        check_err(&mapping, "code ICD10 A00.9: a term without versions");

        let mut mapping = fixture();
        link_mut(&mut mapping, "C4552392", "A00.9").clear();
        check_err(
            &mapping,
            "concept C4552392: code ICD10 A00.9 without versions",
        );

        let mut mapping = fixture();
        unassigned_mut(&mut mapping, "A00.9").clear();
        check_err(&mapping, "unassigned: code ICD10 A00.9 without versions");
    }

    #[test]
    fn empty_maps() {
        let mut mapping = fixture();
        mapping
            .codes
            .insert(VocabularyId("LOCAL".into()), Map::new());
        mapping
            .concepts
            .get_mut("C0494021")
            .unwrap()
            .codes
            .remove("LOCAL");
        check_err(&mapping, "vocabulary LOCAL: empty codes");

        let mut mapping = fixture();
        mapping
            .concepts
            .get_mut("C0494021")
            .unwrap()
            .codes
            .insert(VocabularyId("LOCAL".into()), Map::new());
        check_err(&mapping, "concept C0494021: no codes of LOCAL");

        let mut mapping = fixture();
        mapping
            .unassigned
            .insert(VocabularyId("LOCAL".into()), Map::new());
        check_err(&mapping, "unassigned: no codes of LOCAL");
    }

    #[test]
    fn custom_vocabularies() {
        let mut mapping = fixture();
        let code = code_mut(&mut mapping, "LOCAL", "CHOL");
        let custom = code.custom.take().unwrap();
        code.meanings.push(CodeMeaning::new(CodeTerm::new(
            custom.term,
            custom.versions,
        )));
        check_err(&mapping, "a regular meaning in a custom vocabulary");

        let mut mapping = fixture();
        mapping.vocabularies.get_mut("ICD10").unwrap().versions[1].origin =
            VocabularyOrigin::Custom;
        check_err(
            &mapping,
            "vocabulary ICD10: version 1998 has the origin Custom",
        );
    }

    #[test]
    fn custom_versions_together() {
        let mut mapping = fixture();
        *link_mut(&mut mapping, "C0494021", "X1") = vec![group(&["2019"])];
        mapping.unassigned.add(
            &VocabularyId("ICD10".into()),
            &CodeId("X1".into()),
            vv(&["1998"]),
            &vv(&["2019", "1998"]),
        );
        mapping.check().unwrap();
        let code = code_mut(&mut mapping, "ICD10", "X1");
        code.meanings.clear();
        code.custom.as_mut().unwrap().versions = vv(&["2019", "1998"]);
        check_err(
            &mapping,
            "concept C4552392: some but not all custom versions",
        );
    }

    #[test]
    fn custom_and_regular_version() {
        let mut mapping = fixture();
        code_mut(&mut mapping, "ICD10", "X1")
            .custom
            .as_mut()
            .unwrap()
            .versions = vv(&["2019", "1998"]);
        check_err(
            &mapping,
            "code ICD10 X1: version 2019 both regular and custom (C2)",
        );
    }

    #[test]
    fn link_groups() {
        let mut mapping = fixture();
        link_mut(&mut mapping, "C0494021", "X1")[1].term_type = Some(TermType::Preferred);
        check_err(
            &mapping,
            "concept C0494021: custom version 1998 with a term or term type (L3)",
        );

        let mut mapping = fixture();
        mapping
            .concepts
            .get_mut("C4552392")
            .unwrap()
            .codes
            .get_mut("ICD10")
            .unwrap()
            .remove("A00.0");
        *link_mut(&mut mapping, "C0494021", "A00.0") = vec![group(&["2019"]), group(&["1998"])];
        check_err(
            &mapping,
            "concept C0494021: groups that differ only in their versions (L2)",
        );
        link_mut(&mut mapping, "C0494021", "A00.0")[1].term = Some("Cholera, classical".into());
        mapping.check().unwrap();

        let mut mapping = fixture();
        link_mut(&mut mapping, "C0494021", "A00.0")[0].term = None;
        check_err(
            &mapping,
            "concept C0494021: a term without term type or vice versa (L5)",
        );

        let mut mapping = fixture();
        code_mut(&mut mapping, "ICD10", "A00.0").meanings[0].terms[0].status = CodeStatus::Obsolete;
        link_mut(&mut mapping, "C0494021", "A00.0")[0].retired = true;
        check_err(
            &mapping,
            "concept C0494021: version 1998 retired, but the code is obsolete or custom (L4)",
        );

        let mut mapping = fixture();
        link_mut(&mut mapping, "C0494021", "A00.0")[0].retired = true;
        mapping.check().unwrap();
    }
}
