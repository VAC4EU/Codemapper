use axum::{
    Extension, Router,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
    routing::get,
};
use axum_extra::extract::Form;

use super::internal_error;
use super::sessions::{AuthSession, Credentials, RequestSpan, User};

pub fn router() -> Router {
    Router::new().route(
        "/",
        get(get_user_handler)
            .post(login_handler)
            .delete(logout_handler),
    )
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(get_user_handler, login_handler, logout_handler,))]
pub(crate) struct ApiDoc;

#[derive(serde::Serialize, utoipa::ToSchema)]
struct LoginResult {
    success: bool,
    /// The logged-in user, if successful
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<comap_app::model::User>)]
    user: Option<User>,
    /// Why the login failed, if unsuccessful
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

// GET /session

/// Get the logged-in user
#[utoipa::path(
    get,
    path = "",
    responses(
        (status = 200, description = "The logged-in user", body = comap_app::model::User),
        (status = 204, description = "Not logged in"),
    )
)]
async fn get_user_handler(auth_session: AuthSession) -> Response {
    match auth_session.user {
        Some(user) => Json(User::from(user)).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

// POST /session (login)

/// Log in
#[utoipa::path(
    post,
    path = "",
    request_body(content = Credentials, content_type = "application/x-www-form-urlencoded"),
    responses((status = 200, body = LoginResult))
)]
async fn login_handler(
    mut auth_session: AuthSession,
    Extension(span): Extension<RequestSpan>,
    Form(creds): Form<Credentials>,
) -> Json<LoginResult> {
    let user = match auth_session.authenticate(creds).await {
        Ok(Some(user)) => user,
        Ok(None) => {
            return Json(LoginResult {
                success: false,
                user: None,
                error: Some("Invalid username or password".into()),
            });
        }
        Err(_) => {
            return Json(LoginResult {
                success: false,
                user: None,
                error: Some("Internal error".into()),
            });
        }
    };
    if auth_session.login(&user).await.is_err() {
        return Json(LoginResult {
            success: false,
            user: None,
            error: Some("Internal error".into()),
        });
    }
    span.record_username(&user.username);
    Json(LoginResult {
        success: true,
        user: Some(user.into()),
        error: None,
    })
}

// DELETE /session (logout)

/// Log out
#[utoipa::path(
    delete,
    path = "",
    responses((status = 200))
)]
async fn logout_handler(mut auth_session: AuthSession) -> StatusCode {
    match auth_session.logout().await {
        Ok(_) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}
