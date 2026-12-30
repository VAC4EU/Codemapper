use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};

use super::{AppState, assert_project_role, mapping_project_and_assert_role};
use crate::internal_error;
use crate::sessions::User;
use comap_app::model::{MappingInfo, MappingMeta, ProjectPermission};
use comap_app::model::{RawRevision, Revision, RevisionInfo, SaveRevision};

const IMPORT_USER: &str = "Codelist import";

pub async fn project_mappings(
    State(state): State<AppState>,
    user: User,
    Path(project): Path<String>,
) -> Result<Json<Vec<MappingInfo>>, StatusCode> {
    assert_project_role(&state.app, &user, &project, ProjectPermission::Reviewer).await?;
    let result = state
        .app
        .project_mappings(&project)
        .await
        .map_err(internal_error)?;
    Ok(Json(result))
}

pub async fn project_latest_revisions(
    State(state): State<AppState>,
    user: User,
    Path(project): Path<String>,
) -> Result<Json<HashMap<String, RevisionInfo>>, StatusCode> {
    assert_project_role(&state.app, &user, &project, ProjectPermission::Reviewer).await?;
    let result = state
        .app
        .project_latest_revisions(&project)
        .await
        .map_err(internal_error)?;
    Ok(Json(result))
}

pub async fn mapping_info_by_old_name(
    State(state): State<AppState>,
    user: User,
    Path((project, name)): Path<(String, String)>,
) -> Result<Json<MappingInfo>, StatusCode> {
    assert_project_role(&state.app, &user, &project, ProjectPermission::Reviewer).await?;
    let info = state
        .app
        .mapping_info_by_old_name(&project, &name)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(info))
}

pub async fn mapping_info(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
) -> Result<Json<MappingInfo>, StatusCode> {
    let info = state
        .app
        .mapping_info(&shortkey)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;
    assert_project_role(
        &state.app,
        &user,
        &info.project_name,
        ProjectPermission::Reviewer,
    )
    .await?;
    Ok(Json(info))
}

pub async fn get_mapping_meta(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
) -> Result<Json<MappingMeta>, StatusCode> {
    mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await?;
    let meta = state
        .app
        .mapping_meta(&shortkey)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(meta))
}

pub async fn set_mapping_meta(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
    Json(meta): Json<MappingMeta>,
) -> StatusCode {
    if mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Editor)
        .await
        .is_err()
    {
        return StatusCode::FORBIDDEN;
    }
    let Ok(meta_json) = serde_json::to_string(&meta) else {
        return StatusCode::BAD_REQUEST;
    };
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.set_mapping_meta(&shortkey, &meta_json).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

pub async fn get_mapping_description(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
) -> Result<Json<String>, StatusCode> {
    mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await?;
    let description = state
        .app
        .mapping_description(&shortkey)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(description))
}

pub async fn set_mapping_description(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
    body: String,
) -> StatusCode {
    if mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Editor)
        .await
        .is_err()
    {
        return StatusCode::FORBIDDEN;
    }
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.set_mapping_description(&shortkey, &body).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateMappingForm {
    project_name: String,
    mapping_name: String,
}

pub async fn create_mapping(
    State(state): State<AppState>,
    user: User,
    Json(form): Json<CreateMappingForm>,
) -> Result<Response, StatusCode> {
    assert_project_role(
        &state.app,
        &user,
        &form.project_name,
        ProjectPermission::Owner,
    )
    .await?;
    let status = (user.username == IMPORT_USER).then_some("IMPORTED");
    let mut tx = state.app.begin().await.map_err(internal_error)?;
    let shortkey = tx
        .create_case_definition(&form.project_name, &form.mapping_name, status)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;
    tx.commit().await.map_err(internal_error)?;
    Ok(shortkey.into_response())
}

pub async fn delete_mapping(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
) -> StatusCode {
    if mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Owner)
        .await
        .is_err()
    {
        return StatusCode::FORBIDDEN;
    }
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.delete_mapping(&shortkey).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

pub async fn mapping_latest_revision(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
) -> Result<Json<RawRevision>, StatusCode> {
    mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await?;
    let revision = state
        .app
        .latest_raw_revision(&shortkey)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(revision))
}

/// A revision migrated to the latest format, without saving it
pub async fn mapping_revision(
    State(state): State<AppState>,
    user: User,
    Path((shortkey, version)): Path<(String, i32)>,
) -> Result<Json<Revision>, StatusCode> {
    mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await?;
    let revision = state
        .app
        .revision(&shortkey, version)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?
        .into_latest()
        .map_err(internal_error)?;
    Ok(Json(revision))
}

pub async fn mapping_revisions(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
) -> Result<Json<Vec<RevisionInfo>>, StatusCode> {
    mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await?;
    let revisions = state
        .app
        .mapping_revisions(&shortkey)
        .await
        .map_err(internal_error)?;
    Ok(Json(revisions))
}

pub async fn save_revision(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
    Json(form): Json<SaveRevision>,
) -> Result<Json<RevisionInfo>, StatusCode> {
    mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Editor)
        .await?;
    if let Err(err) = form.mapping.check() {
        tracing::info!(
            "{shortkey}: save-revision: invalid mapping: {}",
            crate::error_message(err)
        );
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let mapping_json = serde_json::to_string(&form.mapping).map_err(internal_error)?;
    let mut tx = state.app.begin().await.map_err(internal_error)?;
    if user.username != IMPORT_USER {
        tx.reopen_mapping(&shortkey).await.map_err(internal_error)?;
    }
    let (version, timestamp) = tx
        .insert_revision(&shortkey, &user.username, &mapping_json, &form.summary)
        .await
        .map_err(internal_error)?
        .ok_or_else(|| internal_error(anyhow::anyhow!("save-revision inserted no row")))?;
    tx.commit().await.map_err(internal_error)?;
    Ok(Json(RevisionInfo {
        version,
        author: user.0.username,
        timestamp,
        summary: form.summary,
    }))
}

#[derive(serde::Deserialize)]
pub struct SetNameForm {
    pub name: String,
}

pub async fn set_mapping_name(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
    Json(form): Json<SetNameForm>,
) -> StatusCode {
    if mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Editor)
        .await
        .is_err()
    {
        return StatusCode::FORBIDDEN;
    }
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.set_mapping_name(&shortkey, &form.name).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}
