//! Lookups of codes and concepts in the versions of vocabulary series

use std::{
    collections::{HashMap, HashSet},
    ops::DerefMut,
};

use comap_shared::{SeriesName, VocabularyVersion};
use sqlx::{PgConnection, types::Json};

use crate::{
    CodeId, CodeStatus, Primary, SeriesVocabulary, TermType, VocabularyId, VocabularyOrigin,
    db::Codes,
};

#[derive(Debug, Clone, PartialEq)]
pub struct VersionTerm {
    pub version: VocabularyVersion,
    pub term: String,
    /// The versions of a code with the same `meaning` have the same meaning
    pub meaning: i32,
    pub status: CodeStatus,
    /// Of `term`
    pub term_type: Option<TermType>,
}

fn code_status(status: Option<&str>) -> anyhow::Result<CodeStatus> {
    Ok(match status {
        None | Some("active") => CodeStatus::Active,
        Some("suppressible") => CodeStatus::Suppressible,
        Some("obsolete") => CodeStatus::Obsolete,
        Some(other) => anyhow::bail!("unknown code status {other}"),
    })
}

/// How a code is in a concept in a version
#[derive(Debug, Clone, PartialEq)]
pub struct LinkVersion {
    pub version: VocabularyVersion,
    /// The code's best term in the concept, or its preferred term if it is in
    /// the concept through a target code
    pub term: Option<String>,
    pub term_type: Option<TermType>,
    /// The code is in the concept only through obsolete terms, of its target
    /// if it has one, but not obsolete itself
    pub retired: bool,
}

/// A code of a concept in a series
#[derive(Debug, Clone)]
pub struct ConceptCode {
    pub cui: String,
    pub series: SeriesName,
    pub code: String,
    /// The versions that link the code to the concept, latest first
    pub versions: Vec<VersionTerm>,
    /// As `versions`
    pub links: Vec<LinkVersion>,
    pub semantic_types: Vec<String>,
}

/// A code that matches an autocomplete query
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct MatchedCode {
    pub voc_id: comap_shared::VocabularyId,
    pub id: String,
    /// Preferred term in the latest version
    pub term: String,
}

/// The codes of a concept that match an autocomplete query
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct CodeMatchGroup {
    /// One of the concepts of the codes in any version, none for a single
    /// code without concept in all versions
    pub cui: Option<String>,
    /// Preferred name of the concept, or term of the first code
    pub name: String,
    pub codes: Vec<MatchedCode>,
}

/// A code in one version, with the CUIs of its concepts in that version
#[derive(Debug, Clone)]
pub struct CodeVersionCuis {
    pub version: VocabularyVersion,
    pub term: String,
    pub meaning: i32,
    pub status: CodeStatus,
    /// Of `term`
    pub term_type: Option<TermType>,
    pub cuis: Vec<String>,
}

/// The primary concept of a code in a version
pub struct PrimaryConcept {
    pub code: String,
    pub version: VocabularyVersion,
    pub primary: Primary,
}

#[derive(Debug, Clone)]
pub struct DescendantCode {
    pub code: String,
    pub term: String,
    pub meaning: i32,
    pub status: CodeStatus,
    /// Of `term`
    pub term_type: Option<TermType>,
}

fn ids(vocabularies: &[SeriesVocabulary]) -> Vec<i32> {
    vocabularies.iter().map(|v| v.vocabulary_id.0).collect()
}

impl<C: DerefMut<Target = PgConnection>> Codes<C> {
    /// Every version of each series, ordered by series, latest first. Unknown
    /// series drop out.
    pub async fn resolve_vocabularies(
        &mut self,
        series: &[SeriesName],
    ) -> anyhow::Result<Vec<SeriesVocabulary>> {
        let series: Vec<&str> = series.iter().map(|s| s.as_str()).collect();
        let rows = sqlx::query!(
            r#"SELECT vocabulary_id AS "vocabulary_id!", name AS "series!", description,
                      version AS "version!", origin AS "origin!: Json<VocabularyOrigin>"
               FROM vocabularies_series
               WHERE name = ANY($1::text[])
               ORDER BY name, position"#,
            &series as &[&str],
        )
        .fetch_all(self.connection())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| SeriesVocabulary {
                vocabulary_id: VocabularyId(r.vocabulary_id),
                series: SeriesName(r.series),
                description: r.description,
                version: VocabularyVersion(r.version),
                origin: r.origin.0,
            })
            .collect())
    }

    /// Codes whose code or preferred term starts with `prefix`, at most
    /// `limit`
    pub async fn autocomplete_code(
        &mut self,
        prefix: &str,
        vocabularies: &[SeriesVocabulary],
        limit: i64,
    ) -> anyhow::Result<Vec<CodeMatchGroup>> {
        if prefix.is_empty() {
            return Ok(vec![]);
        }
        let pattern = format!("{}%", prefix.to_uppercase());
        let rows = sqlx::query!(
            r#"WITH by_code AS (
                   SELECT DISTINCT c.code, vs.name AS series
                   FROM codes c
                   JOIN vocabularies_series vs USING (vocabulary_id)
                   WHERE upper(c.code) LIKE $1
                     AND c.vocabulary_id = ANY($2::int4[])
                   ORDER BY c.code, vs.name
                   LIMIT $3
               ),
               by_term AS (
                   SELECT DISTINCT c.code, vs.name AS series
                   FROM terms t
                   JOIN codes c USING (code_id)
                   JOIN vocabularies_series vs USING (vocabulary_id)
                   WHERE t.type = 'preferred' AND upper(t.term) LIKE $1
                     AND c.vocabulary_id = ANY($2::int4[])
                   ORDER BY c.code, vs.name
                   LIMIT $3
               ),
               matched AS (
                   SELECT * FROM by_code UNION SELECT * FROM by_term
               ),
               latest AS (
                   SELECT DISTINCT ON (m.code, m.series)
                          m.code, m.series, COALESCE(pt.term, '') AS term,
                          MIN(cc.umls_cui) OVER (PARTITION BY m.code, m.series) AS umls_cui
                   FROM matched m
                   JOIN vocabularies_series vs ON vs.name = m.series
                   JOIN codes c USING (vocabulary_id, code)
                   LEFT JOIN codes_preferred_term pt USING (code_id)
                   LEFT JOIN codes_concepts cc USING (code_id)
                   WHERE vs.vocabulary_id = ANY($2::int4[])
                   ORDER BY m.code, m.series, vs.position
               )
               SELECT l.code AS "code!", l.series AS "series!", l.term AS "term!",
                      l.umls_cui, cpt.term AS "concept_name?"
               FROM latest l
               LEFT JOIN concepts_preferred_term cpt USING (umls_cui)
               ORDER BY l.code, l.series
               LIMIT $3"#,
            pattern,
            &ids(vocabularies),
            limit,
        )
        .fetch_all(self.connection())
        .await?;
        let mut groups: Vec<CodeMatchGroup> = vec![];
        for r in rows {
            let code = MatchedCode {
                voc_id: comap_shared::VocabularyId(r.series),
                id: r.code,
                term: r.term,
            };
            let group = match &r.umls_cui {
                Some(cui) => groups.iter_mut().find(|g| g.cui.as_ref() == Some(cui)),
                None => None,
            };
            match group {
                Some(group) => group.codes.push(code),
                None => groups.push(CodeMatchGroup {
                    cui: r.umls_cui,
                    name: r.concept_name.unwrap_or_else(|| code.term.clone()),
                    codes: vec![code],
                }),
            }
        }
        Ok(groups)
    }

    /// Preferred term and CUIs of the codes in the versions that have them,
    /// latest first, by code
    pub async fn cuis_for_codes(
        &mut self,
        codes: &[String],
        vocabularies: &[SeriesVocabulary],
    ) -> anyhow::Result<HashMap<String, Vec<CodeVersionCuis>>> {
        if codes.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query!(
            r#"SELECT c.code AS "code!",
                      v.version AS "version!",
                      COALESCE(pt.term, '') AS "term!",
                      pt.term_type AS "term_type?: TermType",
                      st.status AS "status?",
                      cm.meaning AS "meaning!",
                      ARRAY(SELECT DISTINCT cn.umls_cui
                            FROM code_concepts
                            JOIN concepts cn USING (concept_id)
                            WHERE code_id = c.code_id
                            ORDER BY cn.umls_cui) AS "cuis!"
               FROM codes c
               JOIN vocabularies v USING (vocabulary_id)
               JOIN codes_meaning cm USING (code_id)
               LEFT JOIN codes_preferred_term pt USING (code_id)
               LEFT JOIN codes_status st USING (code_id)
               WHERE c.code = ANY($1)
                 AND c.vocabulary_id = ANY($2::int4[])
               ORDER BY c.code, v.position"#,
            codes,
            &ids(vocabularies),
        )
        .fetch_all(self.connection())
        .await?;
        let mut result: HashMap<String, Vec<CodeVersionCuis>> = HashMap::new();
        for r in rows {
            result.entry(r.code).or_default().push(CodeVersionCuis {
                version: VocabularyVersion(r.version),
                term: r.term,
                meaning: r.meaning,
                status: code_status(r.status.as_deref())?,
                term_type: r.term_type,
                cuis: r.cuis,
            });
        }
        Ok(result)
    }

    /// The primary concept of each code in each version, see
    /// [`Codes::primary_concepts_by_id`]. `vocabularies` are of one series.
    pub async fn primary_concepts(
        &mut self,
        codes: &[String],
        vocabularies: &[SeriesVocabulary],
    ) -> anyhow::Result<Vec<PrimaryConcept>> {
        if codes.is_empty() {
            return Ok(vec![]);
        }
        let rows = sqlx::query!(
            r#"SELECT c.code_id AS "code_id!: CodeId", c.code AS "code!", v.version AS "version!"
               FROM codes c
               JOIN vocabularies v USING (vocabulary_id)
               WHERE c.code = ANY($1)
                 AND c.vocabulary_id = ANY($2::int4[])"#,
            codes,
            &ids(vocabularies),
        )
        .fetch_all(self.connection())
        .await?;
        let code_ids: Vec<CodeId> = rows.iter().map(|r| r.code_id).collect();
        let mut primary = self.primary_concepts_by_id(&code_ids).await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                Some(PrimaryConcept {
                    primary: primary.remove(&r.code_id)?,
                    code: r.code,
                    version: VocabularyVersion(r.version),
                })
            })
            .collect())
    }

    /// The codes of the concepts, ordered by CUI, series and code
    pub async fn concept_codes(
        &mut self,
        cuis: &[String],
        vocabularies: &[SeriesVocabulary],
    ) -> anyhow::Result<Vec<ConceptCode>> {
        if cuis.is_empty() {
            return Ok(vec![]);
        }
        let rows = sqlx::query!(
            r#"SELECT
                   cc.umls_cui AS "umls_cui!",
                   cc.umls_semantic_types,
                   vs.name AS "series!",
                   cc.code AS "code!",
                   vs.version AS "version!",
                   COALESCE(t.term, '') AS "term!",
                   t.term_type AS "term_type?: TermType",
                   st.status AS "status?",
                   bt.term AS "link_term?",
                   bt.term_type AS "link_term_type?: TermType",
                   bt.umls_suppress AS "link_suppress?",
                   cm.meaning AS "meaning!"
               FROM codes_concepts cc
               JOIN vocabularies_series vs USING (vocabulary_id)
               JOIN codes_meaning cm USING (code_id)
               LEFT JOIN codes_preferred_term t USING (code_id)
               LEFT JOIN codes_status st USING (code_id)
               LEFT JOIN code_concepts_best_term bt USING (code_id, concept_id)
               WHERE cc.umls_cui = ANY($1)
                 AND cc.vocabulary_id = ANY($2::int4[])
               ORDER BY cc.umls_cui, vs.name, cc.code, vs.position"#,
            cuis as &[String],
            &ids(vocabularies),
        )
        .fetch_all(self.connection())
        .await?;
        let mut codes: Vec<ConceptCode> = vec![];
        for r in rows {
            let status = code_status(r.status.as_deref())?;
            let link = LinkVersion {
                version: VocabularyVersion(r.version.clone()),
                term: r.link_term,
                term_type: r.link_term_type,
                retired: r.link_suppress.as_deref() == Some("O") && status != CodeStatus::Obsolete,
            };
            let version = VersionTerm {
                version: VocabularyVersion(r.version),
                term: r.term,
                meaning: r.meaning,
                status,
                term_type: r.term_type,
            };
            match codes.last_mut() {
                Some(c) if c.cui == r.umls_cui && *c.series == r.series && c.code == r.code => {
                    c.versions.push(version);
                    c.links.push(link);
                }
                _ => codes.push(ConceptCode {
                    cui: r.umls_cui,
                    series: SeriesName(r.series),
                    code: r.code,
                    versions: vec![version],
                    links: vec![link],
                    semantic_types: r.umls_semantic_types.unwrap_or_default(),
                }),
            }
        }
        Ok(codes)
    }

    /// The preferred term of each concept, by CUI
    pub async fn preferred_names(
        &mut self,
        cuis: &[String],
    ) -> anyhow::Result<HashMap<String, String>> {
        if cuis.is_empty() {
            return Ok(HashMap::new());
        }
        struct PreferredRow {
            umls_cui: String,
            preferred_name: String,
        }
        Ok(sqlx::query_as!(
            PreferredRow,
            r#"SELECT
                   umls_cui AS "umls_cui!",
                   COALESCE(term, '') AS "preferred_name!"
               FROM concepts_preferred_term
               WHERE umls_cui = ANY($1)"#,
            cuis as &[String],
        )
        .fetch_all(self.connection())
        .await?
        .into_iter()
        .map(|r| (r.umls_cui, r.preferred_name))
        .collect())
    }

    /// CUIs of concepts with a code that is a parent (`broader`) or a child of a
    /// code of the concepts in the vocabularies
    pub async fn related_cuis(
        &mut self,
        cuis: &[String],
        vocabularies: &[SeriesVocabulary],
        broader_not_narrower: bool,
    ) -> anyhow::Result<Vec<String>> {
        if cuis.is_empty() {
            return Ok(vec![]);
        }
        // cc1 is the input side (the cui's own codes); cc2 is the related
        // side. For "broader" cc1 is the hierarchy child and cc2 the parent;
        // for "narrower" it's the other way around.
        Ok(sqlx::query_scalar!(
            r#"SELECT DISTINCT cc2.umls_cui AS "umls_cui!"
               FROM codes_concepts cc1
               JOIN hierarchies h ON
                 cc1.code_id = (CASE WHEN $3 THEN h.child_id ELSE h.parent_id END)
               JOIN codes_concepts cc2 ON
                 cc2.code_id = (CASE WHEN $3 THEN h.parent_id ELSE h.child_id END)
               WHERE cc1.umls_cui = ANY($1)
                 AND cc1.vocabulary_id = ANY($2::int4[])"#,
            cuis as &[String],
            &ids(vocabularies),
            broader_not_narrower,
        )
        .fetch_all(self.connection())
        .await?)
    }

    /// The descendants of the codes in the hierarchy of the vocabulary, by
    /// ancestor code and ordered by code
    pub async fn descendants(
        &mut self,
        codes: &[String],
        vocabulary_id: VocabularyId,
    ) -> anyhow::Result<HashMap<String, Vec<DescendantCode>>> {
        if codes.is_empty() {
            return Ok(HashMap::new());
        }
        // The hierarchy below the codes is fetched once and walked per ancestor
        // here, the subtrees shared by the ancestors make the pairs far more
        // numerous than the codes
        let rows = sqlx::query!(
            r#"WITH RECURSIVE reachable AS (
                 SELECT code_id
                 FROM codes
                 WHERE code = ANY($1) AND vocabulary_id = $2
                 UNION
                 SELECT h.child_id
                 FROM reachable r
                 JOIN hierarchies h ON h.parent_id = r.code_id
               )
               SELECT code_id AS "code_id!", c.code AS "code!", COALESCE(t.term, '') AS "term!",
                      t.term_type AS "term_type?: TermType", st.status AS "status?",
                      cm.meaning AS "meaning!",
                      ARRAY(SELECT child_id FROM hierarchies WHERE parent_id = code_id)
                        AS "children!"
               -- DISTINCT replaces the row estimate of the recursion, which is
               -- high enough to join all codes and their terms
               FROM (SELECT DISTINCT code_id FROM reachable) r
               JOIN codes c USING (code_id)
               JOIN codes_meaning cm USING (code_id)
               LEFT JOIN codes_preferred_term t USING (code_id)
               LEFT JOIN codes_status st USING (code_id)"#,
            codes as &[String],
            vocabulary_id.0,
        )
        .fetch_all(self.connection())
        .await?;
        let requested: HashSet<&str> = codes.iter().map(String::as_str).collect();
        let nodes: HashMap<i32, _> = rows.iter().map(|r| (r.code_id, r)).collect();
        let mut result: HashMap<String, Vec<DescendantCode>> = HashMap::new();
        for ancestor in rows.iter().filter(|r| requested.contains(r.code.as_str())) {
            let mut below = HashSet::new();
            let mut pending = ancestor.children.clone();
            while let Some(id) = pending.pop() {
                if below.insert(id) {
                    pending.extend(nodes.get(&id).into_iter().flat_map(|n| &n.children));
                }
            }
            if below.is_empty() {
                continue;
            }
            let mut descendants: Vec<DescendantCode> = below
                .iter()
                .filter_map(|id| nodes.get(id))
                .map(|n| {
                    Ok(DescendantCode {
                        code: n.code.clone(),
                        term: n.term.clone(),
                        meaning: n.meaning,
                        status: code_status(n.status.as_deref())?,
                        term_type: n.term_type,
                    })
                })
                .collect::<anyhow::Result<_>>()?;
            descendants.sort_by(|a, b| a.code.cmp(&b.code));
            result.insert(ancestor.code.clone(), descendants);
        }
        Ok(result)
    }
}
