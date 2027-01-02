//! Sessions: which there are, what they have used up, and agents that direct
//! other agents.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

use super::{aside, bad, Reply, Shared, MAX_WAIT};
use crate::board::{self, Names};
use crate::session::{lock, Kind};

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/v1/sessions", get(sessions).post(start_agent))
        .route("/v1/sessions/{id}/messages", post(send_message))
        .route("/v1/sessions/{id}/answer", get(answer))
        .route("/v1/usage", get(usage))
}

async fn sessions(State(s): State<Shared>) -> Json<Value> {
    let snapshot = lock(&s.registry).sessions.clone();
    let list: Vec<Value> = snapshot
        .iter()
        .map(|(key, i)| {
            json!({"agent": key.kind().name(), "session": i.session_id, "name": i.name, "folder": i.cwd, "status": i.status})
        })
        .collect();
    Json(json!({ "sessions": list }))
}

async fn usage(State(s): State<Shared>) -> Json<Value> {
    Json(json!(*lock(&s.usage)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewAgent {
    agent: String,
    folder: String,
    #[serde(default)]
    message: String,
    /// The session that asks, or several to try in order.
    #[serde(default)]
    from: Names,
}
async fn start_agent(State(s): State<Shared>, body: Bytes) -> Reply {
    s.control.check()?;
    let new: NewAgent = serde_json::from_slice(&body).map_err(bad)?;
    let kind = match new.agent.to_lowercase().as_str() {
        "claude" => Kind::Claude,
        "codex" => Kind::Codex,
        _ => return Err(bad("\"agent\" must be \"claude\" or \"codex\"")),
    };
    let folder = board::local(&new.folder).map_err(bad)?.to_owned();
    if !folder.is_dir() {
        return Err(bad(format!("{} is not a folder", new.folder)));
    }
    let start = move || s.control.start(kind, folder, &new.message, new.from.list());
    Ok(Json(json!({ "session": aside(start).await? })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    text: String,
    #[serde(default)]
    from: Names,
}
async fn send_message(State(s): State<Shared>, Path(id): Path<String>, body: Bytes) -> Reply {
    s.control.check()?;
    let m: Message = serde_json::from_slice(&body).map_err(bad)?;
    let session = id.clone();
    aside(move || s.control.send(&session, &m.text, m.from.list())).await?;
    Ok(Json(json!({ "sent": id })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patience {
    #[serde(default)]
    wait: u64,
}
async fn answer(
    State(s): State<Shared>,
    Path(id): Path<String>,
    Query(q): Query<Patience>,
) -> Reply {
    let until = tokio::time::Instant::now() + Duration::from_secs(q.wait.min(MAX_WAIT));
    loop {
        let (control, session) = (s.control.clone(), id.clone());
        let (status, text) = aside(move || control.answer(&session)).await?;
        if text.is_some() || tokio::time::Instant::now() >= until {
            return Ok(Json(
                json!({"session": id, "status": status, "answer": text}),
            ));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}
