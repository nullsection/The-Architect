//! The local API: JSON over HTTP, for agents and any other program.
//!
//! Only this computer can connect, and every request needs the key from
//! `%LOCALAPPDATA%\Architect\api.json`. Requests from web pages are refused,
//! including ones that reach this address under another name. One window
//! serves it at a time; when that one closes, another takes over.
//!
//! Each part of it has a file here with its routes.

mod access;
mod agents;
mod calls;
mod events;
mod guard;
mod items;
mod themes;

use std::net::{Ipv4Addr, TcpListener};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use access::Access;
use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::board::{self, Board, TYPES};
use crate::control::{Control, Refusal};
use crate::registry::Snapshot;
use crate::session::{lock, Repaint};
use crate::usage::Usage;

/// If another program has it, any free one is used; `api.json` always says which.
const PORT: u16 = 47800;
const MAX_WAIT: u64 = 60;

#[derive(Clone)]
struct Shared {
    board: Arc<Mutex<Board>>,
    registry: Arc<Mutex<Snapshot>>,
    repaint: Repaint,
    key: Arc<str>,
    hosts: Arc<[String; 2]>,
    control: Arc<Control>,
    usage: Arc<Mutex<Usage>>,
}

/// Serves until the program ends.
pub fn start(
    registry: Arc<Mutex<Snapshot>>,
    control: Arc<Control>,
    usage: Arc<Mutex<Usage>>,
    repaint: Repaint,
) -> Arc<Mutex<Board>> {
    let board = Arc::new(Mutex::new(Board::default()));
    if cfg!(test) {
        return board; // the real address belongs to the user's own window
    }
    let shared = board.clone();
    std::thread::spawn(move || loop {
        let problem = match listen(PORT, || Access::load().is_some_and(|a| a.is_served())) {
            Ok(Some(listener)) => {
                let more = (control.clone(), usage.clone());
                serve(listener, &shared, &registry, more, &repaint).err()
            }
            Ok(None) => Some("Another Architect window is receiving items".into()),
            Err(e) => Some(format!("Agents cannot show anything here: {e}")),
        };
        let changed = std::mem::replace(&mut lock(&shared).problem, problem.clone()) != problem;
        if changed {
            repaint();
        }
        std::thread::sleep(Duration::from_secs(2));
    });
    board
}

/// `None` if another window is `served` already.
fn listen(port: u16, served: impl Fn() -> bool) -> std::io::Result<Option<TcpListener>> {
    if served() {
        return Ok(None);
    }
    if let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        return Ok(Some(listener));
    }
    // A window that has just taken the port needs a moment to answer.
    std::thread::sleep(Duration::from_secs(1));
    if served() {
        return Ok(None);
    }
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map(Some)
}

fn serve(
    listener: TcpListener,
    board: &Arc<Mutex<Board>>,
    registry: &Arc<Mutex<Snapshot>>,
    (control, usage): (Arc<Control>, Arc<Mutex<Usage>>),
    repaint: &Repaint,
) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let port = listener.local_addr().map_err(text)?.port();
    listener.set_nonblocking(true).map_err(text)?;
    let access = Access::renew(port)?;
    let app = router(Shared {
        board: board.clone(),
        registry: registry.clone(),
        repaint: repaint.clone(),
        key: access.key.into(),
        hosts: Arc::new([format!("127.0.0.1:{port}"), format!("localhost:{port}")]),
        control,
        usage,
    });
    lock(board).problem = None;
    repaint();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(text)?;
    runtime.block_on(async {
        let listener = tokio::net::TcpListener::from_std(listener).map_err(text)?;
        axum::serve(listener, app).await.map_err(text)
    })
}

fn router(shared: Shared) -> Router {
    Router::new()
        .route("/v1", get(about))
        .merge(agents::routes())
        .merge(calls::routes())
        .merge(themes::routes())
        .merge(items::routes())
        .merge(events::routes())
        .fallback(|| async {
            Problem(
                StatusCode::NOT_FOUND,
                "There is nothing here. See GET /v1".into(),
            )
        })
        // Base64 is a third larger than the file.
        .layer(DefaultBodyLimit::max(board::MAX_FILE / 3 * 4 + 4096))
        .layer(middleware::from_fn_with_state(shared.clone(), guard::check))
        .with_state(shared)
}

struct Problem(StatusCode, String);
impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}
type Reply = Result<Json<Value>, Problem>;
fn bad(e: impl ToString) -> Problem {
    Problem(StatusCode::BAD_REQUEST, e.to_string())
}
impl From<Refusal> for Problem {
    fn from(Refusal(code, text): Refusal) -> Self {
        let code = StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST);
        Self(code, text)
    }
}
/// Does slow work without holding up other requests.
async fn aside<T: Send + 'static, E: Into<Problem> + Send + 'static>(
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, Problem> {
    let done = tokio::task::spawn_blocking(work).await.map_err(bad)?;
    done.map_err(Into::into)
}

async fn about() -> Json<Value> {
    let types: Vec<Value> = TYPES
        .iter()
        .map(|t| json!({"type": t.name, "about": t.about, "data": t.data}))
        .collect();
    Json(
        json!({"name": "The Architect", "version": env!("CARGO_PKG_VERSION"), "types": types,
        "looks": ["window", "paper", "dos"],
        "other_types": "Any other type is accepted and shown as its \"text\", or its data."}),
    )
}

#[cfg(test)]
mod tests;
