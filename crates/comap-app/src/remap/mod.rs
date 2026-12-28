//! Remaps a mapping to the versions of its vocabularies on the server.
//!
//! 1. Before the remap, [`migrate`] makes the vocabularies that the server does
//!    not have custom. It also adds the older versions of the server. After the
//!    remap, it makes sure that the mapping keeps all its codes.
//! 2. The remap makes the custom vocabularies that the server has standard
//!    ([`normalized_vocabularies`]). The mode controls only two things: the
//!    permitted version matches, and what occurs to the codes that the server
//!    does not have ([`reference`]).
//! 3. For each version, the remap finds the codes of the version. It also finds
//!    if a code keeps its state from the mapping ([`Remapped::kept`]).
//! 4. A code that does not keep its state gets the state of a version with the
//!    same meaning ([`settle_states`]).
//! 5. The changes are the differences between each version and its reference
//!    ([`version_changes`]).

use std::{
    collections::{BTreeMap as Map, BTreeSet as Set},
    ops::{Deref, DerefMut},
};

use comap_codes::{CodesConn, Primary, SeriesVocabulary};
use comap_shared::{
    CodeId as C, ConceptId as K, SeriesName, VocabularyId as V, VocabularyVersion as X,
};
use serde::Serialize;
use ts_rs::TS;

mod checks;

use crate::migration::UNKNOWN_VERSION;
use crate::model::{
    Code, CodeMeaning, CodeStatus, CodeTerm, CodeVersions, Codes, Concept, ConceptLink,
    ConceptLinks, Concepts, CustomMeaning, Mapping, MeaningState, Tag, TermType, Vocabularies,
    Vocabulary, VocabularyOrigin, VocabularyVersionOrigin, add_link,
};

/// The part of a mapping for one vocabulary
#[derive(Debug, Clone, PartialEq)]
pub struct Projection {
    pub voc: Vocabulary,
    pub codes: Map<C, Code>,
    pub concepts: Map<K, Map<C, Vec<ConceptLink>>>,
    pub unassigned: Map<C, Vec<X>>,
}

impl Mapping {
    fn project(&self, v: &V) -> Projection {
        Projection {
            voc: self.vocabularies[v].clone(),
            codes: self.codes.get(v).cloned().unwrap_or_default(),
            concepts: self
                .concepts // conceptId |-> {name, codes: vocId |-> codeId |-> vocVersion*}
                .iter()
                .filter_map(|(k, concept)| Some((k.clone(), concept.codes.get(v)?.clone())))
                .collect(),
            unassigned: self.unassigned.get(v).cloned().unwrap_or_default(),
        }
    }
}

/// The codes of a projection: version → code ID → code
#[derive(Debug, PartialEq)]
pub struct Flat<T = FlatCode>(Map<X, Map<C, T>>);

impl<T> Default for Flat<T> {
    fn default() -> Self {
        Flat(Map::new())
    }
}

impl<T> Deref for Flat<T> {
    type Target = Map<X, Map<C, T>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Flat<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<T> IntoIterator for Flat<T> {
    type Item = (X, Map<C, T>);
    type IntoIter = <Map<X, Map<C, T>> as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// The meaning of a code in a version. A regular meaning is the position among
/// the meanings of the code. Compare regular meanings only in one mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Meaning {
    Regular { meaning: u32 },
    Custom,
}

impl Meaning {
    pub fn is_custom(&self) -> bool {
        *self == Meaning::Custom
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlatCode {
    pub term: String,
    pub status: CodeStatus,
    pub term_type: Option<TermType>,
    pub state: MeaningState,
    pub meaning: Meaning,
    /// Empty if the code is unassigned
    pub concepts: Map<K, LinkInfo>,
}

/// The link of a code to a concept in a version, see [`ConceptLink`]
#[derive(Debug, Clone, PartialEq)]
pub struct LinkInfo {
    pub term: Option<String>,
    pub term_type: Option<TermType>,
    pub retired: bool,
}

impl LinkInfo {
    /// For a custom code, or for a link that the codes database does not have
    pub const UNKNOWN: LinkInfo = LinkInfo {
        term: None,
        term_type: None,
        retired: false,
    };

    pub fn of(link: &ConceptLink) -> LinkInfo {
        LinkInfo {
            term: link.term.clone(),
            term_type: link.term_type,
            retired: link.retired,
        }
    }

    pub fn link(&self, versions: Vec<X>) -> ConceptLink {
        ConceptLink {
            versions,
            term: self.term.clone(),
            term_type: self.term_type,
            retired: self.retired,
        }
    }
}

impl MeaningState {
    fn unified(states: &[MeaningState]) -> MeaningState {
        MeaningState {
            enabled: states.iter().any(|s| s.enabled),
            tag: Tag::combined(states.iter().filter_map(|s| s.tag.as_ref())),
        }
    }
}

impl FlatCode {
    /// Makes the code custom: active, with no term type, as [`CustomMeaning`] (L3)
    fn customized(&self) -> FlatCode {
        FlatCode {
            meaning: Meaning::Custom,
            status: CodeStatus::Active,
            term_type: None,
            concepts: self
                .concepts
                .keys()
                .map(|k| (k.clone(), LinkInfo::UNKNOWN))
                .collect(),
            ..self.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// The server does not have the vocabulary. The vocabulary is custom now.
    CustomizedVocabulary,
    /// The vocabulary is custom in the mapping. The server has it. The
    /// vocabulary is standard now.
    NormalizedVocabulary,
    DroppedVersion(X),
    /// The mapping and the server have the code in different concepts
    Moved(X, C),
    /// The code is custom in the mapping. The server has it now.
    Normalized(X, C),
    /// The server has the code. The mapping does not have it.
    Added(X, C),
    /// The code is regular in the mapping. The server does not have it now.
    Removed(X, C),
    /// The code is regular in the mapping. The server does not have it now.
    /// The code is custom now.
    Customized(X, C),
    /// `enabled` or `tag` changed. It agrees with the versions of the same
    /// meaning now.
    StateChanged(X, C),
    /// The server has the code with a different meaning. The code gets the
    /// state of an added code, or the state of a version with the same meaning.
    MeaningChanged(X, C),
}

/// For example, `Added(2025, A)`
impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CustomizedVocabulary => write!(f, "CustomizedVocabulary"),
            Self::NormalizedVocabulary => write!(f, "NormalizedVocabulary"),
            Self::DroppedVersion(x) => write!(f, "DroppedVersion({x})"),
            Self::Moved(x, c) => write!(f, "Moved({x}, {c})"),
            Self::Normalized(x, c) => write!(f, "Normalized({x}, {c})"),
            Self::Added(x, c) => write!(f, "Added({x}, {c})"),
            Self::Removed(x, c) => write!(f, "Removed({x}, {c})"),
            Self::Customized(x, c) => write!(f, "Customized({x}, {c})"),
            Self::StateChanged(x, c) => write!(f, "StateChanged({x}, {c})"),
            Self::MeaningChanged(x, c) => write!(f, "MeaningChanged({x}, {c})"),
        }
    }
}

pub type Changes = Vec<Change>;

impl Projection {
    pub fn flatten(&self) -> Flat {
        let mut flat = Flat::default();
        for (c, code) in &self.codes {
            for (i, m) in code.meanings.iter().enumerate() {
                let meaning = Meaning::Regular {
                    meaning: u32::try_from(i).expect("few meanings"),
                };
                for t in &m.terms {
                    for x in &t.versions {
                        let flat_code = FlatCode {
                            term: t.term.clone(),
                            status: t.status,
                            term_type: t.term_type,
                            state: m.state.clone(),
                            meaning,
                            concepts: self.link_infos(c, x),
                        };
                        flat.entry(x.clone())
                            .or_default()
                            .insert(c.clone(), flat_code);
                    }
                }
            }
            if let Some(m) = &code.custom {
                for x in &m.versions {
                    let flat_code = FlatCode {
                        term: m.term.clone(),
                        status: CodeStatus::Active,
                        term_type: None,
                        state: m.state.clone(),
                        meaning: Meaning::Custom,
                        concepts: self.link_infos(c, x),
                    };
                    flat.entry(x.clone())
                        .or_default()
                        .insert(c.clone(), flat_code);
                }
            }
        }
        flat
    }

    fn link_infos(&self, c: &C, x: &X) -> Map<K, LinkInfo> {
        self.concepts
            .iter()
            .filter_map(|(k, codes)| {
                let link = codes.get(c)?.iter().find(|g| g.versions.contains(x))?;
                Some((k.clone(), LinkInfo::of(link)))
            })
            .collect()
    }
}

impl Flat {
    /// Reverses `flatten`. Concepts without codes are lost. Fails if the
    /// custom versions of a code differ in their term or state (C4).
    pub fn unflatten(&self, voc: &Vocabulary) -> anyhow::Result<Projection> {
        let mut p = Projection {
            voc: voc.clone(),
            codes: Map::new(),
            concepts: Map::new(),
            unassigned: Map::new(),
        };
        let order = voc.version_ids();
        let mut meanings = Map::<&C, Vec<_>>::new();
        let mut customs = Map::<&C, CustomMeaning>::new();
        for x in &order {
            let Some(entries) = self.0.get(x) else {
                continue;
            };
            for (c, e) in entries {
                if e.meaning.is_custom() {
                    match customs.get_mut(c) {
                        Some(m) => {
                            anyhow::ensure!(
                                m.term == e.term && m.state == e.state,
                                "code {c}: custom versions with different terms or states (C4)"
                            );
                            m.versions.push(x.clone());
                        }
                        None => {
                            let m = CustomMeaning {
                                state: e.state.clone(),
                                term: e.term.clone(),
                                versions: vec![x.clone()],
                            };
                            customs.insert(c, m);
                        }
                    }
                } else {
                    let term = CodeTerm {
                        versions: vec![x.clone()],
                        term: e.term.clone(),
                        status: e.status,
                        term_type: e.term_type,
                    };
                    let meaning = CodeMeaning {
                        state: e.state.clone(),
                        terms: vec![term],
                    };
                    let key = (e.meaning, e.state.clone());
                    meanings.entry(c).or_default().push((key, meaning));
                }
                if e.concepts.is_empty() {
                    p.unassigned.entry(c.clone()).or_default().push(x.clone());
                }
                for (k, info) in &e.concepts {
                    let link = info.link(vec![x.clone()]);
                    let groups = p.concepts.entry(k.clone()).or_default();
                    add_link(groups.entry(c.clone()).or_default(), link, &order);
                }
            }
        }
        for (c, meanings) in meanings {
            p.codes.insert(c.clone(), Code::grouped(meanings, &order));
        }
        for (c, custom) in customs {
            p.codes.entry(c.clone()).or_default().custom = Some(custom);
        }
        Ok(p)
    }
}

/// Makes the vocabulary of `p` custom
fn customized(v: &V, mut p: Projection) -> anyhow::Result<Projection> {
    anyhow::ensure!(
        p.voc.versions.len() == 1,
        "the server has no vocabulary {v} anymore, and the mapping has several versions of it"
    );
    p.voc.custom = true;
    for v in &mut p.voc.versions {
        v.origin = VocabularyOrigin::Custom;
    }
    let order = p.voc.version_ids();
    for code in p.codes.values_mut() {
        let mut custom = Code {
            meanings: vec![],
            custom: code.custom.take(),
        };
        for m in std::mem::take(&mut code.meanings) {
            for t in m.terms {
                let added = CustomMeaning {
                    state: m.state.clone(),
                    term: t.term,
                    versions: t.versions,
                };
                custom.add_custom(added, &order);
            }
        }
        *code = custom;
    }
    for codes in p.concepts.values_mut() {
        for groups in codes.values_mut() {
            let mut custom = vec![];
            for g in std::mem::take(groups) {
                let link = LinkInfo::UNKNOWN.link(g.versions);
                add_link(&mut custom, link, &order);
            }
            *groups = custom;
        }
    }
    Ok(p)
}

/// Makes the custom vocabulary of `p` standard, as `voc2` on the server. The
/// vocabulary gets one version, [`UNKNOWN_VERSION`]. Its codes stay custom.
fn normalized(v: &V, p: Projection, voc2: &Vocabulary) -> anyhow::Result<Projection> {
    let [v1] = p.voc.versions.as_slice() else {
        anyhow::bail!("the custom vocabulary {v} that the server has has several versions");
    };
    let origin = voc2
        .versions
        .first()
        .ok_or_else(|| anyhow::anyhow!("the server has no version of {v}"))?
        .origin
        .clone();
    let x = X(UNKNOWN_VERSION.into());
    let voc = Vocabulary {
        description: None,
        custom: false,
        versions: vec![VocabularyVersionOrigin {
            version: x.clone(),
            origin,
        }],
    };
    let mut flat = p.flatten();
    if let Some(codes) = flat.remove(&v1.version) {
        flat.insert(x, codes);
    }
    flat.unflatten(&voc)
}

impl Mapping {
    /// A new concept gets its name from `new_concepts`
    fn insert_voc(&mut self, v: &V, p: Projection, new_concepts: &Concepts) {
        self.vocabularies.insert(v.clone(), p.voc);
        if !p.codes.is_empty() {
            self.codes.insert(v.clone(), p.codes);
        }
        for (k, codes) in p.concepts {
            let concept = self
                .concepts
                .entry(k)
                .or_insert_with_key(|k| new_concepts[k].without_codes());
            concept.codes.insert(v.clone(), codes);
        }
        if !p.unassigned.is_empty() {
            self.unassigned.insert(v.clone(), p.unassigned);
        }
    }
}

impl Concept {
    fn without_codes(&self) -> Self {
        Concept {
            name: self.name.clone(),
            codes: ConceptLinks::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Update,
    /// For [`migrate`]. A code that the server does not have stays as a custom
    /// code. The server can have none of the versions of the mapping.
    Migration,
}

/// Gives the mode for the vocabulary `v` in a remap in `mode`. The vocabularies
/// in `normalized` were custom (see [`normalized_vocabularies`]). They use
/// the mode of the migration.
fn vocabulary_mode(v: &V, mode: Mode, normalized: &Set<V>) -> Mode {
    if normalized.contains(v) {
        Mode::Migration
    } else {
        mode
    }
}

type Report = Map<V, Changes>;

pub fn remap(m1: &Mapping, m2: &Mapping) -> anyhow::Result<(Mapping, Report)> {
    remap_inner(m1, m2, Mode::Update)
}

/// The code that the UMLS gives to an atom that has no code in its source
const NO_CODE: &str = "NOCODE";

fn is_umls(voc: &Vocabulary) -> bool {
    voc.versions
        .iter()
        .any(|x| matches!(x.origin, VocabularyOrigin::Umls { .. }))
}

/// Removes the code [`NO_CODE`] from the UMLS vocabularies of `m`. Reports the
/// removal in each version.
fn without_no_code(m: &Mapping) -> (Mapping, Report) {
    let mut m = m.clone();
    let mut report = Report::new();
    let c = C(NO_CODE.into());
    for (v, voc) in m.vocabularies.iter() {
        if !is_umls(voc) {
            continue;
        }
        let Some(code) = m.codes.get_mut(v).and_then(|codes| codes.remove(&c)) else {
            continue;
        };
        let mut versions: Vec<X> = code.versions().cloned().collect();
        crate::model::sort_versions(&mut versions, &voc.version_ids());
        let changes = versions.into_iter().map(|x| Change::Removed(x, c.clone()));
        report.entry(v.clone()).or_default().extend(changes);
        for concept in m.concepts.values_mut() {
            if let Some(codes) = concept.codes.get_mut(v) {
                codes.remove(&c);
            }
        }
        if let Some(codes) = m.unassigned.get_mut(v) {
            codes.remove(&c);
        }
    }
    m.codes.retain(|_, codes| !codes.is_empty());
    for concept in m.concepts.values_mut() {
        concept.codes.prune();
    }
    m.unassigned.prune();
    (m, report)
}

/// Remaps a mapping in the migration to the format with vocabulary versions
pub fn migrate(m1: &Mapping, m2: &Mapping) -> anyhow::Result<(Mapping, Report)> {
    for (v, voc) in m2.vocabularies.iter() {
        anyhow::ensure!(
            !is_umls(voc)
                || !m2
                    .codes
                    .get(v)
                    .is_some_and(|codes| codes.contains_key(NO_CODE)),
            "the server has {v} {NO_CODE}"
        );
    }
    let (m1, mut report) = without_no_code(m1);
    let m1 = &m1;
    let mut m1_ = m1.clone();
    for (v, voc1) in m1.vocabularies.iter() {
        if voc1.custom {
            continue;
        }
        if let Some(voc2) = m2.vocabularies.get(v) {
            // add the versions of the server that are older than the versions
            // of the mapping, without codes. The remap fills them with the
            // codes of the concepts of the mapping.
            let older = older_versions(voc1, voc2);
            m1_.vocabularies.get_mut(v).unwrap().versions.extend(older);
        } else {
            // a vocabulary that the server does not have becomes custom
            m1_.insert_voc(v, customized(v, m1.project(v))?, &m1.concepts);
            report
                .entry(v.clone())
                .or_default()
                .push(Change::CustomizedVocabulary);
        }
    }
    // in a replaced version, a code that the server does not have becomes
    // custom. The remap can replace all versions of the mapping.
    let (m3, changes) = remap_inner(&m1_, m2, Mode::Migration)?;
    for (v, changes) in changes {
        report.entry(v).or_default().extend(changes);
    }
    // make sure that the mapping keeps all its codes
    let missing = missing_codes(m1, &m3);
    anyhow::ensure!(
        missing.is_empty(),
        "the migration is missing codes of the mapping: {}",
        missing.join(", ")
    );
    Ok((m3, report))
}

/// The versions of `voc2` that are older than all versions of `voc1` in `voc2`
fn older_versions(voc1: &Vocabulary, voc2: &Vocabulary) -> Vec<VocabularyVersionOrigin> {
    let in1 = |x: &X| voc1.versions.iter().any(|v| v.version == *x);
    match voc2.versions.iter().rposition(|v| in1(&v.version)) {
        Some(i) => voc2.versions[i + 1..].to_vec(),
        None => vec![],
    }
}

/// Makes the custom vocabularies of `m1` that `m2` has standard (see
/// [`normalized`]). Gives the changed mapping and the IDs of these
/// vocabularies.
fn normalized_vocabularies(m1: &Mapping, m2: &Mapping) -> anyhow::Result<(Mapping, Set<V>)> {
    let mut m = m1.clone();
    let mut vocs = Set::new();
    for (v, voc1) in m1.vocabularies.iter() {
        if let Some(voc2) = m2.vocabularies.get(v)
            && voc1.custom
        {
            m.insert_voc(v, normalized(v, m1.project(v), voc2)?, &m1.concepts);
            vocs.insert(v.clone());
        }
    }
    Ok((m, vocs))
}

// m1: the mapping, m2: the mapping of the server
// remap(m1, m2, mode):
//   m3 = m1 without codes, concepts without codes
//   for each custom vocabulary v of m1 that m2 has:
//     replace v in m1 by normalized(m1 projected to v)
//   mode(v) = vocabulary_mode(v, mode, these v)
//   for each vocabulary v of m1:
//     p1 = m1 projected to v
//     if v is custom:            p3 = p1
//     elif m2 has v:             p3 = remap_v(v, p1, m2 projected to v, mode(v))
//     else:                      fail
//     insert p3 into m3, new concepts named from m2
//   check_remap(m1, m2, m3, mode, these v), see `checks`
//
// The remap adopts the concepts of m2 that m1 does not have, see
// `RemapConcepts`.
fn remap_inner(m1: &Mapping, m2: &Mapping, mode: Mode) -> anyhow::Result<(Mapping, Report)> {
    let (m1, normalized) = normalized_vocabularies(m1, m2)?;
    let concepts1 = m1
        .concepts
        .iter()
        .map(|(k, concept)| (k.clone(), concept.without_codes()))
        .collect();
    let mut m3 = Mapping {
        format_version: m1.format_version,
        meta: m1.meta.clone(),
        vocabularies: Vocabularies::default(),
        codes: Codes::default(),
        concepts: Concepts(concepts1),
        unassigned: CodeVersions::default(),
    };
    let mapping: Set<K> = m1.concepts.keys().cloned().collect();
    let adopted = m2
        .concepts
        .keys()
        .filter(|k| !mapping.contains(*k))
        .cloned()
        .collect();
    let concepts = RemapConcepts { mapping, adopted };
    let mut report = Report::new();
    let vocs1: Map<_, _> = m1.vocabularies.iter().collect();
    for (v1, voc1) in vocs1 {
        let p1 = m1.project(v1);
        let mut changes = Changes::new();
        let p3 = if voc1.custom {
            p1
        } else {
            anyhow::ensure!(
                m2.vocabularies.contains_key(v1),
                "the server has no vocabulary {v1} anymore"
            );
            remap_v(
                v1,
                &p1,
                &m2.project(v1),
                &concepts,
                vocabulary_mode(v1, mode, &normalized),
                &mut changes,
            )?
        };
        if !changes.is_empty() {
            report.insert(v1.clone(), changes);
        }
        m3.insert_voc(v1, p3, &m2.concepts);
    }
    checks::check_remap(&m1, m2, &m3, mode, &normalized, &report)?;
    for v in normalized {
        report
            .entry(v.clone())
            .or_default()
            .insert(0, Change::NormalizedVocabulary);
    }
    Ok((m3, report))
}

/// The concepts of a remap
#[derive(Debug, Default)]
pub struct RemapConcepts {
    /// The concepts of the mapping
    pub mapping: Set<K>,
    /// Concepts that only the server has. The server has them for codes of
    /// the mapping that are in no concept of the mapping. The remap adds the
    /// other codes of these concepts as disabled codes.
    pub adopted: Set<K>,
}

impl RemapConcepts {
    fn in_mapping(&self, code: &FlatCode) -> bool {
        code.concepts.keys().any(|k| self.mapping.contains(k))
    }

    fn in_any(&self, code: &FlatCode) -> bool {
        self.in_mapping(code) || code.concepts.keys().any(|k| self.adopted.contains(k))
    }
}

// remap_v(v, p1, p2, mode):
//   check dropped versions
//   f1, f2 = flatten(p1), flatten(p2)                 # version → code → FlatCode
//   f3 = ∅                                            # version → code → Remapped
//   for each version x2 of p2:
//     s2 = f2[x2]
//     match reference(version_match(x2), mode):
//       Copy:                s1 = f1[x2];  s3 = copy(s1, s2)
//       From(x1, onMissing): s1 = f1[x1];  s3 = remap_from(s1, f2[x1], s2, onMissing, mode)
//     f3[x2] = s3
//     remember (x2, s1)
//   settle_states(f3)
//   for each (x2, s1): version_changes(x2, s1, f3[x2])
//   return unflatten(f3)
pub fn remap_v(
    v: &V,
    p1: &Projection,
    p2: &Projection,
    concepts: &RemapConcepts,
    mode: Mode,
    changes: &mut Changes,
) -> anyhow::Result<Projection> {
    check_dropped_versions(v, &p1.voc, &p2.voc, mode, changes)?;
    let f1 = p1.flatten();
    let f2 = p2.flatten();
    let empty = Map::<C, FlatCode>::new();
    let mut f3 = Flat::<Remapped>::default();
    // for each version, the codes of the mapping that the remap uses. The
    // changes after `settle_states` use them.
    let mut sources = vec![];
    for v2 in &p2.voc.versions {
        let x2 = &v2.version;
        let s2 = f2.get(x2).unwrap_or(&empty);
        let version_match = version_match(&p1.voc, &p2.voc, v2);
        let (s1, s3) = match reference(v, &p1.voc, v2, version_match, mode)? {
            Reference::Copy => {
                let s1 = f1.get(x2).unwrap_or(&empty);
                (s1, copy(v, x2, s1, s2, concepts)?)
            }
            Reference::From(x1, on_missing) => {
                let s1 = f1.get(&x1).unwrap_or(&empty);
                let s21 = f2.get(&x1).unwrap_or(&empty);
                (s1, remap_from(s1, s21, s2, on_missing, concepts, mode))
            }
        };
        sources.push((x2, s1));
        f3.insert(x2.clone(), s3);
    }
    settle_states(&p2.voc.version_ids(), &mut f3);
    for (x2, s1) in sources {
        version_changes(x2, s1, &f3[x2], changes);
    }
    let f3 = f3
        .into_iter()
        .filter(|(_, s3)| !s3.is_empty())
        .map(|(x, s3)| (x, s3.into_iter().map(|(c, e)| (c, e.code)).collect()))
        .collect();
    Flat::<FlatCode>(f3).unflatten(&p2.voc)
}

/// Checks the versions of the mapping that the server does not have now
fn check_dropped_versions(
    v: &V,
    voc1: &Vocabulary,
    voc2: &Vocabulary,
    mode: Mode,
    changes: &mut Changes,
) -> anyhow::Result<()> {
    // in2(x) is true if voc2 has version x
    let in2 = |x: &X| voc2.versions.iter().any(|v| v.version == *x);
    // voc1 and voc2 have a version in common
    let some_in2 = voc1.versions.iter().any(|v| in2(&v.version));
    for v1 in &voc1.versions {
        if in2(&v1.version) {
            continue;
        }
        anyhow::ensure!(
            mode == Mode::Migration,
            "the server has no version {} of {v} anymore",
            v1.version
        );
        anyhow::ensure!(
            !some_in2,
            "the server has no version {} of {v} anymore, but other versions of the mapping",
            v1.version
        );
        changes.push(Change::DroppedVersion(v1.version.clone()));
    }
    Ok(())
}

/// The relation of a version of the server to the versions of the mapping
enum VersionMatch {
    Same,
    OriginChanged,
    /// The latest older version of the mapping
    Parent(X),
    /// All versions of the mapping are newer
    Older,
    /// The mapping has no version of the server
    Disjoint,
}

// | condition                  | match         | e.g. m1: 2019, x2 |
// |----------------------------|---------------|-------------------|
// | x2 in m1, same origin      | Same          | 2019              |
// | x2 in m1, different origin | OriginChanged | 2019 (new rev.)   |
// | older x1 in m1             | Parent(x1)    | 2024              |
// | some x1 in m2              | Older         | 1998              |
// | otherwise                  | Disjoint      | 2024, no 2019     |
fn version_match(
    voc1: &Vocabulary,
    voc2: &Vocabulary,
    v2: &VocabularyVersionOrigin,
) -> VersionMatch {
    if let Some(v1) = voc1.versions.iter().find(|v| v.version == v2.version) {
        if v1.origin == v2.origin {
            VersionMatch::Same
        } else {
            VersionMatch::OriginChanged
        }
    } else {
        let in1 = |x: &X| voc1.versions.iter().any(|v| v.version == *x);
        let parent = voc2
            .versions
            .iter()
            .skip_while(|v| v.version != v2.version)
            .skip(1)
            .map(|v| &v.version)
            .find(|x| in1(x));
        if let Some(parent) = parent {
            VersionMatch::Parent(parent.clone())
        } else if voc2.versions.iter().any(|v| in1(&v.version)) {
            VersionMatch::Older
        } else {
            VersionMatch::Disjoint
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum OnMissing {
    Remove,
    Customize,
}

/// The source of the codes of a version of the server
enum Reference {
    /// Use the codes and concepts of the same version of the mapping
    Copy,
    /// Use the codes and concepts of the server, and the state of a version of
    /// the mapping
    From(X, OnMissing),
}

// | match         | Update            | Migration                                 |
// |---------------|-------------------|-------------------------------------------|
// | Same          | Copy              | Copy                                      |
// | OriginChanged | From(x2, Remove)  | From(x2, Customize)                       |
// | Parent(x1)    | From(x1, Remove)  | From(x1, Remove)                          |
// | Older         | fail              | fail (`migrate` adds them as Same)        |
// | Disjoint      | fail              | From(the only x1, Customize), else fail   |
fn reference(
    v: &V,
    voc1: &Vocabulary,
    v2: &VocabularyVersionOrigin,
    version_match: VersionMatch,
    mode: Mode,
) -> anyhow::Result<Reference> {
    use {Mode::*, VersionMatch::*};
    let x2 = &v2.version;
    Ok(match (version_match, mode) {
        (Same, _) => Reference::Copy,
        (OriginChanged, Update) => Reference::From(x2.clone(), OnMissing::Remove),
        (OriginChanged, Migration) => Reference::From(x2.clone(), OnMissing::Customize),
        (Parent(x1), _) => Reference::From(x1, OnMissing::Remove),
        (Older, _) => {
            anyhow::bail!("version {x2} of {v} is older than the versions of the mapping")
        }
        (Disjoint, Update) => anyhow::bail!("the server has none of the versions of {v}"),
        (Disjoint, Migration) => {
            anyhow::ensure!(
                voc1.versions.len() == 1,
                "the server has none of the {} versions of {v}",
                voc1.versions.len()
            );
            Reference::From(voc1.versions[0].version.clone(), OnMissing::Customize)
        }
    })
}

/// A code in a version of the remap
#[derive(Debug, Clone)]
struct Remapped {
    code: FlatCode,
    /// `enabled` and `tag` come from the mapping. They set the state of the
    /// meaning.
    kept: bool,
}

impl Remapped {
    fn kept(code: FlatCode) -> Self {
        Remapped { code, kept: true }
    }

    fn default_state(code: FlatCode, enabled: bool) -> Self {
        Remapped {
            code: FlatCode {
                state: MeaningState { enabled, tag: None },
                ..code
            },
            kept: false,
        }
    }
}

/// Copies the codes of the mapping. A regular code gets the meaning, term,
/// status, term type and link infos of the server. It is also in the adopted
/// concepts that the server gives. The codes that the server has in the
/// concepts of the remap are added as disabled codes. With the same origin, the
/// server has all regular codes of the mapping.
fn copy(
    v: &V,
    x: &X,
    s1: &Map<C, FlatCode>,
    s2: &Map<C, FlatCode>,
    concepts: &RemapConcepts,
) -> anyhow::Result<Map<C, Remapped>> {
    let mut s3 = Map::<C, Remapped>::new();
    for (c, a) in s1 {
        let mut code = a.clone();
        match s2.get(c) {
            _ if a.meaning.is_custom() => {}
            Some(b) => {
                code.meaning = b.meaning;
                code.term = b.term.clone();
                code.status = b.status;
                code.term_type = b.term_type;
                for (k, info) in code.concepts.iter_mut() {
                    if let Some(server) = b.concepts.get(k) {
                        *info = server.clone();
                    }
                }
                code.concepts.extend(
                    b.concepts
                        .iter()
                        .filter(|(k, _)| concepts.adopted.contains(*k))
                        .map(|(k, info)| (k.clone(), info.clone())),
                );
            }
            None => anyhow::bail!("{v} {c} is not in version {x} on the server anymore"),
        }
        s3.insert(c.clone(), Remapped::kept(code));
    }
    for (c, b) in s2 {
        if !s1.contains_key(c) && concepts.in_any(b) {
            s3.insert(c.clone(), Remapped::default_state(b.clone(), false));
        }
    }
    Ok(s3)
}

// | in m1               | in m2 | customize | remove |
// |---------------------|-------|-----------|--------|
// | n/a, normal, custom | yes   | normal    | normal |
// | normal              | no    | custom    | remove |
// | custom              | no    | custom    | custom |
//
// `s21` is the version of `s1` on the server. It gives the meanings of its
// codes. In a migration, the codes that are not in `s1` are added as disabled
// codes. The reason: mappings of the old format do not have all codes of their
// concepts, and these codes look the same as new codes of the server. Codes
// that are only in adopted concepts are added as disabled codes. A normalized
// code keeps its concepts and gets the concepts of the server.
fn remap_from(
    s1: &Map<C, FlatCode>,
    s21: &Map<C, FlatCode>,
    s2: &Map<C, FlatCode>,
    on_missing: OnMissing,
    concepts: &RemapConcepts,
    mode: Mode,
) -> Map<C, Remapped> {
    let in_concepts = |b: &FlatCode| concepts.in_mapping(b);
    let mut s3 = Map::<C, Remapped>::new();
    let codes: Set<&C> = s1.keys().chain(s2.keys()).collect();
    for c in codes {
        let remapped = match (s1.get(c), s2.get(c)) {
            (Some(a), Some(b)) => {
                // the codes database has the same meaning in the two versions.
                // If the server does not have the reference version, use the
                // meaning of the mapping.
                let same = s21.get(c).is_none_or(|a2| a2.meaning == b.meaning);
                if a.meaning.is_custom() || same {
                    let mut code = FlatCode {
                        state: a.state.clone(),
                        ..b.clone()
                    };
                    if a.meaning.is_custom() {
                        for (k, info) in &a.concepts {
                            code.concepts.entry(k.clone()).or_insert(info.clone());
                        }
                    }
                    Remapped::kept(code)
                } else {
                    Remapped::default_state(b.clone(), in_concepts(b))
                }
            }
            (None, Some(b)) => {
                Remapped::default_state(b.clone(), mode == Mode::Update && in_concepts(b))
            }
            (Some(a), None) if a.meaning.is_custom() => Remapped::kept(a.clone()),
            (Some(a), None) => match on_missing {
                OnMissing::Customize => Remapped::kept(a.customized()),
                OnMissing::Remove => continue,
            },
            (None, None) => unreachable!(),
        };
        s3.insert(c.clone(), remapped);
    }
    s3
}

/// Sets the state of each code that is not [`Remapped::kept`]. The code gets
/// the state of the latest kept version with the same meaning. If there is no
/// kept version, it gets the state of the latest version with the same
/// meaning. All custom versions of a code get one state from the kept
/// versions, because a code has one custom meaning (C4).
// settle_states(order, f3):                 # order: versions latest first
//   for each code c in f3:
//     classes = versions of c grouped by meaning, in order
//     for each class xs:
//       kept = the kept codes of xs
//       if xs is custom and kept not empty:
//         state = unified(kept)             # enabled = any, tags combined
//         for each x in xs: f3[x][c].state = state
//       else:
//         state = kept[0] if kept not empty else code of xs[0]
//         for each x in xs not kept: f3[x][c].state = state
fn settle_states(order: &[X], f3: &mut Flat<Remapped>) {
    // f3: X -> C -> Remapped
    let cs: Set<C> = f3.values().flat_map(|s| s.keys()).cloned().collect();
    for c in cs {
        let mut classes: Vec<(Meaning, Vec<&X>)> = vec![];
        for x in order {
            let Some(e) = f3.get(x).and_then(|s| s.get(&c)) else {
                continue;
            };
            let class = e.code.meaning;
            if let Some((_, xs)) = classes.iter_mut().find(|(k, _)| *k == class) {
                xs.push(x)
            } else {
                classes.push((class, vec![x]))
            }
        }
        for (meaning, xs) in classes {
            let codes: Vec<&Remapped> = xs.iter().map(|x| &f3[*x][&c]).collect();
            let kept: Vec<MeaningState> = codes
                .iter()
                .filter(|e| e.kept)
                .map(|e| e.code.state.clone())
                .collect();
            let (state, unify) = match kept.first() {
                Some(_) if meaning.is_custom() => (MeaningState::unified(&kept), true),
                Some(state) => (state.clone(), false),
                None => (codes[0].code.state.clone(), false),
            };
            for x in xs {
                let e = f3.get_mut(x).and_then(|s| s.get_mut(&c)).unwrap();
                if unify || !e.kept {
                    e.code.state = state.clone();
                }
            }
        }
    }
}

/// The changes between a version of the remap and its reference in the mapping
fn version_changes(x: &X, s1: &Map<C, FlatCode>, s3: &Map<C, Remapped>, changes: &mut Changes) {
    let codes: Set<&C> = s1.keys().chain(s3.keys()).collect();
    for c in codes {
        let change = |f: fn(X, C) -> Change| f(x.clone(), c.clone());
        let (a, e) = match (s1.get(c), s3.get(c)) {
            (Some(a), Some(e)) => (a, e),
            (None, Some(_)) => {
                changes.push(change(Change::Added));
                continue;
            }
            (Some(_), None) => {
                changes.push(change(Change::Removed));
                continue;
            }
            (None, None) => unreachable!(),
        };
        if !a.concepts.keys().eq(e.code.concepts.keys()) {
            changes.push(change(Change::Moved));
        }
        match (a.meaning.is_custom(), e.code.meaning.is_custom()) {
            (true, false) => changes.push(change(Change::Normalized)),
            (false, true) => changes.push(change(Change::Customized)),
            (false, false) if !e.kept => changes.push(change(Change::MeaningChanged)),
            _ => {}
        }
        if e.kept && a.state != e.code.state {
            changes.push(change(Change::StateChanged));
        }
    }
}

/// The codes of `m` that `m3` does not have in a version
fn missing_codes(m: &Mapping, m3: &Mapping) -> Vec<String> {
    let empty = Map::new();
    let mut missing = vec![];
    for (v, codes) in m.codes.iter() {
        let codes3 = m3.codes.get(v).unwrap_or(&empty);
        for c in codes.keys() {
            if !codes3.contains_key(c) {
                missing.push(format!("{v} {c}"));
            }
        }
    }
    missing.sort();
    missing
}

/// A concept of the mapping, as in the codes database
#[derive(Debug, Clone, Default)]
pub struct ServerConcept {
    pub name: String,
    pub codes: ConceptLinks,
}

/// The data of the codes database for a mapping
#[derive(Debug, Clone, Default)]
pub struct RemapInput {
    /// The vocabularies of the mapping that the server has, with the versions
    /// of the server
    pub vocabularies: Vocabularies,
    /// The concepts of the mapping that the database has in these vocabularies.
    /// Also the primary concepts of the codes of the mapping that are in none
    /// of these concepts.
    pub concepts: Map<K, ServerConcept>,
    /// The term and meaning of each code in each version of the code
    pub terms: Map<V, Map<C, Map<X, ServerTerm>>>,
    /// The codes of the mapping that can cause an adoption, but whose
    /// best-ranked terms are in more than one concept. The remap adopts none
    /// of these concepts.
    pub ambiguous: Map<V, Map<C, Set<X>>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServerTerm {
    pub term: String,
    pub meaning: u32,
    pub status: CodeStatus,
    pub term_type: Option<TermType>,
}

impl ServerTerm {
    fn new(
        term: String,
        meaning: i32,
        status: comap_codes::CodeStatus,
        term_type: Option<comap_codes::TermType>,
    ) -> Self {
        Self {
            term,
            meaning: u32::try_from(meaning).expect("meanings count from 0"),
            status: status.into(),
            term_type: term_type.map(TermType::from),
        }
    }
}

impl From<comap_codes::CodeStatus> for CodeStatus {
    fn from(status: comap_codes::CodeStatus) -> Self {
        use comap_codes::CodeStatus as S;
        match status {
            S::Active => Self::Active,
            S::Suppressible => Self::Suppressible,
            S::Obsolete => Self::Obsolete,
        }
    }
}

impl From<comap_codes::TermType> for TermType {
    fn from(term_type: comap_codes::TermType) -> Self {
        use comap_codes::TermType as T;
        match term_type {
            T::Abbreviation => Self::Abbreviation,
            T::Attribute => Self::Attribute,
            T::EntryTerm => Self::EntryTerm,
            T::Expanded => Self::Expanded,
            T::Hierarchical => Self::Hierarchical,
            T::Obsolete => Self::Obsolete,
            T::Other => Self::Other,
            T::Preferred => Self::Preferred,
            T::Synonym => Self::Synonym,
        }
    }
}

impl From<comap_codes::VocabularyOrigin> for VocabularyOrigin {
    fn from(origin: comap_codes::VocabularyOrigin) -> Self {
        match origin {
            comap_codes::VocabularyOrigin::Umls { version } => Self::Umls { release: version },
            comap_codes::VocabularyOrigin::NonUmls { revision, .. } => Self::NonUmls { revision },
        }
    }
}

/// The versions of the series, in their sequence
impl From<&[SeriesVocabulary]> for Vocabularies {
    fn from(vocabularies: &[SeriesVocabulary]) -> Self {
        let mut res = Vocabularies::default();
        for v in vocabularies {
            res.entry(V(v.series.0.clone()))
                .or_insert_with(|| Vocabulary {
                    description: None,
                    custom: false,
                    versions: vec![],
                })
                .versions
                .push(VocabularyVersionOrigin {
                    version: v.version.clone(),
                    origin: v.origin.clone().into(),
                });
        }
        res
    }
}

fn series_vocabularies(resolved: &[SeriesVocabulary], voc_id: &V) -> Vec<SeriesVocabulary> {
    resolved
        .iter()
        .filter(|v| *v.series == **voc_id)
        .cloned()
        .collect()
}

/// All versions in the database of the vocabularies of the mapping
async fn server_vocabularies(
    codes_conn: &mut CodesConn,
    mapping: &Mapping,
) -> anyhow::Result<Vec<SeriesVocabulary>> {
    let series: Vec<SeriesName> = mapping
        .vocabularies
        .keys()
        .map(|id| SeriesName(id.0.clone()))
        .collect();
    if series.is_empty() {
        return Ok(vec![]);
    }
    codes_conn.resolve_vocabularies(&series).await
}

/// Tells if the vocabularies of the mapping are the same as in the database
pub async fn vocabularies_up_to_date(
    codes_conn: &mut CodesConn,
    mapping: &Mapping,
) -> anyhow::Result<bool> {
    let server = Vocabularies::from(&*server_vocabularies(codes_conn, mapping).await?);
    Ok(vocabulary_updates(&mapping.vocabularies, &server).is_empty())
}

impl RemapInput {
    /// Loads the data of the codes database for the vocabularies, concepts and
    /// codes of the mapping
    pub async fn load(codes_conn: &mut CodesConn, mapping: &Mapping) -> anyhow::Result<Self> {
        let resolved = server_vocabularies(codes_conn, mapping).await?;
        let mut input = RemapInput {
            vocabularies: Vocabularies::from(&*resolved),
            ..Default::default()
        };
        if resolved.is_empty() {
            return Ok(input);
        }

        let cuis: Vec<String> = mapping.concepts.keys().map(|id| id.to_string()).collect();
        input.add_concepts(codes_conn, &cuis, &resolved).await?;

        for (voc_id, codes) in mapping.codes.iter() {
            let vocabularies = series_vocabularies(&resolved, voc_id);
            if vocabularies.is_empty() {
                continue;
            }
            let codes: Vec<String> = codes.keys().map(|id| id.to_string()).collect();
            for (code, versions) in codes_conn.cuis_for_codes(&codes, &vocabularies).await? {
                let terms = input
                    .terms
                    .entry(voc_id.clone())
                    .or_default()
                    .entry(C(code))
                    .or_default();
                for v in versions {
                    let term = ServerTerm::new(v.term, v.meaning, v.status, v.term_type);
                    terms.insert(v.version, term);
                }
            }
        }

        let (adopted, ambiguous) = input
            .adopted_concepts(codes_conn, mapping, &resolved)
            .await?;
        input.ambiguous = ambiguous;
        input.add_concepts(codes_conn, &adopted, &resolved).await?;
        Ok(input)
    }

    /// Adds the concepts with their codes and terms
    async fn add_concepts(
        &mut self,
        codes_conn: &mut CodesConn,
        cuis: &[String],
        resolved: &[SeriesVocabulary],
    ) -> anyhow::Result<()> {
        let names = codes_conn.preferred_names(cuis).await?;
        for code in codes_conn.concept_codes(cuis, resolved).await? {
            let voc_id = V(code.series.0);
            let order = self.vocabularies[&voc_id].version_ids();
            let concept =
                self.concepts
                    .entry(K(code.cui.clone()))
                    .or_insert_with(|| ServerConcept {
                        name: names.get(&code.cui).cloned().unwrap_or_default(),
                        codes: ConceptLinks::default(),
                    });
            let code_id = C(code.code);
            for l in code.links {
                let link = ConceptLink {
                    versions: vec![l.version],
                    term: l.term,
                    term_type: l.term_type.map(TermType::from),
                    retired: l.retired,
                };
                concept.codes.add(&voc_id, &code_id, link, &order);
            }
            let terms = self
                .terms
                .entry(voc_id)
                .or_default()
                .entry(code_id)
                .or_default();
            for v in code.versions {
                let term = ServerTerm::new(v.term, v.meaning, v.status, v.term_type);
                terms.insert(v.version, term);
            }
        }
        Ok(())
    }

    /// Finds the concepts to adopt. These are the primary concepts of the codes
    /// of `mapping`, in the versions where a code is regular, enabled and in no
    /// concept of `self.concepts`. The concepts of `mapping` are not included.
    /// Also finds the codes that have no primary concept because of a tie. In a
    /// version that `mapping` does not have, a code is enabled if it is
    /// enabled in a version.
    async fn adopted_concepts(
        &self,
        codes_conn: &mut CodesConn,
        mapping: &Mapping,
        resolved: &[SeriesVocabulary],
    ) -> anyhow::Result<(Vec<String>, Map<V, Map<C, Set<X>>>)> {
        let mut adopted = Set::new();
        let mut ambiguous = Map::<V, Map<C, Set<X>>>::new();
        for (voc_id, codes) in mapping.codes.iter() {
            let vocabularies = series_vocabularies(resolved, voc_id);
            let Some(terms) = self.terms.get(voc_id) else {
                continue;
            };
            let mapping_versions = mapping
                .vocabularies
                .get(voc_id)
                .map(|v| v.version_ids())
                .unwrap_or_default();
            let adoptable = |code: &Code, x: &X| match code.state_at(x) {
                Some(state) => state.enabled && code.meaning_at(x).is_some(),
                None => !mapping_versions.contains(x) && code.states().any(|s| s.enabled),
            };
            let unassigned: Set<(&C, &X)> = codes
                .iter()
                .filter_map(|(c, code)| Some((c, code, terms.get(c)?)))
                .flat_map(|(c, code, versions)| {
                    versions
                        .keys()
                        .filter(move |x| adoptable(code, x))
                        .map(move |x| (c, x))
                })
                .filter(|(c, x)| {
                    !self
                        .concepts
                        .values()
                        .any(|k| k.codes.get_versions(voc_id, c).contains(x))
                })
                .collect();
            let codes: Vec<String> = unassigned
                .iter()
                .map(|(c, _)| c.to_string())
                .collect::<Set<_>>()
                .into_iter()
                .collect();
            for primary in codes_conn.primary_concepts(&codes, &vocabularies).await? {
                let c = C(primary.code);
                if !unassigned.contains(&(&c, &primary.version)) {
                    continue;
                }
                match primary.primary {
                    Primary::Concept { cui, .. } => {
                        if !mapping.concepts.contains_key(&K(cui.clone())) {
                            adopted.insert(cui);
                        }
                    }
                    Primary::Tied => {
                        ambiguous
                            .entry(voc_id.clone())
                            .or_default()
                            .entry(c)
                            .or_default()
                            .insert(primary.version);
                    }
                }
            }
        }
        Ok((adopted.into_iter().collect(), ambiguous))
    }

    /// Makes a mapping from the codes and concepts, in the versions of the
    /// server. All codes are enabled. A code is in the concepts that have it.
    /// In the other versions, the code has no concept.
    pub fn reference(&self, mapping: &Mapping) -> Mapping {
        let mut reference = Mapping {
            format_version: mapping.format_version,
            meta: mapping.meta.clone(),
            vocabularies: self.vocabularies.clone(),
            codes: Codes::default(),
            concepts: Concepts::default(),
            unassigned: CodeVersions::default(),
        };
        for (voc_id, voc) in self.vocabularies.iter() {
            let order = voc.version_ids();
            for (code_id, terms) in self.terms.get(voc_id).into_iter().flatten() {
                let meanings = order.iter().filter_map(|x| {
                    let t = terms.get(x)?;
                    let term = CodeTerm {
                        versions: vec![x.clone()],
                        term: t.term.clone(),
                        status: t.status,
                        term_type: t.term_type,
                    };
                    Some((t.meaning, CodeMeaning::new(term)))
                });
                let code = Code::grouped(meanings, &order);
                if code.meanings.is_empty() {
                    continue;
                }
                reference
                    .codes
                    .entry(voc_id.clone())
                    .or_default()
                    .insert(code_id.clone(), code);
            }
        }
        for (concept_id, concept) in &self.concepts {
            let name = if concept.name.is_empty() {
                None
            } else {
                Some(concept.name.clone())
            };
            let concept = Concept {
                name,
                codes: concept.codes.clone(),
            };
            reference.concepts.insert(concept_id.clone(), concept);
        }
        reference.unassigned = reference.orphans();
        reference
    }

    /// Remaps `mapping` to the versions of the server. Gives the changes.
    pub fn remap(&self, mapping: &Mapping, mode: Mode) -> anyhow::Result<(Mapping, RemapReport)> {
        let reference = self.reference(mapping);
        let (remapped, changes) = match mode {
            Mode::Update => remap(mapping, &reference)?,
            Mode::Migration => migrate(mapping, &reference)?,
        };
        let mut updates = vocabulary_updates(&mapping.vocabularies, &self.vocabularies);
        for update in &mut updates {
            if let VocabularyUpdate::Removed { voc_id } = update {
                *update = VocabularyUpdate::Customized {
                    voc_id: voc_id.clone(),
                };
            }
        }
        let mut report = RemapReport::new(updates, &changes);
        report.ambiguous = self.ambiguous_unassigned(&remapped);
        Ok((remapped, report))
    }

    /// The ambiguous codes, in the versions where they have no concept in
    /// `remapped`
    fn ambiguous_unassigned(&self, remapped: &Mapping) -> Vec<CodeInVersions> {
        let mut result = vec![];
        for (voc_id, codes) in &self.ambiguous {
            let Some(unassigned) = remapped.unassigned.get(voc_id) else {
                continue;
            };
            let order = self.vocabularies[voc_id].version_ids();
            for (code_id, xs) in codes {
                let Some(unassigned) = unassigned.get(code_id) else {
                    continue;
                };
                let versions: Vec<X> = order
                    .iter()
                    .filter(|x| xs.contains(*x) && unassigned.contains(*x))
                    .cloned()
                    .collect();
                if !versions.is_empty() {
                    result.push(CodeInVersions {
                        voc_id: voc_id.clone(),
                        code_id: code_id.clone(),
                        versions,
                    });
                }
            }
        }
        result
    }
}

/// A change on the server of a vocabulary of a mapping
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VocabularyUpdate {
    Added {
        #[serde(rename = "vocId")]
        voc_id: V,
        version: X,
    },
    Dropped {
        #[serde(rename = "vocId")]
        voc_id: V,
        version: X,
    },
    Origin {
        #[serde(rename = "vocId")]
        voc_id: V,
        version: X,
        from: VocabularyOrigin,
        to: VocabularyOrigin,
    },
    /// The server does not have a version of the vocabulary now
    Removed {
        #[serde(rename = "vocId")]
        voc_id: V,
    },
    /// The server does not have a version of the vocabulary now. The
    /// vocabulary is custom now.
    Customized {
        #[serde(rename = "vocId")]
        voc_id: V,
    },
    /// The vocabulary is custom in the mapping. The server has it. The
    /// vocabulary is standard now.
    Normalized {
        #[serde(rename = "vocId")]
        voc_id: V,
    },
}

/// A code in some versions, with the latest version first
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CodeInVersions {
    pub voc_id: V,
    pub code_id: C,
    pub versions: Vec<X>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RemapReport {
    pub updates: Vec<VocabularyUpdate>,
    /// The code is custom in the mapping. The database has it now.
    pub normalized: Vec<CodeInVersions>,
    /// The database has the code. The mapping does not have it.
    pub added: Vec<CodeInVersions>,
    /// The code is regular in the mapping. The database does not have it now.
    pub removed: Vec<CodeInVersions>,
    /// The code is regular in the mapping. The database does not have it now.
    /// The code is custom now.
    pub customized: Vec<CodeInVersions>,
    /// The mapping and the database have the code in different concepts
    pub moved: Vec<CodeInVersions>,
    /// Versions where `enabled` or `tag` changed. They agree with the versions
    /// of the same meaning now.
    pub state_changed: Vec<CodeInVersions>,
    /// The database has the code with a different meaning
    pub meaning_changed: Vec<CodeInVersions>,
    /// The code has no concept. Its best-ranked terms are in more than one
    /// concept, so the remap adopts none of them. This is not a change.
    pub ambiguous: Vec<CodeInVersions>,
}

fn format_origin(origin: &VocabularyOrigin) -> String {
    match origin {
        VocabularyOrigin::Umls { release } => format!("UMLS {release}"),
        VocabularyOrigin::NonUmls { revision: 0 } => "no revision".into(),
        VocabularyOrigin::NonUmls { revision } => format!("revision {revision}"),
        VocabularyOrigin::Custom => "custom".into(),
    }
}

/// The same as `formatVocabularyUpdate` in the frontend, for example
/// `ICD10 +2024`
impl std::fmt::Display for VocabularyUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Added { voc_id, version } => write!(f, "{voc_id} +{version}"),
            Self::Dropped { voc_id, version } => write!(f, "{voc_id} −{version}"),
            Self::Origin {
                voc_id,
                version,
                from,
                to,
            } => write!(
                f,
                "{voc_id} {version} ({} → {})",
                format_origin(from),
                format_origin(to)
            ),
            Self::Removed { voc_id } => write!(f, "{voc_id} removed"),
            Self::Customized { voc_id } => write!(f, "{voc_id} standard → custom"),
            Self::Normalized { voc_id } => write!(f, "{voc_id} custom → standard"),
        }
    }
}
impl std::fmt::Display for CodeInVersions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let versions: Vec<&str> = self.versions.iter().map(|v| v.as_str()).collect();
        write!(
            f,
            "{} {} ({})",
            self.voc_id,
            self.code_id,
            versions.join(", ")
        )
    }
}

impl RemapReport {
    /// `updates` contains the removed vocabularies and versions
    fn new(updates: Vec<VocabularyUpdate>, changes: &Map<V, Changes>) -> Self {
        type Versions = Map<(V, C), Vec<X>>;
        let mut normalized = Versions::new();
        let mut added = Versions::new();
        let mut removed = Versions::new();
        let mut customized = Versions::new();
        let mut moved = Versions::new();
        let mut state_changed = Versions::new();
        let mut meaning_changed = Versions::new();
        for (voc_id, changes) in changes {
            for change in changes {
                let (codes, x, c) = match change {
                    Change::CustomizedVocabulary
                    | Change::NormalizedVocabulary
                    | Change::DroppedVersion(_) => continue,
                    Change::Normalized(x, c) => (&mut normalized, x, c),
                    Change::Added(x, c) => (&mut added, x, c),
                    Change::Removed(x, c) => (&mut removed, x, c),
                    Change::Customized(x, c) => (&mut customized, x, c),
                    Change::Moved(x, c) => (&mut moved, x, c),
                    Change::StateChanged(x, c) => (&mut state_changed, x, c),
                    Change::MeaningChanged(x, c) => (&mut meaning_changed, x, c),
                };
                codes
                    .entry((voc_id.clone(), c.clone()))
                    .or_default()
                    .push(x.clone());
            }
        }
        let codes = |codes: Versions| {
            codes
                .into_iter()
                .map(|((voc_id, code_id), versions)| CodeInVersions {
                    voc_id,
                    code_id,
                    versions,
                })
                .collect()
        };
        RemapReport {
            updates,
            normalized: codes(normalized),
            added: codes(added),
            removed: codes(removed),
            customized: codes(customized),
            moved: codes(moved),
            state_changed: codes(state_changed),
            meaning_changed: codes(meaning_changed),
            ambiguous: vec![],
        }
    }

    /// Tells if there are no changes. `ambiguous` is not a change.
    pub fn is_empty(&self) -> bool {
        *self
            == RemapReport {
                ambiguous: self.ambiguous.clone(),
                ..RemapReport::default()
            }
    }

    /// For example, `Remap ICD10 +2019, ICD10 −1998`
    pub fn summary(&self) -> String {
        let updates: Vec<String> = self.updates.iter().map(|u| u.to_string()).collect();
        if updates.is_empty() {
            "Remap".into()
        } else {
            format!("Remap {}", updates.join(", "))
        }
    }

    /// The summary, then one line for each change
    pub fn revision_summary(&self) -> String {
        let lines = self.lines();
        if lines.is_empty() {
            self.summary()
        } else {
            format!("{}\n\n{}", self.summary(), lines.join("\n"))
        }
    }

    /// One line for each change
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![];
        let codes = [
            ("no longer available, removed", &self.removed),
            ("no longer available, now custom", &self.customized),
            ("now regular, previously custom", &self.normalized),
            ("added", &self.added),
            ("changed concepts", &self.moved),
            ("changed meaning", &self.meaning_changed),
            ("changed enabled or tag", &self.state_changed),
            (
                "unassigned, its best terms are in several concepts",
                &self.ambiguous,
            ),
        ];
        for (what, codes) in codes {
            lines.extend(codes.iter().map(|c| format!("{c}: {what}")));
        }
        lines
    }
}

/// Gives the changes on the server for each vocabulary of the mapping. A custom
/// vocabulary changes only if `server` has it.
pub fn vocabulary_updates(mapping: &Vocabularies, server: &Vocabularies) -> Vec<VocabularyUpdate> {
    let mut vocs: Vec<_> = mapping.iter().collect();
    vocs.sort_by_key(|(voc_id, _)| *voc_id);
    let mut updates = vec![];
    for (voc_id, from) in vocs {
        if from.custom {
            if server.contains_key(voc_id) {
                updates.push(VocabularyUpdate::Normalized {
                    voc_id: voc_id.clone(),
                });
            }
            continue;
        }
        let Some(to) = server.get(voc_id) else {
            updates.push(VocabularyUpdate::Removed {
                voc_id: voc_id.clone(),
            });
            continue;
        };
        for v in &to.versions {
            match from.versions.iter().find(|old| old.version == v.version) {
                None => updates.push(VocabularyUpdate::Added {
                    voc_id: voc_id.clone(),
                    version: v.version.clone(),
                }),
                Some(old) if old.origin != v.origin => updates.push(VocabularyUpdate::Origin {
                    voc_id: voc_id.clone(),
                    version: v.version.clone(),
                    from: old.origin.clone(),
                    to: v.origin.clone(),
                }),
                Some(_) => {}
            }
        }
        for old in &from.versions {
            if !to.versions.iter().any(|v| v.version == old.version) {
                updates.push(VocabularyUpdate::Dropped {
                    voc_id: voc_id.clone(),
                    version: old.version.clone(),
                });
            }
        }
    }
    updates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DataMeta, VersionV2, VocabularyOrigin, VocabularyVersionOrigin};

    fn version(x: &str) -> X {
        X(x.into())
    }

    fn code(c: &str) -> C {
        C(c.into())
    }

    fn concept(k: &str) -> K {
        K(k.into())
    }

    fn voc_id(v: &str) -> V {
        V(v.into())
    }

    fn voc(versions: &[(&str, u32)]) -> Vocabulary {
        Vocabulary {
            description: None,
            custom: false,
            versions: versions
                .iter()
                .map(|(x, revision)| VocabularyVersionOrigin {
                    version: version(x),
                    origin: VocabularyOrigin::NonUmls {
                        revision: *revision,
                    },
                })
                .collect(),
        }
    }

    fn mapping() -> Mapping {
        Mapping {
            format_version: VersionV2::V2,
            meta: DataMeta {
                allowed_tags: vec![],
                ignore_term_types: vec![],
                ignore_semantic_types: vec![],
                include_descendants: false,
            },
            vocabularies: Vocabularies::default(),
            codes: Codes::default(),
            concepts: Concepts::default(),
            unassigned: CodeVersions::default(),
        }
    }

    fn unnamed() -> Concept {
        Concept {
            name: None,
            codes: ConceptLinks::default(),
        }
    }

    fn insert(m: &mut Mapping, v: &str, p: &Projection) {
        let concepts = p.concepts.keys().map(|k| (k.clone(), unnamed())).collect();
        m.insert_voc(&voc_id(v), p.clone(), &Concepts(concepts));
    }

    fn check(p: &Projection) {
        let mut m = mapping();
        insert(&mut m, "ICD10", p);
        m.check().unwrap();
    }

    fn meaning0(custom: bool) -> Meaning {
        if custom {
            Meaning::Custom
        } else {
            Meaning::Regular { meaning: 0 }
        }
    }

    fn code_meaning(versions: &[&str], term: &str, enabled: bool) -> CodeMeaning {
        let versions = versions.iter().map(|x| version(x)).collect();
        CodeMeaning {
            state: MeaningState { enabled, tag: None },
            terms: vec![CodeTerm::new(term.into(), versions)],
        }
    }

    fn tagged(mut meaning: CodeMeaning, t: &str) -> CodeMeaning {
        meaning.state.tag = tag(t);
        meaning
    }

    fn custom_code(versions: &[&str], term: &str, enabled: bool) -> Code {
        let versions = versions.iter().map(|x| version(x)).collect();
        Code {
            meanings: vec![],
            custom: Some(CustomMeaning {
                state: MeaningState { enabled, tag: None },
                term: term.into(),
                versions,
            }),
        }
    }

    fn tag(tag: &str) -> Option<Tag> {
        Some(Tag(tag.into()))
    }

    fn links(codes: &[(&str, &[&str])]) -> Map<C, Vec<X>> {
        let mut links = Map::new();
        for (c, versions) in codes {
            links.insert(code(c), versions.iter().map(|x| version(x)).collect());
        }
        links
    }

    /// Puts each code in one group, with no term type
    fn concept_links(codes: &[(&str, &[&str])]) -> Map<C, Vec<ConceptLink>> {
        links(codes)
            .into_iter()
            .map(|(c, versions)| {
                let link = LinkInfo::UNKNOWN.link(versions);
                (c, vec![link])
            })
            .collect()
    }

    /// Concept → code → versions
    type ConceptCodes<'a> = [(&'a str, &'a [(&'a str, &'a [&'a str])])];

    /// In `codes`, a code with more than one term occurs once for each term.
    /// All terms have one regular meaning.
    fn projection(
        voc: Vocabulary,
        codes: &[(&str, CodeMeaning)],
        concepts: &ConceptCodes,
        unassigned: &[(&str, &[&str])],
    ) -> Projection {
        let keyed: Vec<_> = codes.iter().map(|(c, m)| (*c, 0, m.clone())).collect();
        projection_keyed(voc, &keyed, concepts, unassigned)
    }

    /// The meanings of a code with the same key are one meaning
    fn projection_keyed(
        voc: Vocabulary,
        codes: &[(&str, u32, CodeMeaning)],
        concepts: &ConceptCodes,
        unassigned: &[(&str, &[&str])],
    ) -> Projection {
        let mut p = Projection {
            voc,
            codes: Map::new(),
            concepts: Map::new(),
            unassigned: links(unassigned),
        };
        let order = p.voc.version_ids();
        let mut meanings: Map<C, Vec<(u32, CodeMeaning)>> = Map::new();
        for (c, key, meaning) in codes {
            let key = *key;
            meanings
                .entry(code(c))
                .or_default()
                .push((key, meaning.clone()));
        }
        for (c, meanings) in meanings {
            p.codes.insert(c, Code::grouped(meanings, &order));
        }
        for (k, codes) in concepts {
            p.concepts.insert(concept(k), concept_links(codes));
        }
        p
    }

    fn empty(voc: Vocabulary) -> Projection {
        projection(voc, &[], &[], &[])
    }

    fn old(x: &str, revision: u32) -> Projection {
        let mut p = projection(
            voc(&[(x, revision)]),
            &[
                ("A", code_meaning(&[x], "a", false)),
                ("R", code_meaning(&[x], "r", true)),
                ("U", code_meaning(&[x], "u", true)),
            ],
            &[("K", &[("A", &[x]), ("R", &[x]), ("X", &[x]), ("Y", &[x])])],
            &[("U", &[x])],
        );
        p.codes.insert(code("X"), custom_code(&[x], "x", true));
        p.codes.insert(code("Y"), custom_code(&[x], "y", false));
        p
    }

    fn old_2019() -> Projection {
        old("2019", 1)
    }

    fn flat_code(term: &str, enabled: bool, custom: bool, concepts: &[&str]) -> FlatCode {
        FlatCode {
            term: term.into(),
            status: CodeStatus::Active,
            term_type: None,
            state: MeaningState { enabled, tag: None },
            meaning: meaning0(custom),
            concepts: concepts
                .iter()
                .map(|k| (concept(k), LinkInfo::UNKNOWN))
                .collect(),
        }
    }

    fn flat(versions: &[(&str, &[(&str, FlatCode)])]) -> Flat {
        let versions = versions.iter().map(|(x, entries)| {
            let entries = entries.iter().map(|(c, e)| (code(c), e.clone())).collect();
            (version(x), entries)
        });
        Flat(versions.collect())
    }

    fn run_with(
        p1: &Projection,
        p2: &Projection,
        concepts: &[&str],
        mode: Mode,
        changes: &mut Changes,
    ) -> Projection {
        check(p1);
        let concepts = RemapConcepts {
            mapping: concepts.iter().map(|k| concept(k)).collect(),
            adopted: Set::new(),
        };
        let p3 = remap_v(&voc_id("ICD10"), p1, p2, &concepts, mode, changes).unwrap();
        check(&p3);
        p3
    }

    fn run(
        p1: &Projection,
        p2: &Projection,
        concepts: &[&str],
        changes: &mut Changes,
    ) -> Projection {
        run_with(p1, p2, concepts, Mode::Update, changes)
    }

    #[test]
    fn flatten_unflatten() {
        let p = old_2019();
        let f = flat(&[(
            "2019",
            &[
                ("A", flat_code("a", false, false, &["K"])),
                ("R", flat_code("r", true, false, &["K"])),
                ("U", flat_code("u", true, false, &[])),
                ("X", flat_code("x", true, true, &["K"])),
                ("Y", flat_code("y", false, true, &["K"])),
            ],
        )]);
        assert_eq!(p.flatten(), f);
        assert_eq!(f.unflatten(&p.voc).unwrap(), p);
    }

    #[test]
    fn copy() {
        let m1 = old_2019();
        let x: &[&str] = &["2019"];
        let m2 = projection(
            m1.voc.clone(),
            &[
                ("A", code_meaning(x, "a", true)),
                ("R", code_meaning(x, "r", true)),
                ("U", code_meaning(x, "u", true)),
            ],
            &[("K", &[("A", x), ("R", x)])],
            &[("U", x)],
        );
        let mut changes = Changes::new();
        assert_eq!(run(&m1, &m2, &["K"], &mut changes), m1);
        assert!(changes.is_empty());
    }

    #[test]
    fn copy_fails_without_a_regular_code_of_the_mapping() {
        let m1 = old_2019();
        let m2 = empty(m1.voc.clone());
        let concepts = RemapConcepts {
            mapping: Set::from([concept("K")]),
            adopted: Set::new(),
        };
        let p3 = remap_v(
            &voc_id("ICD10"),
            &m1,
            &m2,
            &concepts,
            Mode::Update,
            &mut Changes::new(),
        );
        assert!(p3.is_err());
    }

    #[test]
    fn copy_adds_missing_codes_of_the_concepts_disabled() {
        let m1 = old_2019();
        let x: &[&str] = &["2019"];
        let m2 = projection(
            m1.voc.clone(),
            &[
                ("A", code_meaning(x, "a db", true)),
                ("N", code_meaning(x, "n", true)),
                ("N2", code_meaning(x, "n2", true)),
                ("N3", code_meaning(x, "n3", true)),
                ("R", code_meaning(x, "r", true)),
                ("U", code_meaning(x, "u", true)),
                ("Y", code_meaning(x, "y db", true)),
            ],
            &[
                ("K", &[("N", x), ("R", x), ("Y", x)]),
                ("K2", &[("A", x), ("N2", x)]),
            ],
            &[("N3", x), ("U", x)],
        );
        let mut changes = Changes::new();
        let m3 = run(&m1, &m2, &["K"], &mut changes);
        let mut expected = m1.flatten();
        let s3 = expected.get_mut(&version("2019")).unwrap();
        // A gets the term of the server. The custom code Y keeps its term.
        s3.get_mut(&code("A")).unwrap().term = "a db".into();
        s3.insert(code("N"), flat_code("n", false, false, &["K"]));
        assert_eq!(m3.flatten(), expected);
        assert_eq!(changes, [Change::Added(version("2019"), code("N"))]);
    }

    #[test]
    fn new_version() {
        let m1 = old_2019();
        let x: &[&str] = &["2024"];
        let m2 = projection(
            voc(&[("2024", 1), ("2019", 1)]),
            &[
                ("A", code_meaning(&["2024", "2019"], "a", true)),
                ("N", code_meaning(x, "n", true)),
                ("N2", code_meaning(x, "n2", true)),
                ("R", code_meaning(&["2019"], "r", true)),
                ("U", code_meaning(&["2024", "2019"], "u", true)),
                ("Y", code_meaning(x, "y db", true)),
            ],
            &[
                (
                    "K",
                    &[("A", &["2019"]), ("N", x), ("R", &["2019"]), ("Y", x)],
                ),
                ("K2", &[("A", x), ("N2", x)]),
            ],
            &[("U", &["2024", "2019"])],
        );
        let mut changes = Changes::new();
        let m3 = run(&m1, &m2, &["K"], &mut changes);
        let mut expected = m1.flatten();
        expected.extend(flat(&[(
            "2024",
            &[
                ("A", flat_code("a", false, false, &["K2"])),
                ("N", flat_code("n", true, false, &["K"])),
                ("N2", flat_code("n2", false, false, &["K2"])),
                ("U", flat_code("u", true, false, &[])),
                ("X", flat_code("x", true, true, &["K"])),
                ("Y", flat_code("y db", false, false, &["K"])),
            ],
        )]));
        assert_eq!(m3.flatten(), expected);
        let change = |f: fn(X, C) -> Change, c: &str| f(version("2024"), code(c));
        assert_eq!(
            changes,
            [
                change(Change::Moved, "A"),
                change(Change::Added, "N"),
                change(Change::Added, "N2"),
                change(Change::Removed, "R"),
                change(Change::Normalized, "Y"),
            ]
        );
    }

    #[test]
    fn migration_keeps_codes_of_a_replaced_version_as_custom() {
        let m1 = old("unknown", 0);
        let m2 = projection(
            voc(&[("2019", 1)]),
            &[("A", code_meaning(&["2019"], "a", true))],
            &[("K", &[("A", &["2019"])])],
            &[],
        );
        let mut changes = Changes::new();
        let m3 = run_with(&m1, &m2, &["K"], Mode::Migration, &mut changes);
        assert_eq!(
            m3.flatten(),
            flat(&[(
                "2019",
                &[
                    ("A", flat_code("a", false, false, &["K"])),
                    ("R", flat_code("r", true, true, &["K"])),
                    ("U", flat_code("u", true, true, &[])),
                    ("X", flat_code("x", true, true, &["K"])),
                    ("Y", flat_code("y", false, true, &["K"])),
                ],
            )])
        );
        let customized = |c: &str| Change::Customized(version("2019"), code(c));
        assert_eq!(
            changes,
            [
                Change::DroppedVersion(version("unknown")),
                customized("R"),
                customized("U"),
            ]
        );
    }

    #[test]
    fn migration_keeps_codes_of_a_new_revision_as_custom() {
        let m1 = old_2019();
        let m2 = empty(voc(&[("2019", 2)]));
        let mut changes = Changes::new();
        let m3 = run_with(&m1, &m2, &["K"], Mode::Migration, &mut changes);
        assert_eq!(m3.codes.len(), 5);
        assert!(
            m3.flatten()[&version("2019")]
                .values()
                .all(|e| e.meaning.is_custom())
        );

        let m3 = run(&m1, &m2, &["K"], &mut Changes::new());
        assert_eq!(m3.codes.len(), 2);
    }

    fn umls_voc(release: &str) -> Vocabulary {
        Vocabulary {
            versions: vec![VocabularyVersionOrigin {
                version: version(release),
                origin: VocabularyOrigin::Umls {
                    release: release.into(),
                },
            }],
            ..voc(&[])
        }
    }

    fn snm(release: &str, codes: &[&str]) -> Mapping {
        let x: &[&str] = &[release];
        let meanings: Vec<_> = codes
            .iter()
            .map(|c| (*c, code_meaning(x, &c.to_lowercase(), true)))
            .collect();
        let links: Vec<(&str, &[&str])> = codes.iter().map(|c| (*c, x)).collect();
        let p = projection(umls_voc(release), &meanings, &[("K", &links)], &[]);
        let mut m = mapping();
        insert(&mut m, "SNM", &p);
        m
    }

    #[test]
    fn migration_removes_no_code() {
        let m1 = snm("2025AB", &["A", "NOCODE"]);
        let removed = [Change::Removed(version("2025AB"), code(NO_CODE))];
        let remapped = [
            migrate(&m1, &snm("2025AB", &["A"])),
            migrate(&m1, &snm("2026AA", &["A"])),
        ];
        for (m3, report) in remapped.into_iter().map(Result::unwrap) {
            m3.check().unwrap();
            assert_eq!(
                m3.codes[&voc_id("SNM")].keys().collect::<Vec<_>>(),
                [&code("A")]
            );
            assert!(
                m3.concepts
                    .values()
                    .all(|k| !k.codes[&voc_id("SNM")].contains_key(NO_CODE))
            );
            assert_eq!(report[&voc_id("SNM")][..1], removed);
        }
    }

    #[test]
    fn migration_keeps_no_code_of_a_non_umls_vocabulary() {
        let mut m1 = mapping();
        let x: &[&str] = &["2019"];
        let p = projection(
            voc(&[("2019", 1)]),
            &[("NOCODE", code_meaning(x, "n", true))],
            &[("K", &[("NOCODE", x)])],
            &[],
        );
        insert(&mut m1, "ICD10", &p);
        let (m3, report) = migrate(&m1, &m1).unwrap();
        assert_eq!(m3, m1);
        assert!(report.is_empty());
    }

    #[test]
    fn migration_fails_if_the_server_has_no_code() {
        let m1 = snm("2025AB", &["A"]);
        assert!(migrate(&m1, &snm("2025AB", &["A", "NOCODE"])).is_err());
    }

    #[test]
    fn migration_adds_older_versions() {
        let mut m1 = mapping();
        insert(&mut m1, "ICD10", &old_2019());
        let server = |r_meaning: u32| {
            let x: &[&str] = &["1998"];
            let p2 = projection_keyed(
                voc(&[("2019", 1), ("1998", 1)]),
                &[
                    ("A", 0, code_meaning(&["2019"], "a", true)),
                    ("N", 0, code_meaning(x, "n", true)),
                    ("R", 0, code_meaning(&["2019"], "r", true)),
                    ("R", r_meaning, code_meaning(x, "r", true)),
                    ("U", 0, code_meaning(&["2019", "1998"], "u", true)),
                ],
                &[("K", &[("A", &["2019"]), ("N", x), ("R", &["2019", "1998"])])],
                &[("U", &["2019", "1998"])],
            );
            let mut m2 = mapping();
            insert(&mut m2, "ICD10", &p2);
            m2
        };
        let (m3, report) = migrate(&m1, &server(0)).unwrap();
        m3.check().unwrap();
        let mut expected = old_2019().flatten();
        expected.extend(flat(&[(
            "1998",
            &[
                ("N", flat_code("n", false, false, &["K"])),
                ("R", flat_code("r", true, false, &["K"])),
            ],
        )]));
        assert_eq!(m3.project(&voc_id("ICD10")).flatten(), expected);
        let added = |c: &str| Change::Added(version("1998"), code(c));
        assert_eq!(
            report,
            Map::from([(voc_id("ICD10"), vec![added("N"), added("R")])])
        );

        // with a different meaning, R in 1998 does not get the state of 2019
        let (m3, _) = migrate(&m1, &server(1)).unwrap();
        let f3 = m3.project(&voc_id("ICD10")).flatten();
        assert!(!f3[&version("1998")][&code("R")].state.enabled);
    }

    fn flat_meaning(meaning: u32, code: FlatCode) -> FlatCode {
        FlatCode {
            meaning: Meaning::Regular { meaning },
            ..code
        }
    }

    #[test]
    fn changed_meaning_is_not_taken_over() {
        let narrow = tagged(code_meaning(&["2019"], "a", false), "narrow");
        let m1 = projection(
            voc(&[("2019", 1)]),
            &[("A", narrow.clone())],
            &[("K", &[("A", &["2019"])])],
            &[],
        );
        let m2 = projection_keyed(
            voc(&[("2024", 1), ("2019", 1)]),
            &[
                ("A", 1, code_meaning(&["2024"], "a", true)),
                ("A", 0, code_meaning(&["2019"], "a", true)),
            ],
            &[("K", &[("A", &["2024", "2019"])])],
            &[],
        );
        let mut changes = Changes::new();
        let m3 = run(&m1, &m2, &["K"], &mut changes);
        // the meanings in their sequence in the code, with the latest first
        let a = FlatCode {
            state: MeaningState {
                enabled: false,
                tag: tag("narrow"),
            },
            ..flat_meaning(1, flat_code("a", false, false, &["K"]))
        };
        assert_eq!(
            m3.flatten(),
            flat(&[
                ("2024", &[("A", flat_code("a", true, false, &["K"]))]),
                ("2019", &[("A", a)]),
            ])
        );
        assert_eq!(
            changes,
            [Change::MeaningChanged(version("2024"), code("A"))]
        );
    }

    #[test]
    fn keeps_states_of_versions_of_the_same_meaning() {
        // temporary meanings of a migration
        let possible = tagged(code_meaning(&["2019"], "a", false), "possible");
        let narrow = tagged(code_meaning(&["1998"], "a", true), "narrow");
        let m1 = projection_keyed(
            voc(&[("2019", 1), ("1998", 1)]),
            &[("A", 0, possible.clone()), ("A", 1, narrow.clone())],
            &[("K", &[("A", &["2019", "1998"])])],
            &[],
        );
        let m2 = projection(
            m1.voc.clone(),
            &[("A", code_meaning(&["2019", "1998"], "a", true))],
            &[("K", &[("A", &["2019", "1998"])])],
            &[],
        );
        let mut changes = Changes::new();
        let m3 = run(&m1, &m2, &["K"], &mut changes);
        assert_eq!(m3.codes[&code("A")].meanings, [possible, narrow]);
        assert_eq!(changes, []);
    }

    #[test]
    fn added_version_gets_state_of_latest_kept() {
        let m1 = projection_keyed(
            voc(&[("2024", 1), ("2019", 1), ("1998", 1)]),
            &[
                (
                    "A",
                    0,
                    tagged(code_meaning(&["2019"], "a", false), "possible"),
                ),
                ("A", 1, tagged(code_meaning(&["1998"], "a", true), "narrow")),
            ],
            &[("K", &[("A", &["2019", "1998"])])],
            &[],
        );
        let m2 = projection(
            m1.voc.clone(),
            &[("A", code_meaning(&["2024", "2019", "1998"], "a", true))],
            &[("K", &[("A", &["2024", "2019", "1998"])])],
            &[],
        );
        let mut changes = Changes::new();
        let m3 = run(&m1, &m2, &["K"], &mut changes);
        assert_eq!(
            m3.codes[&code("A")].meanings,
            [
                tagged(code_meaning(&["2024", "2019"], "a", false), "possible"),
                tagged(code_meaning(&["1998"], "a", true), "narrow"),
            ]
        );
        assert_eq!(changes, [Change::Added(version("2024"), code("A"))]);
    }

    #[test]
    fn keeps_tag() {
        let narrow = tagged(code_meaning(&["2019"], "a", true), "narrow");
        let m1 = projection(
            voc(&[("2019", 1)]),
            &[("A", narrow)],
            &[("K", &[("A", &["2019"])])],
            &[],
        );
        let x: &[&str] = &["2024"];
        let m2 = projection(
            voc(&[("2024", 1), ("2019", 1)]),
            &[
                ("A", code_meaning(&["2024", "2019"], "a", true)),
                ("N", code_meaning(x, "n", true)),
            ],
            &[("K", &[("A", &["2024", "2019"]), ("N", x)])],
            &[],
        );
        let mut changes = Changes::new();
        let m3 = run(&m1, &m2, &["K"], &mut changes);
        let a = FlatCode {
            state: MeaningState {
                enabled: true,
                tag: tag("narrow"),
            },
            ..flat_code("a", true, false, &["K"])
        };
        let mut expected = m1.flatten();
        expected.extend(flat(&[(
            "2024",
            &[("A", a), ("N", flat_code("n", true, false, &["K"]))],
        )]));
        assert_eq!(m3.flatten(), expected);
        assert_eq!(changes, [Change::Added(version("2024"), code("N"))]);
    }

    #[test]
    fn references() {
        let voc1 = voc(&[("2019", 1), ("1998", 1)]);
        let x = |x: &str| version(x);
        let reference_of = |voc1: &Vocabulary, voc2: &Vocabulary, i: usize, mode: Mode| {
            let v2 = &voc2.versions[i];
            let version_match = version_match(voc1, voc2, v2);
            reference(&voc_id("ICD10"), voc1, v2, version_match, mode).map(|r| match r {
                Reference::Copy => None,
                Reference::From(x1, on_missing) => Some((x1, on_missing)),
            })
        };
        let voc2 = voc(&[("2024", 1), ("2019", 2), ("2010", 1), ("1998", 1)]);
        let of = |i: usize, mode: Mode| reference_of(&voc1, &voc2, i, mode).unwrap();
        assert_eq!(of(0, Mode::Update), Some((x("2019"), OnMissing::Remove)));
        assert_eq!(of(1, Mode::Update), Some((x("2019"), OnMissing::Remove)));
        assert_eq!(
            of(1, Mode::Migration),
            Some((x("2019"), OnMissing::Customize))
        );
        assert_eq!(of(2, Mode::Update), Some((x("1998"), OnMissing::Remove)));
        assert_eq!(of(3, Mode::Update), None);

        let voc2 = voc(&[("1998", 1), ("1990", 1)]);
        assert!(reference_of(&voc1, &voc2, 1, Mode::Update).is_err());
        assert!(reference_of(&voc1, &voc2, 1, Mode::Migration).is_err());

        let voc2 = voc(&[("2024", 1)]);
        assert!(reference_of(&voc1, &voc2, 0, Mode::Update).is_err());
        assert!(reference_of(&voc1, &voc2, 0, Mode::Migration).is_err());
        let voc1 = voc(&[("2019", 1)]);
        assert!(reference_of(&voc1, &voc2, 0, Mode::Update).is_err());
        assert_eq!(
            reference_of(&voc1, &voc2, 0, Mode::Migration).unwrap(),
            Some((x("2019"), OnMissing::Customize))
        );
    }

    #[test]
    fn fails_when_the_server_dropped_one_of_several_versions() {
        let m1 = empty(voc(&[("2019", 1), ("1998", 1)]));
        let m2 = empty(voc(&[("2024", 1), ("2019", 1)]));
        for mode in [Mode::Update, Mode::Migration] {
            assert!(
                remap_v(
                    &voc_id("ICD10"),
                    &m1,
                    &m2,
                    &RemapConcepts::default(),
                    mode,
                    &mut Changes::new()
                )
                .is_err()
            );
        }
    }

    #[test]
    fn missing_vocabulary_with_several_versions_fails() {
        let p = empty(voc(&[("2019", 1), ("1998", 1)]));
        assert!(super::customized(&voc_id("ICD10"), p).is_err());
    }

    #[test]
    fn fails_without_a_version_of_the_mapping_unless_migration() {
        let m1 = old_2019();
        let m2 = empty(voc(&[("2024", 1)]));
        assert!(
            remap_v(
                &voc_id("ICD10"),
                &m1,
                &m2,
                &RemapConcepts::default(),
                Mode::Update,
                &mut Changes::new()
            )
            .is_err()
        );
    }

    #[test]
    fn vocabularies() {
        let custom = Vocabulary {
            description: None,
            custom: true,
            versions: vec![VocabularyVersionOrigin {
                version: version("1"),
                origin: VocabularyOrigin::Custom,
            }],
        };
        let mut custom = projection(custom, &[], &[("K", &[("W1", &["1"])])], &[]);
        custom
            .codes
            .insert(code("W1"), custom_code(&["1"], "w", true));
        let gone = projection(
            voc(&[("2019", 1)]),
            &[("G", code_meaning(&["2019"], "g", true))],
            &[("K3", &[("G", &["2019"])])],
            &[],
        );
        let icd10 = old_2019();
        let mut expected = mapping();
        insert(&mut expected, "ICD10", &icd10);
        insert(&mut expected, "W", &custom);
        let mut m1 = expected.clone();
        insert(&mut m1, "GONE", &gone);
        let mut m2 = mapping();
        insert(&mut m2, "ICD10", &icd10);
        m1.check().unwrap();
        assert!(remap(&m1, &m2).is_err());

        let kept = Vocabulary {
            description: None,
            custom: true,
            versions: vec![VocabularyVersionOrigin {
                version: version("2019"),
                origin: VocabularyOrigin::Custom,
            }],
        };
        let mut kept = projection(kept, &[], &[("K3", &[("G", &["2019"])])], &[]);
        kept.codes
            .insert(code("G"), custom_code(&["2019"], "g", true));
        insert(&mut expected, "GONE", &kept);
        let report = Map::from([(voc_id("GONE"), vec![Change::CustomizedVocabulary])]);
        expected.check().unwrap();
        assert_eq!(migrate(&m1, &m2).unwrap(), (expected, report));
    }

    #[test]
    fn normalizes_a_custom_vocabulary_of_the_server() {
        let custom = Vocabulary {
            description: Some("w".into()),
            custom: true,
            versions: vec![VocabularyVersionOrigin {
                version: version("1"),
                origin: VocabularyOrigin::Custom,
            }],
        };
        let x: &[&str] = &["1"];
        let mut p1 = projection(custom, &[], &[("K", &[("A", x), ("Z", x)])], &[("U", x)]);
        p1.codes.insert(code("A"), custom_code(x, "a", true));
        p1.codes.insert(code("Z"), custom_code(x, "z", true));
        p1.codes.insert(code("U"), custom_code(x, "u", false));
        let mut m1 = mapping();
        insert(&mut m1, "W", &p1);
        m1.check().unwrap();
        let x2: &[&str] = &["2026"];
        let p2 = projection(
            voc(&[("2026", 1)]),
            &[("A", code_meaning(x2, "a db", true))],
            &[("K", &[("A", x2)])],
            &[],
        );
        let mut m2 = mapping();
        insert(&mut m2, "W", &p2);

        let remapped = [migrate(&m1, &m2).unwrap(), remap(&m1, &m2).unwrap()];
        assert_eq!(remapped[0], remapped[1]);
        let (m3, report) = remapped.into_iter().next().unwrap();
        m3.check().unwrap();
        assert_eq!(m3.vocabularies[&voc_id("W")], p2.voc);
        assert_eq!(
            m3.project(&voc_id("W")).flatten(),
            flat(&[(
                "2026",
                &[
                    ("A", flat_code("a db", true, false, &["K"])),
                    ("U", flat_code("u", false, true, &[])),
                    ("Z", flat_code("z", true, true, &["K"])),
                ],
            )])
        );
        assert_eq!(
            report,
            Map::from([(
                voc_id("W"),
                vec![
                    Change::NormalizedVocabulary,
                    Change::DroppedVersion(version(UNKNOWN_VERSION)),
                    Change::Normalized(version("2026"), code("A")),
                ]
            )])
        );

        assert_eq!(
            vocabulary_updates(&m1.vocabularies, &m2.vocabularies),
            [VocabularyUpdate::Normalized {
                voc_id: voc_id("W")
            }]
        );
    }

    #[test]
    fn check_remap() {
        let mut m1 = mapping();
        insert(
            &mut m1,
            "ICD10",
            &projection(voc(&[("2019", 1)]), &[], &[], &[]),
        );
        let new = projection(
            voc(&[("2019", 1)]),
            &[("N", code_meaning(&["2019"], "n", true))],
            &[("K2", &[("N", &["2019"])])],
            &[],
        );
        let mut m2 = mapping();
        insert(&mut m2, "ICD10", &new);
        let (m3, report) = remap(&m1, &m2).unwrap();
        let check = |m3: &Mapping| {
            checks::check_remap(&m1, &m2, m3, Mode::Update, &Set::new(), &report)
                .map_err(|e| e.to_string())
        };
        assert_eq!(check(&m3), Ok(()));
        assert_eq!(
            check(&m1).unwrap_err(),
            "the remap is wrong: concepts of the server missing: K2; \
             codes of the server missing: ICD10 N; ICD10 N (2019) missing; \
             report of ICD10: [\"Added(2019, N)\"] instead of []"
        );
    }

    #[test]
    fn new_concept_from_reference() {
        let k2 = Concept {
            name: Some("k2".into()),
            ..unnamed()
        };
        let m1_voc = old_2019();
        let m2_voc = projection(
            voc(&[("2019", 2)]),
            &[("A", code_meaning(&["2019"], "a", true))],
            &[("K2", &[("A", &["2019"])])],
            &[],
        );
        let mut m1 = mapping();
        insert(&mut m1, "ICD10", &m1_voc);
        let mut m2 = mapping();
        m2.concepts.insert(concept("K2"), k2.clone());
        insert(&mut m2, "ICD10", &m2_voc);
        let (m3, _) = remap(&m1, &m2).unwrap();
        m3.check().unwrap();
        assert_eq!(m3.concepts[&concept("K2")].name, k2.name);
        assert!(m3.concepts.contains_key(&concept("K")));
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;
    use crate::model::{DataMeta, VersionV2};

    const ICD10: &str = "ICD10";

    fn vv(versions: &[&str]) -> Vec<X> {
        versions.iter().map(|v| X(v.to_string())).collect()
    }

    fn vocabularies(versions: &[&str]) -> Vocabularies {
        let voc = Vocabulary {
            description: None,
            custom: false,
            versions: vv(versions)
                .into_iter()
                .map(|version| VocabularyVersionOrigin {
                    version,
                    origin: VocabularyOrigin::NonUmls { revision: 1 },
                })
                .collect(),
        };
        Vocabularies(Map::from([(V(ICD10.into()), voc)]))
    }

    fn links(codes: &[(&str, &[&str])]) -> CodeVersions {
        if codes.is_empty() {
            return CodeVersions::default();
        }
        CodeVersions(Map::from([(
            V(ICD10.into()),
            codes
                .iter()
                .map(|(id, versions)| (C(id.to_string()), vv(versions)))
                .collect(),
        )]))
    }

    fn code(id: &str, versions: &[&str], custom: bool) -> (C, Code) {
        let term = format!("term {id}");
        let code = if custom {
            Code {
                meanings: vec![],
                custom: Some(CustomMeaning::new(term, vv(versions))),
            }
        } else {
            Code {
                meanings: vec![CodeMeaning::new(CodeTerm::new(term, vv(versions)))],
                custom: None,
            }
        };
        (C(id.into()), code)
    }

    /// In 1998: A00 is in K, B00 has no concept, X00 is custom and in K
    fn current() -> Mapping {
        let concept = Concept {
            name: Some("k".into()),
            codes: concept_links(&[("A00", &["1998"]), ("X00", &["1998"])]),
        };
        let mapping = Mapping {
            format_version: VersionV2::V2,
            meta: DataMeta {
                allowed_tags: vec![],
                ignore_term_types: vec![],
                ignore_semantic_types: vec![],
                include_descendants: false,
            },
            vocabularies: vocabularies(&["1998"]),
            codes: Codes(Map::from([(
                V(ICD10.into()),
                Map::from([
                    code("A00", &["1998"], false),
                    code("B00", &["1998"], false),
                    code("X00", &["1998"], true),
                ]),
            )])),
            concepts: Concepts(Map::from([(K("K".into()), concept)])),
            unassigned: links(&[("B00", &["1998"])]),
        };
        mapping.check().unwrap();
        mapping
    }

    /// The database has 2019 and 1998. `concept` contains the codes of K.
    /// `codes` contains the terms of the codes of the mapping.
    fn input(concept: &[(&str, &[&str])], codes: &[(&str, &[&str])]) -> RemapInput {
        let terms = concept
            .iter()
            .chain(codes)
            .map(|(id, versions)| {
                let terms = vv(versions)
                    .into_iter()
                    .map(|x| (x, server_term(&format!("term {id}"), 0)))
                    .collect();
                (C(id.to_string()), terms)
            })
            .collect();
        let server_concept = ServerConcept {
            name: "k".into(),
            codes: concept_links(concept),
        };
        RemapInput {
            vocabularies: vocabularies(&["2019", "1998"]),
            concepts: Map::from([(K("K".into()), server_concept)]),
            terms: Map::from([(V(ICD10.into()), terms)]),
            ambiguous: Map::new(),
        }
    }

    fn server_term(term: &str, meaning: i32) -> ServerTerm {
        ServerTerm::new(term.into(), meaning, comap_codes::CodeStatus::Active, None)
    }

    /// Puts each code in one group, with no term type
    fn concept_links(codes: &[(&str, &[&str])]) -> ConceptLinks {
        ConceptLinks(Map::from([(
            V(ICD10.into()),
            codes
                .iter()
                .map(|(id, versions)| {
                    let link = LinkInfo::UNKNOWN.link(vv(versions));
                    (C(id.to_string()), vec![link])
                })
                .collect(),
        )]))
    }

    fn in_versions(code_id: &str, versions: &[&str]) -> CodeInVersions {
        CodeInVersions {
            voc_id: V(ICD10.into()),
            code_id: C(code_id.into()),
            versions: vv(versions),
        }
    }

    #[test]
    fn reference_has_the_codes_of_the_database() {
        let input = input(
            &[("A00", &["2019", "1998"]), ("A01", &["2019"])],
            &[("B00", &["2019", "1998"]), ("A01", &["2019", "1998"])],
        );
        let reference = input.reference(&current());
        reference.check().unwrap();
        assert_eq!(reference.vocabularies, input.vocabularies);
        assert_eq!(
            reference.concepts[&K("K".into())].codes.code_versions(),
            links(&[("A00", &["2019", "1998"]), ("A01", &["2019"])])
        );
        assert_eq!(
            reference.unassigned,
            links(&[("B00", &["2019", "1998"]), ("A01", &["1998"])])
        );
    }

    #[test]
    fn reference_has_the_meanings_of_the_database() {
        let mut input = input(&[("A00", &["2019", "1998"])], &[]);
        let terms = &mut input.terms.get_mut(&V(ICD10.into())).unwrap();
        terms
            .get_mut(&C("A00".into()))
            .unwrap()
            .get_mut(&X("2019".into()))
            .unwrap()
            .meaning = 1;
        let reference = input.reference(&current());
        reference.check().unwrap();
        let meanings = &reference.codes[ICD10]["A00"].meanings;
        let versions: Vec<Vec<X>> = meanings
            .iter()
            .map(|m| m.versions().cloned().collect())
            .collect();
        assert_eq!(versions, [vv(&["2019"]), vv(&["1998"])]);
    }

    #[test]
    fn remap_to_a_new_version() {
        // A00 stays. A01 is new in K. B00 is removed. X00 is in the database.
        let input = input(
            &[("A00", &["2019", "1998"]), ("A01", &["2019"])],
            &[("B00", &["1998"]), ("X00", &["2019"])],
        );
        let (remapped, report) = input.remap(&current(), Mode::Update).unwrap();
        remapped.check().unwrap();
        assert_eq!(remapped.vocabularies, input.vocabularies);
        assert_eq!(
            report,
            RemapReport {
                updates: vec![VocabularyUpdate::Added {
                    voc_id: V(ICD10.into()),
                    version: X("2019".into()),
                }],
                normalized: vec![in_versions("X00", &["2019"])],
                added: vec![in_versions("A01", &["2019"])],
                removed: vec![in_versions("B00", &["2019"])],
                customized: vec![],
                moved: vec![],
                state_changed: vec![],
                meaning_changed: vec![],
                ambiguous: vec![],
            }
        );
        assert_eq!(report.summary(), "Remap ICD10 +2019");
        assert_eq!(
            report.lines(),
            [
                "ICD10 B00 (2019): no longer available, removed",
                "ICD10 X00 (2019): now regular, previously custom",
                "ICD10 A01 (2019): added",
            ]
        );
        assert_eq!(
            report.revision_summary(),
            "Remap ICD10 +2019\n\n\
             ICD10 B00 (2019): no longer available, removed\n\
             ICD10 X00 (2019): now regular, previously custom\n\
             ICD10 A01 (2019): added"
        );
    }

    #[test]
    fn remap_without_changes() {
        let mut input = input(&[("A00", &["1998"])], &[("B00", &["1998"])]);
        input.vocabularies = vocabularies(&["1998"]);
        let (remapped, report) = input.remap(&current(), Mode::Update).unwrap();
        assert_eq!(remapped, current());
        assert!(report.is_empty());
    }

    #[test]
    fn remap_reports_ambiguous() {
        let mut input = input(&[("A00", &["1998"])], &[("B00", &["1998"])]);
        input.vocabularies = vocabularies(&["1998"]);
        input.ambiguous = Map::from([(
            V(ICD10.into()),
            Map::from([
                (C("A00".into()), Set::from([X("1998".into())])),
                (C("B00".into()), Set::from([X("1998".into())])),
            ]),
        )]);
        let (remapped, report) = input.remap(&current(), Mode::Update).unwrap();
        assert_eq!(remapped, current());
        // A00 is in K
        assert_eq!(report.ambiguous, vec![in_versions("B00", &["1998"])]);
        assert!(report.is_empty());
        assert_eq!(
            report.lines(),
            ["ICD10 B00 (1998): unassigned, its best terms are in several concepts"]
        );
    }

    /// An example in `tests/fixtures/remap`
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Case {
        description: String,
        /// Use [`migrate`] for the remap, not [`remap`]
        #[serde(default)]
        migration: bool,
        #[serde(default)]
        changes: Map<String, Vec<String>>,
        error: Option<String>,
    }

    type Outcome = Result<(Mapping, Map<String, Vec<String>>), String>;

    impl Case {
        fn outcome(&self) -> Result<Map<String, Vec<String>>, String> {
            match &self.error {
                Some(error) => Err(error.clone()),
                None => Ok(self.changes.clone()),
            }
        }

        fn toml(&self, outcome: &Outcome) -> String {
            let quoted = |s: &str| toml::Value::String(s.into()).to_string();
            let mut out = format!("description = \"\"\"\n{}\"\"\"\n", self.description);
            if self.migration {
                out.push_str("migration = true\n");
            }
            match outcome {
                Ok((_, changes)) if !changes.is_empty() => {
                    out.push_str("\n[changes]\n");
                    for (v, changes) in changes {
                        out.push_str(&format!("{v} = [\n"));
                        for change in changes {
                            out.push_str(&format!("    {},\n", quoted(change)));
                        }
                        out.push_str("]\n");
                    }
                }
                Ok(_) => {}
                Err(error) => out.push_str(&format!("error = {}\n", quoted(error))),
            }
            out
        }
    }

    /// If `UPDATE_FIXTURES` is set, writes the results of the remaps to the
    /// examples. It does not compare them.
    #[test]
    fn fixtures() {
        let update = std::env::var_os("UPDATE_FIXTURES").is_some();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/remap");
        let mut dirs: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        assert!(!dirs.is_empty());
        for dir in dirs {
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
            let mapping = |f: &str| -> Mapping { serde_json::from_str(&read(f)).unwrap() };
            let case: Case = toml::from_str(&read("case.toml")).unwrap();
            let run = if case.migration { migrate } else { remap };
            let outcome: Outcome = match run(&mapping("m1.json"), &mapping("m2.json")) {
                Ok((m3, report)) => Ok((
                    m3,
                    report
                        .into_iter()
                        .map(|(v, cs)| (v.to_string(), cs.iter().map(|c| c.to_string()).collect()))
                        .collect(),
                )),
                Err(err) => Err(err.to_string()),
            };
            let m3_path = dir.join("m3.json");
            if update {
                match &outcome {
                    Ok((m3, _)) => {
                        let json = serde_json::to_string_pretty(m3).unwrap();
                        std::fs::write(&m3_path, json + "\n").unwrap();
                    }
                    Err(_) if m3_path.exists() => std::fs::remove_file(&m3_path).unwrap(),
                    Err(_) => {}
                }
                std::fs::write(dir.join("case.toml"), case.toml(&outcome)).unwrap();
                continue;
            }
            match outcome {
                Ok((m3, changes)) => {
                    assert_eq!(m3, mapping("m3.json"), "{name}");
                    assert_eq!(Ok(changes), case.outcome(), "{name}");
                }
                Err(error) => {
                    assert_eq!(Err(error), case.outcome(), "{name}");
                    assert!(!m3_path.exists(), "{name}");
                }
            }
        }
    }
}
