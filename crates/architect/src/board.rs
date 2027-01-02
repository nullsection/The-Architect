//! What agents and programs have asked The Architect to show.
//!
//! An item has a type, a title and any JSON. Types listed in `TYPES` get a
//! view of their own; any other is kept and shown as text, so programs can use
//! new ones before The Architect knows them. What the user does with an item goes
//! back as an event, which has the same shape for every type.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Component, Path, Prefix};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::sync::watch;

use crate::changes::Diff;
use crate::codex;
use crate::look::Look;
use crate::picture;
use crate::pixels;
use crate::registry::{Info, Key, Sessions};
use crate::web::is_web;

pub const MAX_FILE: usize = 64 << 20;
const MAX_DATA: usize = 8 << 20;
const MAX_ITEMS: usize = 500;
const MAX_BYTES: usize = 512 << 20;
const MAX_EVENTS: usize = 1000;
const MAX_NODES: usize = 2000;
const MAX_EDGES: usize = 10_000;
/// The type of event for what the user wrote about an item.
pub const NOTE: &str = "note";

pub struct Type {
    pub name: &'static str,
    pub about: &'static str,
    /// The fields of `data`.
    pub data: &'static str,
}

pub const TYPES: &[Type] = &[
    Type {
        name: "image",
        about: "A render, screenshot or photo. PNG, JPEG, WebP, GIF or BMP.",
        data: r#"{"path": "C:/full/path.png"} or {"base64": "..."}"#,
    },
    Type {
        name: "drawing",
        about: "Anything you draw yourself, as SVG: a diagram, a sketch that explains an idea, a map, a plot. Scripts and links to files are ignored. For something that moves or reacts, use a web page with a canvas.",
        data: r#"{"svg": "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 200 100\">...</svg>"}"#,
    },
    Type {
        name: "pixels",
        about: "A picture you make pixel by pixel, in any colours: pixel art, sprites, plots. rows has one character per pixel; a space is see-through. set paints pixels or boxes. To paint on top later, update it with only set.",
        data: r##"{"colors": {"o": "red", ".": "#102030"}, "rows": [".o.o.", "ooooo"]} or {"width": 320, "height": 200, "background": "black"}, and "set": [[x, y, "#ff8800"], [x, y, width, height, "gold"]]"##,
    },
    Type {
        name: "code",
        about: "Source, disassembly or a hex dump. Panes are side by side. Line numbers in highlight and notes count from first_line.",
        data: r#"{"panes": [{"title": "Disassembly", "text": "...", "first_line": 1, "highlight": [3, 4], "notes": {"3": "loop counter"}}]}. A pane can have "path" instead of "text", with optional "last_line"."#,
    },
    Type {
        name: "diff",
        about: "Changes to files, added lines in green and removed ones in red. The user can pick lines and comment.",
        data: r#"{"diff": "..."}, the text that git diff prints"#,
    },
    Type {
        name: "table",
        about: "Rows the user can sort, filter and click.",
        data: r#"{"columns": ["Name", "Size"], "rows": [["main", 120]]}"#,
    },
    Type {
        name: "graph",
        about: "Boxes and arrows: call trees, control flow, dependencies, plans.",
        data: r#"{"nodes": [{"id": "a", "label": "main", "detail": "0x1400", "color": "green"}], "edges": [{"from": "a", "to": "b", "label": "calls"}], "direction": "right"}. Colors: green, amber, red, accent, muted or #rrggbb. Direction: right or down."#,
    },
    Type {
        name: "progress",
        about: "How far a long job is. Update the same item as it goes.",
        data: r#"{"value": 0.4, "status": "Rendering frame 12 of 30"}"#,
    },
    Type {
        name: "web",
        about: "A live web page the user can use: a site, a local server, or HTML you write.",
        data: r#"{"url": "https://..."} or {"html": "<!doctype html>..."}"#,
    },
    Type {
        name: "text",
        about: "Notes, a summary, or a drawing made of characters, which keeps its shape. ANSI codes give any colour.",
        data: r#"{"text": "..."}, with colours such as \u001b[38;2;255;136;0morange\u001b[0m"#,
    },
    Type {
        name: "file",
        about: "Points to a file on this computer.",
        data: r#"{"path": "C:/full/path.blend"}"#,
    },
];

#[derive(Clone, Debug, Deserialize)]
pub struct Code {
    pub panes: Vec<Pane>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Pane {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default = "one")]
    pub first_line: usize,
    #[serde(default)]
    pub highlight: Vec<usize>,
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
}
impl Code {
    pub fn plain(text: &str) -> Self {
        let pane = Pane {
            title: String::new(),
            text: text.into(),
            first_line: 1,
            highlight: Vec::new(),
            notes: BTreeMap::new(),
        };
        Self { panes: vec![pane] }
    }
}
fn one() -> usize {
    1
}
#[derive(Clone, Debug, Deserialize)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub direction: String,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Node {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub color: String,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: String,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Progress {
    pub value: f32,
    #[serde(default)]
    pub status: String,
}

/// A request to show something.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct New {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub data: Value,
    /// Shown for types The Architect does not know.
    pub text: Option<String>,
    /// A name of the sender's choice. Showing the same one again replaces it.
    pub key: Option<String>,
    /// The program that made it.
    pub source: Option<String>,
    /// How it should look: "window", "paper" or "dos".
    pub look: Option<String>,
    pub session: Names,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Change {
    pub title: Option<String>,
    /// Merged into the present data. A null removes a field.
    pub data: Option<Value>,
    pub text: Option<String>,
    pub look: Option<String>,
}

/// An agent's session id, or several to try in order.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(untagged)]
pub enum Names {
    #[default]
    None,
    One(String),
    Many(Vec<String>),
}
impl Names {
    pub fn list(&self) -> &[String] {
        match self {
            Self::None => &[],
            Self::One(name) => std::slice::from_ref(name),
            Self::Many(names) => names,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub data: Value,
    pub text: Option<String>,
    pub key: Option<String>,
    pub source: Option<String>,
    pub look: Option<String>,
    pub session: Option<String>,
    /// Goes up with every change.
    pub revision: u64,
    /// In milliseconds since 1970.
    pub updated: u64,
    #[serde(skip)]
    pub picture: Option<Arc<Vec<u8>>>,
    /// Where the session was, and when its process started. Still right after
    /// /clear gives Claude a new session id.
    #[serde(skip)]
    place: Option<Place>,
    /// What it takes in memory, about.
    #[serde(skip)]
    size: usize,
}
/// A session's process, and when it started.
type Place = (Key, u64);
impl Item {
    pub fn belongs_to(&self, key: Key, info: Option<&Info>) -> bool {
        let Some(info) = info else { return false };
        self.place == Some((key, info.started_at))
            || self.session.is_some() && self.session == info.session_id
    }
}

/// Something the user did with an item, or that happened to a session.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Event {
    pub seq: u64,
    /// "note", or a session's "started", "finished" or "needs_you".
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub item: Option<u64>,
    pub title: String,
    pub key: Option<String>,
    pub session: Option<String>,
    /// What was picked in the item, such as a graph node or lines of code.
    pub target: Value,
    pub note: String,
    /// A picture of the marked area.
    pub picture: Option<String>,
    /// The note was already typed into the agent's session.
    pub delivered: bool,
    #[serde(skip)]
    place: Option<Place>,
}

/// Sessions to look for: by id, and by place, as /clear changes the id.
#[derive(Default)]
pub struct Wanted {
    names: Vec<String>,
    places: Vec<Place>,
}
impl Wanted {
    pub fn new(names: Vec<String>, sessions: &Sessions) -> Self {
        let place = |name| locate(name, sessions);
        Self {
            places: names.iter().filter_map(place).collect(),
            names,
        }
    }
    /// Without names, everything is wanted.
    fn has(&self, session: Option<&String>, place: Option<Place>) -> bool {
        self.names.is_empty()
            || session.is_some_and(|s| self.names.contains(s))
            || place.is_some_and(|p| self.places.contains(&p))
    }
}

pub struct Board {
    items: Vec<Arc<Item>>,
    events: VecDeque<Event>,
    last: u64,
    /// Holds the last event's number.
    pub news: watch::Sender<u64>,
    /// Why nothing can arrive.
    pub problem: Option<String>,
}
impl Default for Board {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            events: VecDeque::new(),
            last: 0,
            news: watch::Sender::new(0),
            problem: None,
        }
    }
}

impl Board {
    /// Newest first.
    pub fn items(&self) -> impl Iterator<Item = &Arc<Item>> {
        self.items.iter().rev()
    }
    pub fn items_of<'a>(&'a self, wanted: &'a Wanted) -> impl Iterator<Item = &'a Arc<Item>> {
        let ours = |i: &&Arc<Item>| wanted.has(i.session.as_ref(), i.place);
        self.items().filter(ours)
    }
    pub fn get(&self, id: u64) -> Option<&Arc<Item>> {
        self.items.iter().find(|i| i.id == id)
    }
    /// Numbers go up even over a restart, so old ones never match new things.
    fn number(&mut self) -> u64 {
        self.last = now().max(self.last + 1);
        self.last
    }

    pub fn add(&mut self, new: New, content: Content, sessions: &Sessions) -> Arc<Item> {
        let (session, place) = resolve(&new.session, sessions);
        let id = self.number();
        let mut item = Item {
            id,
            kind: new.kind,
            title: new.title,
            data: content.data,
            text: new.text,
            key: new.key,
            source: new.source,
            look: new.look,
            session,
            revision: 1,
            updated: now(),
            picture: content.picture,
            place,
            size: content.size,
        };
        let same = |i: &Arc<Item>| {
            i.key.is_some()
                && (&i.key, &i.source) == (&item.key, &item.source)
                && (i.session == item.session || i.place.is_some() && i.place == item.place)
        };
        if let Some(at) = self.items.iter().position(same) {
            item.id = self.items[at].id;
            item.revision = self.items[at].revision + 1;
            self.items.remove(at);
        }
        let item = Arc::new(item);
        self.items.push(item.clone());
        self.trim(item.id);
        item
    }

    /// `content` was made from the item at `revision`.
    pub fn change(
        &mut self,
        id: u64,
        revision: u64,
        change: Change,
        content: Content,
    ) -> Option<Arc<Item>> {
        let at = self
            .items
            .iter()
            .position(|i| i.id == id && i.revision == revision)?;
        let mut item = (*self.items[at]).clone();
        item.data = content.data;
        item.picture = content.picture;
        item.size = content.size;
        item.title = change.title.unwrap_or(item.title);
        item.text = change.text.or(item.text);
        item.look = change.look.or(item.look);
        item.revision += 1;
        item.updated = now();
        let item = Arc::new(item);
        self.items[at] = item.clone();
        self.trim(id);
        Some(item)
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.id != id);
        self.items.len() < before
    }

    /// Drops the oldest items when there are too many or they are too big, but
    /// not the one that has just arrived or changed.
    fn trim(&mut self, keep: u64) {
        let mut total: usize = self.items.iter().map(|i| i.size).sum();
        while self.items.len() > MAX_ITEMS || total > MAX_BYTES {
            let Some(oldest) = self.items.iter().position(|i| i.id != keep) else {
                break;
            };
            total -= self.items.remove(oldest).size;
        }
    }

    pub fn tell(
        &mut self,
        item: &Item,
        target: Value,
        note: String,
        picture: Option<String>,
        delivered: bool,
    ) {
        self.push(Event {
            kind: NOTE,
            item: Some(item.id),
            title: item.title.clone(),
            key: item.key.clone(),
            session: item.session.clone(),
            target,
            note,
            picture,
            delivered,
            place: item.place,
            ..Default::default()
        });
    }

    /// Reports something about a session: what happened, and which it is.
    pub fn report(&mut self, kind: &'static str, key: Key, info: &Info) {
        let agent = if matches!(key, Key::Codex(_)) {
            "Codex"
        } else {
            "Claude"
        };
        self.push(Event {
            kind,
            title: info.name.clone().unwrap_or_default(),
            session: info.session_id.clone(),
            target: json!({"agent": agent, "folder": info.cwd}),
            place: Some((key, info.started_at)),
            ..Default::default()
        });
    }

    fn push(&mut self, mut event: Event) {
        let seq = self.number();
        event.seq = seq;
        self.events.push_back(event);
        if self.events.len() > MAX_EVENTS {
            self.events.pop_front();
        }
        self.news.send_replace(seq);
    }
    /// Events after a number, of these types and sessions.
    pub fn events(&self, after: u64, kinds: &[String], sessions: &Wanted) -> Vec<Event> {
        let wanted = |e: &&Event| {
            e.seq > after
                && kinds.iter().any(|k| k == e.kind)
                && sessions.has(e.session.as_ref(), e.place)
        };
        self.events.iter().filter(wanted).cloned().collect()
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn locate(name: &String, sessions: &Sessions) -> Option<Place> {
    let codex = codex::parse_id(name).map(Key::Codex);
    let found = sessions
        .iter()
        .find(|(k, i)| i.session_id.as_ref() == Some(name) || Some(**k) == codex);
    found.map(|(key, info)| (*key, info.started_at))
}
/// The first of these sessions that is running, or else the first.
fn resolve(names: &Names, sessions: &Sessions) -> (Option<String>, Option<Place>) {
    for name in names.list() {
        if let Some(place) = locate(name, sessions) {
            return (Some(name.clone()), Some(place));
        }
    }
    (names.list().first().cloned(), None)
}

pub fn check_look(look: Option<&str>) -> Result<(), String> {
    look.map_or(Ok(()), |name| Look::named(name).map(|_| ()))
}

/// An item's data, checked, with the files it names read.
pub struct Content {
    pub data: Value,
    pub picture: Option<Arc<Vec<u8>>>,
    /// In bytes, about.
    size: usize,
}
impl Content {
    pub fn new(data: Value, picture: Option<Arc<Vec<u8>>>) -> Result<Self, String> {
        let size = data.to_string().len();
        if size > MAX_DATA {
            return Err("\"data\" is over 8 MB".into());
        }
        Ok(Self {
            size: size + picture.as_ref().map_or(0, |p| p.len()),
            data,
            picture,
        })
    }
    /// What an item has now.
    pub fn of(item: &Item) -> Self {
        Self {
            data: item.data.clone(),
            picture: item.picture.clone(),
            size: item.size,
        }
    }
}

/// Reads files, so call it off the UI thread. Files are read once, so an item
/// keeps showing what was there when it was sent.
pub fn load(
    kind: &str,
    mut data: Value,
    uploaded: Option<Vec<u8>>,
    before: Option<&Item>,
) -> Result<Content, String> {
    if kind.is_empty() || kind.len() > 60 {
        return Err("\"type\" must have 1 to 60 characters".into());
    }
    let mut picture = None;
    match kind {
        "image" => {
            if data.is_null() {
                data = json!({});
            }
            let fields = data.as_object_mut().ok_or("\"data\" must be an object")?;
            let bytes = if let Some(bytes) = uploaded {
                Arc::new(bytes)
            } else if let Some(Value::String(text)) = fields.remove("base64") {
                let text = text.rsplit("base64,").next().unwrap_or_default();
                let bytes = base64::engine::general_purpose::STANDARD.decode(text.trim());
                Arc::new(bytes.map_err(|e| format!("\"base64\" is not valid: {e}"))?)
            } else if let Some(path) = fields.get("path").and_then(Value::as_str) {
                Arc::new(read(path)?)
            } else {
                let kept = before.and_then(|b| b.picture.clone());
                kept.ok_or("An image needs \"path\" or \"base64\"")?
            };
            let (width, height) = picture::size(&bytes)?;
            fields.insert("width".into(), width.into());
            fields.insert("height".into(), height.into());
            picture = Some(bytes);
        }
        "pixels" => picture = Some(pixels::paint(&mut data, before)?),
        "drawing" => {
            let svg = data["svg"].as_str().ok_or("A drawing needs \"svg\"")?;
            let (width, height) = picture::svg_size(svg)?;
            data["width"] = width.into();
            data["height"] = height.into();
        }
        "code" => {
            for pane in data
                .get_mut("panes")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                read_pane(pane)?;
            }
            parse::<Code>(&data)?;
        }
        "diff" => {
            let text = data["diff"].as_str().ok_or("A diff needs \"diff\"")?;
            if Diff::parse(text).rows.is_empty() && !text.trim().is_empty() {
                return Err("\"diff\" is not a unified diff, such as git diff prints".into());
            }
        }
        "table" => {
            let table: Table = parse(&data)?;
            if table.columns.is_empty() {
                return Err("A table needs at least one column".into());
            }
        }
        "graph" => {
            let graph: Graph = parse(&data)?;
            if graph.nodes.len() > MAX_NODES {
                return Err(format!("A graph can have at most {MAX_NODES} nodes"));
            }
            if graph.edges.len() > MAX_EDGES {
                return Err(format!("A graph can have at most {MAX_EDGES} edges"));
            }
            let mut ids = HashSet::new();
            if let Some(twice) = graph.nodes.iter().find(|n| !ids.insert(&n.id)) {
                return Err(format!("Two nodes have the id \"{}\"", twice.id));
            }
            for id in graph.edges.iter().flat_map(|e| [&e.from, &e.to]) {
                if !ids.contains(id) {
                    return Err(format!("An edge names \"{id}\", which is not a node"));
                }
            }
        }
        "progress" => {
            parse::<Progress>(&data)?;
        }
        "text" => {
            data["text"].as_str().ok_or("Text needs \"text\"")?;
        }
        "web" => match (data["url"].as_str(), data["html"].as_str()) {
            (Some(url), None) => check_address(url)?,
            (None, Some(_)) => {}
            _ => return Err("A web page needs either \"url\" or \"html\"".into()),
        },
        "file" => {
            let path = data["path"].as_str().ok_or("A file needs \"path\"")?;
            let size = local(path)?
                .metadata()
                .map_err(|e| format!("{path}: {e}"))?
                .len();
            data["size"] = size.into();
        }
        _ => {}
    }
    Content::new(data, picture)
}

pub fn parse<T: serde::de::DeserializeOwned>(data: &Value) -> Result<T, String> {
    T::deserialize(data).map_err(|e| format!("\"data\": {e}"))
}

fn read_pane(pane: &mut Value) -> Result<(), String> {
    let Some(path) = pane["path"].as_str().map(String::from) else {
        return Ok(());
    };
    let text = String::from_utf8_lossy(&read(&path)?).into_owned();
    let first = pane["first_line"].as_u64().unwrap_or(1).max(1) as usize;
    let last = pane["last_line"]
        .as_u64()
        .map_or(usize::MAX, |n| n as usize);
    let count = (last + usize::from(last < usize::MAX)).saturating_sub(first);
    let lines: Vec<&str> = text.lines().skip(first - 1).take(count).collect();
    pane["text"] = lines.join("\n").into();
    if pane["title"].is_null() {
        let name = Path::new(&path).file_name();
        pane["title"] = name.map(|n| n.to_string_lossy()).into();
    }
    Ok(())
}

fn check_address(url: &str) -> Result<(), String> {
    let parsed = url.parse::<ureq::http::Uri>();
    let host = parsed.as_ref().ok().and_then(|u| u.authority());
    // What comes before an @ can pass for the site's name.
    if !is_web(url) || host.is_none_or(|h| h.as_str().contains('@')) {
        return Err(
            "\"url\" must be a full http or https address, without spaces or a user name".into(),
        );
    }
    Ok(())
}

/// Only files on this computer. Opening a network path would send the user's
/// Windows sign-in to whoever it names.
pub fn local(path: &str) -> Result<&Path, String> {
    let path = Path::new(path);
    match path.components().next() {
        Some(Component::Prefix(p)) if path.is_absolute() && matches!(p.kind(), Prefix::Disk(_)) => {
            Ok(path)
        }
        _ => Err("Paths must be full and on this computer, such as C:/renders/a.png".into()),
    }
}
fn read(path: &str) -> Result<Vec<u8>, String> {
    let problem = |e: std::io::Error| format!("{path}: {e}");
    let info = local(path)?.metadata().map_err(problem)?;
    if !info.is_file() || info.len() > MAX_FILE as u64 {
        return Err(format!("{path}: not a file, or over 64 MB"));
    }
    std::fs::read(path).map_err(problem)
}

/// JSON merge patch, RFC 7396.
pub fn merge(into: &mut Value, change: Value) {
    let Value::Object(change) = change else {
        *into = change;
        return;
    };
    if !into.is_object() {
        *into = Value::Object(Map::new());
    }
    for (name, value) in change {
        if value.is_null() {
            into.as_object_mut().unwrap().remove(&name);
        } else {
            merge(&mut into[name], value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(board: &mut Board, new: Value, sessions: &Sessions) -> Result<Arc<Item>, String> {
        let new: New = serde_json::from_value(new).map_err(|e| e.to_string())?;
        let content = load(&new.kind, new.data.clone(), None, None)?;
        Ok(board.add(new, content, sessions))
    }

    #[test]
    fn keeps_types_it_does_not_know() {
        let mut b = Board::default();
        let item = show(
            &mut b,
            json!({"type": "hologram", "data": {"any": [1]}}),
            &Sessions::new(),
        );
        assert_eq!(item.unwrap().data["any"][0], 1);
    }

    #[test]
    fn a_key_replaces_and_numbers_go_up() {
        let mut b = Board::default();
        let none = Sessions::new();
        let new = |t: &str| json!({"type": "text", "key": "live", "data": {"text": t}});
        let first = show(&mut b, new("a"), &none).unwrap();
        let other = show(
            &mut b,
            json!({"type": "text", "data": {"text": "x"}}),
            &none,
        )
        .unwrap();
        let again = show(&mut b, new("b"), &none).unwrap();
        assert_eq!(
            (again.id, again.revision, b.items().count()),
            (first.id, 2, 2)
        );
        assert!(other.id > first.id);
        b.tell(&again, json!({"node": "n"}), "why?".into(), None, false);
        let notes = [NOTE.to_owned()];
        let all = Wanted::default();
        let seen = b.events(0, &notes, &all);
        assert_eq!((seen.len(), seen[0].item), (1, Some(again.id)));
        assert!(b.events(seen[0].seq, &notes, &all).is_empty());
        let other = Wanted::new(vec!["someone else".into()], &none);
        assert!(b.events(0, &notes, &other).is_empty());
    }

    #[test]
    fn finds_the_session() {
        let id = "01900001-9f8b-7ac1-85f7-dd1430000000";
        let info = |s: &str| Info {
            session_id: Some(s.into()),
            started_at: 5,
            ..Default::default()
        };
        let codex = Key::Codex(codex::parse_id(id).unwrap());
        let mut sessions = Sessions::from([(Key::Claude(7), info("abc")), (codex, info(id))]);
        let mut b = Board::default();
        let new = json!({"type": "x", "session": ["a subagent", id]});
        assert!(show(&mut b, new, &sessions)
            .unwrap()
            .belongs_to(codex, sessions.get(&codex)));
        let new = |id: &str| json!({"type": "x", "key": "k", "session": id});
        let item = show(&mut b, new("abc"), &sessions).unwrap();
        b.tell(&item, Value::Null, "hm".into(), None, false);
        // /clear changes the id, and a new process could reuse the pid.
        sessions.insert(Key::Claude(7), info("new id"));
        assert!(item.belongs_to(Key::Claude(7), sessions.get(&Key::Claude(7))));
        // The agent still gets its notes and finds its items.
        let wanted = Wanted::new(vec!["new id".into()], &sessions);
        assert_eq!(b.events(0, &[NOTE.into()], &wanted).len(), 1);
        assert_eq!(b.items_of(&wanted).count(), 1);
        assert_eq!(show(&mut b, new("new id"), &sessions).unwrap().id, item.id);
        let stranger = Info {
            started_at: 9,
            ..info("other")
        };
        assert!(!item.belongs_to(Key::Claude(7), Some(&stranger)));
    }

    #[test]
    fn large_items_push_out_old_ones() {
        let mut b = Board::default();
        let none = Sessions::new();
        let mut first = None;
        for _ in 0..3 {
            let mut content = load("x", Value::Null, None, None).unwrap();
            content.size = MAX_BYTES / 3;
            let item = b.add(New::default(), content, &none);
            first.get_or_insert(item);
        }
        assert_eq!(b.items().count(), 3);
        // One that grows is kept, even if it is the oldest.
        let first = first.unwrap();
        let mut content = Content::of(&first);
        content.size = MAX_BYTES;
        assert!(b.change(first.id, 1, Change::default(), content).is_some());
        assert!(b.items().map(|i| i.id).eq([first.id]));
    }

    #[test]
    fn refuses_bad_data_with_a_reason() {
        let bad = |kind: &str, data: Value| load(kind, data, None, None).err().unwrap();
        assert!(bad("image", json!({"path": r"\\evil\share\a.png"})).contains("this computer"));
        assert!(bad("image", json!({"path": "a.png"})).contains("this computer"));
        assert!(bad("image", json!({"base64": "aGVsbG8="})).contains("image"));
        assert!(bad("table", json!({"rows": []})).contains("columns"));
        for url in [
            "file:///C:/a.html",
            "javascript:alert(1)",
            "example.com",
            "https://bank.com@evil.com/",
        ] {
            assert!(
                bad("web", json!({ "url": url })).contains("full http"),
                "{url}"
            );
        }
        assert!(bad("web", json!({"url": "https://a.com", "html": "x"})).contains("either"));
        let proof = json!({"url": "https://a.com/p?q=1#:~:text=only%20%245"});
        assert!(load("web", proof, None, None).is_ok());
        let edge = json!({"nodes": [{"id": "a"}], "edges": [{"from": "a", "to": "b"}]});
        assert!(bad("graph", edge).contains("\"b\""));
        let twice = json!({"nodes": [{"id": "a"}, {"id": "a"}]});
        assert!(bad("graph", twice).contains("Two nodes"));
    }

    #[test]
    fn reads_part_of_a_file() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").replace('\\', "/");
        let data = json!({"panes": [{"path": path, "first_line": 1, "last_line": 2}]});
        let code: Code = parse(&load("code", data, None, None).unwrap().data).unwrap();
        assert_eq!(code.panes[0].text, "[package]\nname = \"architect\"");
    }

    #[test]
    fn merges_changes() {
        let mut data = json!({"a": {"b": 1, "c": 2}, "d": 3});
        merge(&mut data, json!({"a": {"b": null, "e": 4}, "d": 5}));
        assert_eq!(data, json!({"a": {"c": 2, "e": 4}, "d": 5}));
    }
}
