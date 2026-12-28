use anyhow::Context as _;

use crate::{CodeId, CodesTx, ConceptId, TermId, TermType, umls::Suppress};

/// A term to insert. `atom` is the MRCONSO atom it came from, absent for
/// vocabularies imported from CSV.
pub struct NewTerm {
    pub code_id: CodeId,
    pub term: String,
    pub type_: TermType,
    pub atom: Option<TermAtom>,
}

/// Keeps the atom columns together, so a term cannot carry one without the
/// others — the `umls_atom_whole` constraint, in the type.
pub struct TermAtom {
    pub tty: String,
    pub suppress: Suppress,
    pub rank: i32,
    pub concept_id: ConceptId,
}

impl CodesTx {
    pub async fn insert_terms(&mut self, terms: &[NewTerm]) -> anyhow::Result<Vec<TermId>> {
        tracing::debug!(count = terms.len(), "inserting terms");
        let code_ids: Vec<CodeId> = terms.iter().map(|t| t.code_id).collect();
        let texts: Vec<&str> = terms.iter().map(|t| t.term.as_str()).collect();
        let types: Vec<TermType> = terms.iter().map(|t| t.type_).collect();
        let ttys: Vec<Option<&str>> = terms
            .iter()
            .map(|t| t.atom.as_ref().map(|a| a.tty.as_str()))
            .collect();
        let suppress: Vec<Option<&str>> = terms
            .iter()
            .map(|t| t.atom.as_ref().map(|a| a.suppress.as_str()))
            .collect();
        let ranks: Vec<Option<i32>> = terms
            .iter()
            .map(|t| t.atom.as_ref().map(|a| a.rank))
            .collect();
        let concept_ids: Vec<Option<ConceptId>> = terms
            .iter()
            .map(|t| t.atom.as_ref().map(|a| a.concept_id))
            .collect();
        sqlx::query_scalar!(
            r#"INSERT INTO terms (code_id, term, type, umls_tty, umls_suppress, umls_rank, concept_id)
               SELECT * FROM UNNEST($1::int4[], $2::text[], $3::term_type[], $4::text[], $5::text[], $6::int4[], $7::int4[])
               RETURNING term_id as "id: TermId""#,
            &code_ids as &[CodeId],
            &texts as &[&str],
            &types as &[TermType],
            &ttys as &[Option<&str>],
            &suppress as &[Option<&str>],
            &ranks as &[Option<i32>],
            &concept_ids as &[Option<ConceptId>],
        )
        .fetch_all(self.connection())
        .await
        .context("could not insert terms")
    }
}
