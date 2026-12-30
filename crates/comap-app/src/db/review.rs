use super::{AppPool, AppTx};

/// Row of `review_all_messages_shortkey`
pub struct ReviewMessageRow {
    pub cui: Option<String>,
    pub sab: Option<String>,
    pub code: Option<String>,
    pub topic_id: Option<i32>,
    pub topic_heading: Option<String>,
    pub created_by: Option<String>,
    pub created_at: Option<String>,
    pub resolved: Option<bool>,
    pub resolved_user: Option<String>,
    pub resolved_timestamp: Option<String>,
    pub message_id: Option<i32>,
    pub message_author: Option<String>,
    pub message_timestamp: Option<String>,
    pub message_content: Option<String>,
    pub is_read: Option<bool>,
}

impl AppPool {
    /// Kept flat since the caller folds the rows into a nested
    /// by-concept/by-code/general structure.
    pub async fn review_all_messages(
        &self,
        shortkey: &str,
        username: &str,
    ) -> sqlx::Result<Vec<ReviewMessageRow>> {
        sqlx::query_as!(
            ReviewMessageRow,
            "SELECT \
               cui::TEXT, sab, code, topic_id, topic_heading, created_by, \
               created_at::TEXT, resolved, resolved_user, resolved_timestamp::TEXT, \
               message_id, message_author, message_timestamp::TEXT, message_content, is_read \
             FROM review_all_messages_shortkey($1::TEXT::shortkey, $2::TEXT)",
            shortkey,
            username,
        )
        .fetch_all(&self.0)
        .await
    }

    pub async fn check_topic_belongs(&self, topic_id: i32, shortkey: &str) -> sqlx::Result<bool> {
        let topic_shortkey = sqlx::query_scalar!(
            "SELECT cd.shortkey FROM review_topic t \
             INNER JOIN case_definitions cd ON cd.id = t.case_definition_id \
             WHERE t.id = $1",
            topic_id,
        )
        .fetch_optional(&self.0)
        .await?;
        Ok(topic_shortkey.is_some_and(|s| s == shortkey))
    }

    pub async fn topic_is_resolved(&self, topic_id: i32) -> sqlx::Result<bool> {
        let resolved =
            sqlx::query_scalar!("SELECT resolved FROM review_topic WHERE id = $1", topic_id)
                .fetch_optional(&self.0)
                .await?;
        Ok(resolved.unwrap_or(true))
    }

    pub async fn topic_creator(&self, topic_id: i32) -> sqlx::Result<Option<String>> {
        sqlx::query_scalar!("SELECT review_topic_created_by($1) AS creator", topic_id)
            .fetch_one(&self.0)
            .await
    }
}

impl AppTx {
    #[allow(clippy::too_many_arguments)]
    pub async fn create_topic(
        &mut self,
        shortkey: &str,
        cui: Option<&str>,
        sab: Option<&str>,
        code: Option<&str>,
        heading: Option<&str>,
        created_by: Option<&str>,
        created_at: &str,
    ) -> sqlx::Result<Option<i32>> {
        let topic_id = sqlx::query_scalar!(
            "SELECT topic_id FROM review_new_topic_shortkey($1::TEXT::shortkey, $2, $3, $4, $5, $6, $7::TEXT)",
            shortkey,
            cui,
            sab,
            code,
            heading,
            created_by,
            created_at,
        )
        .fetch_optional(&mut *self.0)
        .await?;
        Ok(topic_id.flatten())
    }

    pub async fn create_topic_now(
        &mut self,
        shortkey: &str,
        cui: Option<&str>,
        sab: Option<&str>,
        code: Option<&str>,
        heading: &str,
        created_by: &str,
    ) -> sqlx::Result<Option<i32>> {
        let topic_id = sqlx::query_scalar!(
            "SELECT topic_id FROM review_new_topic_shortkey($1::TEXT::shortkey, $2, $3, $4, $5, $6, NOW()::TEXT)",
            shortkey,
            cui,
            sab,
            code,
            heading,
            created_by,
        )
        .fetch_optional(&mut *self.0)
        .await?;
        Ok(topic_id.flatten())
    }

    pub async fn create_message(
        &mut self,
        topic_id: i32,
        content: &str,
        username: Option<&str>,
        timestamp: &str,
    ) -> sqlx::Result<()> {
        sqlx::query_scalar!(
            "SELECT message_id FROM review_new_message($1, $2, $3, $4::TEXT)",
            topic_id,
            content,
            username,
            timestamp,
        )
        .fetch_optional(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn create_message_now(
        &mut self,
        topic_id: i32,
        content: &str,
        username: &str,
    ) -> sqlx::Result<()> {
        sqlx::query_scalar!(
            "SELECT message_id FROM review_new_message($1, $2, $3, NOW()::TEXT)",
            topic_id,
            content,
            username,
        )
        .fetch_optional(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn resolve_topic(
        &mut self,
        topic_id: i32,
        username: Option<&str>,
        timestamp: &str,
    ) -> sqlx::Result<()> {
        sqlx::query_scalar!(
            "SELECT review_resolve_topic($1::INT4, $2::TEXT, str_to_timestamp($3, '1970-01-01'::TIMESTAMP))",
            topic_id,
            username,
            timestamp,
        )
        .fetch_one(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn resolve_topic_now(&mut self, topic_id: i32, username: &str) -> sqlx::Result<()> {
        sqlx::query_scalar!(
            "SELECT review_resolve_topic($1::INT4, $2::TEXT, NOW()::TIMESTAMP)",
            topic_id,
            username,
        )
        .fetch_one(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn reset_topic_read(&mut self, topic_id: i32) -> sqlx::Result<()> {
        sqlx::query!("SELECT review_reset_mark_read($1)", topic_id)
            .execute(&mut *self.0)
            .await?;
        Ok(())
    }

    /// Scoped to the topic so the caller's belongs/resolved checks on the
    /// topic also cover the edited message; only the author may edit.
    pub async fn edit_message(
        &mut self,
        message_id: i32,
        topic_id: i32,
        username: &str,
        content: &str,
    ) -> sqlx::Result<bool> {
        let result = sqlx::query!(
            "UPDATE review_message m \
             SET content = $4 \
             FROM users u \
             WHERE m.id = $1 AND m.topic_id = $2 \
               AND u.id = m.author_id AND u.username = $3",
            message_id,
            topic_id,
            username,
            content,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn mark_topic_read(&mut self, topic_id: i32, username: &str) -> sqlx::Result<()> {
        sqlx::query!(
            "SELECT review_mark_topic_read($1, $2::TEXT)",
            topic_id,
            username
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }
}
