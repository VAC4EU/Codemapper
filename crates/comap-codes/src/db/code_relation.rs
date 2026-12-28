use anyhow::Context as _;

use crate::{CodeId, CodesTx, RelationType, VocabularyId};

impl CodesTx {
    pub async fn insert_relations(
        &mut self,
        voc_id: VocabularyId,
        code1_ids: &[CodeId],
        code2_ids: &[CodeId],
        rel_types: &[RelationType],
    ) -> anyhow::Result<()> {
        tracing::debug!(count = code1_ids.len(), "inserting relations");
        sqlx::query!(
            r#"INSERT INTO relations (vocabulary_id, code1_id, code2_id, type)
           SELECT $1, *
           FROM UNNEST($2::int4[], $3::int4[], $4::relation_type[])"#,
            voc_id as VocabularyId,
            &code1_ids as &[CodeId],
            &code2_ids as &[CodeId],
            &rel_types as &[RelationType],
        )
        .execute(self.connection())
        .await
        .context("could not insert relations")?;
        Ok(())
    }
}
