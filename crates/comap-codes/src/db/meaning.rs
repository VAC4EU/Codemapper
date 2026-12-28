use std::collections::HashSet;

use anyhow::Context as _;

use crate::{CodeId, CodesTx, VocabularyId};

impl CodesTx {
    /// Replaces the codes of the vocabulary whose meaning changed. Fails for
    /// codes that the vocabulary or the older versions of its series do not
    /// have.
    pub async fn set_meaning_changes(
        &mut self,
        voc_id: VocabularyId,
        codes: &[String],
    ) -> anyhow::Result<()> {
        let rows = sqlx::query!(
            r#"SELECT c.code, c.code_id AS "code_id: CodeId",
                      EXISTS (
                          SELECT FROM codes c2
                          JOIN vocabularies v2 USING (vocabulary_id)
                          WHERE c2.code = c.code
                            AND v2.vocabulary_series_id = v.vocabulary_series_id
                            AND v2.position > v.position
                      ) AS "in_older!"
               FROM codes c
               JOIN vocabularies v USING (vocabulary_id)
               WHERE c.vocabulary_id = $1 AND c.code = ANY($2)"#,
            voc_id.0,
            codes,
        )
        .fetch_all(self.connection())
        .await
        .context("could not look up codes with changed meaning")?;
        let found: HashSet<&str> = rows.iter().map(|r| r.code.as_str()).collect();
        let unknown: Vec<&str> = codes
            .iter()
            .map(String::as_str)
            .filter(|c| !found.contains(c))
            .collect();
        anyhow::ensure!(unknown.is_empty(), "unknown codes {}", unknown.join(", "));
        let new: Vec<&str> = rows
            .iter()
            .filter(|r| !r.in_older)
            .map(|r| r.code.as_str())
            .collect();
        anyhow::ensure!(
            new.is_empty(),
            "codes not in an older version {}",
            new.join(", ")
        );

        sqlx::query!(
            "DELETE FROM code_meaning_changes
             WHERE code_id IN (SELECT code_id FROM codes WHERE vocabulary_id = $1)",
            voc_id.0,
        )
        .execute(self.connection())
        .await?;
        let code_ids: Vec<CodeId> = rows.iter().map(|r| r.code_id).collect();
        sqlx::query!(
            "INSERT INTO code_meaning_changes (code_id) SELECT * FROM UNNEST($1::int4[])",
            &code_ids as &[CodeId],
        )
        .execute(self.connection())
        .await
        .context("could not insert meaning changes")?;
        Ok(())
    }
}
