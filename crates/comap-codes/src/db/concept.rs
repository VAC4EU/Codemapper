use std::{collections::HashMap, ops::DerefMut};

use anyhow::Context as _;
use sqlx::PgConnection;

use crate::{CodeId, CodesTx, ConceptId, Primary, SemanticRelation, VocabularyId, db::Codes};

impl CodesTx {
    pub async fn insert_cui_concepts(
        &mut self,
        cuis: &[&str],
        semantic_types: &HashMap<String, Vec<String>>,
    ) -> anyhow::Result<HashMap<String, ConceptId>> {
        tracing::debug!(count = cuis.len(), "inserting concepts");
        let semantic_types: Vec<_> = cuis
            .iter()
            .map(|cui| {
                semantic_types
                    .get(*cui)
                    .cloned()
                    .unwrap_or_default()
                    .join("-")
            })
            .collect();
        struct Row {
            umls_cui: String,
            concept_id: ConceptId,
        }
        sqlx::query_as!(
            Row,
            r#"WITH ins AS (
               INSERT INTO concepts (umls_cui, umls_semantic_types)
               SELECT umls_cui, string_to_array(umls_semantic_types, '-')
               FROM UNNEST($1::TEXT[], $2::TEXT[]) AS t(umls_cui, umls_semantic_types)
               ON CONFLICT (umls_cui) DO NOTHING
               RETURNING umls_cui, concept_id
           )
           SELECT umls_cui as "umls_cui!", concept_id as "concept_id!" FROM ins
           UNION ALL
           SELECT c.umls_cui as "umls_cui!", c.concept_id as "concept_id!" FROM concepts c
           WHERE c.umls_cui = ANY($1::text[])
           AND NOT EXISTS (SELECT 1 FROM ins WHERE ins.umls_cui = c.umls_cui)"#,
            cuis as &[&str],
            &semantic_types,
        )
        .fetch_all(self.connection())
        .await
        .context("could not insert concepts")
        .map(|rows| {
            rows.into_iter()
                .map(|r| (r.umls_cui, r.concept_id))
                .collect()
        })
    }

    /// The concepts of non-UMLS codes, each the primary concept of a target code
    pub async fn insert_code_concepts_with_meta(
        &mut self,
        cc_code_ids: &[CodeId],
        cc_concept_ids: &[ConceptId],
        target_code_ids: &[CodeId],
        relations: &[Option<SemanticRelation>],
        import_steps: &[Option<String>],
    ) -> anyhow::Result<()> {
        tracing::debug!(
            count = cc_code_ids.len(),
            "inserting code-concepts with meta"
        );
        sqlx::query!(
            r#"INSERT INTO code_concepts (code_id, concept_id, target_code_id, relation, import_step)
               SELECT * FROM UNNEST(
                   $1::int4[],
                   $2::int4[],
                   $3::int4[],
                   $4::semantic_relation[],
                   $5::text[]
               )
               ON CONFLICT DO NOTHING"#,
            cc_code_ids as &[CodeId],
            cc_concept_ids as &[ConceptId],
            target_code_ids as &[CodeId],
            relations as &[Option<SemanticRelation>],
            import_steps as &[Option<String>],
        )
        .execute(self.connection())
        .await
        .map(drop)
        .context("could not insert code_concepts with meta")
    }

    pub async fn insert_code_concepts(
        &mut self,
        cc_code_ids: &[CodeId],
        cc_concept_ids: &[ConceptId],
    ) -> anyhow::Result<()> {
        tracing::debug!(count = cc_code_ids.len(), "inserting code-concepts");
        sqlx::query!(
            r#"INSERT INTO code_concepts (code_id, concept_id)
               SELECT * FROM UNNEST($1::int4[], $2::int4[])
               ON CONFLICT DO NOTHING"#,
            &cc_code_ids as &[CodeId],
            &cc_concept_ids as &[ConceptId]
        )
        .execute(self.connection())
        .await
        .map(drop)
        .context("could not insert code_concept")
    }
}

impl<C: DerefMut<Target = PgConnection>> Codes<C> {
    /// The primary concept of each code with concepts: of a code with UMLS
    /// terms, the concept of its best-ranked terms, ordered like
    /// `codes_preferred_term` with obsolete terms only if there are no others;
    /// of another code, its only concept. `Tied` if these are several concepts.
    /// Codes without concepts are missing.
    pub async fn primary_concepts_by_id(
        &mut self,
        code_ids: &[CodeId],
    ) -> anyhow::Result<HashMap<CodeId, Primary>> {
        let rows = sqlx::query!(
            r#"WITH best AS (
                   SELECT t.code_id, t.concept_id,
                          rank() OVER (
                              PARTITION BY t.code_id
                              ORDER BY t.umls_suppress = 'O', t.umls_suppress = 'Y', t.umls_rank DESC
                          ) AS r
                   FROM terms t
                   WHERE t.code_id = ANY($1) AND t.umls_tty IS NOT NULL
               ),
               candidates AS (
                   SELECT code_id, MIN(concept_id) AS concept_id, COUNT(DISTINCT concept_id) AS n
                   FROM best
                   WHERE r = 1
                   GROUP BY code_id
                   UNION ALL
                   SELECT cc.code_id, MIN(cc.concept_id), COUNT(*)
                   FROM code_concepts cc
                   WHERE cc.code_id = ANY($1)
                     AND NOT EXISTS (
                         SELECT 1 FROM terms t
                         WHERE t.code_id = cc.code_id AND t.umls_tty IS NOT NULL
                     )
                   GROUP BY cc.code_id
               )
               SELECT p.code_id AS "code_id!: CodeId",
                      p.concept_id AS "concept_id!: ConceptId",
                      cn.umls_cui AS "cui!",
                      p.n AS "n!"
               FROM candidates p
               JOIN concepts cn USING (concept_id)"#,
            code_ids as &[CodeId],
        )
        .fetch_all(self.connection())
        .await
        .context("look up primary concepts")?;
        let mut primary = HashMap::new();
        for r in rows {
            let p = if r.n == 1 {
                Primary::Concept {
                    concept_id: r.concept_id,
                    cui: r.cui,
                }
            } else {
                Primary::Tied
            };
            anyhow::ensure!(
                primary.insert(r.code_id, p).is_none(),
                "code {} has several primary concepts",
                r.code_id.0
            );
        }
        Ok(primary)
    }

    /// The target codes with their primary concept, if any. A target without
    /// a row does not exist.
    pub async fn target_concepts(
        &mut self,
        vocabulary_ids: &[VocabularyId],
        codes: &[&str],
    ) -> anyhow::Result<Vec<TargetConcept>> {
        struct Row {
            code_id: CodeId,
            vocabulary_id: VocabularyId,
            code: String,
        }
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT c.code_id AS "code_id!: CodeId",
                      c.vocabulary_id AS "vocabulary_id!: VocabularyId",
                      c.code AS "code!"
               FROM UNNEST($1::int4[], $2::text[]) AS t(vocabulary_id, code)
               JOIN codes c USING (vocabulary_id, code)"#,
            vocabulary_ids as &[VocabularyId],
            codes as &[&str],
        )
        .fetch_all(self.connection())
        .await
        .context("look up target codes")?;
        let code_ids: Vec<CodeId> = rows.iter().map(|r| r.code_id).collect();
        let primary = self.primary_concepts_by_id(&code_ids).await?;
        Ok(rows
            .into_iter()
            .map(|r| TargetConcept {
                concept_id: primary.get(&r.code_id).and_then(Primary::concept_id),
                code_id: r.code_id,
                vocabulary_id: r.vocabulary_id,
                code: r.code,
            })
            .collect())
    }
}

pub struct TargetConcept {
    pub concept_id: Option<ConceptId>,
    pub code_id: CodeId,
    pub vocabulary_id: VocabularyId,
    pub code: String,
}
