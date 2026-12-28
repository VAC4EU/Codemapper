use std::collections::HashMap;

use serde_json::value::RawValue;

use super::{AppPool, AppTx};
use crate::migration::{self, StoredRevision, Version, Versioned};
use crate::model::{MappingInfo, MappingMeta};
use crate::model::{RawRevision, Revision, RevisionInfo};

/// Version of the dummy revision of a mapping from the old CodeMapper that was
/// never saved
pub const LEGACY_VERSION: i32 = 0;

fn legacy_revision_info() -> RevisionInfo {
    RevisionInfo {
        version: LEGACY_VERSION,
        author: String::new(),
        timestamp: String::new(),
        summary: "Imported from old CodeMapper".into(),
    }
}

fn load(info: RevisionInfo, version: Version, json: &str) -> anyhow::Result<StoredRevision> {
    Ok(StoredRevision {
        info,
        data: Versioned::parse(version, json)?,
    })
}

fn migration_summary(report: &migration::Report) -> String {
    let mut summary = "Migrated to the latest format".to_string();
    if !report.is_empty() {
        summary.push_str("\n\n");
        summary.push_str(&report.messages().join("\n"));
    }
    summary
}

impl AppPool {
    pub async fn project_mappings(&self, project: &str) -> sqlx::Result<Vec<MappingInfo>> {
        let rows = sqlx::query!(
            r#"SELECT cd.shortkey, cd.name, cd.status, cd.meta::TEXT AS "meta!", cd.description
               FROM projects p
               INNER JOIN case_definitions cd ON cd.project_id = p.id
               WHERE p.name = $1 AND (cd.status IS NULL OR cd.status != 'DELETED')"#,
            project,
        )
        .fetch_all(&self.0)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| MappingInfo {
                mapping_shortkey: row.shortkey,
                mapping_name: row.name,
                project_name: project.to_string(),
                status: row.status,
                meta: serde_json::from_str(&row.meta).unwrap_or_default(),
                description: row.description,
            })
            .collect())
    }

    pub async fn project_latest_revisions(
        &self,
        project: &str,
    ) -> sqlx::Result<HashMap<String, RevisionInfo>> {
        let rows = sqlx::query!(
            r#"SELECT pcd.case_definition_shortkey AS "shortkey!", r.version AS "version!",
                 r.timestamp::TEXT AS "timestamp!", u.username, r.summary AS "summary!"
               FROM projects_case_definitions pcd
               INNER JOIN case_definition_latest_revision r ON pcd.case_definition_id = r.case_definition_id
               INNER JOIN users u ON u.id = r.user_id
               WHERE pcd.project_name = $1"#,
            project,
        )
        .fetch_all(&self.0)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let info = RevisionInfo {
                    version: row.version,
                    author: row.username,
                    timestamp: row.timestamp,
                    summary: row.summary,
                };
                (row.shortkey, info)
            })
            .collect())
    }

    pub async fn mapping_info_by_old_name(
        &self,
        project: &str,
        old_name: &str,
    ) -> sqlx::Result<Option<MappingInfo>> {
        let row = sqlx::query!(
            r#"SELECT mapping_shortkey AS "mapping_shortkey!", mapping_name AS "mapping_name!",
                 project_name AS "project_name!"
               FROM projects_mappings_shortkey
               WHERE project_name = $1 AND mapping_old_name = $2"#,
            project,
            old_name,
        )
        .fetch_optional(&self.0)
        .await?;
        Ok(row.map(|row| MappingInfo {
            mapping_shortkey: row.mapping_shortkey,
            mapping_name: row.mapping_name,
            project_name: row.project_name,
            status: None,
            meta: MappingMeta::default(),
            description: String::new(),
        }))
    }

    pub async fn mapping_info(&self, shortkey: &str) -> sqlx::Result<Option<MappingInfo>> {
        let row = sqlx::query!(
            r#"SELECT mapping_name AS "mapping_name!", project_name AS "project_name!",
                 mapping_status, mapping_meta::TEXT AS "mapping_meta!",
                 mapping_description AS "mapping_description!"
               FROM projects_mappings_shortkey WHERE mapping_shortkey = $1"#,
            shortkey,
        )
        .fetch_optional(&self.0)
        .await?;
        Ok(row.map(|row| MappingInfo {
            mapping_shortkey: shortkey.to_string(),
            mapping_name: row.mapping_name,
            project_name: row.project_name,
            status: row.mapping_status,
            meta: serde_json::from_str(&row.mapping_meta).unwrap_or_default(),
            description: row.mapping_description,
        }))
    }

    pub async fn mapping_meta(&self, shortkey: &str) -> sqlx::Result<Option<MappingMeta>> {
        let meta_json = sqlx::query_scalar!(
            r#"SELECT meta::TEXT AS "meta!" FROM case_definitions WHERE shortkey = $1"#,
            shortkey,
        )
        .fetch_optional(&self.0)
        .await?;
        Ok(meta_json.and_then(|json| serde_json::from_str(&json).ok()))
    }

    pub async fn mapping_description(&self, shortkey: &str) -> sqlx::Result<Option<String>> {
        sqlx::query_scalar!(
            "SELECT description FROM case_definitions WHERE shortkey = $1",
            shortkey,
        )
        .fetch_optional(&self.0)
        .await
    }

    async fn legacy_state(&self, shortkey: &str) -> sqlx::Result<Option<String>> {
        sqlx::query_scalar!(
            r#"SELECT state AS "state!" FROM case_definitions WHERE shortkey = $1 AND state <> ''"#,
            shortkey,
        )
        .fetch_optional(&self.0)
        .await
    }

    /// Info, format version and stored data of a revision, the latest one
    /// without `version`
    async fn stored_revision(
        &self,
        shortkey: &str,
        version: Option<i32>,
    ) -> anyhow::Result<Option<(RevisionInfo, Version, String)>> {
        let row = sqlx::query!(
            r#"SELECT r.version AS "version!", r.mapping::TEXT AS "mapping!",
                 r.mapping ->> 'formatVersion' AS format_version,
                 r.mapping #>> '{meta,formatVersion}' AS version_v1,
                 r.timestamp::TEXT AS "timestamp!", r.summary AS "summary!", u.username
               FROM (SELECT r.*
                     FROM case_definitions cd
                     INNER JOIN case_definition_revisions r ON r.case_definition_id = cd.id
                     WHERE cd.shortkey = $1 AND ($2::int4 IS NULL OR r.version = $2)
                     ORDER BY r.version DESC LIMIT 1) r
               INNER JOIN users u ON u.id = r.user_id"#,
            shortkey,
            version,
        )
        .fetch_optional(&self.0)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let info = RevisionInfo {
            version: row.version,
            author: row.username,
            timestamp: row.timestamp,
            summary: row.summary,
        };
        let format_version =
            Version::detect(row.format_version.as_deref(), row.version_v1.as_deref())?;
        Ok(Some((info, format_version, row.mapping)))
    }

    /// The latest revision. A legacy mapping gives its state with a dummy
    /// revision info, see [`LEGACY_VERSION`].
    pub async fn latest_revision(&self, shortkey: &str) -> anyhow::Result<Option<StoredRevision>> {
        if let Some((info, version, json)) = self.stored_revision(shortkey, None).await? {
            return load(info, version, &json).map(Some);
        }
        match self.legacy_state(shortkey).await? {
            Some(state) => load(legacy_revision_info(), Version::Legacy, &state).map(Some),
            None => Ok(None),
        }
    }

    /// The latest revision with its mapping as stored, which must be in the
    /// latest format. A legacy mapping is migrated, see [`LEGACY_VERSION`].
    pub async fn latest_raw_revision(&self, shortkey: &str) -> anyhow::Result<Option<RawRevision>> {
        if let Some((info, version, json)) = self.stored_revision(shortkey, None).await? {
            anyhow::ensure!(
                version == Version::LATEST,
                "{shortkey}: revision {} is in format {version:?}, run `comap mappings migrate-format`",
                info.version,
            );
            return Ok(Some(RawRevision {
                info,
                mapping: RawValue::from_string(json)?,
            }));
        }
        let Some(state) = self.legacy_state(shortkey).await? else {
            return Ok(None);
        };
        let (mapping, report) = migration::migrate(Version::Legacy, &state)?;
        report.log(shortkey);
        Ok(Some(RawRevision {
            info: legacy_revision_info(),
            mapping: serde_json::value::to_raw_value(&mapping)?,
        }))
    }

    /// Shortkeys of the mappings whose latest revision is not in the latest
    /// format, or that have only a legacy state, optionally only in `project`
    pub async fn mappings_with_outdated_format(
        &self,
        project: Option<&str>,
    ) -> sqlx::Result<Vec<String>> {
        sqlx::query_scalar!(
            r#"SELECT pcd.case_definition_shortkey AS "shortkey!"
               FROM projects_case_definitions pcd
               LEFT JOIN case_definition_latest_revision r USING (case_definition_id)
               WHERE (r.mapping IS NOT NULL AND r.mapping ->> 'formatVersion' IS DISTINCT FROM $1
                      OR r.mapping IS NULL
                         AND pcd.case_definition_id IN (SELECT id FROM case_definitions WHERE state <> ''))
                 AND ($2::TEXT IS NULL OR pcd.project_name = $2)
               ORDER BY pcd.project_name, pcd.case_definition_name"#,
            Version::LATEST.id(),
            project,
        )
        .fetch_all(&self.0)
        .await
    }

    /// Shortkeys of the mappings whose latest revision is in the latest
    /// format, optionally only in `project`
    pub async fn mappings_with_latest_format(
        &self,
        project: Option<&str>,
    ) -> sqlx::Result<Vec<String>> {
        sqlx::query_scalar!(
            r#"SELECT pcd.case_definition_shortkey AS "shortkey!"
               FROM projects_case_definitions pcd
               INNER JOIN case_definition_latest_revision r USING (case_definition_id)
               WHERE r.mapping ->> 'formatVersion' = $1
                 AND ($2::TEXT IS NULL OR pcd.project_name = $2)
               ORDER BY pcd.project_name, pcd.case_definition_name"#,
            Version::LATEST.id(),
            project,
        )
        .fetch_all(&self.0)
        .await
    }

    pub async fn revision(
        &self,
        shortkey: &str,
        version: i32,
    ) -> anyhow::Result<Option<StoredRevision>> {
        match self.stored_revision(shortkey, Some(version)).await? {
            Some((info, version, json)) => load(info, version, &json).map(Some),
            None => Ok(None),
        }
    }

    pub async fn mapping_revisions(&self, shortkey: &str) -> sqlx::Result<Vec<RevisionInfo>> {
        sqlx::query_as!(
            RevisionInfo,
            r#"SELECT r.version, u.username AS author, r.timestamp::TEXT AS "timestamp!", r.summary
               FROM case_definition_revisions r
               INNER JOIN case_definitions cd ON r.case_definition_id = cd.id
               INNER JOIN users u ON u.id = r.user_id
               WHERE cd.shortkey = $1
               ORDER BY r.version DESC"#,
            shortkey,
        )
        .fetch_all(&self.0)
        .await
    }
}

impl AppTx {
    pub async fn set_mapping_meta(&mut self, shortkey: &str, meta_json: &str) -> sqlx::Result<()> {
        sqlx::query!(
            "UPDATE case_definitions SET meta = $1::TEXT::jsonb WHERE shortkey = $2",
            meta_json,
            shortkey,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn set_mapping_description(
        &mut self,
        shortkey: &str,
        description: &str,
    ) -> sqlx::Result<()> {
        sqlx::query!(
            "UPDATE case_definitions SET description = $1 WHERE shortkey = $2",
            description,
            shortkey,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn create_case_definition(
        &mut self,
        project_name: &str,
        mapping_name: &str,
        status: Option<&str>,
    ) -> sqlx::Result<Option<String>> {
        sqlx::query_scalar!(
            "INSERT INTO case_definitions (project_id, name, status) \
             SELECT p.id, $1, $2 FROM projects p WHERE p.name = $3 \
             RETURNING shortkey",
            mapping_name,
            status,
            project_name,
        )
        .fetch_optional(&mut *self.0)
        .await
    }

    pub async fn delete_mapping(&mut self, shortkey: &str) -> sqlx::Result<()> {
        sqlx::query!(
            "UPDATE case_definitions SET status = 'DELETED' WHERE shortkey = $1",
            shortkey,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn reopen_mapping(&mut self, shortkey: &str) -> sqlx::Result<()> {
        sqlx::query!(
            "UPDATE case_definitions SET status = NULL WHERE shortkey = $1",
            shortkey,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn insert_revision(
        &mut self,
        shortkey: &str,
        username: &str,
        mapping_json: &str,
        summary: &str,
    ) -> sqlx::Result<Option<(i32, String)>> {
        let row = sqlx::query!(
            r#"INSERT INTO case_definition_revisions (case_definition_id, user_id, mapping, summary)
               SELECT cd.id, u.id, $1::TEXT::jsonb, $2
               FROM case_definitions cd, users u
               WHERE u.username = $3 AND cd.shortkey = $4
               RETURNING version, timestamp::TEXT AS "timestamp!""#,
            mapping_json,
            summary,
            username,
            shortkey,
        )
        .fetch_optional(&mut *self.0)
        .await?;
        Ok(row.map(|row| (row.version, row.timestamp)))
    }

    /// Save the mapping of `revision`, migrated from an older format, as a new
    /// revision by `username`. `None` if another revision was saved since.
    pub async fn save_migrated_revision(
        &mut self,
        shortkey: &str,
        username: &str,
        revision: &Revision,
    ) -> anyhow::Result<Option<RevisionInfo>> {
        let previous_version = if revision.info.version == LEGACY_VERSION {
            None
        } else {
            Some(revision.info.version)
        };
        let summary = migration_summary(&revision.migration);
        let stored = serde_json::to_string(&revision.mapping)?;
        let inserted = self
            .insert_revision_after(shortkey, username, &stored, &summary, previous_version)
            .await?;
        Ok(inserted.map(|(version, timestamp)| RevisionInfo {
            version,
            author: username.to_string(),
            timestamp,
            summary,
        }))
    }

    /// Like [`Self::insert_revision`], but only if the latest revision is still
    /// `previous_version`, `None` for a mapping without revisions
    pub async fn insert_revision_after(
        &mut self,
        shortkey: &str,
        username: &str,
        mapping_json: &str,
        summary: &str,
        previous_version: Option<i32>,
    ) -> sqlx::Result<Option<(i32, String)>> {
        sqlx::query_scalar!(
            "SELECT id FROM case_definitions WHERE shortkey = $1 FOR UPDATE",
            shortkey,
        )
        .fetch_optional(&mut *self.0)
        .await?;
        let row = sqlx::query!(
            r#"INSERT INTO case_definition_revisions (case_definition_id, user_id, mapping, summary)
               SELECT cd.id, u.id, $1::TEXT::jsonb, $2
               FROM case_definitions cd, users u
               WHERE u.username = $3 AND cd.shortkey = $4
                 AND (SELECT max(r.version) FROM case_definition_revisions r
                      WHERE r.case_definition_id = cd.id) IS NOT DISTINCT FROM $5
               RETURNING version, timestamp::TEXT AS "timestamp!""#,
            mapping_json,
            summary,
            username,
            shortkey,
            previous_version,
        )
        .fetch_optional(&mut *self.0)
        .await?;
        Ok(row.map(|row| (row.version, row.timestamp)))
    }

    pub async fn set_mapping_name(&mut self, shortkey: &str, name: &str) -> sqlx::Result<()> {
        sqlx::query!(
            "UPDATE case_definitions SET name = $1 WHERE shortkey = $2",
            name,
            shortkey,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }
}
