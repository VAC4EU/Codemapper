//! Invariants of the codes database, checked before an import commits. A
//! violation rolls the import back. `comap vocabularies check` checks the
//! database. `codes_invariants.md` gives their status in the database.
//!
//! | ID | Invariant                                                                                                                                    |
//! |----|----------------------------------------------------------------------------------------------------------------------------------------------|
//! | V1 | The positions of a series are 0..n-1 (0 is the latest)                                                                                       |
//! | V2 | A vocabulary with UMLS origin has only terms with atoms, any other only terms without                                                        |
//! | V3 | Series names match `[A-Z][A-Z0-9_.]*`                                                                                                        |
//! | V4 | The series of a vocabulary has a description                                                                                                 |
//! | C1 | Every code has a term                                                                                                                        |
//! | C2 | Codes are not empty and trimmed                                                                                                              |
//! | T1 | A term has all atom columns or none (constraint `umls_atom_whole`, not checked here)                                                         |
//! | T2 | `umls_suppress` is N, O, E or Y                                                                                                              |
//! | T3 | Terms are not empty                                                                                                                          |
//! | K1 | Every concept has a code                                                                                                                     |
//! | K2 | `umls_cui` matches `C[0-9]{7}`                                                                                                               |
//! | K3 | Every concept has a name (`concepts_preferred_term`); not checked, because it is slow                                                        |
//! | L1 | A UMLS code's concepts are exactly the concepts of its terms, obsolete ones included                                                         |
//! | L2 | A non-UMLS code's concepts are the primary concepts of their targets (`code_concepts.target_code_id`); a UMLS code's concepts have no target |
//! | P1 | A code has at most one primary concept (by the type `Primary`)                                                                               |
//! | P2 | The primary concept is among the code's concepts; not checked, follows from L1                                                               |
//! | M1 | A meaning change marks a code that an older version of the series has                                                                        |
//! | R1 | Both codes of a relation are in its vocabulary (foreign keys)                                                                                |
//! | R2 | No code is its own parent                                                                                                                    |
//! | R3 | The parent–child relation is acyclic, except in [`ACYCLIC_EXEMPT`]                                                                           |
//!
//! Obsolete atoms link codes to concepts (L1), because the mappings use these
//! links. For the same reason, a code with only obsolete terms has the primary
//! concept of those terms.
//!
//! `target_code_id` is `ON DELETE SET NULL`: when a target vocabulary is
//! replaced, the links of the non-UMLS vocabularies that target it have no
//! target (L2 fails) until these vocabularies are imported again.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::DerefMut,
};

use anyhow::Context as _;
use sqlx::PgConnection;

use crate::{CodeId, ConceptId, Primary, VocabularyId, db::Codes};

const EXAMPLES: usize = 5;

/// Series exempt from R3: the legacy SNOMED versions have cycles in their
/// UMLS hierarchy
const ACYCLIC_EXEMPT: &[&str] = &["SNM", "SNMI"];

/// The violations of an invariant
struct Violation {
    id: &'static str,
    invariant: &'static str,
    count: i64,
    examples: Vec<String>,
}

struct Found {
    count: i64,
    examples: Vec<String>,
}

impl<C: DerefMut<Target = PgConnection>> Codes<C> {
    /// Checks the invariants that an import of `voc_id` can break
    pub async fn check_vocabulary_invariants(
        &mut self,
        voc_id: VocabularyId,
    ) -> anyhow::Result<()> {
        let mut violations = vec![];
        let mut record_violation = |id, invariant, found: Found| {
            if found.count > 0 {
                violations.push(Violation {
                    id,
                    invariant,
                    count: found.count,
                    examples: found.examples,
                });
            }
        };
        record_violation(
            "V1",
            "the positions of a series are 0..n-1",
            self.v1_positions().await?,
        );
        record_violation(
            "V2",
            "a UMLS vocabulary has only terms with atoms, another only terms without",
            self.v2_atoms(voc_id).await?,
        );
        record_violation(
            "V3",
            "series names match [A-Z][A-Z0-9_.]*",
            self.v3_names().await?,
        );
        record_violation(
            "V4",
            "the series has a description",
            self.v4_description(voc_id).await?,
        );
        record_violation("C1", "every code has a term", self.c1_terms(voc_id).await?);
        record_violation(
            "C2",
            "codes are not empty and trimmed",
            self.c2_codes(voc_id).await?,
        );
        record_violation(
            "T2",
            "umls_suppress is N, O, E or Y",
            self.t2_suppress(voc_id).await?,
        );
        record_violation("T3", "terms are not empty", self.t3_terms(voc_id).await?);
        record_violation("K1", "every concept has a code", self.k1_concepts().await?);
        record_violation("K2", "CUIs match C[0-9]{7}", self.k2_cuis().await?);
        record_violation(
            "L1",
            "a UMLS code's concepts are the concepts of its terms",
            self.l1_code_concepts(voc_id).await?,
        );
        record_violation(
            "L2",
            "a non-UMLS code's concepts are the primary concepts of their targets, \
             a UMLS code's have no target",
            self.l2_target_concepts(voc_id).await?,
        );
        record_violation(
            "R2",
            "no code is its own parent",
            self.r2_self_parents(voc_id).await?,
        );
        let series = sqlx::query_scalar!(
            r#"SELECT name AS "name!" FROM vocabularies_series WHERE vocabulary_id = $1"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("look up the series")?;
        if !ACYCLIC_EXEMPT.contains(&series.as_str()) {
            let found = self.r3_cycles(voc_id).await?;
            if found.count > 0 {
                violations.push(Violation {
                    id: "R3",
                    invariant: "the hierarchy is acyclic",
                    count: found.count,
                    examples: found.examples,
                });
            }
        }
        report(violations)
    }

    /// Checks the invariants that setting meaning changes can break
    pub async fn check_meaning_invariants(&mut self) -> anyhow::Result<()> {
        let found = self.m1_meaning_changes().await?;
        let mut violations = vec![];
        if found.count > 0 {
            violations.push(Violation {
                id: "M1",
                invariant: "a meaning change marks a code that an older version of the series has",
                count: found.count,
                examples: found.examples,
            });
        }
        report(violations)
    }

    async fn v1_positions(&mut self) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(name ORDER BY name))[1:5], '{}') AS "examples!"
               FROM (
                   SELECT s.name
                   FROM vocabularies v
                   JOIN vocabulary_series s USING (vocabulary_series_id)
                   GROUP BY s.name
                   HAVING MIN(v.position) <> 0
                       OR MAX(v.position) <> COUNT(*) - 1
                       OR COUNT(DISTINCT v.position) <> COUNT(*)
               ) x"#
        )
        .fetch_one(self.connection())
        .await
        .context("check V1")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn v2_atoms(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(code ORDER BY code))[1:5], '{}') AS "examples!"
               FROM (
                   SELECT DISTINCT c.code
                   FROM codes c
                   JOIN vocabularies v USING (vocabulary_id)
                   JOIN terms t USING (code_id)
                   WHERE c.vocabulary_id = $1
                     AND (t.umls_tty IS NOT NULL) <> (v.origin->>'origin' = 'umls')
               ) x"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("check V2")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn v3_names(&mut self) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(quote_literal(name) ORDER BY name))[1:5], '{}') AS "examples!"
               FROM vocabulary_series
               WHERE name !~ '^[A-Z][A-Z0-9_.]*$'"#
        )
        .fetch_one(self.connection())
        .await
        .context("check V3")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn v4_description(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE(array_agg(name), '{}') AS "examples!"
               FROM vocabularies_series
               WHERE vocabulary_id = $1 AND btrim(COALESCE(description, '')) = ''"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("check V4")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn c1_terms(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(code ORDER BY code))[1:5], '{}') AS "examples!"
               FROM codes c
               WHERE c.vocabulary_id = $1
                 AND NOT EXISTS (SELECT 1 FROM terms t WHERE t.code_id = c.code_id)"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("check C1")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn c2_codes(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(quote_literal(code) ORDER BY code))[1:5], '{}') AS "examples!"
               FROM codes
               WHERE vocabulary_id = $1 AND (code = '' OR code <> btrim(code))"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("check C2")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn t2_suppress(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(c.code ORDER BY c.code))[1:5], '{}') AS "examples!"
               FROM terms t
               JOIN codes c USING (code_id)
               WHERE c.vocabulary_id = $1 AND t.umls_suppress NOT IN ('N', 'O', 'E', 'Y')"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("check T2")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn t3_terms(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(c.code ORDER BY c.code))[1:5], '{}') AS "examples!"
               FROM terms t
               JOIN codes c USING (code_id)
               WHERE c.vocabulary_id = $1 AND btrim(t.term) = ''"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("check T3")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn k1_concepts(&mut self) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(umls_cui ORDER BY umls_cui))[1:5], '{}') AS "examples!"
               FROM concepts k
               WHERE NOT EXISTS (SELECT 1 FROM code_concepts cc WHERE cc.concept_id = k.concept_id)"#
        )
        .fetch_one(self.connection())
        .await
        .context("check K1")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn k2_cuis(&mut self) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(quote_literal(umls_cui) ORDER BY umls_cui))[1:5], '{}') AS "examples!"
               FROM concepts
               WHERE umls_cui !~ '^C[0-9]{7}$'"#
        )
        .fetch_one(self.connection())
        .await
        .context("check K2")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn l1_code_concepts(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"WITH umls_codes AS (
                   SELECT DISTINCT c.code_id, c.code
                   FROM codes c
                   JOIN terms t USING (code_id)
                   WHERE c.vocabulary_id = $1 AND t.umls_tty IS NOT NULL
               ),
               term_concepts AS (
                   SELECT DISTINCT t.code_id, t.concept_id
                   FROM terms t
                   JOIN umls_codes USING (code_id)
               ),
               linked AS (
                   SELECT cc.code_id, cc.concept_id
                   FROM code_concepts cc
                   JOIN umls_codes USING (code_id)
               ),
               differing AS (
                   (SELECT * FROM term_concepts EXCEPT SELECT * FROM linked)
                   UNION ALL
                   (SELECT * FROM linked EXCEPT SELECT * FROM term_concepts)
               )
               SELECT COUNT(*) AS "count!",
                      COALESCE((array_agg(u.code || ' ' || k.umls_cui ORDER BY u.code))[1:5], '{}') AS "examples!"
               FROM differing d
               JOIN umls_codes u USING (code_id)
               JOIN concepts k USING (concept_id)"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("check L1")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    async fn l2_target_concepts(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let links = sqlx::query!(
            r#"SELECT c.code AS "code!", k.umls_cui AS "cui!", cc.concept_id AS "concept_id!: ConceptId",
                      cc.target_code_id AS "target_code_id: CodeId",
                      v.origin->>'origin' = 'umls' AS "umls!"
               FROM code_concepts cc
               JOIN codes c USING (code_id)
               JOIN vocabularies v USING (vocabulary_id)
               JOIN concepts k ON k.concept_id = cc.concept_id
               WHERE c.vocabulary_id = $1"#,
            voc_id as VocabularyId,
        )
        .fetch_all(self.connection())
        .await
        .context("check L2")?;
        let targets: Vec<CodeId> = links
            .iter()
            .filter_map(|l| l.target_code_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let primary = self.primary_concepts_by_id(&targets).await?;
        let mut examples: Vec<String> = links
            .iter()
            .filter(|l| match (l.umls, l.target_code_id) {
                (true, target) => target.is_some(),
                (false, None) => true,
                (false, Some(target)) => {
                    primary
                        .get(&target)
                        .and_then(Primary::concept_id)
                        .map(|k| k.0)
                        != Some(l.concept_id.0)
                }
            })
            .map(|l| format!("{} {}", l.code, l.cui))
            .collect();
        examples.sort();
        let count = examples.len() as i64;
        examples.truncate(EXAMPLES);
        Ok(Found { count, examples })
    }

    async fn r2_self_parents(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!", COALESCE((array_agg(c.code ORDER BY c.code))[1:5], '{}') AS "examples!"
               FROM relations r
               JOIN codes c ON c.code_id = r.code1_id
               WHERE r.vocabulary_id = $1 AND r.code1_id = r.code2_id"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("check R2")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }

    /// The codes on a cycle or below one, by removing codes without parents
    /// until none is left
    async fn r3_cycles(&mut self, voc_id: VocabularyId) -> anyhow::Result<Found> {
        let edges = sqlx::query!(
            r#"SELECT code1_id AS "parent!: CodeId", code2_id AS "child!: CodeId"
               FROM relations
               WHERE vocabulary_id = $1 AND type = 'PC' AND code1_id <> code2_id"#,
            voc_id as VocabularyId,
        )
        .fetch_all(self.connection())
        .await
        .context("check R3")?;
        let mut parents: HashMap<CodeId, usize> = HashMap::new();
        let mut children: HashMap<CodeId, Vec<CodeId>> = HashMap::new();
        for e in &edges {
            *parents.entry(e.child).or_default() += 1;
            parents.entry(e.parent).or_default();
            children.entry(e.parent).or_default().push(e.child);
        }
        let mut roots: VecDeque<CodeId> = parents
            .iter()
            .filter(|(_, n)| **n == 0)
            .map(|(c, _)| *c)
            .collect();
        while let Some(code) = roots.pop_front() {
            for child in children.get(&code).into_iter().flatten() {
                let n = parents.get_mut(child).expect("child of an edge");
                *n -= 1;
                if *n == 0 {
                    roots.push_back(*child);
                }
            }
        }
        let cyclic: Vec<i32> = parents
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(c, _)| c.0)
            .collect();
        if cyclic.is_empty() {
            return Ok(Found {
                count: 0,
                examples: vec![],
            });
        }
        let mut examples = sqlx::query_scalar!(
            r#"SELECT code AS "code!" FROM codes WHERE code_id = ANY($1) ORDER BY code LIMIT 5"#,
            &cyclic,
        )
        .fetch_all(self.connection())
        .await
        .context("check R3")?;
        examples.truncate(EXAMPLES);
        Ok(Found {
            count: cyclic.len() as i64,
            examples,
        })
    }

    async fn m1_meaning_changes(&mut self) -> anyhow::Result<Found> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!",
                      COALESCE((array_agg(vs.name || '@' || vs.version || ' ' || c.code ORDER BY c.code))[1:5], '{}') AS "examples!"
               FROM code_meaning_changes m
               JOIN codes c USING (code_id)
               JOIN vocabularies_series vs USING (vocabulary_id)
               WHERE NOT EXISTS (
                   SELECT 1
                   FROM codes c2
                   JOIN vocabularies v2 USING (vocabulary_id)
                   WHERE c2.code = c.code
                     AND v2.vocabulary_series_id = vs.vocabulary_series_id
                     AND v2.position > vs.position
               )"#
        )
        .fetch_one(self.connection())
        .await
        .context("check M1")?;
        Ok(Found {
            count: r.count,
            examples: r.examples,
        })
    }
}

fn report(violations: Vec<Violation>) -> anyhow::Result<()> {
    if violations.is_empty() {
        return Ok(());
    }
    let lines: Vec<String> = violations
        .iter()
        .map(|v| {
            let more = if v.count > v.examples.len() as i64 {
                ", ..."
            } else {
                ""
            };
            format!(
                "{} {} — {} violations: {}{more}",
                v.id,
                v.invariant,
                v.count,
                v.examples.join(", ")
            )
        })
        .collect();
    anyhow::bail!(
        "invariants of the codes database broken:\n{}",
        lines.join("\n")
    )
}
