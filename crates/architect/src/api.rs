//! The local API: JSON over HTTP, for agents and any other program.
//!
//! Only this computer can connect, and every request needs the key from
//! `%LOCALAPPDATA%\Architect\api.json`. Requests from web pages are refused,
//! including ones that reach this address under another name. One window
//! serves it at a time; when that one closes, another takes over.

use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::board::{self, Board, Change, Content, Item, Names, New, Wanted, TYPES};
use crate::control::{Control, Refusal};
use crate::look::Look;
use crate::registry::{Key, Snapshot};
use crate::session::{lock, Kind, Repaint};
use crate::usage::Usage;
use crate::{picture, scene, theme, theme_files};

/// If another program has it, any free one is used; `api.json` always says which.
const PORT: u16 = 47800;
const MAX_WAIT: u64 = 60;

/// How to connect, as saved in `api.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Access {
    pub url: String,
    pub key: String,
}
impl Access {
    /// `ARCHITECT_API_FILE` names another file, for tests.
    pub fn file() -> Option<PathBuf> {
        std::env::var_os("ARCHITECT_API_FILE")
            .map(PathBuf::from)
            .or_else(|| {
                Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Architect\api.json"))
            })
    }
    pub fn load() -> Option<Self> {
        serde_json::from_slice(&std::fs::read(Self::file()?).ok()?).ok()
    }
    /// Whether an Architect window answers there now.
    fn is_served(&self) -> bool {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(1)))
            .proxy(None)
            .build();
        let about = ureq::Agent::new_with_config(config)
            .get(format!("{}/v1", self.url))
            .header("Authorization", format!("Bearer {}", self.key))
            .call()
            .ok()
            .and_then(|mut r| r.body_mut().read_json::<Value>().ok());
        about.is_some_and(|a| a["name"] == "The Architect")
    }
    /// Keeps the key of the last time, so programs can go on using it.
    fn renew(port: u16) -> Result<Self, String> {
        let old = Self::load().map(|a| a.key).filter(|k| k.len() == 64);
        let key = match old {
            Some(key) => key,
            None => {
                let mut bytes = [0; 32];
                getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
                bytes.iter().map(|b| format!("{b:02x}")).collect()
            }
        };
        let access = Self {
            url: format!("http://127.0.0.1:{port}"),
            key,
        };
        let file = Self::file().ok_or("There is no local app data folder")?;
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_vec_pretty(&access).map_err(|e| e.to_string())?;
        std::fs::write(file, text).map_err(|e| e.to_string())?;
        Ok(access)
    }
}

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
        .route("/v1/sessions", get(sessions).post(start_agent))
        .route("/v1/sessions/{id}/messages", post(send_message))
        .route("/v1/sessions/{id}/answer", get(answer))
        .route("/v1/usage", get(usage))
        .route(
            "/v1/themes",
            get(themes).post(save_theme).delete(remove_theme),
        )
        .route("/v1/items", get(items).post(add))
        .route("/v1/items/{id}", get(item).patch(change).delete(remove))
        .route("/v1/items/{id}/picture", get(picture_of))
        .route("/v1/events", get(events))
        .fallback(|| async {
            Problem(
                StatusCode::NOT_FOUND,
                "There is nothing here. See GET /v1".into(),
            )
        })
        // Base64 is a third larger than the file.
        .layer(DefaultBodyLimit::max(board::MAX_FILE / 3 * 4 + 4096))
        .layer(middleware::from_fn_with_state(shared.clone(), check))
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
fn missing() -> Problem {
    Problem(
        StatusCode::NOT_FOUND,
        "There is no such item. It may have been closed.".into(),
    )
}

/// Runs before anything else, so a refused request does nothing.
async fn check(State(shared): State<Shared>, request: Request, next: Next) -> Response {
    let request = take_in(request).await;
    let headers = request.headers();
    let text = |name| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    };
    // Programs do not send Origin. Browsers do, and a page that points its own
    // name at this computer still sends that name as the host.
    if headers.contains_key(header::ORIGIN) || !shared.hosts.iter().any(|h| h == text(header::HOST))
    {
        return Problem(StatusCode::FORBIDDEN, "Web pages cannot use this".into()).into_response();
    }
    let given = text(header::AUTHORIZATION)
        .strip_prefix("Bearer ")
        .unwrap_or_default();
    let differ = given
        .bytes()
        .zip(shared.key.bytes())
        .fold(0, |d, (a, b)| d | (a ^ b));
    if given.len() != shared.key.len() || differ != 0 {
        let help = "Send \"Authorization: Bearer <key>\" with the key from %LOCALAPPDATA%\\Architect\\api.json";
        return Problem(StatusCode::UNAUTHORIZED, help.into()).into_response();
    }
    explain(next.run(request).await).await
}

/// The server's own refusals, such as of a wrong method, are plain text. Gives
/// them the same form as all others.
async fn explain(response: Response) -> Response {
    let status = response.status();
    let kind = response.headers().get(header::CONTENT_TYPE);
    let is_json = kind.is_some_and(|k| k.as_bytes().starts_with(b"application/json"));
    if is_json || !(status.is_client_error() || status.is_server_error()) {
        return response;
    }
    let (head, body) = response.into_parts();
    let text = axum::body::to_bytes(body, 4096).await.unwrap_or_default();
    let text = match text.is_empty() {
        true => status.canonical_reason().unwrap_or("Refused").to_owned(),
        false => String::from_utf8_lossy(&text).into_owned(),
    };
    let mut better = Problem(status, text).into_response();
    if let Some(methods) = head.headers.get(header::ALLOW) {
        better.headers_mut().insert(header::ALLOW, methods.clone());
    }
    better
}

/// Takes in a small body before anything can refuse the request. Closing with
/// some of it unread makes Windows reset the connection, and the sender may
/// never see why it was refused.
async fn take_in(request: Request) -> Request {
    const SMALL: usize = 1 << 16;
    let size = request.headers().get(header::CONTENT_LENGTH);
    let size = size.and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if size.is_none_or(|n| n == 0 || n > SMALL) {
        return request;
    }
    let (head, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, SMALL).await.unwrap_or_default();
    Request::from_parts(head, bytes.into())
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

async fn sessions(State(s): State<Shared>) -> Json<Value> {
    let snapshot = lock(&s.registry).sessions.clone();
    let list: Vec<Value> = snapshot
        .iter()
        .map(|(key, i)| {
            let agent = if matches!(key, Key::Codex(_)) { "Codex" } else { "Claude" };
            json!({"agent": agent, "session": i.session_id, "name": i.name, "folder": i.cwd, "status": i.status})
        })
        .collect();
    Json(json!({ "sessions": list }))
}

async fn usage(State(s): State<Shared>) -> Json<Value> {
    Json(json!(*lock(&s.usage)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeName {
    name: Option<String>,
}
fn find_theme(name: &str) -> Result<&'static theme::Theme, Problem> {
    let help = || format!("There is no theme called {name}. See GET /v1/themes");
    theme::find(name).ok_or_else(|| Problem(StatusCode::NOT_FOUND, help()))
}
async fn themes(Query(q): Query<ThemeName>) -> Reply {
    if let Some(name) = q.name {
        return Ok(Json(theme_files::describe(find_theme(&name)?)));
    }
    let list: Vec<Value> = theme::all()
        .iter()
        .map(|t| {
            json!({"name": t.name, "group": t.group, "light": t.light, "moves": t.rains() || !t.shader.is_empty()})
        })
        .collect();
    let problems: Vec<String> = theme::problems()
        .into_iter()
        .chain(scene::problem())
        .collect();
    Ok(Json(json!({
        "current": theme::current().name, "folder": theme_files::folder(), "themes": list, "problems": problems,
    })))
}
/// Makes or changes a theme if it is given anything but a name.
async fn save_theme(State(s): State<Shared>, body: Bytes) -> Reply {
    let mut given: serde_json::Map<String, Value> = serde_json::from_slice(&body).map_err(bad)?;
    let Some(Value::String(name)) = given.remove("name") else {
        return Err(bad("\"name\" must be the theme's name"));
    };
    let select = match given.remove("select") {
        None => false,
        Some(Value::Bool(on)) => on,
        Some(_) => return Err(bad("\"select\" must be true or false")),
    };
    if !given.is_empty() {
        let folder = theme_files::folder().ok_or_else(|| bad("There is no folder for themes"))?;
        theme_files::save(&folder, &name, given).map_err(bad)?;
        theme_files::reload();
    }
    let name = find_theme(&name)?.name;
    if select {
        theme::ask_for(name);
    }
    (s.repaint)();
    Ok(Json(
        json!({"name": name, "selected": select || theme::current().name == name}),
    ))
}
async fn remove_theme(State(s): State<Shared>, Query(q): Query<ThemeName>) -> Reply {
    let name = q
        .name
        .ok_or_else(|| bad("Add ?name= with the theme's name"))?;
    let folder = theme_files::folder().ok_or_else(|| bad("There is no folder for themes"))?;
    theme_files::remove(&folder, &name).map_err(bad)?;
    theme_files::reload();
    (s.repaint)();
    Ok(Json(json!({ "removed": name })))
}

impl From<Refusal> for Problem {
    fn from(Refusal(code, text): Refusal) -> Self {
        let code = StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST);
        Self(code, text)
    }
}
async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Refusal> + Send + 'static,
) -> Result<T, Problem> {
    Ok(tokio::task::spawn_blocking(work).await.map_err(bad)??)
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
    Ok(Json(json!({ "session": off_thread(start).await? })))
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
    off_thread(move || s.control.send(&session, &m.text, m.from.list())).await?;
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
        let (status, text) = off_thread(move || control.answer(&session)).await?;
        if text.is_some() || tokio::time::Instant::now() >= until {
            return Ok(Json(
                json!({"session": id, "status": status, "answer": text}),
            ));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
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
    let (new, picture) = if kind.starts_with("image/") {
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
    let (kind, data) = (new.kind.clone(), new.data.clone());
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
    tokio::task::spawn_blocking(work)
        .await
        .map_err(bad)?
        .map_err(bad)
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
    let look = Look::Auto.or(q.look.as_deref().or(item.look.as_deref()));
    let side = q.size.unwrap_or(1024).clamp(64, 4096);
    let png = tokio::task::spawn_blocking(move || picture::seen(&item, look, side));
    let png = png.await.map_err(bad)?.map_err(bad)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    #[test]
    fn finds_a_port_when_another_program_has_it() {
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let taken = other.local_addr().unwrap().port();
        let found = listen(taken, || false).unwrap().unwrap();
        assert_ne!(found.local_addr().unwrap().port(), taken);
        assert!(listen(taken, || true).unwrap().is_none());

        let (port, _) = server();
        let access = |port: u16, key: &str| Access {
            url: format!("http://127.0.0.1:{port}"),
            key: key.into(),
        };
        assert!(access(port, "secret").is_served());
        assert!(!access(port, "wrong!").is_served() && !access(taken, "secret").is_served());
    }

    /// A server of its own, which leaves the user's `api.json` alone.
    fn server() -> (u16, Arc<Mutex<Board>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let board = Arc::new(Mutex::new(Board::default()));
        let app = router(Shared {
            board: board.clone(),
            registry: Arc::default(),
            repaint: Arc::new(|| {}),
            key: "secret".into(),
            hosts: Arc::new([format!("127.0.0.1:{port}"), format!("localhost:{port}")]),
            control: Arc::new(Control::new(
                std::sync::mpsc::channel().0,
                Arc::new(|| {}),
                Arc::default(),
                Arc::default(),
            )),
            usage: Arc::default(),
        });
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        (port, board)
    }
    fn ask(port: u16, line: &str, headers: &str, body: &[u8]) -> (u16, Value) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let head = format!(
            "{line} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        let text = String::from_utf8_lossy(&bytes); // it can be a picture
        let body = text.split_once("\r\n\r\n").unwrap().1;
        (
            text[9..12].parse().unwrap(),
            serde_json::from_str(body).unwrap_or_default(),
        )
    }

    #[test]
    fn refuses_strangers() {
        let (port, board) = server();
        let new = br#"{"type": "text", "data": {"text": "hi"}}"#;
        let host = format!("Host: 127.0.0.1:{port}\r\n");
        let key = "Authorization: Bearer secret\r\n";
        let post = |headers: String| ask(port, "POST /v1/items", &headers, new).0;
        assert_eq!(post(host.clone()), 401);
        assert_eq!(post(format!("{host}Authorization: Bearer secreT\r\n")), 401);
        assert_eq!(post(format!("Host: evil.example:{port}\r\n{key}")), 403);
        assert_eq!(
            post(format!("{host}{key}Origin: https://evil.example\r\n")),
            403
        );
        assert_eq!(lock(&board).items().count(), 0);
        assert_eq!(post(format!("{host}{key}")), 200);
    }

    #[test]
    fn shows_changes_and_reports_back() {
        let (port, board) = server();
        let headers = format!("Host: localhost:{port}\r\nAuthorization: Bearer secret\r\nContent-Type: application/json\r\n");
        let json = |line: &str, body: Value| ask(port, line, &headers, body.to_string().as_bytes());
        let (_, made) = json(
            "POST /v1/items",
            json!({"type": "progress", "data": {"value": 0.1, "status": "go"}}),
        );
        let path = format!("/v1/items/{}", made["id"]);
        assert_eq!(
            json(&format!("PATCH {path}"), json!({"data": {"value": 0.5}})).0,
            200
        );
        let (_, item) = json(&format!("GET {path}"), Value::Null);
        assert_eq!(item["data"], json!({"value": 0.5, "status": "go"}));
        assert_eq!(
            json(&format!("PATCH {path}"), json!({"data": {"value": "x"}})).0,
            400
        );

        // Refusals by the server itself look like the others.
        for (line, code) in [
            ("GET /v1/items/abc", 400),
            ("PUT /v1/items", 405),
            ("GET /v1/events?wait=soon", 400),
            ("GET /v1/items?sesion=x", 400),
        ] {
            let (given, answer) = json(line, Value::Null);
            assert!(
                given == code && answer["error"].is_string(),
                "{line}: {answer}"
            );
        }

        // A picture as the body, like Blender or Unity would send.
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(3, 2)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let picture = headers.replace("application/json", "image/png");
        let (code, made) = ask(
            port,
            "POST /v1/items?title=Render%201&key=live",
            &picture,
            png.get_ref(),
        );
        assert_eq!(code, 200, "{made}");
        let shown = lock(&board)
            .get(made["id"].as_u64().unwrap())
            .unwrap()
            .clone();
        assert_eq!(
            (&*shown.title, &shown.data["width"]),
            ("Render 1", &json!(3))
        );
        let picture = format!("PATCH /v1/items/{}", made["id"]);
        assert_eq!(json(&picture, json!({"data": 5})).0, 400);
        assert_eq!(json(&picture, json!({"data": {"width": 900}})).0, 200);
        let kept = lock(&board)
            .get(made["id"].as_u64().unwrap())
            .unwrap()
            .clone();
        assert_eq!(kept.data["width"], 3);

        // Pixels are painted on, and can be seen.
        let black =
            json!({"type": "pixels", "data": {"width": 4, "height": 2, "background": "black"}});
        let (_, made) = json("POST /v1/items", black);
        let pixels = format!("/v1/items/{}", made["id"]);
        for set in [json!([[0, 0, "red"]]), json!([[3, 1, "#00ff00"]])] {
            let (code, answer) = json(&format!("PATCH {pixels}"), json!({"data": {"set": set}}));
            assert_eq!(code, 200, "{answer}");
        }
        let drawn = lock(&board)
            .get(made["id"].as_u64().unwrap())
            .unwrap()
            .clone();
        let seen = picture::seen(&drawn, Look::Window, 256).unwrap();
        let seen = image::load_from_memory(&seen).unwrap().into_rgb8();
        assert_eq!(seen.dimensions(), (256, 128));
        let at = |x, y| seen.get_pixel(x, y).0;
        assert_eq!(
            (at(5, 5), at(100, 5), at(250, 120)),
            ([255, 0, 0], [0, 0, 0], [0, 255, 0])
        );
        let see = |path: &str| json(&format!("GET {path}/picture?size=64"), Value::Null).0;
        assert_eq!((see(&pixels), see(&path)), (200, 400));

        // Waiting ends as soon as the user does something.
        let waiting = {
            let headers = headers.clone();
            std::thread::spawn(move || ask(port, "GET /v1/events?wait=20", &headers, b""))
        };
        std::thread::sleep(Duration::from_millis(200));
        let started = std::time::Instant::now();
        lock(&board).tell(&shown, json!({"x": 1}), "brighter".into(), None, false);
        let (_, told) = waiting.join().unwrap();
        assert_eq!(told["events"][0]["note"], "brighter");
        assert!(started.elapsed() < Duration::from_secs(5));

        // What happens to sessions comes only when asked for.
        let info = crate::registry::Info {
            session_id: Some("abc".into()),
            ..Default::default()
        };
        lock(&board).report("finished", Key::Claude(1), &info);
        let after = told["last"].as_u64().unwrap();
        let events = |types: &str| {
            let path = format!("GET /v1/events?after={after}&session=abc&types={types}");
            json(&path, Value::Null).1["events"].clone()
        };
        assert_eq!(events(""), json!([]));
        assert_eq!(events("needs_you,finished")[0]["target"]["agent"], "Claude");

        // The user has not allowed this.
        let start = json!({"agent": "claude", "folder": "C:/"});
        assert_eq!(json("POST /v1/sessions", start).0, 403);
        assert_eq!(
            json("POST /v1/sessions/abc/messages", json!({"text": "hi"})).0,
            403
        );
        assert_eq!(json("GET /v1/sessions/abc/answer", Value::Null).0, 403);
        assert_eq!(json("GET /v1/usage", Value::Null).1["codex"], json!([]));
        assert_eq!(json(&format!("DELETE {path}"), Value::Null).0, 200);
        assert_eq!(json(&format!("GET {path}"), Value::Null).0, 404);
    }
}
