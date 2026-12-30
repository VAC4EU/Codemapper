use std::collections::HashMap;

use anyhow::Context as _;

use crate::{CodeId, CodesTx, VocabularyId};

impl CodesTx {
    pub async fn insert_codes(
        &mut self,
        VocabularyId(voc_id): VocabularyId,
        codes: &[String],
    ) -> anyhow::Result<HashMap<String, CodeId>> {
        tracing::debug!(voc_id, n = codes.len(), "inserting codes");
        struct Row {
            code: String,
            code_id: CodeId,
        }
        let rows = sqlx::query_as!(
            Row,
            r#"INSERT INTO codes (vocabulary_id, code)
               SELECT $1, code
               FROM UNNEST($2::text[]) AS code
               RETURNING code, code_id"#,
            voc_id,
            codes,
        )
        .fetch_all(self.connection())
        .await
        .context("could not insert codes")?;
        Ok(rows.into_iter().map(|r| (r.code, r.code_id)).collect())
    }
}
