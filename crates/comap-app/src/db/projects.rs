use std::collections::HashMap;

use super::{AppPool, AppTx};
use crate::model::{ProjectInfo, ProjectPermission, User, UserRole};

struct ProjectRoleRow {
    name: String,
    role: Option<String>,
}

impl AppPool {
    pub async fn project_role(
        &self,
        username: &str,
        project: &str,
    ) -> sqlx::Result<Option<ProjectPermission>> {
        let role = sqlx::query_scalar!(
            r#"SELECT up.role AS "role!" FROM users u
               JOIN users_projects up ON up.user_id = u.id
               JOIN projects p ON p.id = up.project_id
               WHERE u.username = $1 AND p.name = $2"#,
            username,
            project,
        )
        .fetch_optional(&self.0)
        .await?;
        Ok(role.and_then(|c| ProjectPermission::from_char(&c)))
    }

    pub async fn mapping_project_name(&self, shortkey: &str) -> sqlx::Result<Option<String>> {
        sqlx::query_scalar!(
            "SELECT p.name FROM case_definitions cd \
             JOIN projects p ON p.id = cd.project_id \
             WHERE cd.shortkey = $1",
            shortkey,
        )
        .fetch_optional(&self.0)
        .await
    }

    pub async fn project_permissions_for_user(
        &self,
        username: &str,
    ) -> sqlx::Result<HashMap<String, ProjectPermission>> {
        let rows = sqlx::query_as!(
            ProjectRoleRow,
            r#"SELECT p.name, up.role AS "role?"
               FROM users u
               INNER JOIN users_projects up ON up.user_id = u.id
               INNER JOIN projects p ON p.id = up.project_id
               WHERE u.username = $1"#,
            username,
        )
        .fetch_all(&self.0)
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let role = ProjectPermission::from_char(row.role.as_deref()?)?;
                Some((row.name, role))
            })
            .collect())
    }

    pub async fn project_user_roles(&self, project_name: &str) -> sqlx::Result<Vec<UserRole>> {
        let rows = sqlx::query!(
            r#"SELECT u.username, COALESCE(u.email, '') AS "email!", u.is_admin, up.role AS "role!"
               FROM projects p
               INNER JOIN users_projects up ON up.project_id = p.id
               INNER JOIN users u ON u.id = up.user_id
               WHERE p.name = $1"#,
            project_name,
        )
        .fetch_all(&self.0)
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let role = ProjectPermission::from_char(&row.role)?;
                Some(UserRole {
                    user: User {
                        username: row.username,
                        email: row.email,
                        is_admin: row.is_admin,
                    },
                    role,
                })
            })
            .collect())
    }

    pub async fn list_projects_for_user(
        &self,
        username: &str,
        is_admin: bool,
    ) -> sqlx::Result<Vec<ProjectInfo>> {
        let rows = if is_admin {
            sqlx::query_as!(
                ProjectRoleRow,
                "SELECT DISTINCT p.name, up.role AS \"role?\" \
                 FROM projects p \
                 LEFT JOIN ( \
                   SELECT up.* FROM users_projects up \
                   JOIN users u ON u.id = up.user_id \
                   WHERE u.username = $1 \
                 ) up ON up.project_id = p.id \
                 WHERE p.status IS DISTINCT FROM 'DELETED'",
                username,
            )
            .fetch_all(&self.0)
            .await?
        } else {
            sqlx::query_as!(
                ProjectRoleRow,
                "SELECT p.name, up.role AS \"role?\" \
                 FROM users u \
                 INNER JOIN users_projects up ON up.user_id = u.id \
                 INNER JOIN projects p ON p.id = up.project_id \
                 WHERE u.username = $1 AND p.status IS DISTINCT FROM 'DELETED'",
                username,
            )
            .fetch_all(&self.0)
            .await?
        };
        Ok(rows
            .into_iter()
            .map(|row| ProjectInfo {
                name: row.name,
                role: row.role.and_then(|c| ProjectPermission::from_char(&c)),
            })
            .collect())
    }
}

impl AppTx {
    pub async fn create_project(&mut self, name: &str) -> sqlx::Result<()> {
        sqlx::query!("INSERT INTO projects (name) VALUES ($1)", name)
            .execute(&mut *self.0)
            .await?;
        Ok(())
    }

    pub async fn rename_project(&mut self, old_name: &str, new_name: &str) -> sqlx::Result<()> {
        sqlx::query!(
            "UPDATE projects SET name = $1 WHERE name = $2",
            new_name,
            old_name,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn delete_project(&mut self, name: &str) -> sqlx::Result<()> {
        sqlx::query!(
            "UPDATE projects SET status = 'DELETED' WHERE name = $1",
            name
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn set_project_user_role(
        &mut self,
        project_name: &str,
        username: &str,
        role: Option<ProjectPermission>,
    ) -> sqlx::Result<()> {
        match role {
            None => {
                sqlx::query!(
                    "DELETE FROM users_projects \
                     WHERE project_id IN (SELECT id FROM projects WHERE name = $1) \
                     AND user_id IN (SELECT id FROM users WHERE username = $2)",
                    project_name,
                    username,
                )
                .execute(&mut *self.0)
                .await?;
            }
            Some(role) => {
                sqlx::query!(
                    "INSERT INTO users_projects (user_id, project_id, role) \
                     SELECT u.id, p.id, $1 \
                     FROM users u, projects p \
                     WHERE u.username = $2 AND p.name = $3 \
                     ON CONFLICT (user_id, project_id) DO UPDATE SET role = $1",
                    role.to_char(),
                    username,
                    project_name,
                )
                .execute(&mut *self.0)
                .await?;
            }
        }
        Ok(())
    }
}
