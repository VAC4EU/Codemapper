use std::collections::HashMap;

use axum::{
    Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::Json,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use crate::internal_error;
use crate::persistency::mapping_project_and_assert_role;
use crate::sessions::User;
use comap_app::db::{AppPool, AppTx};
use comap_app::model::ProjectPermission;

#[derive(Clone)]
pub struct AppState {
    pub app: AppPool,
}

pub fn router(app: AppPool) -> Router {
    let state = AppState { app };
    Router::new()
        .route("/topics/{shortkey}", get(get_topics).post(save_topics))
        .route("/topic/{shortkey}", post(new_topic))
        .route(
            "/message/{shortkey}/{topicId}",
            post(new_message).put(edit_message),
        )
        .route("/topic-mark-read/{shortkey}/{topicId}", post(mark_read))
        .route("/topic-resolve/{shortkey}/{topicId}", post(resolve_topic))
        .with_state(state)
}

// ── data model ──────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone)]
struct Action {
    user: Option<String>,
    timestamp: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: i32,
    username: Option<String>,
    timestamp: String,
    content: String,
    is_read: bool,
}

#[derive(Serialize, Deserialize, Clone)]
struct Topic {
    id: i32,
    heading: Option<String>,
    created: Action,
    resolved: Option<Action>,
    messages: Vec<Message>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AllTopics {
    by_concept: HashMap<String, HashMap<i32, Topic>>,
    by_code: HashMap<String, HashMap<String, HashMap<i32, Topic>>>,
    general: HashMap<i32, Topic>,
}

// ── GET /topics/{shortkey} ───────────────────────────────────────────────────

async fn get_topics(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
) -> Result<Json<AllTopics>, StatusCode> {
    mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await?;

    let rows = state
        .app
        .review_all_messages(&shortkey, &user.username)
        .await
        .map_err(internal_error)?;

    let mut all = AllTopics::default();

    for row in rows {
        let topic_id = row.topic_id.unwrap_or(0);
        let heading = row.topic_heading;
        let created_by = row.created_by;
        let created_at = row.created_at.unwrap_or_default();
        let message_id = row.message_id.unwrap_or(0);
        let message_author = row.message_author;
        let message_ts = row.message_timestamp;
        let message_content = row.message_content;
        let is_read = row.is_read.unwrap_or(false);

        let cui_trimmed = row
            .cui
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let sab_trimmed = row.sab.filter(|s| !s.is_empty());
        let code_trimmed = row.code.filter(|s| !s.is_empty());

        let resolved = if row.resolved.unwrap_or(false) {
            Some(Action {
                user: row.resolved_user,
                timestamp: row.resolved_timestamp.unwrap_or_default(),
            })
        } else {
            None
        };

        let topic_map: &mut HashMap<i32, Topic> = match (&cui_trimmed, &sab_trimmed, &code_trimmed)
        {
            (Some(cui), _, _) => all.by_concept.entry(cui.clone()).or_default(),
            (None, Some(sab), Some(code)) => all
                .by_code
                .entry(sab.clone())
                .or_default()
                .entry(code.clone())
                .or_default(),
            _ => &mut all.general,
        };

        let topic = topic_map.entry(topic_id).or_insert_with(|| Topic {
            id: topic_id,
            heading: heading.clone(),
            created: Action {
                user: created_by.clone(),
                timestamp: created_at.clone(),
            },
            resolved: resolved.clone(),
            messages: Vec::new(),
        });
        topic.resolved = resolved;

        if message_id != 0 && !topic.messages.iter().any(|m| m.id == message_id) {
            topic.messages.push(Message {
                id: message_id,
                username: message_author,
                timestamp: message_ts.unwrap_or_default(),
                content: message_content.unwrap_or_default(),
                is_read,
            });
        }
    }

    Ok(Json(all))
}

// ── POST /topics/{shortkey} ──────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveTopicsForm {
    all_topics: AllTopics,
}

async fn save_topics(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
    Json(form): Json<SaveTopicsForm>,
) -> StatusCode {
    if mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await
        .is_err()
    {
        return StatusCode::FORBIDDEN;
    }

    let all = form.all_topics;

    const EPOCH: &str = "1970-01-01T00:00:00Z";

    // All topics are written in one transaction so a mid-save failure leaves
    // no partially-imported set: an early return drops `tx`, rolling it back.
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    for (cui, topics) in &all.by_concept {
        for topic in topics.values() {
            if let Err(e) =
                insert_topic(&mut tx, &shortkey, Some(cui), None, None, topic, EPOCH).await
            {
                return internal_error(e);
            }
        }
    }
    for (sab, by_code) in &all.by_code {
        for (code, topics) in by_code {
            for topic in topics.values() {
                if let Err(e) = insert_topic(
                    &mut tx,
                    &shortkey,
                    None,
                    Some(sab),
                    Some(code),
                    topic,
                    EPOCH,
                )
                .await
                {
                    return internal_error(e);
                }
            }
        }
    }
    for topic in all.general.values() {
        if let Err(e) = insert_topic(&mut tx, &shortkey, None, None, None, topic, EPOCH).await {
            return internal_error(e);
        }
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

async fn insert_topic(
    tx: &mut AppTx,
    shortkey: &str,
    cui: Option<&str>,
    sab: Option<&str>,
    code: Option<&str>,
    topic: &Topic,
    epoch: &str,
) -> sqlx::Result<()> {
    let ts = match &topic.created.timestamp {
        t if t.len() >= 10 => t.as_str(),
        _ => epoch,
    };
    let Some(id) = tx
        .create_topic(
            shortkey,
            cui,
            sab,
            code,
            topic.heading.as_deref(),
            topic.created.user.as_deref(),
            ts,
        )
        .await?
    else {
        return Err(sqlx::Error::RowNotFound);
    };

    for msg in &topic.messages {
        let ts = match &msg.timestamp {
            t if t.len() >= 10 => t.as_str(),
            _ => epoch,
        };
        tx.create_message(id, &msg.content, msg.username.as_deref(), ts)
            .await?;
    }

    if let Some(resolved) = &topic.resolved {
        tx.resolve_topic(id, resolved.user.as_deref(), &resolved.timestamp)
            .await?;
    }

    Ok(())
}

// ── POST /topic/{shortkey} ───────────────────────────────────────────────────

#[derive(Deserialize)]
struct NewTopicQuery {
    cui: Option<String>,
    sab: Option<String>,
    code: Option<String>,
}

#[derive(Deserialize)]
struct NewTopicForm {
    heading: String,
}

async fn new_topic(
    State(state): State<AppState>,
    user: User,
    Path(shortkey): Path<String>,
    Query(query): Query<NewTopicQuery>,
    Json(form): Json<NewTopicForm>,
) -> Result<Json<i32>, StatusCode> {
    mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await?;

    let mut tx = state.app.begin().await.map_err(internal_error)?;
    let topic_id = tx
        .create_topic_now(
            &shortkey,
            query.cui.as_deref(),
            query.sab.as_deref(),
            query.code.as_deref(),
            &form.heading,
            &user.username,
        )
        .await
        .map_err(internal_error)?
        .ok_or_else(|| internal_error(anyhow::anyhow!("new-topic returned no id")))?;
    tx.commit().await.map_err(internal_error)?;

    Ok(Json(topic_id))
}

// ── POST /message/{shortkey}/{topicId} ──────────────────────────────────────

#[derive(Deserialize)]
struct MessageForm {
    content: String,
}

async fn new_message(
    State(state): State<AppState>,
    user: User,
    Path((shortkey, topic_id)): Path<(String, i32)>,
    Json(form): Json<MessageForm>,
) -> StatusCode {
    if mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await
        .is_err()
    {
        return StatusCode::FORBIDDEN;
    }
    match state.app.check_topic_belongs(topic_id, &shortkey).await {
        Ok(false) | Err(_) => return StatusCode::BAD_REQUEST,
        Ok(true) => {}
    }
    if state.app.topic_is_resolved(topic_id).await.unwrap_or(true) {
        return StatusCode::BAD_REQUEST;
    }
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx
        .create_message_now(topic_id, &form.content, &user.username)
        .await
    {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

// ── PUT /message/{shortkey}/{topicId} ───────────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditMessageForm {
    message_id: i32,
    content: String,
}

async fn edit_message(
    State(state): State<AppState>,
    user: User,
    Path((shortkey, topic_id)): Path<(String, i32)>,
    Json(form): Json<EditMessageForm>,
) -> StatusCode {
    if mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await
        .is_err()
    {
        return StatusCode::FORBIDDEN;
    }
    match state.app.check_topic_belongs(topic_id, &shortkey).await {
        Ok(false) | Err(_) => return StatusCode::BAD_REQUEST,
        Ok(true) => {}
    }
    if state.app.topic_is_resolved(topic_id).await.unwrap_or(true) {
        return StatusCode::BAD_REQUEST;
    }
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    let edited = match tx
        .edit_message(form.message_id, topic_id, &user.username, &form.content)
        .await
    {
        Ok(edited) => edited,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.commit().await {
        return internal_error(e);
    }
    if edited {
        StatusCode::OK
    } else {
        // no such message in this topic, or not the author
        StatusCode::BAD_REQUEST
    }
}

// ── POST /topic-mark-read/{shortkey}/{topicId} ───────────────────────────────

async fn mark_read(
    State(state): State<AppState>,
    user: User,
    Path((shortkey, topic_id)): Path<(String, i32)>,
) -> StatusCode {
    if mapping_project_and_assert_role(&state.app, &user, &shortkey, ProjectPermission::Reviewer)
        .await
        .is_err()
    {
        return StatusCode::FORBIDDEN;
    }
    match state.app.check_topic_belongs(topic_id, &shortkey).await {
        Ok(false) | Err(_) => return StatusCode::BAD_REQUEST,
        Ok(true) => {}
    }
    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.mark_topic_read(topic_id, &user.username).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}

// ── POST /topic-resolve/{shortkey}/{topicId} ─────────────────────────────────

async fn resolve_topic(
    State(state): State<AppState>,
    user: User,
    Path((shortkey, topic_id)): Path<(String, i32)>,
) -> StatusCode {
    let project = match state.app.mapping_project_name(&shortkey).await {
        Ok(Some(p)) => p,
        _ => return StatusCode::NOT_FOUND,
    };

    let perm = state
        .app
        .project_role(&user.username, &project)
        .await
        .unwrap_or(None);

    let can_resolve = user.is_admin
        || perm
            .as_ref()
            .is_some_and(|p| p.implies(&ProjectPermission::Reviewer));

    let can_resolve = if !can_resolve {
        let creator = state.app.topic_creator(topic_id).await.unwrap_or(None);
        creator.as_deref() == Some(user.username.as_str()) && perm.is_some()
    } else {
        can_resolve
    };

    if !can_resolve {
        return StatusCode::FORBIDDEN;
    }

    match state.app.check_topic_belongs(topic_id, &shortkey).await {
        Ok(false) | Err(_) => return StatusCode::BAD_REQUEST,
        Ok(true) => {}
    }

    let mut tx = match state.app.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(e),
    };
    if let Err(e) = tx.resolve_topic_now(topic_id, &user.username).await {
        return internal_error(e);
    }
    if let Err(e) = tx.reset_topic_read(topic_id).await {
        return internal_error(e);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::OK,
        Err(e) => internal_error(e),
    }
}
