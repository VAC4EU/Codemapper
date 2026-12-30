//! The alignment of a non-UMLS vocabulary, in the tables of its directory, and
//! its import into the database.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read,
    path::Path,
};

use anyhow::Context as _;

use super::vocabulary_dir::{CODES, HIERARCHY, MANUAL, TARGETS, VocabularyDir};
use comap_codes::{
    CodeId, CodesTx, ConceptId, RelationType, SemanticRelation, TermType, Vocabulary, VocabularyId,
    db::term::NewTerm,
};

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CodeRow {
    code: String,
    term: String,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ParentRow {
    code: String,
    /// Empty for a code that can be without a parent
    parent: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetRow {
    code: String,
    action: Option<Action>,
    /// `NAME@VERSION`
    vocabulary: Option<String>,
    target_code: Option<String>,
    relation: Option<SemanticRelation>,
    step: String,
}

/// It can have other columns, such as the term or a comment
#[derive(Debug, serde::Deserialize)]
struct ManualRow {
    code: String,
    action: Option<Action>,
    target_vocabulary: Option<String>,
    target_code: Option<String>,
    #[serde(default)]
    relation: Option<SemanticRelation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Keep,
    Ignore,
}

#[derive(Debug)]
struct Code {
    code: String,
    term: String,
    parents: Vec<String>,
    targets: Vec<Target>,
}

#[derive(Debug, Clone)]
struct Target {
    /// `NAME@VERSION`
    vocabulary: String,
    code: String,
    relation: Option<SemanticRelation>,
    /// How the target was found
    step: String,
}

/// By vocabulary and code
type ResolvedTargets<'a> = HashMap<(&'a str, &'a str), (CodeId, Option<ConceptId>)>;

/// The codes to import, without the ignored ones
#[derive(Debug)]
pub struct Alignment {
    codes: Vec<Code>,
}

impl Alignment {
    pub fn read(dir: &VocabularyDir) -> anyhow::Result<Self> {
        let targets: Vec<TargetRow> = read_table(&dir.table(TARGETS)?)?;
        if let Some(path) = dir.manual() {
            check_manual(&read_table(&path)?, &targets)
                .with_context(|| format!("error in {}", path.display()))?;
        }
        Self::new(
            read_table(&dir.table(CODES)?)?,
            read_table(&dir.table(HIERARCHY)?)?,
            targets,
        )
    }

    fn new(
        codes: Vec<CodeRow>,
        parents: Vec<ParentRow>,
        targets: Vec<TargetRow>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(!codes.is_empty(), "no codes");
        ensure_none(
            "codes without a code or a term",
            codes
                .iter()
                .filter(|row| row.code.is_empty() || row.term.is_empty())
                .map(|row| format!("{:?} {:?}", row.code, row.term)),
        )?;
        let mut names: HashSet<&str> = HashSet::new();
        ensure_none(
            "codes that are there twice",
            codes
                .iter()
                .map(|row| row.code.as_str())
                .filter(|code| !names.insert(code)),
        )?;
        for (table, found) in [
            (
                HIERARCHY,
                parents.iter().map(|r| &r.code).collect::<Vec<_>>(),
            ),
            (
                HIERARCHY,
                parents.iter().filter_map(|r| r.parent.as_ref()).collect(),
            ),
            (TARGETS, targets.iter().map(|r| &r.code).collect()),
        ] {
            ensure_none(
                &format!("codes in {table} that are not in {CODES}"),
                found
                    .into_iter()
                    .filter(|code| !names.contains(code.as_str())),
            )?;
        }

        let (actions, targets_of) = Self::settle(&codes, &targets)?;

        let mut pairs: HashSet<(&str, Option<&str>)> = HashSet::new();
        ensure_none(
            "codes that have the same parent twice",
            parents
                .iter()
                .filter(|row| !pairs.insert((&row.code, row.parent.as_deref())))
                .map(|row| &row.code),
        )?;
        let mut parents_of: HashMap<&str, Vec<String>> = HashMap::new();
        let mut roots: HashSet<&str> = HashSet::new();
        for row in &parents {
            match &row.parent {
                None => {
                    roots.insert(&row.code);
                }
                Some(parent) if actions.get(parent.as_str()) != Some(&Action::Ignore) => {
                    parents_of
                        .entry(&row.code)
                        .or_default()
                        .push(parent.clone());
                }
                Some(_) => {}
            }
        }
        ensure_none(
            &format!("codes with an empty parent and an imported parent in {HIERARCHY}"),
            roots
                .iter()
                .copied()
                .filter(|code| parents_of.contains_key(code)),
        )?;
        let imported: Vec<&CodeRow> = codes
            .iter()
            .filter(|row| actions.get(row.code.as_str()) != Some(&Action::Ignore))
            .collect();
        ensure_none(
            &format!("codes that have no imported parent and no empty parent in {HIERARCHY}"),
            imported
                .iter()
                .map(|row| row.code.as_str())
                .filter(|code| !parents_of.contains_key(code) && !roots.contains(code)),
        )?;
        Ok(Self {
            codes: imported
                .into_iter()
                .map(|row| Code {
                    code: row.code.clone(),
                    term: row.term.clone(),
                    parents: parents_of.remove(row.code.as_str()).unwrap_or_default(),
                    targets: targets_of
                        .get(row.code.as_str())
                        .into_iter()
                        .flatten()
                        .cloned()
                        .collect(),
                })
                .collect(),
        })
    }

    /// Each code has either targets or one action
    fn settle<'a>(
        codes: &'a [CodeRow],
        targets: &'a [TargetRow],
    ) -> anyhow::Result<(HashMap<&'a str, Action>, HashMap<&'a str, Vec<Target>>)> {
        ensure_none(
            "targets without a step",
            targets
                .iter()
                .filter(|row| row.step.is_empty())
                .map(|row| &row.code),
        )?;
        let mut actions: HashMap<&str, Action> = HashMap::new();
        let mut targets_of: HashMap<&str, Vec<Target>> = HashMap::new();
        let mut unclear: Vec<&str> = Vec::new();
        let mut twice: Vec<&str> = Vec::new();
        for row in targets {
            match (row.action, &row.vocabulary, &row.target_code) {
                (Some(action), None, None) => {
                    if actions.insert(&row.code, action).is_some() {
                        twice.push(&row.code);
                    }
                }
                (None, Some(vocabulary), Some(target_code)) => {
                    let targets = targets_of.entry(&row.code).or_default();
                    if targets
                        .iter()
                        .any(|t| t.vocabulary == *vocabulary && t.code == *target_code)
                    {
                        twice.push(&row.code);
                    }
                    targets.push(Target {
                        vocabulary: vocabulary.clone(),
                        code: target_code.clone(),
                        relation: row.relation,
                        step: row.step.clone(),
                    });
                }
                _ => unclear.push(&row.code),
            }
        }
        ensure_none(
            "codes with neither a complete target nor an action, or with both",
            unclear,
        )?;
        ensure_none("codes that have the same target or action twice", twice)?;
        ensure_none(
            "codes that have an action and targets",
            codes
                .iter()
                .map(|row| row.code.as_str())
                .filter(|code| actions.contains_key(code) && targets_of.contains_key(code)),
        )?;
        ensure_none(
            "codes without a target, keep or ignore",
            codes
                .iter()
                .map(|row| row.code.as_str())
                .filter(|code| !actions.contains_key(code) && !targets_of.contains_key(code)),
        )?;
        Ok((actions, targets_of))
    }

    /// The alignment assigns only to `targets`
    pub fn check_targets(&self, targets: &[Vocabulary]) -> anyhow::Result<()> {
        let targets: HashSet<String> = targets.iter().map(Vocabulary::to_string).collect();
        ensure_none(
            "assignments to a vocabulary that is not in assign_targets",
            self.targets()
                .filter(|(_, target)| !targets.contains(&target.vocabulary))
                .map(|(code, target)| assignment(code, target)),
        )
    }

    fn targets(&self) -> impl Iterator<Item = (&Code, &Target)> {
        self.codes
            .iter()
            .flat_map(|code| code.targets.iter().map(move |target| (code, target)))
    }

    /// The code and the primary concept of each target. Every target code exists
    pub async fn resolve_targets(
        &self,
        codes_tx: &mut CodesTx,
    ) -> anyhow::Result<ResolvedTargets<'_>> {
        let mut voc_ids: HashMap<&str, VocabularyId> = HashMap::new();
        for (_, target) in self.targets() {
            let name = target.vocabulary.as_str();
            if !voc_ids.contains_key(name) {
                voc_ids.insert(name, codes_tx.get_vocabulary_id(&name.parse()?).await?);
            }
        }
        let (target_vocs, target_codes): (Vec<VocabularyId>, Vec<&str>) = self
            .targets()
            .map(|(_, t)| (voc_ids[t.vocabulary.as_str()], t.code.as_str()))
            .unzip();
        let rows = codes_tx
            .target_concepts(&target_vocs, &target_codes)
            .await?;
        let found: HashMap<(VocabularyId, &str), (CodeId, Option<ConceptId>)> = rows
            .iter()
            .map(|row| {
                (
                    (row.vocabulary_id, row.code.as_str()),
                    (row.code_id, row.concept_id),
                )
            })
            .collect();

        let mut resolved = HashMap::new();
        let mut dangling: Vec<String> = Vec::new();
        let mut conceptless: Vec<String> = Vec::new();
        for (code, target) in self.targets() {
            let key = (voc_ids[target.vocabulary.as_str()], target.code.as_str());
            match found.get(&key) {
                None => dangling.push(assignment(code, target)),
                Some(&ids) => {
                    if ids.1.is_none() {
                        conceptless.push(assignment(code, target));
                    }
                    resolved.insert((target.vocabulary.as_str(), target.code.as_str()), ids);
                }
            }
        }
        ensure_none(
            "assignments to a code that is not in the target vocabulary",
            dangling,
        )?;
        if !conceptless.is_empty() {
            tracing::warn!(
                "{}",
                report_assignments("whose target code has no primary concept", &conceptless)
            );
        }
        Ok(resolved)
    }

    /// Writes the codes, terms, hierarchy and concepts of `voc_id`.
    pub async fn insert(&self, codes_tx: &mut CodesTx, voc_id: VocabularyId) -> anyhow::Result<()> {
        let codes = &self.codes;
        let resolved = self.resolve_targets(codes_tx).await?;

        let code_strings: Vec<String> = codes.iter().map(|c| c.code.clone()).collect();
        let code_ids = codes_tx.insert_codes(voc_id, &code_strings).await?;

        let terms: Vec<NewTerm> = codes
            .iter()
            .map(|c| NewTerm {
                code_id: code_ids[&c.code],
                term: c.term.clone(),
                type_: TermType::Preferred,
                atom: None,
            })
            .collect();
        codes_tx.insert_terms(&terms).await?;

        let (parent_ids, child_ids): (Vec<CodeId>, Vec<CodeId>) = codes
            .iter()
            .flat_map(|c| c.parents.iter().map(move |p| (p, &c.code)))
            .map(|(parent, child)| (code_ids[parent], code_ids[child]))
            .unzip();
        let types = vec![RelationType::PC; parent_ids.len()];
        codes_tx
            .insert_relations(voc_id, &parent_ids, &child_ids, &types)
            .await?;

        let mut cc_code_ids: Vec<CodeId> = Vec::new();
        let mut cc_concept_ids: Vec<ConceptId> = Vec::new();
        let mut cc_target_code_ids: Vec<CodeId> = Vec::new();
        let mut cc_relations: Vec<Option<SemanticRelation>> = Vec::new();
        let mut cc_import_steps: Vec<Option<String>> = Vec::new();
        for (code, target) in self.targets() {
            let key = (target.vocabulary.as_str(), target.code.as_str());
            if let (target_code_id, Some(concept_id)) = resolved[&key] {
                // Two targets may share a concept; the insert is ON CONFLICT DO NOTHING.
                cc_code_ids.push(code_ids[&code.code]);
                cc_concept_ids.push(concept_id);
                cc_target_code_ids.push(target_code_id);
                cc_relations.push(target.relation);
                cc_import_steps.push(Some(target.step.clone()));
            }
        }
        if !cc_code_ids.is_empty() {
            codes_tx
                .insert_code_concepts_with_meta(
                    &cc_code_ids,
                    &cc_concept_ids,
                    &cc_target_code_ids,
                    &cc_relations,
                    &cc_import_steps,
                )
                .await?;
        }
        Ok(())
    }
}

fn report_assignments(what: &str, codes: &[String]) -> String {
    format!(
        "{} assignments {what}: {}{}",
        codes.len(),
        codes
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join(", "),
        if codes.len() > 10 { ", ..." } else { "" },
    )
}

fn assignment(code: &Code, target: &Target) -> String {
    format!("{} -> {} {}", code.code, target.vocabulary, target.code)
}

/// Fails with the number of codes and the first ten
fn ensure_none(
    problem: &str,
    codes: impl IntoIterator<Item = impl AsRef<str>>,
) -> anyhow::Result<()> {
    let mut codes = codes.into_iter();
    let first: Vec<_> = codes.by_ref().take(10).collect();
    if first.is_empty() {
        return Ok(());
    }
    let shown: Vec<&str> = first.iter().map(AsRef::as_ref).collect();
    let more = codes.count();
    anyhow::bail!(
        "{problem}, {}: {}{}",
        first.len() + more,
        shown.join(", "),
        if more > 0 { ", …" } else { "" },
    )
}

/// The codes of `manual` have exactly its rows in `targets`
fn check_manual(manual: &[ManualRow], targets: &[TargetRow]) -> anyhow::Result<()> {
    type Row<'a> = (
        Option<Action>,
        Option<&'a str>,
        Option<&'a str>,
        Option<SemanticRelation>,
    );
    let mut expected: BTreeMap<&str, Vec<Row>> = BTreeMap::new();
    for row in manual {
        expected.entry(&row.code).or_default().push((
            row.action,
            row.target_vocabulary.as_deref(),
            row.target_code.as_deref(),
            row.relation,
        ));
    }
    let mut found: HashMap<&str, Vec<Row>> = HashMap::new();
    for row in targets {
        if expected.contains_key(row.code.as_str()) {
            found.entry(&row.code).or_default().push((
                row.action,
                row.vocabulary.as_deref(),
                row.target_code.as_deref(),
                row.relation,
            ));
        }
    }
    for (code, expected) in expected {
        let found = found.remove(code).unwrap_or_default();
        anyhow::ensure!(
            found.len() == expected.len() && expected.iter().all(|row| found.contains(row)),
            "{TARGETS} contradicts {MANUAL}: {code} has {found:?}, not {expected:?}"
        );
    }
    Ok(())
}

fn read_table<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<Vec<T>> {
    let file =
        std::fs::File::open(path).with_context(|| format!("cannot read {}", path.display()))?;
    parse_table(file).with_context(|| format!("error in {}", path.display()))
}

fn parse_table<T: serde::de::DeserializeOwned>(reader: impl Read) -> anyhow::Result<Vec<T>> {
    Ok(csv::Reader::from_reader(reader)
        .deserialize()
        .collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGETS_HEADER: &str = "code,action,vocabulary,target_code,relation,step";
    const CODES: &str = "A,a\nA1,a1\n";
    const HIERARCHY: &str = "A,\nA1,A\n";
    const TARGETS: &str = "A,,X@1,a,exact,s\nA1,keep,,,,s\n";

    fn parse(codes: &str, parents: &str, targets: &str) -> anyhow::Result<Alignment> {
        Alignment::new(
            parse_table(format!("code,term\n{codes}").as_bytes())?,
            parse_table(format!("code,parent\n{parents}").as_bytes())?,
            parse_table(format!("{TARGETS_HEADER}\n{targets}").as_bytes())?,
        )
    }

    #[test]
    fn combines_the_tables() {
        let alignment = parse(CODES, HIERARCHY, TARGETS).unwrap();
        let [a, a1] = alignment.codes.as_slice() else {
            panic!("{alignment:?}")
        };
        assert_eq!((a.targets.len(), a1.targets.len()), (1, 0));
        assert_eq!(a.targets[0].relation, Some(SemanticRelation::Exact));
        assert_eq!(a1.parents, ["A"]);
    }

    #[test]
    fn leaves_out_ignored_codes() {
        let targets = "A,ignore,,,,s\nA1,keep,,,,s\n";
        assert!(parse(CODES, HIERARCHY, targets).is_err());
        let alignment = parse(CODES, "A,\nA1,A\nA1,\n", targets).unwrap();
        assert_eq!(alignment.codes.len(), 1);
        assert!(alignment.codes[0].parents.is_empty());
    }

    #[test]
    fn rejects_inconsistent_tables() {
        for (codes, parents, targets) in [
            ("", "", ""),
            ("A,a\nA,a\n", "A,\n", "A,keep,,,,s\n"),
            ("A,\n", "A,\n", "A,keep,,,,s\n"),
            (CODES, "A,\nA1,B\n", TARGETS),
            (CODES, "A,\nA1,A\nA1,A\n", TARGETS),
            (CODES, "A,\nA,\nA1,A\n", TARGETS),
            (CODES, "A,\n", TARGETS),
            (CODES, "A1,A\n", TARGETS),
            (CODES, "A,\nB,\nA1,A\n", TARGETS),
            (CODES, "A,\nA1,A\nA1,\n", TARGETS),
            (CODES, HIERARCHY, "A,keep,,,,s\n"),
            (CODES, HIERARCHY, "A,,X@1,,,s\nA1,keep,,,,s\n"),
            (CODES, HIERARCHY, "A,drop,,,,s\nA1,keep,,,,s\n"),
            (CODES, HIERARCHY, "A,keep,X@1,a,,s\nA1,keep,,,,s\n"),
            (CODES, HIERARCHY, "A,,X@1,a,exact,\nA1,keep,,,,s\n"),
            (CODES, HIERARCHY, "A,,X@1,a,same,s\nA1,keep,,,,s\n"),
        ] {
            assert!(
                parse(codes, parents, targets).is_err(),
                "{codes} {parents} {targets}"
            );
        }
        for row in ["A,keep,,,,s", "A,,X@1,a,,s", "B,keep,,,,s"] {
            let targets = format!("{TARGETS}{row}\n");
            assert!(parse(CODES, HIERARCHY, &targets).is_err(), "{row}");
        }
    }

    #[test]
    fn detects_contradictions_to_manual() {
        let header = "code,term,target_vocabulary,target_code,relation,action";
        for (manual, ok) in [
            ("", true),
            ("A,a,X@1,a,exact,\nA1,a1,,,,keep\n", true),
            ("A,a,X@1,a,,\n", false),
            ("A,a,X@1,b,exact,\n", false),
            ("A,a,X@1,a,exact,\nA,a,X@1,b,exact,\n", false),
            ("A,a,,,,keep\n", false),
            ("A1,a1,,,,ignore\n", false),
            ("B,b,,,,keep\n", false),
        ] {
            let targets = parse_table(format!("{TARGETS_HEADER}\n{TARGETS}").as_bytes()).unwrap();
            let rows = parse_table(format!("{header}\n{manual}").as_bytes()).unwrap();
            assert_eq!(check_manual(&rows, &targets).is_ok(), ok, "{manual}");
        }
    }

    #[test]
    fn lists_the_first_codes() {
        let codes: Vec<String> = (0..12).map(|n| n.to_string()).collect();
        assert!(ensure_none("bad", &codes[..0]).is_ok());
        for (n, message) in [
            (2, "bad, 2: 0, 1"),
            (12, "bad, 12: 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, …"),
        ] {
            let error = ensure_none("bad", &codes[..n]).unwrap_err();
            assert_eq!(error.to_string(), message);
        }
    }

    #[test]
    fn assigns_only_to_the_targets() {
        let alignment = parse(CODES, HIERARCHY, TARGETS).unwrap();
        assert!(
            alignment
                .check_targets(&[Vocabulary::new("X", "1")])
                .is_ok()
        );
        assert!(
            alignment
                .check_targets(&[Vocabulary::new("X", "2")])
                .is_err()
        );
    }
}
