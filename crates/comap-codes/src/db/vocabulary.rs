use std::ops::DerefMut;

use anyhow::Context as _;
use comap_shared::{SeriesName, VocabularyVersion};
use sqlx::{PgConnection, types::Json};

use crate::{CodesTx, SemanticRelation, Vocabulary, VocabularyId, VocabularyOrigin, db::Codes};

impl<C: DerefMut<Target = PgConnection>> Codes<C> {
    pub async fn find_vocabulary_id(
        &mut self,
        voc: &Vocabulary,
    ) -> anyhow::Result<Option<VocabularyId>> {
        let opt: Option<i32> = sqlx::query_scalar!(
            r#"SELECT vocabulary_id
               FROM vocabularies
               JOIN vocabulary_series USING (vocabulary_series_id)
               WHERE name = $1 AND version = $2"#,
            voc.series.as_str(),
            voc.version.as_str(),
        )
        .fetch_optional(self.connection())
        .await?;
        Ok(opt.map(VocabularyId))
    }

    pub async fn find_vocabulary_origin(
        &mut self,
        voc: &Vocabulary,
    ) -> anyhow::Result<Option<(VocabularyId, VocabularyOrigin)>> {
        let row = sqlx::query!(
            r#"SELECT vocabulary_id AS "vocabulary_id!",
                      origin AS "origin!: Json<VocabularyOrigin>"
               FROM vocabularies_series
               WHERE name = $1 AND version = $2"#,
            voc.series.as_str(),
            voc.version.as_str(),
        )
        .fetch_optional(self.connection())
        .await?;
        Ok(row.map(|r| (VocabularyId(r.vocabulary_id), r.origin.0)))
    }

    pub async fn get_vocabulary_id(&mut self, voc: &Vocabulary) -> anyhow::Result<VocabularyId> {
        self.find_vocabulary_id(voc)
            .await?
            .ok_or(anyhow::anyhow!("unknown vocabulary {voc}"))
    }
}

impl CodesTx {
    /// Deletes the vocabulary and the concepts left without codes
    pub async fn delete_vocabulary(&mut self, voc_id: VocabularyId) -> anyhow::Result<()> {
        sqlx::query!(
            "DELETE FROM vocabularies WHERE vocabulary_id = $1",
            voc_id as VocabularyId,
        )
        .execute(self.connection())
        .await?;
        sqlx::query!(
            r#"DELETE FROM concepts k
               WHERE NOT EXISTS (SELECT 1 FROM code_concepts cc WHERE cc.concept_id = k.concept_id)
                 AND NOT EXISTS (SELECT 1 FROM terms t WHERE t.concept_id = k.concept_id)"#
        )
        .execute(self.connection())
        .await
        .context("could not delete concepts without codes")?;
        Ok(())
    }

    pub async fn ensure_vocabulary_series(&mut self, series: &SeriesName) -> anyhow::Result<()> {
        let result = sqlx::query!(
            r#"INSERT INTO vocabulary_series (name)
               VALUES ($1)
               ON CONFLICT DO NOTHING"#,
            series.as_str(),
        )
        .execute(self.connection())
        .await
        .context("could not create vocabulary series")?;
        if result.rows_affected() == 0 {
            tracing::debug!(%series, "vocabulary series already exists");
        } else {
            tracing::debug!(%series, "created vocabulary series");
        }
        Ok(())
    }

    pub async fn set_series_description(
        &mut self,
        series: &SeriesName,
        description: &str,
    ) -> anyhow::Result<()> {
        let result = sqlx::query!(
            "UPDATE vocabulary_series SET description = $2 WHERE name = $1",
            series.as_str(),
            description,
        )
        .execute(self.connection())
        .await
        .context("could not set vocabulary series description")?;
        anyhow::ensure!(result.rows_affected() == 1, "no vocabulary series {series}");
        Ok(())
    }

    /// The new version is the oldest of its series until
    /// `set_vocabulary_positions` orders them.
    pub async fn create_vocabulary(
        &mut self,
        voc: &Vocabulary,
        origin: &VocabularyOrigin,
    ) -> anyhow::Result<VocabularyId> {
        let id = sqlx::query_scalar!(
            r#"INSERT INTO vocabularies (vocabulary_series_id, version, origin, position)
               VALUES (
                   (SELECT vocabulary_series_id FROM vocabulary_series WHERE name = $1),
                   $2, $3,
                   (SELECT COUNT(*) FROM vocabularies_series WHERE name = $1)::int4
               )
               RETURNING vocabulary_id"#,
            voc.series.as_str(),
            voc.version.as_str(),
            Json(origin) as _,
        )
        .fetch_one(self.connection())
        .await
        .context("could not create vocabulary")?;
        tracing::debug!(voc = voc.to_string(), id, "created vocabulary");
        Ok(VocabularyId(id))
    }

    /// Orders the versions of every series as in `vocabularies`, latest first.
    /// Vocabularies that are not in the database are skipped.
    pub async fn set_vocabulary_positions(
        &mut self,
        vocabularies: &[Vocabulary],
    ) -> anyhow::Result<()> {
        let (series, versions): (Vec<&str>, Vec<&str>) = vocabularies
            .iter()
            .map(|v| (v.series.as_str(), v.version.as_str()))
            .unzip();
        sqlx::query!(
            r#"UPDATE vocabularies v
               SET position = p.position
               FROM (
                   SELECT vocabulary_id,
                          (ROW_NUMBER() OVER (
                              PARTITION BY vocabulary_series_id ORDER BY o.ord
                          ) - 1)::int4 AS position
                   FROM UNNEST($1::text[], $2::text[]) WITH ORDINALITY AS o(name, version, ord)
                   JOIN vocabularies_series USING (name, version)
               ) p
               WHERE v.vocabulary_id = p.vocabulary_id"#,
            &series as &[&str],
            &versions as &[&str],
        )
        .execute(self.connection())
        .await
        .context("could not set vocabulary positions")?;
        Ok(())
    }
}

impl<C: DerefMut<Target = PgConnection>> Codes<C> {
    pub async fn list_vocabularies(&mut self) -> anyhow::Result<Vec<(Vocabulary, VocabularyInfo)>> {
        let rows = sqlx::query!(
            r#"SELECT name, version, origin AS "origin: Json<VocabularyOrigin>",
                      vocabulary_id IN (SELECT vocabulary_id FROM vocabularies_latest) AS "is_latest!"
               FROM vocabularies
               JOIN vocabulary_series USING (vocabulary_series_id)"#
        )
        .fetch_all(self.connection())
        .await
        .context("could not list vocabularies")?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    Vocabulary::new(&r.name, &r.version),
                    VocabularyInfo {
                        version: VocabularyVersion(r.version),
                        origin: r.origin.0,
                        is_latest: r.is_latest,
                    },
                )
            })
            .collect())
    }

    pub async fn list_vocabulary_names(&mut self) -> anyhow::Result<Vec<Vocabulary>> {
        Ok(self
            .list_vocabularies()
            .await?
            .into_iter()
            .map(|(vocabulary, _)| vocabulary)
            .collect())
    }

    pub async fn list_series(&mut self) -> anyhow::Result<Vec<SeriesName>> {
        let series = sqlx::query_scalar!("SELECT name FROM vocabulary_series ORDER BY name")
            .fetch_all(self.connection())
            .await
            .context("could not list vocabulary series")?;
        Ok(series.into_iter().map(SeriesName).collect())
    }

    pub async fn list_series_versions(
        &mut self,
        series: &SeriesName,
    ) -> anyhow::Result<Vec<VocabularyInfo>> {
        let rows = sqlx::query!(
            r#"SELECT v.version, v.origin AS "origin: Json<VocabularyOrigin>",
                      v.vocabulary_id IN (SELECT vocabulary_id FROM vocabularies_latest) AS "is_latest!"
               FROM vocabularies v
               JOIN vocabulary_series vs USING (vocabulary_series_id)
               WHERE vs.name = $1
               ORDER BY v.position"#,
            series.as_str(),
        )
        .fetch_all(self.connection())
        .await
        .context("could not list series versions")?;
        Ok(rows
            .into_iter()
            .map(|r| VocabularyInfo {
                version: VocabularyVersion(r.version),
                origin: r.origin.0,
                is_latest: r.is_latest,
            })
            .collect())
    }

    pub async fn summary(&mut self, voc_id: VocabularyId) -> anyhow::Result<VocabularySummary> {
        struct Stats {
            codes: i64,
            relations: i64,
            pc_relations: i64,
        }
        let stats = sqlx::query_as!(
            Stats,
            r#"SELECT
                   (SELECT COUNT(*) FROM codes     WHERE vocabulary_id = $1)                  AS "codes!",
                   (SELECT COUNT(*) FROM relations WHERE vocabulary_id = $1)                  AS "relations!",
                   (SELECT COUNT(*) FROM relations WHERE vocabulary_id = $1 AND type = 'PC')  AS "pc_relations!""#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await?;

        let roots: Vec<String> = sqlx::query_scalar!(
            r#"SELECT c.code
               FROM codes c
               WHERE c.vocabulary_id = $1
               AND NOT EXISTS (SELECT 1 FROM hierarchies h WHERE h.child_id = c.code_id)
               ORDER BY c.code"#,
            voc_id as VocabularyId,
        )
        .fetch_all(self.connection())
        .await?;

        Ok(VocabularySummary {
            codes: stats.codes,
            relations: stats.relations,
            pc_relations: stats.pc_relations,
            roots,
        })
    }

    pub async fn stats(&mut self, voc_id: VocabularyId) -> anyhow::Result<VocabularyStats> {
        let counts = sqlx::query!(
            r#"SELECT
                   (SELECT COUNT(*) FROM codes WHERE vocabulary_id = $1) AS "codes!",
                   (SELECT COUNT(*) FROM vocs_codes_terms WHERE vocabulary_id = $1) AS "terms!",
                   (SELECT COUNT(*) FROM relations WHERE vocabulary_id = $1 AND type = 'PC') AS "pc_relations!",
                   (SELECT COUNT(*) FROM codes c
                    LEFT JOIN hierarchies h ON h.child_id = c.code_id
                    WHERE c.vocabulary_id = $1 AND h.child_id IS NULL) AS "roots!",
                   (SELECT COUNT(DISTINCT concept_id) FROM codes_concepts WHERE vocabulary_id = $1) AS "concepts!",
                   (SELECT COUNT(*) FROM codes_concepts WHERE vocabulary_id = $1) AS "code_concepts!",
                   (SELECT COUNT(*) FROM codes
                    LEFT JOIN code_concepts USING (code_id)
                    WHERE vocabulary_id = $1 AND concept_id IS NULL) AS "codes_without_concept!""#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("vocabulary stats")?;
        let steps = sqlx::query_as!(
            StepStats,
            r#"SELECT import_step AS step,
                      relation AS "relation: SemanticRelation",
                      COUNT(DISTINCT code_id) AS "codes!"
               FROM codes_concepts
               WHERE vocabulary_id = $1
               GROUP BY import_step, relation
               ORDER BY import_step, relation"#,
            voc_id as VocabularyId,
        )
        .fetch_all(self.connection())
        .await
        .context("vocabulary stats by step")?;
        Ok(VocabularyStats {
            codes: counts.codes,
            terms: counts.terms,
            pc_relations: counts.pc_relations,
            roots: counts.roots,
            concepts: counts.concepts,
            code_concepts: counts.code_concepts,
            codes_without_concept: counts.codes_without_concept,
            steps,
        })
    }

    pub async fn codes(&mut self, voc_id: VocabularyId) -> anyhow::Result<Vec<CodeRow>> {
        sqlx::query_as!(
            CodeRow,
            r#"SELECT c.code, t.term AS "term?"
               FROM codes c
               LEFT JOIN terms t
               ON t.code_id = c.code_id AND t.type = 'preferred'
               WHERE c.vocabulary_id = $1
               ORDER BY c.code"#,
            voc_id as VocabularyId,
        )
        .fetch_all(self.connection())
        .await
        .context("fetch codes")
    }

    /// Every term of every code
    pub async fn terms(&mut self, voc_id: VocabularyId) -> anyhow::Result<Vec<TermRow>> {
        sqlx::query_as!(
            TermRow,
            r#"SELECT c.code, t.type::text AS "type!", t.term
               FROM terms t
               JOIN codes c USING (code_id)
               WHERE c.vocabulary_id = $1
               ORDER BY c.code, t.type, t.term"#,
            voc_id as VocabularyId,
        )
        .fetch_all(self.connection())
        .await
        .context("fetch terms")
    }

    pub async fn vocabulary_metadata(
        &mut self,
        voc_id: VocabularyId,
    ) -> anyhow::Result<VocabularyMetadata> {
        let row = sqlx::query!(
            r#"SELECT name AS "series!",
                      version AS "version!",
                      description,
                      origin AS "origin!: Json<VocabularyOrigin>",
                      (SELECT COUNT(*) FROM codes     WHERE vocabulary_id = $1) AS "codes!",
                      (SELECT COUNT(*) FROM relations WHERE vocabulary_id = $1) AS "relations!"
               FROM vocabularies_series
               WHERE vocabulary_id = $1"#,
            voc_id as VocabularyId,
        )
        .fetch_one(self.connection())
        .await
        .context("fetch vocabulary metadata")?;
        Ok(VocabularyMetadata {
            series: SeriesName(row.series),
            version: row.version,
            description: row.description,
            origin: row.origin.0.to_string(),
            codes: row.codes,
            relations: row.relations,
        })
    }

    pub async fn hierarchy(&mut self, voc_id: VocabularyId) -> anyhow::Result<Vec<HierarchyRow>> {
        sqlx::query_as!(
            HierarchyRow,
            r#"SELECT p.code AS "parent!", c.code AS "child!"
               FROM hierarchies h
               JOIN codes p ON p.code_id = h.parent_id
               JOIN codes c ON c.code_id = h.child_id
               WHERE p.vocabulary_id = $1
               ORDER BY p.code, c.code"#,
            voc_id as VocabularyId,
        )
        .fetch_all(self.connection())
        .await
        .context("fetch hierarchy")
    }

    pub async fn code_concepts(
        &mut self,
        voc_id: VocabularyId,
    ) -> anyhow::Result<Vec<CodeConceptRow>> {
        sqlx::query_as!(
            CodeConceptRow,
            r#"SELECT c.code,
                      k.umls_cui AS cui,
                      cpt.term AS concept_name,
                      cc.relation AS "relation: SemanticRelation",
                      tv.name || '@' || tv.version AS target_vocabulary,
                      t.code AS "target_code?",
                      cc.import_step
               FROM codes c
               JOIN code_concepts cc USING (code_id)
               JOIN concepts k USING (concept_id)
               JOIN concepts_preferred_term cpt USING (concept_id)
               LEFT JOIN codes t ON t.code_id = cc.target_code_id
               LEFT JOIN vocabularies_series tv ON tv.vocabulary_id = t.vocabulary_id
               WHERE c.vocabulary_id = $1
               ORDER BY c.code, k.umls_cui"#,
            voc_id as VocabularyId,
        )
        .fetch_all(self.connection())
        .await
        .context("fetch code concepts")
    }

    pub async fn relations(&mut self, voc_id: VocabularyId) -> anyhow::Result<Vec<RelationRow>> {
        sqlx::query_as!(
            RelationRow,
            r#"SELECT c1.code AS code1, c2.code AS code2, r.type::text AS "type!"
               FROM relations r
               JOIN codes c1 ON c1.code_id = r.code1_id
               JOIN codes c2 ON c2.code_id = r.code2_id
               WHERE r.vocabulary_id = $1
               ORDER BY r.type, c1.code, c2.code"#,
            voc_id as VocabularyId,
        )
        .fetch_all(self.connection())
        .await
        .context("fetch relations")
    }

    async fn latest_version(&mut self, series: &str) -> anyhow::Result<Option<String>> {
        sqlx::query_scalar!(
            r#"SELECT vl.version
               FROM vocabularies_latest vl
               JOIN vocabulary_series USING (vocabulary_series_id)
               WHERE name = $1"#,
            series,
        )
        .fetch_optional(self.connection())
        .await
        .map(|o| o.flatten())
        .map_err(Into::into)
    }

    pub async fn parse_or_latest_vocabulary(
        &mut self,
        voc_str: &str,
    ) -> anyhow::Result<Vocabulary> {
        if let Ok(voc) = voc_str.parse::<Vocabulary>() {
            return Ok(voc);
        }
        let version = self
            .latest_version(voc_str)
            .await?
            .ok_or_else(|| anyhow::anyhow!("unknown vocabulary '{voc_str}'"))?;
        Ok(Vocabulary::new(voc_str, version))
    }
}

#[derive(serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CodeRow {
    pub code: String,
    pub term: Option<String>,
}

#[derive(serde::Serialize)]
pub struct TermRow {
    pub code: String,
    pub r#type: String,
    pub term: String,
}

#[derive(serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct HierarchyRow {
    pub parent: String,
    pub child: String,
}

#[derive(serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CodeConceptRow {
    pub code: String,
    pub cui: String,
    pub concept_name: Option<String>,
    /// Of the code to the concept, if stated by the alignment
    pub relation: Option<SemanticRelation>,
    /// `NAME@VERSION` of the target code
    pub target_vocabulary: Option<String>,
    /// Of a non-UMLS code, the code it was aligned to
    pub target_code: Option<String>,
    /// Of a non-UMLS code, the alignment command that assigned the target code
    pub import_step: Option<String>,
}

#[derive(serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct VocabularyMetadata {
    #[serde(rename = "vocabulary")]
    pub series: SeriesName,
    pub version: String,
    pub description: Option<String>,
    pub origin: String,
    pub codes: i64,
    pub relations: i64,
}

#[derive(serde::Serialize)]
pub struct VocabularyInfo {
    pub version: VocabularyVersion,
    pub origin: VocabularyOrigin,
    pub is_latest: bool,
}

pub struct VocabularySummary {
    pub codes: i64,
    pub relations: i64,
    pub pc_relations: i64,
    pub roots: Vec<String>,
}

pub struct VocabularyStats {
    pub codes: i64,
    pub terms: i64,
    pub pc_relations: i64,
    pub roots: i64,
    pub concepts: i64,
    pub code_concepts: i64,
    pub codes_without_concept: i64,
    pub steps: Vec<StepStats>,
}

/// The codes with a concept from one import step and relation
#[derive(Debug)]
pub struct StepStats {
    pub step: Option<String>,
    pub relation: Option<SemanticRelation>,
    pub codes: i64,
}

pub struct RelationRow {
    pub code1: String,
    pub code2: String,
    pub r#type: String,
}
