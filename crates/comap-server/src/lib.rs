pub mod account;
pub mod code_mapper;
mod openapi;
pub mod persistency;
pub mod review;
pub mod session;
pub mod sessions;
pub mod vocabularies;

use axum::Router;
use axum::http::StatusCode;
use axum_login::AuthManagerLayerBuilder;
use comap_codes::CodesPool;
use sqlx::PgPool;

use comap_app::db::AppPool;

/// The error with its causes, for anyhow errors
pub(crate) fn error_message(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

/// The enclosing request span identifies the request. The backtrace is the one
/// of the anyhow error, or captured here for other errors.
pub(crate) fn log_error(e: impl Into<anyhow::Error>) -> anyhow::Error {
    let e = e.into();
    tracing::error!(
        error = %format_args!("{e:#}"),
        backtrace = %e.backtrace(),
        "internal server error"
    );
    e
}

pub(crate) fn internal_error(e: impl Into<anyhow::Error>) -> StatusCode {
    log_error(e);
    StatusCode::INTERNAL_SERVER_ERROR
}

#[derive(Clone, serde::Deserialize)]
pub struct Config {
    pub umls_api_key: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub contact_email: String,
    #[serde(default)]
    pub peregrine_resource_url: String,
}

pub async fn router(
    codes_pool: CodesPool,
    app_pool: PgPool,
    session_pool: PgPool,
    config: Config,
    api_base_url: String,
) -> anyhow::Result<Router> {
    let app = AppPool::new(app_pool);
    let session_layer = sessions::layer(session_pool).await?;
    let backend = sessions::Backend::new(app.clone());
    let auth_layer = AuthManagerLayerBuilder::new(backend, session_layer).build();
    Ok(Router::new()
        .merge(code_mapper::router(codes_pool.clone(), config.clone()))
        .merge(persistency::router(
            app.clone(),
            codes_pool.clone(),
            config.url.clone(),
        ))
        .nest_service("/review", review::router(app.clone()))
        .nest_service("/session", session::router())
        .nest_service("/account", account::router(app))
        .nest_service("/vocabularies", vocabularies::router(codes_pool))
        .layer(axum::middleware::from_fn(sessions::record_user))
        .layer(auth_layer)
        .layer(axum::middleware::from_fn(sessions::capture_request_span))
        .merge(openapi::router(&api_base_url)?))
}
