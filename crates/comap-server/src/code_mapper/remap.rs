//! Remap of a mapping to the versions of its vocabularies on the server

use axum::{extract::State, http::StatusCode, response::Json};
use comap_app::model::{Mapping, Vocabularies};
use comap_app::remap::{Mode, RemapInput, RemapReport, VocabularyUpdate, vocabulary_updates};
use comap_shared::VocabularyId;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{AppState, Error, Lookup, server_error};
use crate::sessions::User;

#[derive(Deserialize)]
pub(super) struct RemapRequest {
    mapping: Mapping,
}

#[derive(Serialize, TS)]
pub struct RemapResponse {
    pub mapping: Mapping,
    pub report: RemapReport,
}

// POST /remap

pub(super) async fn remap_handler(
    State(state): State<AppState>,
    _user: User,
    Json(req): Json<RemapRequest>,
) -> Result<Json<RemapResponse>, Error> {
    req.mapping
        .check()
        .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
    let mut codes_conn = state.codes.acquire().await.map_err(server_error)?;
    let input = RemapInput::load(&mut codes_conn, &req.mapping)
        .await
        .map_err(server_error)?;
    let (mapping, report) = input
        .remap(&req.mapping, Mode::Update)
        .map_err(server_error)?;
    Ok(Json(RemapResponse { mapping, report }))
}

#[derive(Deserialize)]
pub(super) struct VocabularyUpdatesRequest {
    vocabularies: Vocabularies,
}

// POST /vocabulary-updates

/// The changes of the vocabularies on the server
pub(super) async fn vocabulary_updates_handler(
    State(state): State<AppState>,
    _user: User,
    Json(req): Json<VocabularyUpdatesRequest>,
) -> Result<Json<Vec<VocabularyUpdate>>, Error> {
    let voc_ids: Vec<VocabularyId> = req.vocabularies.keys().cloned().collect();
    let server = if voc_ids.is_empty() {
        Vocabularies::default()
    } else {
        let mut codes_conn = state.codes.acquire().await.map_err(server_error)?;
        Lookup::new(&mut codes_conn)
            .vocabularies(&voc_ids)
            .await
            .map_err(server_error)?
    };
    Ok(Json(vocabulary_updates(&req.vocabularies, &server)))
}
