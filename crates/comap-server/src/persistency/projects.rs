use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};

use super::{AppState, assert_project_role};
use crate::internal_error;
use crate::sessions::User;
use comap_app::model::{ProjectInfo, ProjectPermission, UserRole};

pub async fn user_project_permissions(
    State(state): State<AppState>,
    user: User,
) -> Result<Json<HashMap<String, ProjectPermission>>, StatusCode> {
    state
        .app
        .project_permissions_for_user(&user.username)
        .await
        .map(Json)
        .map_err(internal_error)
}

pub async fn user_project_permission(
    State(state): State<AppState>,
    user: User,
    Path(project_name): Path<String>,
) -> Result<Json<Option<ProjectPermission>>, StatusCode> {
    let mut perms = state
        .app
        .project_permissions_for_user(&user.username)
        .await
        .map_err(internal_error)?;
    Ok(Json(perms.remove(&project_name)))
}

pub async fn project_user_roles(
    State(state): State<AppState>,
    user: User,
    Path(project_name): Path<String>,
) -> Result<Json<Vec<UserRole>>, StatusCode> {
    assert_project_role(
        &state.app,
        &user,
        &project_name,
        ProjectPermission::Reviewer,
    )
    .await?;
    state
        .app
        .project_user_roles(&project_name)
        .await
        .map(Json)
        .map_err(internal_error)
}

pub async fn get_projects(
    State(state): State<AppState>,
    user: User,
) -> Result<Json<Vec<ProjectInfo>>, StatusCode> {
    let result = state
        .app
        .list_projects_for_user(&user.username, user.is_admin)
        .await
        .map_err(internal_error)?;
    Ok(Json(result))
}

#[derive(serde::Deserialize)]
pub struct CreateProjectForm {
    pub name: String,
}

pub async fn create_project(
    State(state): State<AppState>,
    user: User,
    Json(form): Json<CreateProjectForm>,
) -> StatusCode {
    if !user.is_admin {
        return StatusCode::FORBIDDEN;
    }
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    let result = match tx.create_project(&form.name).await {
        Ok(()) => tx.commit().await,
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => StatusCode::OK,
        Err(e) if e.to_string().contains("unique") || e.to_string().contains("duplicate") => {
            StatusCode::CONFLICT
        }
        Err(e) => internal_error(e),
    }
}

#[derive(serde::Deserialize)]
pub struct RenameForm {
    pub name: String,
}

pub async fn rename_project(
    State(state): State<AppState>,
    user: User,
    Path(project_name): Path<String>,
    Json(form): Json<RenameForm>,
) -> StatusCode {
    if !user.is_admin {
        return StatusCode::FORBIDDEN;
    }
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.rename_project(&project_name, &form.name).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

pub async fn delete_project(
    State(state): State<AppState>,
    user: User,
    Path(project_name): Path<String>,
) -> StatusCode {
    if !user.is_admin {
        return StatusCode::FORBIDDEN;
    }
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.delete_project(&project_name).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

#[derive(serde::Deserialize)]
pub struct SetUserRoleForm {
    pub username: String,
    pub role: Option<String>,
}

pub async fn set_project_user_role(
    State(state): State<AppState>,
    user: User,
    Path(project_name): Path<String>,
    Json(form): Json<SetUserRoleForm>,
) -> StatusCode {
    let authorized = user.is_admin || {
        match state.app.project_role(&user.username, &project_name).await {
            Ok(Some(r)) => r.implies(&ProjectPermission::Owner),
            _ => false,
        }
    };
    if !authorized {
        return StatusCode::FORBIDDEN;
    }
    let role = match form.role.as_deref() {
        None => None,
        Some(r) => match ProjectPermission::from_name(r) {
            Some(p) => Some(p),
            None => return StatusCode::BAD_REQUEST,
        },
    };
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx
        .set_project_user_role(&project_name, &form.username, role)
        .await
    {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}
