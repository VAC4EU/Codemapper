use super::AppPool;

pub struct CaseDefinitionInfo {
    pub name: String,
    pub meta_json: String,
}

impl AppPool {
    pub async fn case_definition_info(
        &self,
        shortkey: &str,
        project: &str,
    ) -> sqlx::Result<Option<CaseDefinitionInfo>> {
        sqlx::query_as!(
            CaseDefinitionInfo,
            r#"SELECT cd.name, cd.meta::TEXT AS "meta_json!"
               FROM case_definitions cd
               JOIN projects p ON p.id = cd.project_id
               WHERE cd.shortkey = $1 AND p.name = $2"#,
            shortkey,
            project,
        )
        .fetch_optional(&self.0)
        .await
    }
}
