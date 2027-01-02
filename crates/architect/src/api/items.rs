//! What is on the display, and pictures of it.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{aside, bad, Problem, Reply, Shared};
use crate::board::{self, Change, Content, Item, Names, New, Wanted};
use crate::look::Look;
use crate::picture;
use crate::session::lock;

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/v1/items", get(items).post(add))
        .route("/v1/items/{id}", get(item).patch(change).delete(remove))
        .route("/v1/items/{id}/picture", get(picture_of))
}

fn missing() -> Problem {
    Problem(
        StatusCode::NOT_FOUND,
        "There is no such item. It may have been closed.".into(),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Filter {
    session: Option<String>,
}
async fn items(State(s): State<Shared>, Query(f): Query<Filter>) -> Json<Value> {
    let sessions = lock(&s.registry).sessions.clone();
    let wanted = Wanted::new(f.session.into_iter().collect(), &sessions);
    let board = lock(&s.board);
    // Without the data, which can be large.
    let list: Vec<Value> = board
        .items_of(&wanted)
        .map(|i| {
            json!({"id": i.id, "type": i.kind, "title": i.title, "key": i.key, "source": i.source,
                "session": i.session, "revision": i.revision, "updated": i.updated})
        })
        .collect();
    Json(json!({ "items": list }))
}

/// The details of an item whose body is the picture itself.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    #[serde(default)]
    title: String,
    key: Option<String>,
    source: Option<String>,
    look: Option<String>,
    session: Option<String>,
}
async fn add(
    State(s): State<Shared>,
    Query(q): Query<Upload>,
    headers: HeaderMap,
    body: Bytes,
) -> Reply {
    let kind = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let (mut new, picture) = if kind.starts_with("image/") {
        let new = New {
            kind: "image".into(),
            title: q.title,
            key: q.key,
            source: q.source,
            look: q.look,
            session: q.session.map_or(Names::None, Names::One),
            ..Default::default()
        };
        (new, Some(body.to_vec()))
    } else {
        (serde_json::from_slice::<New>(&body).map_err(bad)?, None)
    };
    board::check_look(new.look.as_deref()).map_err(bad)?;
    let (kind, data) = (new.kind.clone(), new.data.take());
    let content = load(move || board::load(&kind, data, picture, None)).await?;
    let sessions = lock(&s.registry).sessions.clone();
    let item = lock(&s.board).add(new, content, &sessions);
    (s.repaint)();
    Ok(brief(&item))
}
fn brief(item: &Item) -> Json<Value> {
    Json(json!({"id": item.id, "revision": item.revision, "session": item.session}))
}
async fn load(
    work: impl FnOnce() -> Result<Content, String> + Send + 'static,
) -> Result<Content, Problem> {
    aside(move || work().map_err(bad)).await
}

async fn item(State(s): State<Shared>, Path(id): Path<u64>) -> Reply {
    let item = lock(&s.board).get(id).cloned().ok_or_else(missing)?;
    Ok(Json(serde_json::to_value(&*item).map_err(bad)?))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sight {
    /// The longest side, in pixels.
    size: Option<u32>,
    look: Option<String>,
}
/// How an item looks on the display, as a PNG.
async fn picture_of(
    State(s): State<Shared>,
    Path(id): Path<u64>,
    Query(q): Query<Sight>,
) -> Result<Response, Problem> {
    let item = lock(&s.board).get(id).cloned().ok_or_else(missing)?;
    if !picture::is_picture(&item) {
        return Err(bad("Only images, drawings and pixels can be seen this way"));
    }
    board::check_look(q.look.as_deref()).map_err(bad)?;
    // As the user sees it, unless another look is asked for.
    let chosen = lock(&s.board).look;
    let look = match q.look.as_deref() {
        Some(look) => Look::Auto.or(Some(look)),
        None => chosen.or(item.look.as_deref()),
    };
    let side = q.size.unwrap_or(1024).clamp(64, 4096);
    let png = aside(move || picture::seen(&item, look, side).map_err(bad)).await?;
    Ok(([(header::CONTENT_TYPE, "image/png")], png).into_response())
}
async fn change(State(s): State<Shared>, Path(id): Path<u64>, body: Bytes) -> Reply {
    let mut change: Change = serde_json::from_slice(&body).map_err(bad)?;
    board::check_look(change.look.as_deref()).map_err(bad)?;
    let before = lock(&s.board).get(id).cloned().ok_or_else(missing)?;
    let revision = before.revision;
    let content = match change.data.take() {
        None => Content::of(&before),
        Some(new) => {
            // Only a file named in this change is read again.
            let new_picture = ["path", "base64"].iter().any(|k| new[k].is_string());
            load(move || {
                let mut data = before.data.clone();
                board::merge(&mut data, new);
                if before.kind == "image" && !new_picture {
                    let fields = data.as_object_mut().ok_or("\"data\" must be an object")?;
                    for side in ["width", "height"] {
                        fields.insert(side.into(), before.data[side].clone());
                    }
                    return Content::new(data, before.picture.clone());
                }
                board::load(&before.kind, data, None, Some(&before))
            })
            .await?
        }
    };
    let changed = lock(&s.board).change(id, revision, change, content);
    (s.repaint)();
    let busy = "The item changed at the same moment. Try again.";
    changed
        .map(|i| brief(&i))
        .ok_or(Problem(StatusCode::CONFLICT, busy.into()))
}
async fn remove(State(s): State<Shared>, Path(id): Path<u64>) -> Reply {
    if !lock(&s.board).remove(id) {
        return Err(missing());
    }
    (s.repaint)();
    Ok(Json(json!({ "removed": id })))
}
