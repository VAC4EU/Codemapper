use axum::{Router, extract::State, http::StatusCode, routing::post};
use axum_extra::extract::Form;

use super::internal_error;
use super::sessions::{AuthSession, User, argon2_hash, verify_password};
use comap_app::db::AppPool;

pub fn router(pool: AppPool) -> Router {
    Router::new()
        .route("/password", post(password_handler))
        .route("/email", post(email_handler))
        .with_state(pool)
}

// POST /password

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordForm {
    old_password: String,
    new_password: String,
}

async fn password_handler(
    State(pool): State<AppPool>,
    mut auth_session: AuthSession,
    Form(form): Form<ChangePasswordForm>,
) -> StatusCode {
    let Some(mut user) = auth_session.user.clone() else {
        return StatusCode::FORBIDDEN;
    };
    if !verify_password(&user.password_hash, &form.old_password) {
        return StatusCode::FORBIDDEN;
    }
    let new_hash = match argon2_hash(&form.new_password) {
        Ok(new_hash) => new_hash,
        Err(e) => return internal_error(e),
    };
    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.set_password_hash(&user.username, &new_hash).await {
        return internal_error(e);
    }
    if let Err(e) = tx.commit().await {
        return internal_error(e);
    }
    user.password_hash = new_hash;
    // refresh the session's auth hash so the current session survives the password change
    let _ = auth_session.login(&user).await;
    StatusCode::OK
}

// POST /email

#[derive(serde::Deserialize)]
struct ChangeEmailForm {
    email: String,
}

async fn email_handler(
    State(pool): State<AppPool>,
    user: User,
    Form(form): Form<ChangeEmailForm>,
) -> StatusCode {
    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    let updated = match tx.set_email(&user.username, &form.email).await {
        Ok(updated) => updated,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.commit().await {
        return internal_error(e);
    }
    if updated {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    }
}
