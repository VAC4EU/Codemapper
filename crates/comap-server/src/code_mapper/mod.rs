use std::collections::HashMap;

use axum::{
    Router,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    response::Json,
    routing::{get, post},
};
use axum_extra::extract::Query;

use crate::sessions::User;

type Error = (StatusCode, String);

fn server_error(e: impl Into<anyhow::Error>) -> Error {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        crate::error_message(crate::log_error(e)),
    )
}

const PROJECT_VERSION: &str = "0";
const GIT_COMMIT: &str = env!("GIT_COMMIT");
const BUILD_DATE: &str = env!("BUILD_DATE");
const DEFAULT_VOCABULARIES: &[&str] = &["ICD10CM", "SNOMEDCT_US", "MEDCODEID", "ATC"];
const DEFAULT_IGNORE_TERM_TYPES: &[&str] = &[
    "AA", "AD", "AM", "AS", "AT", "CE", "EP", "ES", "ETAL", "ETCF", "ETCLIN", "ET", "EX", "GT",
    "IS", "IT", "LLTJKN1", "LLTJKN", "LLT", "LO", "MP", "MTH_ET", "MTH_IS", "MTH_LLT", "MTH_LO",
    "MTH_OAF", "MTH_OAP", "MTH_OAS", "MTH_OET", "MTH_OF", "MTH_OL", "MTH_OPN", "MTH_OP", "OAF",
    "OAM", "OAP", "OAS", "OA", "OET", "OF", "OLC", "OLG", "OLJKN1", "OLJKN", "OL", "OM", "ONP",
    "OOSN", "OPN", "OP", "PCE", "PEP", "PHENO_ET", "PQ", "PXQ", "SCALE", "TQ", "XQ",
];
const DEFAULT_IGNORE_SEMANTIC_TYPES: &[&str] =
    &["T079", "T080", "T081", "T169", "T170", "T185", "T089"];
const DEFAULT_ALLOWED_TAGS: &[&str] = &["narrow", "possible", "exclude", "ignore"];

mod import_csv;
mod lookup;
pub mod model;
mod remap;
mod search_uts;
#[cfg(test)]
mod ts_bindings;

use comap_codes::CodesPool;
use comap_shared::{VocabularyId, VocabularyVersion};
pub use lookup::{Lookup, VersionDescendants};
use model::{ConceptsCodes, ServerVocabulary};
use search_uts::search_uts;

#[derive(Clone)]
struct AppState {
    codes: CodesPool,
    config: super::Config,
}

pub fn router(codes: CodesPool, config: super::Config) -> Router {
    let state = AppState { codes, config };
    let lookup = Router::new()
        .route("/autocomplete-code", get(autocomplete_code_handler))
        .route("/vocabularies", get(vocabularies_handler))
        .route("/search-uts", post(search_uts_handler))
        .route("/codes", post(codes_handler))
        .route("/concepts", post(concepts_handler))
        .route("/concepts/broader", post(broader_concepts_handler))
        .route("/concepts/narrower", post(narrower_concepts_handler))
        .route("/descendants", post(descendants_handler))
        .route(
            "/remap",
            post(remap::remap_handler).layer(DefaultBodyLimit::max(
                crate::persistency::SAVE_REVISION_BODY_LIMIT,
            )),
        )
        .route(
            "/vocabulary-updates",
            post(remap::vocabulary_updates_handler),
        );
    Router::new()
        .nest("/lookup", lookup)
        .route("/server-info", get(server_info_handler))
        .route("/config", get(config_handler))
        .route("/mappings/import-csv", post(import_csv::import_csv_handler))
        .with_state(state)
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(
    codes_handler,
    concepts_handler,
    broader_concepts_handler,
    narrower_concepts_handler,
    descendants_handler
))]
pub(crate) struct LookupDoc;

#[derive(utoipa::OpenApi)]
#[openapi(paths(server_info_handler))]
pub(crate) struct ServerInfoDoc;

// GET /server-info

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
struct ServerInfo {
    /// The URL of the frontend
    url: String,
    contact_email: String,
    project_version: String,
    git_commit: String,
    build_date: String,
    default_vocabularies: Vec<String>,
    default_allowed_tags: Vec<String>,
    default_ignore_term_types: Vec<String>,
    default_ignore_semantic_types: Vec<String>,
}

/// Get the server version and the defaults for new mappings
#[utoipa::path(
    get,
    path = "/server-info",
    responses((status = 200, body = ServerInfo))
)]
async fn server_info_handler(State(state): State<AppState>) -> Json<ServerInfo> {
    Json(ServerInfo {
        url: state.config.url,
        contact_email: state.config.contact_email,
        project_version: PROJECT_VERSION.into(),
        git_commit: GIT_COMMIT.into(),
        build_date: BUILD_DATE.into(),
        default_vocabularies: DEFAULT_VOCABULARIES.iter().map(|s| s.to_string()).collect(),
        default_allowed_tags: DEFAULT_ALLOWED_TAGS.iter().map(|s| s.to_string()).collect(),
        default_ignore_term_types: DEFAULT_IGNORE_TERM_TYPES
            .iter()
            .map(|s| s.to_string())
            .collect(),
        default_ignore_semantic_types: DEFAULT_IGNORE_SEMANTIC_TYPES
            .iter()
            .map(|s| s.to_string())
            .collect(),
    })
}

// GET /autocomplete-code

const AUTOCOMPLETE_CODE_LIMIT: i64 = 20;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AutocompleteQuery {
    str: String,
    #[serde(default)]
    voc_ids: Vec<VocabularyId>,
}

/// Codes in the vocabularies, none if there are no vocabularies
async fn autocomplete_code_handler(
    State(state): State<AppState>,
    _user: User,
    Query(q): Query<AutocompleteQuery>,
) -> Result<Json<Vec<comap_codes::db::lookup::CodeMatchGroup>>, Error> {
    if q.voc_ids.is_empty() {
        return Ok(Json(vec![]));
    }
    let mut codes_conn = state.codes.acquire().await.map_err(server_error)?;
    let vocabularies = Lookup::new(&mut codes_conn)
        .resolve(&q.voc_ids)
        .await
        .map_err(server_error)?;
    let result = codes_conn
        .autocomplete_code(&q.str, &vocabularies, AUTOCOMPLETE_CODE_LIMIT)
        .await
        .map_err(server_error)?;
    Ok(Json(result))
}

// GET /vocabularies

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocabulariesQuery {
    #[serde(default)]
    voc_ids: Vec<VocabularyId>,
}

/// The standard vocabularies, all if none are requested
async fn vocabularies_handler(
    State(state): State<AppState>,
    _user: User,
    Query(q): Query<VocabulariesQuery>,
) -> Result<Json<HashMap<VocabularyId, ServerVocabulary>>, Error> {
    let mut codes_conn = state.codes.acquire().await.map_err(server_error)?;
    let result = Lookup::new(&mut codes_conn)
        .server_vocabularies(&q.voc_ids)
        .await
        .map_err(server_error)?;
    Ok(Json(result))
}

// POST /lookup/codes

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
struct CodesRequest {
    voc_id: VocabularyId,
    codes: Vec<String>,
}

/// Get codes of a vocabulary
///
/// Responds with the codes in all versions of the vocabulary that have them,
/// and with the concepts of each code in each version. Codes that no version
/// has are omitted.
#[utoipa::path(
    post,
    path = "/codes",
    security(("session" = [])),
    request_body = CodesRequest,
    responses((status = 200, body = model::DatabaseCodes))
)]
async fn codes_handler(
    State(state): State<AppState>,
    _user: User,
    Json(req): Json<CodesRequest>,
) -> Result<Json<model::DatabaseCodes>, Error> {
    let mut codes_conn = state.codes.acquire().await.map_err(server_error)?;
    let result = Lookup::new(&mut codes_conn)
        .database_codes(&req.codes, &req.voc_id)
        .await
        .map_err(server_error)?;
    Ok(Json(result))
}

// POST /lookup/concepts, /lookup/concepts/broader, /lookup/concepts/narrower

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
struct ConceptsRequest {
    cuis: Vec<String>,
    /// All vocabularies if empty
    #[serde(default)]
    voc_ids: Vec<VocabularyId>,
    /// Concepts whose semantic types are all ignored are omitted. No concepts
    /// are omitted if none.
    #[serde(default)]
    ignore_semantic_types: Option<Vec<String>>,
}

/// Get the concepts for the given CUIs
///
/// Responds with the concepts of the CUIs (concept IDs) in the request that
/// have codes in the requested vocabularies, and with these codes.
#[utoipa::path(
    post,
    path = "/concepts",
    security(("session" = [])),
    request_body = ConceptsRequest,
    responses((status = 200, body = ConceptsCodes))
)]
async fn concepts_handler(
    State(state): State<AppState>,
    _user: User,
    Json(req): Json<ConceptsRequest>,
) -> Result<Json<ConceptsCodes>, Error> {
    let mut codes_conn = state.codes.acquire().await.map_err(server_error)?;
    let result = Lookup::new(&mut codes_conn)
        .concepts_codes(
            &req.cuis,
            &req.voc_ids,
            req.ignore_semantic_types.as_deref(),
        )
        .await
        .map_err(server_error)?;
    Ok(Json(result))
}

async fn related_concepts(
    state: AppState,
    req: ConceptsRequest,
    broader_not_narrower: bool,
) -> Result<Json<ConceptsCodes>, Error> {
    let mut codes_conn = state.codes.acquire().await.map_err(server_error)?;
    let result = Lookup::new(&mut codes_conn)
        .related_concepts_codes(
            &req.cuis,
            &req.voc_ids,
            broader_not_narrower,
            req.ignore_semantic_types.as_deref(),
        )
        .await
        .map_err(server_error)?;
    Ok(Json(result))
}

/// Get the concepts with a code that is a parent of a code of the given concepts
#[utoipa::path(
    post,
    path = "/concepts/broader",
    security(("session" = [])),
    request_body = ConceptsRequest,
    responses((status = 200, body = ConceptsCodes))
)]
async fn broader_concepts_handler(
    State(state): State<AppState>,
    _user: User,
    Json(req): Json<ConceptsRequest>,
) -> Result<Json<ConceptsCodes>, Error> {
    related_concepts(state, req, true).await
}

/// Get the concepts with a code that is a child of a code of the given concepts
#[utoipa::path(
    post,
    path = "/concepts/narrower",
    security(("session" = [])),
    request_body = ConceptsRequest,
    responses((status = 200, body = ConceptsCodes))
)]
async fn narrower_concepts_handler(
    State(state): State<AppState>,
    _user: User,
    Json(req): Json<ConceptsRequest>,
) -> Result<Json<ConceptsCodes>, Error> {
    related_concepts(state, req, false).await
}

// GET /config

async fn config_handler(
    State(state): State<AppState>,
    _user: User,
) -> Json<HashMap<String, String>> {
    let mut map = HashMap::new();
    map.insert(
        "peregrineResourceUrl".to_string(),
        state.config.peregrine_resource_url.clone(),
    );
    Json(map)
}

// POST /search-uts

#[derive(serde::Deserialize)]
struct SearchUtsRequest {
    query: String,
}

async fn search_uts_handler(
    State(state): State<AppState>,
    _user: User,
    Json(req): Json<SearchUtsRequest>,
) -> Result<Json<Vec<String>>, Error> {
    let api_key = state
        .config
        .umls_api_key
        .ok_or_else(|| server_error(anyhow::anyhow!("UMLS_API_KEY not configured")))?;
    let result = search_uts(&api_key, &req.query)
        .await
        .map_err(server_error)?;
    Ok(Json(result))
}

// POST /descendants

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
struct DescendantsRequest {
    voc_id: VocabularyId,
    /// The codes by the version to find their descendants in
    codes: HashMap<VocabularyVersion, Vec<String>>,
}

/// Get the descendants of the given codes
///
/// Descendant codes are all codes below, i.e. more specific than, a code in the
/// hierarchy of a version of the vocabulary. The response maps codes of the
/// request to their descendant codes in the versions requested for the code.
/// Codes without descendants are omitted.
#[utoipa::path(
    post,
    path = "/descendants",
    security(("session" = [])),
    request_body = DescendantsRequest,
    responses((status = 200, description = "Descendant codes by code", body = HashMap<String, HashMap<String, model::ImportedCode>>))
)]
async fn descendants_handler(
    State(state): State<AppState>,
    _user: User,
    Json(req): Json<DescendantsRequest>,
) -> Result<Json<HashMap<String, HashMap<comap_shared::CodeId, model::ImportedCode>>>, Error> {
    let mut codes_conn = state.codes.acquire().await.map_err(server_error)?;
    let mut lookup = Lookup::new(&mut codes_conn);
    let descendants = lookup
        .descendants(&req.voc_id, &req.codes)
        .await
        .map_err(server_error)?;
    let descendants = lookup::merge_descendants(descendants);
    let codes: Vec<String> = descendants
        .values()
        .flat_map(|codes| codes.keys().map(|c| c.0.clone()))
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    let meanings = lookup
        .server_meanings(&req.voc_id, &codes)
        .await
        .map_err(server_error)?;
    Ok(Json(
        descendants
            .into_iter()
            .map(|(ancestor, codes)| {
                let codes = codes
                    .into_iter()
                    .map(|(id, code)| {
                        let server_meanings =
                            meanings.get(id.as_str()).cloned().unwrap_or_default();
                        (
                            id,
                            model::ImportedCode {
                                code,
                                server_meanings,
                            },
                        )
                    })
                    .collect();
                (ancestor, codes)
            })
            .collect(),
    ))
}
