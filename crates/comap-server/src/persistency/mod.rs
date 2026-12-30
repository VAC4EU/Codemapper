use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::StatusCode,
    routing::{delete, get, post},
};

use crate::internal_error;
use crate::sessions::User;
use comap_app::db::AppPool;
use comap_app::model::ProjectPermission;
use comap_codes::CodesPool;

mod code_lists_csv;
mod mappings;
mod projects;
mod users;

pub(crate) const SAVE_REVISION_BODY_LIMIT: usize = 100 * 1024 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub app: AppPool,
    pub codes: CodesPool,
    pub base_url: String,
}

pub fn router(app: AppPool, codes: CodesPool, base_url: String) -> Router {
    let state = AppState {
        app,
        codes,
        base_url,
    };
    Router::new()
        .route("/mappings", post(mappings::create_mapping))
        .route("/mappings/{shortkey}", delete(mappings::delete_mapping))
        .route("/mappings/{shortkey}/info", get(mappings::mapping_info))
        .route(
            "/mappings/{shortkey}/meta",
            get(mappings::get_mapping_meta).post(mappings::set_mapping_meta),
        )
        .route(
            "/mappings/{shortkey}/description",
            get(mappings::get_mapping_description).post(mappings::set_mapping_description),
        )
        .route(
            "/mappings/{shortkey}/latest-revision",
            get(mappings::mapping_latest_revision),
        )
        .route(
            "/mappings/{shortkey}/revision/{version}",
            get(mappings::mapping_revision),
        )
        .route(
            "/mappings/{shortkey}/revisions",
            get(mappings::mapping_revisions),
        )
        .route(
            "/mappings/{shortkey}/save-revision",
            post(mappings::save_revision).layer(DefaultBodyLimit::max(SAVE_REVISION_BODY_LIMIT)),
        )
        .route(
            "/mappings/{shortkey}/name",
            post(mappings::set_mapping_name),
        )
        .route(
            "/mappings/code-lists-csv",
            get(code_lists_csv::code_lists_csv_get).post(code_lists_csv::code_lists_csv),
        )
        .route(
            "/projects",
            get(projects::get_projects).post(projects::create_project),
        )
        .route("/projects/{project}", delete(projects::delete_project))
        .route("/projects/{project}/name", post(projects::rename_project))
        .route(
            "/projects/{project}/user-role",
            post(projects::set_project_user_role),
        )
        .route(
            "/projects/{project}/user-roles",
            get(projects::project_user_roles),
        )
        .route(
            "/projects/{project}/mappings",
            get(mappings::project_mappings),
        )
        .route(
            "/projects/{project}/latest-mapping-revisions",
            get(mappings::project_latest_revisions),
        )
        .route(
            "/projects/{project}/mappings/{name}/info-old-name",
            get(mappings::mapping_info_by_old_name),
        )
        .route("/users", get(users::get_users).post(users::create_user))
        .route("/users/password", post(users::set_user_password))
        .route("/users/admin", post(users::set_user_admin))
        .route(
            "/users/project-permissions",
            get(projects::user_project_permissions),
        )
        .route(
            "/users/project-permission/{project}",
            get(projects::user_project_permission),
        )
        .with_state(state)
}

pub async fn assert_project_role(
    app: &AppPool,
    user: &User,
    project: &str,
    min: ProjectPermission,
) -> Result<(), StatusCode> {
    if user.is_admin {
        return Ok(());
    }
    match app.project_role(&user.username, project).await {
        Ok(Some(r)) if r.implies(&min) => Ok(()),
        Ok(_) => Err(StatusCode::FORBIDDEN),
        Err(e) => Err(internal_error(e)),
    }
}

pub async fn mapping_project_and_assert_role(
    app: &AppPool,
    user: &User,
    shortkey: &str,
    min: ProjectPermission,
) -> Result<String, StatusCode> {
    let project = app
        .mapping_project_name(shortkey)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;
    assert_project_role(app, user, &project, min).await?;
    Ok(project)
}
