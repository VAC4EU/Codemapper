use axum::{
    Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Json, Response},
    routing::get,
};

use crate::internal_error;
use crate::sessions::User;
use comap_codes::db::vocabulary::{CodeConceptRow, CodeRow, HierarchyRow, VocabularyMetadata};
use comap_codes::{CodesConn, CodesPool, Vocabulary, VocabularyId, util};
use comap_shared::SeriesName;
#[derive(Clone)]
pub(crate) struct AppState {
    codes_pool: CodesPool,
}

pub fn router(codes_pool: CodesPool) -> Router {
    Router::new()
        .route("/", get(vocabularies))
        .route("/{voc}", get(vocabulary_metadata))
        .route("/{voc}/codes", get(vocabulary_codes))
        .route("/{voc}/hierarchy", get(vocabulary_hierarchy))
        .route("/{voc}/concepts", get(vocabulary_concepts))
        .with_state(AppState { codes_pool })
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(
        vocabularies,
        vocabulary_metadata,
        vocabulary_codes,
        vocabulary_hierarchy,
        vocabulary_concepts
    ),
    components(schemas(Format))
)]
pub(crate) struct ApiDoc;

#[derive(serde::Serialize, utoipa::ToSchema)]
pub(crate) struct VocabularyEntry {
    /// e.g. `ICD10CM`
    #[serde(rename = "vocabulary")]
    series: SeriesName,
    version: String,
    /// How the version was imported, e.g. `umls:version=2025AB` or
    /// `non-umls:revision=1`
    origin: String,
    /// Whether this is the newest version of its series
    is_latest: bool,
}

#[derive(Default, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Format {
    #[default]
    Json,
    Csv,
}

#[derive(serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct FormatQuery {
    #[serde(default)]
    format: Format,
}

#[derive(serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct VocabulariesQuery {
    #[serde(default)]
    format: Format,
    /// Restrict to versions of this vocabulary series.
    #[serde(rename = "vocabulary")]
    #[param(rename = "vocabulary")]
    series: Option<SeriesName>,
}

/// List all vocabularies
#[utoipa::path(
    get,
    path = "",
    params(VocabulariesQuery),
    responses((status = 200, description = "Ready vocabularies", body = Vec<VocabularyEntry>)),
    security(("session" = [])),
)]
pub(crate) async fn vocabularies(
    State(state): State<AppState>,
    _user: User,
    Query(query): Query<VocabulariesQuery>,
) -> Result<Response, StatusCode> {
    let mut codes_conn = state.codes_pool.acquire().await.map_err(internal_error)?;
    let entries: Vec<VocabularyEntry> = codes_conn
        .list_vocabularies()
        .await
        .map_err(internal_error)?
        .into_iter()
        .filter(|(voc, _)| {
            query
                .series
                .as_ref()
                .is_none_or(|series| *series == voc.series)
        })
        .map(|(voc, info)| VocabularyEntry {
            series: voc.series,
            version: voc.version.0,
            origin: info.origin.to_string(),
            is_latest: info.is_latest,
        })
        .collect();
    format_response(query.format, "vocabularies", &entries)
}

fn format_response<T: serde::Serialize>(
    format: Format,
    filename: &str,
    rows: &[T],
) -> Result<Response, StatusCode> {
    match format {
        Format::Json => Ok(Json(rows).into_response()),
        Format::Csv => {
            let csv = util::to_csv(rows).map_err(internal_error)?;
            let disposition = format!("attachment; filename=\"{filename}.csv\"");
            Ok((
                [
                    (header::CONTENT_TYPE, "text/csv".to_string()),
                    (header::CONTENT_DISPOSITION, disposition),
                ],
                csv,
            )
                .into_response())
        }
    }
}

// `NAME@latest` resolves to the newest version of the series
async fn get_vocabulary(
    codes_conn: &mut CodesConn,
    voc: &str,
) -> Result<(VocabularyId, Vocabulary), StatusCode> {
    let mut voc: Vocabulary = voc.parse().map_err(|_| StatusCode::BAD_REQUEST)?;
    if *voc.version == "latest" {
        voc = codes_conn
            .parse_or_latest_vocabulary(&voc.series)
            .await
            .map_err(|_| StatusCode::NOT_FOUND)?;
    }
    let id = codes_conn
        .find_vocabulary_id(&voc)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((id, voc))
}

#[utoipa::path(
    get,
    path = "/{voc}",
    description = "Metadata for one vocabulary version: name, version, description, origin, and code/relation counts.",
    params(
        ("voc" = String, Path, description = "NAME@VERSION, or NAME@latest for the newest version"),
        FormatQuery,
    ),
    responses((status = 200, body = Vec<VocabularyMetadata>), (status = 404, description = "Unknown vocabulary")),
    security(("session" = [])),
)]
pub(crate) async fn vocabulary_metadata(
    State(state): State<AppState>,
    _user: User,
    Path(voc): Path<String>,
    Query(query): Query<FormatQuery>,
) -> Result<Response, StatusCode> {
    let mut codes_conn = state.codes_pool.acquire().await.map_err(internal_error)?;
    let (voc_id, voc) = get_vocabulary(&mut codes_conn, &voc).await?;
    let meta = codes_conn
        .vocabulary_metadata(voc_id)
        .await
        .map_err(internal_error)?;
    format_response(query.format, &voc.to_string(), std::slice::from_ref(&meta))
}

#[utoipa::path(
    get,
    path = "/{voc}/codes",
    description = "All codes of a vocabulary with their preferred term.",
    params(
        ("voc" = String, Path, description = "NAME@VERSION, or NAME@latest for the newest version"),
        FormatQuery,
    ),
    responses((status = 200, body = Vec<CodeRow>), (status = 404, description = "Unknown vocabulary")),
    security(("session" = [])),
)]
pub(crate) async fn vocabulary_codes(
    State(state): State<AppState>,
    _user: User,
    Path(voc): Path<String>,
    Query(query): Query<FormatQuery>,
) -> Result<Response, StatusCode> {
    let mut codes_conn = state.codes_pool.acquire().await.map_err(internal_error)?;
    let (voc_id, voc) = get_vocabulary(&mut codes_conn, &voc).await?;
    let codes = codes_conn.codes(voc_id).await.map_err(internal_error)?;
    format_response(query.format, &format!("{voc}-codes"), &codes)
}

#[utoipa::path(
    get,
    path = "/{voc}/hierarchy",
    description = "Parent-child relations between the codes of a vocabulary.",
    params(
        ("voc" = String, Path, description = "NAME@VERSION, or NAME@latest for the newest version"),
        FormatQuery,
    ),
    responses((status = 200, body = Vec<HierarchyRow>), (status = 404, description = "Unknown vocabulary")),
    security(("session" = [])),
)]
pub(crate) async fn vocabulary_hierarchy(
    State(state): State<AppState>,
    _user: User,
    Path(voc): Path<String>,
    Query(query): Query<FormatQuery>,
) -> Result<Response, StatusCode> {
    let mut codes_conn = state.codes_pool.acquire().await.map_err(internal_error)?;
    let (voc_id, voc) = get_vocabulary(&mut codes_conn, &voc).await?;
    let hierarchy = codes_conn.hierarchy(voc_id).await.map_err(internal_error)?;
    format_response(query.format, &format!("{voc}-hierarchy"), &hierarchy)
}

#[utoipa::path(
    get,
    path = "/{voc}/concepts",
    description = "The concepts of the codes of a vocabulary, and for non-UMLS vocabularies the alignment they come from. Codes without a concept are omitted.",
    params(
        ("voc" = String, Path, description = "NAME@VERSION, or NAME@latest for the newest version"),
        FormatQuery,
    ),
    responses((status = 200, body = Vec<CodeConceptRow>), (status = 404, description = "Unknown vocabulary")),
    security(("session" = [])),
)]
pub(crate) async fn vocabulary_concepts(
    State(state): State<AppState>,
    _user: User,
    Path(voc): Path<String>,
    Query(query): Query<FormatQuery>,
) -> Result<Response, StatusCode> {
    let mut codes_conn = state.codes_pool.acquire().await.map_err(internal_error)?;
    let (voc_id, voc) = get_vocabulary(&mut codes_conn, &voc).await?;
    let concepts = codes_conn
        .code_concepts(voc_id)
        .await
        .map_err(internal_error)?;
    format_response(query.format, &format!("{voc}-concepts"), &concepts)
}
