//! Lookups of concepts, codes and vocabularies in the codes database, in
//! the types of the mapping format
use std::collections::HashMap;

use comap_app::model::{Code, CodeMeaning, CodeTerm, TermType, mapping};

use comap_codes::CodesConn;
use comap_codes::SeriesVocabulary;
use comap_codes::db::lookup;
use comap_shared::SeriesName;
use comap_shared::{CodeId, VocabularyId, VocabularyVersion};

use super::model::{ConceptsCodes, DatabaseCodes, ServerVocabulary};

pub struct Lookup<'a> {
    codes_conn: &'a mut CodesConn,
}

fn voc_id(series: &SeriesName) -> VocabularyId {
    VocabularyId(series.0.clone())
}

/// The descendants in one version by ancestor code
pub type VersionDescendants = HashMap<String, Vec<lookup::DescendantCode>>;

/// The descendants in the versions of their ancestor
pub fn merge_descendants(
    descendants: Vec<(VocabularyVersion, VersionDescendants)>,
) -> HashMap<String, HashMap<CodeId, Code>> {
    let order: Vec<VocabularyVersion> = descendants.iter().map(|(x, _)| x.clone()).collect();
    let mut meanings: HashMap<String, HashMap<CodeId, Vec<(i32, CodeMeaning)>>> = HashMap::new();
    for (version, by_ancestor) in descendants {
        for (ancestor, descendants) in by_ancestor {
            let ancestor = meanings.entry(ancestor).or_default();
            for d in descendants {
                let term = CodeTerm {
                    versions: vec![version.clone()],
                    term: d.term,
                    status: d.status.into(),
                    term_type: d.term_type.map(TermType::from),
                };
                ancestor
                    .entry(CodeId(d.code))
                    .or_default()
                    .push((d.meaning, CodeMeaning::new(term)));
            }
        }
    }
    meanings
        .into_iter()
        .map(|(ancestor, descendants)| {
            let descendants = descendants
                .into_iter()
                .map(|(id, meanings)| (id, Code::grouped(meanings, &order)))
                .collect();
            (ancestor, descendants)
        })
        .collect()
}

impl<'a> Lookup<'a> {
    pub fn new(codes_conn: &'a mut CodesConn) -> Self {
        Self { codes_conn }
    }

    /// Every version of the vocabularies, or of every series if there are
    /// none, ordered by series, latest first. Unknown vocabularies drop out.
    pub async fn resolve(
        &mut self,
        voc_ids: &[VocabularyId],
    ) -> anyhow::Result<Vec<SeriesVocabulary>> {
        let series: Vec<SeriesName> = if voc_ids.is_empty() {
            self.codes_conn.list_series().await?
        } else {
            voc_ids.iter().map(|id| SeriesName(id.0.clone())).collect()
        };
        self.codes_conn.resolve_vocabularies(&series).await
    }

    /// The versions of each code, grouped by meaning, latest first
    pub async fn server_meanings(
        &mut self,
        voc_id: &VocabularyId,
        codes: &[String],
    ) -> anyhow::Result<HashMap<String, Vec<Vec<VocabularyVersion>>>> {
        let vocabularies = self.resolve(std::slice::from_ref(voc_id)).await?;
        let mut result = HashMap::new();
        for (code, versions) in self.codes_conn.cuis_for_codes(codes, &vocabularies).await? {
            let mut meanings: Vec<(i32, Vec<VocabularyVersion>)> = vec![];
            for v in versions {
                match meanings.iter_mut().find(|(m, _)| *m == v.meaning) {
                    Some((_, vs)) => vs.push(v.version),
                    None => meanings.push((v.meaning, vec![v.version])),
                }
            }
            result.insert(code, meanings.into_iter().map(|(_, vs)| vs).collect());
        }
        Ok(result)
    }

    /// The standard vocabularies, or every series if there are none
    pub async fn vocabularies(
        &mut self,
        voc_ids: &[VocabularyId],
    ) -> anyhow::Result<mapping::Vocabularies> {
        Ok((&*self.resolve(voc_ids).await?).into())
    }

    /// As [`Self::vocabularies`], with the descriptions of the series
    pub async fn server_vocabularies(
        &mut self,
        voc_ids: &[VocabularyId],
    ) -> anyhow::Result<HashMap<VocabularyId, ServerVocabulary>> {
        let resolved = self.resolve(voc_ids).await?;
        let mut descriptions: HashMap<VocabularyId, Option<String>> = resolved
            .iter()
            .map(|v| (voc_id(&v.series), v.description.clone()))
            .collect();
        Ok(mapping::Vocabularies::from(&*resolved)
            .0
            .into_iter()
            .map(|(id, vocabulary)| {
                let description = descriptions.remove(&id).flatten();
                let voc = ServerVocabulary {
                    description,
                    versions: vocabulary.versions,
                };
                (id, voc)
            })
            .collect())
    }

    /// The codes in the versions of the vocabulary that have them, latest
    /// first. Codes in no version drop out.
    pub async fn cuis_for_codes(
        &mut self,
        codes: &[String],
        voc_id: &VocabularyId,
    ) -> anyhow::Result<HashMap<String, Vec<lookup::CodeVersionCuis>>> {
        let vocabularies = self.resolve(std::slice::from_ref(voc_id)).await?;
        self.codes_conn.cuis_for_codes(codes, &vocabularies).await
    }

    /// See [`DatabaseCodes::new`]
    pub async fn database_codes(
        &mut self,
        codes: &[String],
        voc_id: &VocabularyId,
    ) -> anyhow::Result<DatabaseCodes> {
        let vocabularies = self.resolve(std::slice::from_ref(voc_id)).await?;
        let versions = self.codes_conn.cuis_for_codes(codes, &vocabularies).await?;
        DatabaseCodes::new(voc_id, versions, (&*vocabularies).into())
    }

    /// The concepts with codes in the vocabularies, see [`ConceptsCodes::new`]
    pub async fn concepts_codes(
        &mut self,
        cuis: &[String],
        voc_ids: &[VocabularyId],
        ignore_semantic_types: Option<&[String]>,
    ) -> anyhow::Result<ConceptsCodes> {
        if cuis.is_empty() {
            return Ok(ConceptsCodes::default());
        }
        let vocabularies = self.resolve(voc_ids).await?;
        let concept_codes = self.codes_conn.concept_codes(cuis, &vocabularies).await?;
        let names = self.codes_conn.preferred_names(cuis).await?;
        let mut codes: HashMap<VocabularyId, Vec<String>> = HashMap::new();
        for code in &concept_codes {
            codes
                .entry(voc_id(&code.series))
                .or_default()
                .push(code.code.clone());
        }
        let mut code_versions = HashMap::new();
        for (voc_id, mut codes) in codes {
            codes.sort();
            codes.dedup();
            let series: Vec<SeriesVocabulary> = vocabularies
                .iter()
                .filter(|v| v.series.0 == voc_id.0)
                .cloned()
                .collect();
            let versions = self.codes_conn.cuis_for_codes(&codes, &series).await?;
            code_versions.insert(voc_id, versions);
        }
        ConceptsCodes::new(
            concept_codes,
            &code_versions,
            &names,
            (&*vocabularies).into(),
            ignore_semantic_types,
        )
    }

    /// The preferred names of the concepts, by CUI
    pub async fn concept_names(
        &mut self,
        cuis: &[String],
    ) -> anyhow::Result<HashMap<String, String>> {
        self.codes_conn.preferred_names(cuis).await
    }

    /// The concepts with a code that is a parent (`broader`) or a child of a
    /// code of the concepts, as [`Self::concepts_codes`]
    pub async fn related_concepts_codes(
        &mut self,
        cuis: &[String],
        voc_ids: &[VocabularyId],
        broader_not_narrower: bool,
        ignore_semantic_types: Option<&[String]>,
    ) -> anyhow::Result<ConceptsCodes> {
        let vocabularies = self.resolve(voc_ids).await?;
        let related = self
            .codes_conn
            .related_cuis(cuis, &vocabularies, broader_not_narrower)
            .await?;
        self.concepts_codes(&related, voc_ids, ignore_semantic_types)
            .await
    }

    /// The descendants of the codes of each version of the series, latest
    /// version first. Versions that the series does not have drop out.
    pub async fn descendants(
        &mut self,
        voc_id: &VocabularyId,
        codes: &HashMap<VocabularyVersion, Vec<String>>,
    ) -> anyhow::Result<Vec<(VocabularyVersion, VersionDescendants)>> {
        let mut result = vec![];
        for vocabulary in self.resolve(std::slice::from_ref(voc_id)).await? {
            let Some(codes) = codes.get(&vocabulary.version) else {
                continue;
            };
            let descendants = self
                .codes_conn
                .descendants(codes, vocabulary.vocabulary_id)
                .await?;
            result.push((vocabulary.version, descendants));
        }
        Ok(result)
    }
}
