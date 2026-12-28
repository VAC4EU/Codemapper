use std::io::{Write as _, stdin, stdout};

pub mod database;
pub mod import;
pub mod mappings;
pub mod umls;
pub mod vocabularies;
pub mod vocabulary;

pub use comap_codes::{
    CodeId, CodesConn, CodesPool, CodesTx, ConceptId, RelationType, SemanticRelation, TermType,
    Vocabulary, VocabularyId, VocabularyOrigin, db, util,
};

pub fn ask(question: &str) -> anyhow::Result<String> {
    let mut stdout = stdout();
    write!(&mut stdout, "{question}")?;
    stdout.flush()?;
    let mut answer = String::new();
    stdin().read_line(&mut answer)?;
    Ok(answer)
}
