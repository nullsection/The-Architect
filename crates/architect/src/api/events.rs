//! What the user does on the display, and what sessions do, as it happens.

use std::time::Duration;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{Shared, MAX_WAIT};
use crate::board::{self, Wanted};
use crate::session::lock;

pub fn routes() -> Router<Shared> {
    Router::new().route("/v1/events", get(events))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Since {
    #[serde(default)]
    after: u64,
    /// One or more session ids with commas between them.
    #[serde(default)]
    session: String,
    /// Types of event with commas between them. Only notes if there are none.
    #[serde(default)]
    types: String,
    /// Seconds to wait for the first event.
    #[serde(default)]
    wait: u64,
}
async fn events(State(s): State<Shared>, Query(q): Query<Since>) -> Json<Value> {
    let list = |text: &str| -> Vec<String> {
        let parts = text.split(',').filter(|n| !n.is_empty());
        parts.map(String::from).collect()
    };
    let sessions = lock(&s.registry).sessions.clone();
    let (wanted, mut kinds) = (Wanted::new(list(&q.session), &sessions), list(&q.types));
    if kinds.is_empty() {
        kinds.push(board::NOTE.into());
    }
    let mut news = lock(&s.board).news.subscribe();
    let until = tokio::time::Instant::now() + Duration::from_secs(q.wait.min(MAX_WAIT));
    loop {
        let events = lock(&s.board).events(q.after, &kinds, &wanted);
        let more = events.is_empty()
            && matches!(
                tokio::time::timeout_at(until, news.changed()).await,
                Ok(Ok(()))
            );
        if !more {
            let last = events.last().map_or(q.after, |e| e.seq);
            return Json(json!({"events": events, "last": last}));
        }
    }
}
