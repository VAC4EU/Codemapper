use super::{AppPool, AppTx};
use crate::model::User;

#[derive(sqlx::FromRow)]
pub struct UserRow {
    pub username: String,
    pub password: String,
    pub email: Option<String>,
    pub is_admin: bool,
}

impl AppPool {
    pub async fn find_user(&self, username: &str) -> sqlx::Result<Option<UserRow>> {
        sqlx::query_as!(
            UserRow,
            "SELECT username, password, email, is_admin FROM users WHERE username = $1",
            username,
        )
        .fetch_optional(&self.0)
        .await
    }

    pub async fn user_owns_any_project(&self, username: &str) -> sqlx::Result<bool> {
        sqlx::query_scalar!(
            r#"SELECT EXISTS (
                 SELECT FROM users_projects up
                 JOIN users u ON u.id = up.user_id
                 WHERE u.username = $1 AND up.role = 'O'
               ) AS "exists!""#,
            username,
        )
        .fetch_one(&self.0)
        .await
    }

    pub async fn list_users(&self) -> sqlx::Result<Vec<User>> {
        sqlx::query_as!(
            User,
            r#"SELECT username, COALESCE(email, '') AS "email!", is_admin FROM users"#
        )
        .fetch_all(&self.0)
        .await
    }

    pub async fn user_exists(&self, username: &str) -> sqlx::Result<bool> {
        sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT FROM users WHERE username = $1) AS "exists!""#,
            username,
        )
        .fetch_one(&self.0)
        .await
    }
}

impl AppTx {
    pub async fn set_password_hash(
        &mut self,
        username: &str,
        password_hash: &str,
    ) -> sqlx::Result<()> {
        sqlx::query!(
            "UPDATE users SET password = $1 WHERE username = $2",
            password_hash,
            username,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn set_email(&mut self, username: &str, email: &str) -> sqlx::Result<bool> {
        let result = sqlx::query!(
            "UPDATE users SET email = $1 WHERE username = $2",
            email,
            username,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn insert_user(
        &mut self,
        username: &str,
        password_hash: &str,
        email: &str,
    ) -> sqlx::Result<()> {
        sqlx::query!(
            "INSERT INTO users (username, password, email) VALUES ($1, $2, $3)",
            username,
            password_hash,
            email,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn set_admin(&mut self, username: &str, is_admin: bool) -> sqlx::Result<()> {
        sqlx::query!(
            "UPDATE users SET is_admin = $1 WHERE username = $2",
            is_admin,
            username,
        )
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }
}
