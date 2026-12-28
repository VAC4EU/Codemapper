use std::fmt;

use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};
use axum::{
    Extension,
    extract::{FromRequestParts, Request},
    http::{StatusCode, request::Parts},
    middleware::Next,
    response::Response,
};
use axum_login::tower_sessions::{
    ExpiredDeletion, Expiry, SessionManagerLayer, cookie::time::Duration,
};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower_sessions_sqlx_store::PostgresStore;

use comap_app::db::{AppPool, UserRow};

pub async fn layer(pool: PgPool) -> anyhow::Result<SessionManagerLayer<PostgresStore>> {
    let session_store = PostgresStore::new(pool.clone());
    session_store.migrate().await?;
    tokio::task::spawn(
        session_store
            .clone()
            .continuously_delete_expired(std::time::Duration::from_secs(3600)),
    );
    let layer = SessionManagerLayer::new(session_store)
        .with_name("session")
        .with_expiry(Expiry::OnInactivity(Duration::days(365)));
    Ok(layer)
}

pub type AuthSession = axum_login::AuthSession<Backend>;

/// The span of the `TraceLayer`. The session and auth layers enter spans of
/// their own, so it is not the current span in handlers.
#[derive(Clone)]
pub struct RequestSpan(tracing::Span);

impl RequestSpan {
    pub fn record_username(&self, username: &str) {
        self.0.record("user", tracing::field::display(username));
    }
}

/// To be layered outside of the session and auth layers
pub async fn capture_request_span(mut request: Request, next: Next) -> Response {
    request
        .extensions_mut()
        .insert(RequestSpan(tracing::Span::current()));
    next.run(request).await
}

pub async fn record_user(
    auth_session: AuthSession,
    Extension(span): Extension<RequestSpan>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(user) = &auth_session.user {
        span.record_username(&user.username);
    }
    next.run(request).await
}

/// The authenticated user of a request, an extractor for handlers
#[derive(Clone, serde::Serialize)]
#[serde(transparent)]
pub struct User(pub comap_app::model::User);

impl std::ops::Deref for User {
    type Target = comap_app::model::User;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<SessionUser> for User {
    fn from(u: SessionUser) -> Self {
        User(comap_app::model::User {
            username: u.username,
            email: u.email,
            is_admin: u.is_admin,
        })
    }
}

impl<S> FromRequestParts<S> for User
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let auth_session = AuthSession::from_request_parts(parts, state)
            .await
            .map_err(|(_, message)| crate::internal_error(anyhow::anyhow!(message)))?;
        // Java's assertAuthentificated responds 403 to unauthenticated requests
        auth_session
            .user
            .map(Into::into)
            .ok_or(StatusCode::FORBIDDEN)
    }
}

/// User as tracked by the auth backend, carries the password hash needed for
/// `AuthUser::session_auth_hash` (invalidates sessions on password change).
#[derive(Clone)]
pub struct SessionUser {
    pub username: String,
    pub email: String,
    pub is_admin: bool,
    pub password_hash: String,
}

impl fmt::Debug for SessionUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionUser")
            .field("username", &self.username)
            .field("email", &self.email)
            .field("is_admin", &self.is_admin)
            .finish()
    }
}

impl axum_login::AuthUser for SessionUser {
    type Id = String;

    fn id(&self) -> Self::Id {
        self.username.clone()
    }

    fn session_auth_hash(&self) -> &[u8] {
        self.password_hash.as_bytes()
    }
}

#[derive(Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl From<UserRow> for SessionUser {
    fn from(row: UserRow) -> Self {
        SessionUser {
            username: row.username,
            email: row.email.unwrap_or_default(),
            is_admin: row.is_admin,
            password_hash: row.password,
        }
    }
}

#[derive(Clone)]
pub struct Backend {
    pool: AppPool,
}

impl Backend {
    pub fn new(pool: AppPool) -> Self {
        Self { pool }
    }
}

impl axum_login::AuthnBackend for Backend {
    type User = SessionUser;
    type Credentials = Credentials;
    type Error = sqlx::Error;

    async fn authenticate(&self, creds: Credentials) -> Result<Option<SessionUser>, sqlx::Error> {
        let Some(mut row) = self.pool.find_user(&creds.username).await? else {
            return Ok(None);
        };
        if !verify_password(&row.password, &creds.password) {
            return Ok(None);
        }
        if PasswordHash::new(&row.password).is_err()
            && let Ok(new_hash) = argon2_hash(&creds.password)
        {
            tracing::info!(username = creds.username, "migrate password");
            let mut tx = self.pool.begin().await?;
            tx.set_password_hash(&row.username, &new_hash).await?;
            tx.commit().await?;
            row.password = new_hash;
        }
        Ok(Some(row.into()))
    }

    async fn get_user(&self, user_id: &String) -> Result<Option<SessionUser>, sqlx::Error> {
        Ok(self.pool.find_user(user_id).await?.map(Into::into))
    }
}

fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    format!("{:x}", h.finalize())
}

pub fn argon2_hash(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .to_string())
}

pub(crate) fn verify_password(stored: &str, password: &str) -> bool {
    match PasswordHash::new(stored) {
        Ok(h) => Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .is_ok(),
        Err(_) => stored == sha256_hex(password),
    }
}
