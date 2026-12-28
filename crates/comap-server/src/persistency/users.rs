use axum::{Json, extract::State, http::StatusCode};

use super::AppState;
use crate::internal_error;
use crate::sessions::{User, argon2_hash};

pub async fn get_users(
    State(state): State<AppState>,
    user: User,
) -> Result<Json<Vec<comap_app::model::User>>, StatusCode> {
    let is_owner = state
        .app
        .user_owns_any_project(&user.username)
        .await
        .map_err(internal_error)?;
    if !is_owner && !user.is_admin {
        return Err(StatusCode::FORBIDDEN);
    }
    let users = state.app.list_users().await.map_err(internal_error)?;
    Ok(Json(users))
}

#[derive(serde::Deserialize)]
pub struct CreateUserForm {
    pub username: String,
    pub password: String,
    pub email: String,
}

pub async fn create_user(
    State(state): State<AppState>,
    user: User,
    Json(form): Json<CreateUserForm>,
) -> StatusCode {
    if !user.is_admin {
        return StatusCode::FORBIDDEN;
    }
    if matches!(state.app.user_exists(&form.username).await, Ok(true)) {
        return StatusCode::CONFLICT;
    }
    let hash = match argon2_hash(&form.password) {
        Ok(hash) => hash,
        Err(e) => return internal_error(e),
    };
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.insert_user(&form.username, &hash, &form.email).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

#[derive(serde::Deserialize)]
pub struct SetPasswordForm {
    pub username: String,
    pub password: String,
}

pub async fn set_user_password(
    State(state): State<AppState>,
    user: User,
    Json(form): Json<SetPasswordForm>,
) -> StatusCode {
    if !user.is_admin {
        return StatusCode::FORBIDDEN;
    }
    let hash = match argon2_hash(&form.password) {
        Ok(hash) => hash,
        Err(e) => return internal_error(e),
    };
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.set_password_hash(&form.username, &hash).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAdminForm {
    pub username: String,
    pub is_admin: bool,
}

pub async fn set_user_admin(
    State(state): State<AppState>,
    user: User,
    Json(form): Json<SetAdminForm>,
) -> StatusCode {
    if !user.is_admin {
        return StatusCode::FORBIDDEN;
    }
    let is_admin = form.is_admin;
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.set_admin(&form.username, is_admin).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}
