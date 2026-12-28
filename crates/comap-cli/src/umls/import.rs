use std::{
    collections::{HashMap, HashSet},
    path::Path,
    str::FromStr as _,
};

use comap_codes::{
    CodeId, CodesTx, ConceptId, RelationType, TermType, Vocabulary, VocabularyId, VocabularyOrigin,
    db::term::{NewTerm, TermAtom},
    umls::{CodeInfo, RelUmls, UmlsData},
};

/// Imports a vocabulary from a release's META directory, unless the database
/// already has it; returns whether it did. The release has to provide exactly
/// the requested version.
pub async fn import_vocabulary(
    codes_tx: &mut CodesTx,
    meta_dir: &Path,
    vocabulary: &Vocabulary,
    umls_version: &str,
) -> anyhow::Result<bool> {
    if codes_tx.find_vocabulary_id(vocabulary).await?.is_some() {
        tracing::info!(vocabulary = vocabulary.to_string(), "already imported");
        return Ok(false);
    }
    let series = &vocabulary.series;
    let sab = series.as_str();
    let info = super::read::read_vocabulary_info(meta_dir, umls_version, sab)?;
    anyhow::ensure!(
        info.version == *vocabulary.version,
        "UMLS provides {sab}@{} but {vocabulary} was requested",
        info.version,
    );
    tracing::debug!(
        vocabulary = vocabulary.to_string(),
        "import UMLS vocabulary"
    );
    let data = super::read::read_from_dir(meta_dir, umls_version, sab, &vocabulary.version)?;
    let origin = VocabularyOrigin::Umls {
        version: umls_version.to_string(),
    };
    let voc_id = codes_tx.create_vocabulary(vocabulary, &origin).await?;
    codes_tx
        .set_series_description(series, &info.description)
        .await?;
    insert_umls_data(codes_tx, voc_id, &data).await?;
    Ok(true)
}

/// Write the data read from a UMLS release into `voc_id`.
pub async fn insert_umls_data(
    codes_tx: &mut CodesTx,
    voc_id: VocabularyId,
    data: &UmlsData,
) -> anyhow::Result<()> {
    let codes = data.code_infos.keys().map(String::from).collect::<Vec<_>>();
    let code_ids = codes_tx.insert_codes(voc_id, &codes).await?;
    let cuis = cuis(&data.code_infos);
    let concept_ids = codes_tx
        .insert_cui_concepts(&cuis, &data.semantic_types)
        .await?;
    codes_tx
        .insert_terms(&new_terms(&data.code_infos, &code_ids, &concept_ids))
        .await?;
    let (cc_code_ids, cc_concept_ids) = code_concepts(&data.code_infos, &code_ids, &concept_ids);
    codes_tx
        .insert_code_concepts(&cc_code_ids, &cc_concept_ids)
        .await?;
    let (code1_ids, code2_ids, rel_types) =
        relations(&data.relations, &data.parent_childs, &code_ids);
    codes_tx
        .insert_relations(voc_id, &code1_ids, &code2_ids, &rel_types)
        .await?;
    Ok(())
}

fn new_terms(
    codes: &HashMap<String, CodeInfo>,
    code_ids: &HashMap<String, CodeId>,
    concept_ids: &HashMap<String, ConceptId>,
) -> Vec<NewTerm> {
    codes
        .iter()
        .flat_map(|(code, info)| {
            let code_id = code_ids[code];
            info.terms.iter().map(move |term| {
                let type_ = term
                    .tty_class
                    .as_deref()
                    .and_then(|s| TermType::from_str(s).ok())
                    .unwrap_or_else(|| {
                        tracing::warn!("unknown tty {} in UMLS code {}", term.tty, code);
                        TermType::Other
                    });
                NewTerm {
                    code_id,
                    term: term.str.clone(),
                    type_,
                    atom: Some(TermAtom {
                        tty: term.tty.clone(),
                        suppress: term.suppress,
                        rank: term.rank,
                        concept_id: concept_ids[&term.cui],
                    }),
                }
            })
        })
        .collect()
}

pub fn cuis(codes: &HashMap<String, CodeInfo>) -> Vec<&str> {
    codes
        .values()
        .flat_map(CodeInfo::cuis)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect()
}

pub fn code_concepts(
    codes: &HashMap<String, CodeInfo>,
    code_ids: &HashMap<String, CodeId>,
    concept_ids: &HashMap<String, ConceptId>,
) -> (Vec<CodeId>, Vec<ConceptId>) {
    codes
        .iter()
        .flat_map(|(code, info)| {
            let code_id = code_ids[code];
            info.cuis()
                .into_iter()
                .map(move |cui| (code_id, concept_ids[cui]))
        })
        .unzip()
}

pub fn relations(
    relations: &[(String, String, RelUmls)],
    parent_childs: &[(String, String)],
    code_ids: &HashMap<String, CodeId>,
) -> (Vec<CodeId>, Vec<CodeId>, Vec<RelationType>) {
    let mut parent_childs = parent_childs
        .iter()
        .map(|(c1, c2)| (c1.as_str(), c2.as_str()))
        .collect::<HashSet<_>>();
    parent_childs.extend(relations.iter().map(|(c1, c2, rel)| match rel {
        RelUmls::CHD => (c1.as_ref(), c2.as_ref()),
        RelUmls::PAR => (c2.as_ref(), c1.as_ref()),
    }));
    let ((parents, children), rels) = parent_childs
        .iter()
        .filter_map(|(code1, code2)| {
            let Some(id1) = code_ids.get(*code1).copied() else {
                tracing::warn!(id = code1, "unknown code");
                return None;
            };
            let Some(id2) = code_ids.get(*code2).copied() else {
                tracing::warn!(id = code2, "unknown code");
                return None;
            };
            if id1 == id2 {
                tracing::debug!(id = code1, "code is its own parent, skipped");
                return None;
            }
            Some(((id1, id2), RelationType::PC))
        })
        .unzip();
    (parents, children, rels)
}
