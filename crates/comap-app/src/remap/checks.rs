//! The remap result against the mapping and the server
//!
//! - m1: the mapping. If m2 has a custom vocabulary of the mapping, this
//!   vocabulary is standard in m1. It has one version, `unknown`, and its codes
//!   are custom ([`super::normalized`]).
//! - m2: the server reference, [`super::RemapInput::reference`]
//! - m3: the remap result
//!
//! For a code c of vocabulary v in version x of mapping m:
//!
//! - `meaning(m, v, c, x)`: the meaning of c whose terms have x
//! - `state(m, v, c, x)`: (enabled, tag) of that meaning
//! - `links(m, v, c, x)`: { k | x ∈ m.concepts[k].codes[v][c] }
//! - `X(m, v)`: the versions of v in m
//!
//! - `K1 = concepts(m1)`
//! - `adopted = concepts(m2) \ K1`
//!
//! Concepts are compared by ID only, name and definition are not significant.
//!
//! Each version x2 of the server is remapped from its reference in m1
//! ([`super::reference`]): `Copy` takes the codes of x2 in m1, `From(x1, on_missing)`
//! those of x1 for their state. Below, `s1`, `s21`, `s2` and `s3` are the codes of
//! the reference in m1, the reference on the server, x2 on the server and x2 in m3.
//!
//! ```text
//! normalized: these formerly custom vocabularies, remapped as in the migration
//! (`mode(v)`, see [`super::vocabulary_mode`])
//!
//! check_remap(m1, m2, m3, mode, normalized, report):
//!   require m3.check()
//!   check_vocabularies(m1, m2, m3, mode)        # 1
//!   check_concepts(m1, m2, m3)                  # 2
//!   check_server_codes(m2, m3)                  # 4  per code
//!   for v standard in m1, x2 in X(m2, v):
//!     check_kept(reference, s1, s2, s3)         # 3  codes of m1
//!     check_server(reference, s1, s21, s2, s3)  # 4  codes of m2
//!   check_meanings(m2, m3)                      # 4  meanings of m2
//!   check_states(m3, sources)                   # 5
//!   check_report(report, s1, s3, sources)       # 6
//! ```

use std::collections::{BTreeMap as Map, BTreeSet as Set};

use comap_shared::{CodeId as C, ConceptId as K, VocabularyId as V, VocabularyVersion as X};

use super::Meaning;
use super::{
    Change, Flat, FlatCode, MeaningState, Mode, OnMissing, Reference, Report, missing_codes,
    reference, version_match, vocabulary_mode,
};
use crate::model::Mapping;

const MAX_ERRORS: usize = 20;

#[derive(Default)]
struct Errors(Vec<String>);

impl Errors {
    fn require(&mut self, ok: bool, message: impl FnOnce() -> String) {
        if !ok {
            self.0.push(message());
        }
    }
}

/// Where the state of a code in a version of m3 comes from
#[derive(Clone)]
enum Source {
    /// The state of the reference in m1, decides for the meaning
    Kept(MeaningState),
    /// Disabled, untagged, or enabled
    Default(bool),
}

impl Source {
    fn kept(&self) -> bool {
        matches!(self, Source::Kept(_))
    }
}

pub(super) fn check_remap(
    m1: &Mapping,
    m2: &Mapping,
    m3: &Mapping,
    mode: Mode,
    normalized: &Set<V>,
    report: &Report,
) -> anyhow::Result<()> {
    m3.check()?;
    let mut errors = Errors::default();
    check_vocabularies(m1, m2, m3, mode, normalized, &mut errors);
    check_concepts(m1, m2, m3, &mut errors);
    check_server_codes(m2, m3, &mut errors);
    let k1: Set<K> = m1.concepts.keys().cloned().collect();
    let adopted: Set<K> = m2
        .concepts
        .keys()
        .filter(|k| !k1.contains(*k))
        .cloned()
        .collect();
    let empty = Map::new();
    for (v, voc1) in m1.vocabularies.iter() {
        if voc1.custom || !m2.vocabularies.contains_key(v) {
            continue;
        }
        let mode = vocabulary_mode(v, mode, normalized);
        let p1 = m1.project(v);
        let p2 = m2.project(v);
        let (f1, f2, f3) = (p1.flatten(), p2.flatten(), m3.project(v).flatten());
        let mut sources = Map::<X, Map<C, Source>>::new();
        let mut changes = dropped_versions(&p1.voc.version_ids(), &p2.voc.version_ids());
        for v2 in &p2.voc.versions {
            let x2 = &v2.version;
            let reference = reference(v, &p1.voc, v2, version_match(&p1.voc, &p2.voc, v2), mode)?;
            let x1 = match &reference {
                Reference::Copy => x2,
                Reference::From(x1, _) => x1,
            };
            let at = VersionAt { v, x: x2 };
            let s1 = f1.get(x1).unwrap_or(&empty);
            let s21 = f2.get(x1).unwrap_or(&empty);
            let s2 = f2.get(x2).unwrap_or(&empty);
            let s3 = f3.get(x2).unwrap_or(&empty);
            check_kept(&at, &reference, s1, s2, s3, &adopted, &mut errors);
            let s = check_server(
                &at,
                &reference,
                s1,
                s21,
                s2,
                s3,
                &k1,
                &adopted,
                mode,
                &mut errors,
            );
            changes.extend(version_changes(x2, s1, s3, &s));
            sources.insert(x2.clone(), s);
        }
        check_meanings(v, &f2, &f3, &mut errors);
        check_states(v, &p2.voc.version_ids(), &f2, &f3, &sources, &mut errors);
        check_report(v, report, changes, &mut errors);
    }
    if errors.0.is_empty() {
        return Ok(());
    }
    let more = errors.0.len().saturating_sub(MAX_ERRORS);
    errors.0.truncate(MAX_ERRORS);
    if more > 0 {
        errors.0.push(format!("{more} more"));
    }
    anyhow::bail!("the remap is wrong: {}", errors.0.join("; "))
}

fn ids<T: std::fmt::Display>(ids: impl IntoIterator<Item = T>) -> String {
    ids.into_iter()
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

struct VersionAt<'a> {
    v: &'a V,
    x: &'a X,
}

impl VersionAt<'_> {
    fn code(&self, c: &C) -> String {
        format!("{} {c} ({})", self.v, self.x)
    }
}

/// 1. Vocabularies
///
/// - Custom vocabularies pass through unchanged.
/// - A standard vocabulary has the versions of the server; a version the server
///   no longer has is dropped only in a migration.
///
/// ```text
/// require vocabularies(m3) == vocabularies(m1)
/// for v in vocabularies(m1):
///   if custom(m1, v):
///     require projection(m3, v) == projection(m1, v)
///   else:
///     require v ∈ vocabularies(m2)
///     require m3.vocabularies[v] == m2.vocabularies[v]
///     require X(m1, v) ⊆ X(m2, v) or mode(v) == Migration
/// ```
fn check_vocabularies(
    m1: &Mapping,
    m2: &Mapping,
    m3: &Mapping,
    mode: Mode,
    normalized: &Set<V>,
    errors: &mut Errors,
) {
    let vocs1: Set<&V> = m1.vocabularies.keys().collect();
    let vocs3: Set<&V> = m3.vocabularies.keys().collect();
    errors.require(vocs1 == vocs3, || {
        format!("vocabularies {} instead of {}", ids(&vocs3), ids(&vocs1))
    });
    for (v, voc1) in m1.vocabularies.iter() {
        if !m3.vocabularies.contains_key(v) {
            continue;
        }
        if voc1.custom {
            errors.require(m3.project(v) == m1.project(v), || {
                format!("custom vocabulary {v} changed")
            });
            continue;
        }
        let Some(voc2) = m2.vocabularies.get(v) else {
            errors.require(false, || format!("the server has no vocabulary {v}"));
            continue;
        };
        errors.require(m3.vocabularies[v] == *voc2, || {
            format!("vocabulary {v} differs from the server's")
        });
        let xs2 = voc2.version_ids();
        errors.require(
            vocabulary_mode(v, mode, normalized) == Mode::Migration
                || voc1.version_ids().iter().all(|x| xs2.contains(x)),
            || format!("versions of {v} of the mapping dropped"),
        );
    }
}

/// 2. Concepts and adoption
///
/// - No concept of m1 is lost, and nothing beyond m1's and the adopted concepts
///   is added.
/// - An adopted concept is the primary concept of an unassigned, regular,
///   enabled code of m1. This reads the codes database and is decided in
///   [`super::RemapInput::adopted_concepts`], not checked here.
///
/// ```text
/// require concepts(m3) == K1 ∪ adopted
/// ```
fn check_concepts(m1: &Mapping, m2: &Mapping, m3: &Mapping, errors: &mut Errors) {
    let k1: Set<&K> = m1.concepts.keys().collect();
    let k2: Set<&K> = m2.concepts.keys().collect();
    let k3: Set<&K> = m3.concepts.keys().collect();
    let lost: Vec<_> = k1.difference(&k3).collect();
    errors.require(lost.is_empty(), || {
        format!("concepts of the mapping lost: {}", ids(lost))
    });
    let missing: Vec<_> = k2.difference(&k3).collect();
    errors.require(missing.is_empty(), || {
        format!("concepts of the server missing: {}", ids(missing))
    });
    let extra: Vec<_> = k3
        .iter()
        .filter(|k| !k1.contains(*k) && !k2.contains(*k))
        .collect();
    errors.require(extra.is_empty(), || {
        format!("unknown concepts: {}", ids(extra))
    });
}

/// 3. Codes of m1 are kept
///
/// - Per (code, version), not per (code, meaning): meanings can be renumbered,
///   merged or split, and a meaning can survive while one of its versions is
///   lost.
/// - Custom codes keep their custom meaning and concepts in the versions m1 has,
///   even when the server has the code. Regular codes take the server's term,
///   status and term type, and its link infos where it has the link.
/// - Concepts only grow, and only by adopted concepts the server links.
/// - In a new version, a code of m1 that the server lacks stays if custom, and
///   else becomes custom or is removed, by `on_missing`.
/// - The codes of m1 in both versions are checked in portion 4.
///
/// ```text
/// for c, a in s1:
///   match reference:
///     Copy:
///       if custom(a):
///         require s3[c] == a
///       else:
///         require c ∈ s2
///         require regular, term, status and term type of s3[c] as of s2[c]
///         require links(s3[c]) == links(a) ∪ (links(s2[c]) ∩ adopted), with
///           the link infos of s2[c] where it has the link
///     From(x1, on_missing) if c ∉ s2:
///       if custom(a) or on_missing == Customize:
///         require s3[c] == customized(a)   # active, no term types (L3)
///       else:
///         require c ∉ s3
/// ```
fn check_kept(
    at: &VersionAt,
    reference: &Reference,
    s1: &Map<C, FlatCode>,
    s2: &Map<C, FlatCode>,
    s3: &Map<C, FlatCode>,
    adopted: &Set<K>,
    errors: &mut Errors,
) {
    for (c, a) in s1 {
        let expected = match reference {
            Reference::Copy if a.meaning.is_custom() => Some(a.clone()),
            Reference::Copy => {
                let Some(b) = s2.get(c) else {
                    errors.require(false, || format!("{} not on the server", at.code(c)));
                    continue;
                };
                let mut concepts = a.concepts.clone();
                for (k, info) in concepts.iter_mut() {
                    if let Some(server) = b.concepts.get(k) {
                        *info = server.clone();
                    }
                }
                for (k, info) in &b.concepts {
                    if adopted.contains(k) {
                        concepts.insert(k.clone(), info.clone());
                    }
                }
                Some(FlatCode {
                    meaning: b.meaning,
                    term: b.term.clone(),
                    status: b.status,
                    term_type: b.term_type,
                    concepts,
                    ..a.clone()
                })
            }
            Reference::From(..) if s2.contains_key(c) => continue,
            Reference::From(_, on_missing) => {
                if a.meaning.is_custom() {
                    Some(a.clone())
                } else if *on_missing == OnMissing::Customize {
                    Some(a.customized())
                } else {
                    None
                }
            }
        };
        check_code(at, c, expected.as_ref(), s3.get(c), errors);
    }
}

/// 4. Codes of the server are present
///
/// - In a version m1 has, the server's codes that m1 lacks are added if the
///   server has them in a concept of m3 (the mapping's or adopted).
/// - In a new version, all codes of the server are present, with its meaning,
///   term and concepts. A code custom in m1 becomes regular (`Normalized`) and
///   keeps its concepts, besides those of the server.
/// - Nothing beyond the codes of m1 and m2 is added.
/// - Every code of m2 is in m3 in some version.
///
/// ```text
/// for c, b in s2:
///   match reference:
///     Copy if c ∉ s1:
///       if links(b) ∩ (K1 ∪ adopted) ≠ ∅:
///         require c ∈ s3, as b
///       else:
///         require c ∉ s3
///     From(..):
///       require c ∈ s3, regular, term as b
///       if c ∈ s1 and custom(s1[c]):
///         require links(s3[c]) == links(s1[c]) ∪ links(b)
///       else:
///         require links(s3[c]) == links(b)
/// for c in s3:
///   require c ∈ s1 ∪ s2
/// require codes(m2) ⊆ codes(m3)
/// ```
///
/// Returns the source of the state of each code of `s3`:
///
/// ```text
/// Copy:   c ∈ s1                                    → Kept(state(s1[c]))
///         else                                      → Default(false)
/// From:   c ∈ s1 ∩ s2, custom(s1[c])
///           or c ∉ s21 or meaning(s21[c]) == meaning(s2[c]) → Kept(state(s1[c]))
///         c ∈ s1 ∩ s2                               → Default(in_mapping)
///         c ∈ s2 only                               → Default(mode == Update and in_mapping)
///         c ∈ s1 only                               → Kept(state(s1[c]))
/// in_mapping = links(s2[c]) ∩ K1 ≠ ∅
/// ```
#[allow(clippy::too_many_arguments)]
fn check_server(
    at: &VersionAt,
    reference: &Reference,
    s1: &Map<C, FlatCode>,
    s21: &Map<C, FlatCode>,
    s2: &Map<C, FlatCode>,
    s3: &Map<C, FlatCode>,
    k1: &Set<K>,
    adopted: &Set<K>,
    mode: Mode,
    errors: &mut Errors,
) -> Map<C, Source> {
    let in_mapping = |b: &FlatCode| b.concepts.keys().any(|k| k1.contains(k));
    let in_any = |b: &FlatCode| in_mapping(b) || b.concepts.keys().any(|k| adopted.contains(k));
    for (c, b) in s2 {
        let a = s1.get(c);
        match reference {
            Reference::Copy if a.is_some() => continue,
            Reference::Copy => {
                let expected = if in_any(b) { Some(b) } else { None };
                check_code(at, c, expected, s3.get(c), errors);
            }
            Reference::From(..) => {
                let mut expected = b.clone();
                if let Some(a) = a.filter(|a| a.meaning.is_custom()) {
                    for (k, info) in &a.concepts {
                        expected.concepts.entry(k.clone()).or_insert(info.clone());
                    }
                }
                check_code(at, c, Some(&expected), s3.get(c), errors);
            }
        }
    }
    for c in s3.keys() {
        errors.require(s1.contains_key(c) || s2.contains_key(c), || {
            format!("{} neither in the mapping nor on the server", at.code(c))
        });
    }
    let mut sources = Map::new();
    for (c, e) in s3 {
        let source = match (reference, s1.get(c), s2.get(c)) {
            (Reference::Copy, Some(a), _) => Source::Kept(a.state.clone()),
            (Reference::Copy, None, _) => Source::Default(false),
            (Reference::From(..), Some(a), Some(b)) => {
                let same = s21.get(c).is_none_or(|a2| a2.meaning == b.meaning);
                if a.meaning.is_custom() || same {
                    Source::Kept(a.state.clone())
                } else {
                    Source::Default(in_mapping(b))
                }
            }
            (Reference::From(..), None, Some(b)) => {
                Source::Default(mode == Mode::Update && in_mapping(b))
            }
            (Reference::From(..), Some(a), None) => Source::Kept(a.state.clone()),
            (Reference::From(..), None, None) => Source::Default(e.state.enabled),
        };
        sources.insert(c.clone(), source);
    }
    sources
}

/// Every code of m2 is in m3 in some version (portion 4)
fn check_server_codes(m2: &Mapping, m3: &Mapping, errors: &mut Errors) {
    let missing = missing_codes(m2, m3);
    errors.require(missing.is_empty(), || {
        format!("codes of the server missing: {}", missing.join(", "))
    });
}

fn custom_or_regular(code: &FlatCode) -> &'static str {
    if code.meaning.is_custom() {
        "custom"
    } else {
        "regular"
    }
}

/// 4. Meanings of the server
///
/// - Two regular versions of a code share a meaning in m3 exactly if they share
///   a meaning on the server and have the same state. The meanings of a mapping
///   identify the meanings of its codes only within the mapping.
///
/// ```text
/// for c in m3.codes[v], regular versions x, y of c in m3 and m2:
///   require (meaning(m3, x) == meaning(m3, y))
///     == (meaning(m2, x) == meaning(m2, y) and state(m3, x) == state(m3, y))
/// ```
fn check_meanings(v: &V, f2: &Flat, f3: &Flat, errors: &mut Errors) {
    let mut by_code: Map<&C, Vec<(&X, Meaning, Meaning, &MeaningState)>> = Map::new();
    for (x, s3) in f3.iter() {
        for (c, e) in s3 {
            let Some(b) = f2.get(x).and_then(|s2| s2.get(c)) else {
                continue;
            };
            if !e.meaning.is_custom() && !b.meaning.is_custom() {
                by_code
                    .entry(c)
                    .or_default()
                    .push((x, e.meaning, b.meaning, &e.state));
            }
        }
    }
    for (c, versions) in by_code {
        for (i, (x, m3, m2, s3)) in versions.iter().enumerate() {
            for (y, n3, n2, t3) in &versions[i + 1..] {
                errors.require((m3 == n3) == (m2 == n2 && s3 == t3), || {
                    format!("{v} {c}: versions {x} and {y} differ in sharing their meaning")
                });
            }
        }
    }
}

/// `e` is `expected`, except for its state
fn check_code(
    at: &VersionAt,
    c: &C,
    expected: Option<&FlatCode>,
    found: Option<&FlatCode>,
    errors: &mut Errors,
) {
    match (expected, found) {
        (None, None) => {}
        (Some(_), None) => errors.0.push(format!("{} missing", at.code(c))),
        (None, Some(_)) => errors.0.push(format!("{} not expected", at.code(c))),
        (Some(a), Some(e)) => {
            // meanings of different mappings are compared by `check_meanings`
            errors.require(a.meaning.is_custom() == e.meaning.is_custom(), || {
                format!(
                    "{}: {} instead of {}",
                    at.code(c),
                    custom_or_regular(e),
                    custom_or_regular(a)
                )
            });
            errors.require(a.term == e.term, || {
                format!("{}: term {:?} instead of {:?}", at.code(c), e.term, a.term)
            });
            errors.require(a.status == e.status && a.term_type == e.term_type, || {
                format!(
                    "{}: status {:?}, term type {:?} instead of {:?}, {:?}",
                    at.code(c),
                    e.status,
                    e.term_type,
                    a.status,
                    a.term_type
                )
            });
            errors.require(a.concepts == e.concepts, || {
                format!(
                    "{}: concepts {:?} instead of {:?}",
                    at.code(c),
                    e.concepts,
                    a.concepts
                )
            });
        }
    }
}

/// 5. States
///
/// - A code with the source `Kept` has the state of m1. Any other code has the
///   state of the latest `Kept` version with the same meaning on the server, or
///   else the default state of the latest version with that meaning. All custom
///   versions of a code have the unified state of the `Kept` ones.
/// - Codes new to the mapping, codes only in adopted concepts, and codes whose
///   meaning changed are disabled, except in `Update` mode when they are in a
///   concept of m1.
/// - Unification is reported as `StateChanged` (portion 6).
///
/// ```text
/// for c in m3.codes[v]:
///   for each meaning M of c in m2, or custom in m3, xs = versions of M, latest first:
///     kept = [ s | x ∈ xs, sources[x][c] == Kept(s) ]
///     for x ∈ xs:
///       if M custom and kept not empty:
///         expected = unified(kept)   # enabled = any, tags combined
///       else if sources[x][c] == Kept(s):
///         expected = s
///       else if kept not empty:
///         expected = kept[0]
///       else:
///         expected = (sources[xs[0]][c] == Default(enabled), tag none)
///       require state(m3, v, c, x) == expected
/// ```
fn check_states(
    v: &V,
    order: &[X],
    f2: &Flat,
    f3: &Flat,
    sources: &Map<X, Map<C, Source>>,
    errors: &mut Errors,
) {
    let codes: Set<&C> = f3.values().flat_map(|s| s.keys()).collect();
    for c in codes {
        let mut classes: Vec<(Meaning, Vec<&X>)> = vec![];
        for x in order {
            let Some(e) = f3.get(x).and_then(|s| s.get(c)) else {
                continue;
            };
            let meaning = match f2.get(x).and_then(|s| s.get(c)) {
                Some(b) if !e.meaning.is_custom() => b.meaning,
                _ => e.meaning,
            };
            match classes.iter_mut().find(|(m, _)| *m == meaning) {
                Some((_, xs)) => xs.push(x),
                None => classes.push((meaning, vec![x])),
            }
        }
        for (meaning, xs) in classes {
            let source = |x: &X| sources.get(x).and_then(|s| s.get(c));
            let mut kept: Vec<MeaningState> = vec![];
            for x in &xs {
                if let Some(Source::Kept(s)) = source(x) {
                    kept.push(s.clone());
                }
            }
            let default = match (kept.first(), source(xs[0])) {
                (Some(s), _) => s.clone(),
                (None, Some(Source::Default(enabled))) => MeaningState {
                    enabled: *enabled,
                    tag: None,
                },
                (None, _) => {
                    errors
                        .0
                        .push(format!("{v} {c} ({}): no source of its state", xs[0]));
                    continue;
                }
            };
            for x in xs {
                let expected = match source(x) {
                    _ if meaning.is_custom() && !kept.is_empty() => MeaningState::unified(&kept),
                    Some(Source::Kept(s)) => s.clone(),
                    _ => default.clone(),
                };
                let e = &f3[x][c];
                errors.require(e.state == expected, || {
                    format!(
                        "{v} {c} ({x}): state ({}, {:?}) instead of ({}, {:?})",
                        e.state.enabled, e.state.tag, expected.enabled, expected.tag
                    )
                });
            }
        }
    }
}

/// The versions of the mapping that the server no longer has (portion 6)
fn dropped_versions(xs1: &[X], xs2: &[X]) -> Vec<Change> {
    xs1.iter()
        .filter(|x| !xs2.contains(x))
        .map(|x| Change::DroppedVersion(x.clone()))
        .collect()
}

/// The changes of version `x` of m3 to its reference `s1` in m1 (portion 6)
///
/// | Change           | Condition                            |
/// |------------------|--------------------------------------|
/// | `DroppedVersion` | x1 ∈ X(m1, v) \ X(m2, v)             |
/// | `Added`          | c ∉ s1, c ∈ s3                       |
/// | `Removed`        | c ∈ s1, c ∉ s3                       |
/// | `Moved`          | links differ                         |
/// | `Normalized`     | custom in s1, regular in s3          |
/// | `Customized`     | regular in s1, custom in s3          |
/// | `MeaningChanged` | regular in both and not kept         |
/// | `StateChanged`   | kept and state differs               |
fn version_changes(
    x: &X,
    s1: &Map<C, FlatCode>,
    s3: &Map<C, FlatCode>,
    sources: &Map<C, Source>,
) -> Vec<Change> {
    let mut changes = vec![];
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
            (None, None) => continue,
        };
        let kept = sources.get(c).is_some_and(Source::kept);
        if !a.concepts.keys().eq(e.concepts.keys()) {
            changes.push(change(Change::Moved));
        }
        match (a.meaning.is_custom(), e.meaning.is_custom()) {
            (true, false) => changes.push(change(Change::Normalized)),
            (false, true) => changes.push(change(Change::Customized)),
            (false, false) if !kept => changes.push(change(Change::MeaningChanged)),
            _ => {}
        }
        if kept && a.state != e.state {
            changes.push(change(Change::StateChanged));
        }
    }
    changes
}

/// 6. Report
///
/// - The report of each vocabulary is the difference of m3 to m1, see
///   [`version_changes`], in any order.
///
/// ```text
/// require sorted(report[v]) == sorted(dropped versions ++ version_changes(x2) for x2)
/// ```
fn check_report(v: &V, report: &Report, expected: Vec<Change>, errors: &mut Errors) {
    let sorted = |changes: &[Change]| {
        let mut changes: Vec<String> = changes.iter().map(Change::to_string).collect();
        changes.sort();
        changes
    };
    let found = sorted(report.get(v).map_or(&[], Vec::as_slice));
    let expected = sorted(&expected);
    errors.require(found == expected, || {
        format!("report of {v}: {found:?} instead of {expected:?}")
    });
}
