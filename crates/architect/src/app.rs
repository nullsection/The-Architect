//! The Architect window.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, vec2, Align, Button, Color32, FontData, FontDefinitions, FontFamily, Frame, Key,
    KeyboardShortcut, Layout, Margin, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui,
};
use serde::{Deserialize, Serialize};

use crate::agents::Agent;
use crate::alerts::{self, Change, Watcher};
use crate::api;
use crate::audio::{self, Mic};
use crate::board::{Board, Content, Names, New};
use crate::changes;
use crate::codex;
use crate::control::{Control, Reach, Request, Who, MAX_STARTED};
use crate::look::Look;
use crate::panel::{Panel, Reply};
use crate::picture;
use crate::rain;
use crate::registry::{self, Info, Key as SessionKey, Sessions, Snapshot};
use crate::scene;
use crate::session::{folder_name, lock, Hook, Kind, Launch, Repaint, Session, Size, BRIEFING};
use crate::talk_key::{self, Capture};
use crate::terminal_view;
use crate::theme::{self, Theme, THEMES};
use crate::theme_files;
use crate::transcript;
use crate::tree::{self, Item, Line};
use crate::usage::{self, Usage};
use crate::voice::{self, Talk};

const NAME_LENGTH: usize = 60;
const SESSION_HEIGHT: f32 = 42.0;
/// Until the first frame fits a terminal to the window.
const FIRST_SIZE: Size = Size {
    cols: 100,
    rows: 30,
};
const MAX_RECENT: usize = 20;
/// Goes to the next session that waits for the user.
const NEXT: Key = Key::F8;
/// The key of the display item with a session's changes.
const CHANGES: &str = "architect-changes";

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    folder: Option<PathBuf>,
    microphone: Option<String>,
    /// Send as soon as the transcript is final, instead of waiting for Enter.
    send_on_release: bool,
    talk_key: KeyboardShortcut,
    theme: String,
    /// Let backgrounds move.
    motion: bool,
    /// How the display looks.
    look: Look,
    /// Start new sessions without permission checks.
    unchecked: bool,
    /// Tell Windows when an agent finishes or needs the user.
    notify: bool,
    /// Let agents and programs start and message agents.
    control: bool,
    /// Names the user gave to sessions, by the agent's own session id.
    names: BTreeMap<String, String>,
    /// Conversations that were open here, newest first.
    recent: Vec<Recent>,
}
/// A conversation that can be opened again once nothing runs it any more.
#[derive(Clone, Serialize, Deserialize)]
struct Recent {
    codex: bool,
    /// The agent's own id for it.
    id: String,
    name: Option<String>,
    folder: PathBuf,
    /// It ran without permission checks, and will again.
    unchecked: bool,
    /// It was open when this was saved, so the next window opens it again.
    #[serde(default)]
    open: bool,
}
impl Default for Saved {
    fn default() -> Self {
        Self {
            folder: None,
            microphone: None,
            send_on_release: true,
            talk_key: talk_key::DEFAULT,
            theme: THEMES[0].name.into(),
            motion: true,
            look: Look::Auto,
            unchecked: false,
            notify: true,
            control: false,
            names: BTreeMap::new(),
            recent: Vec::new(),
        }
    }
}

/// The name being typed for a session.
struct Rename {
    key: SessionKey,
    text: String,
    fresh: bool,
}

#[derive(Default)]
struct Settings {
    /// Waiting for the user to press the new talk key.
    capturing: bool,
    refused: Option<&'static str>,
}

enum Confirm {
    Close(u64),
    /// Closes a Claude in another window, or moves it here to reload it.
    Leave(SessionKey, bool),
}

/// A Claude that was asked to exit.
struct Leaving {
    id: u64,
    /// Then continue its conversation in a new process.
    reload: Option<(PathBuf, String)>,
    done: Receiver<Result<(), String>>,
}

/// What the user chose in a session's menu.
#[derive(Clone, Copy)]
enum Choice {
    Close,
    Disconnect,
    Reload,
}

pub struct Architect {
    repaint: Repaint,
    saved: Saved,
    sessions: Vec<Session>,
    selected: Option<u64>,
    next_id: u64,
    registry: Arc<Mutex<Snapshot>>,
    codex: Arc<codex::Service>,
    devices: Arc<Mutex<Vec<String>>>,
    /// The agent, and whether to start it without permission checks.
    picker: Option<(Kind, bool, Receiver<Option<PathBuf>>)>,
    mic: Option<Mic>,
    /// The talk button or key was down in the last frame.
    held: bool,
    /// The latest utterance and the session it went to.
    talk: Option<(u64, Arc<Mutex<Talk>>)>,
    message: Option<String>,
    /// Why the last command typed for the user did not run.
    command_problem: Arc<Mutex<Option<String>>>,
    confirm: Option<Confirm>,
    settings: Option<Settings>,
    rename: Option<Rename>,
    /// The user's names by session, which also covers ones that have no id
    /// yet, and ones that change it with /clear.
    names: HashMap<SessionKey, String>,
    /// Sessions whose finished agents are listed too.
    expanded: HashSet<SessionKey>,
    /// Codex conversations the user closed. Codex keeps them for a minute, or
    /// as long as another window shows them.
    closed: HashSet<SessionKey>,
    /// New Codex sessions that have not been told about The Architect yet.
    unbriefed: HashSet<u64>,
    /// Started here without permission checks, even if disconnected since.
    unchecked: HashSet<SessionKey>,
    leaving: Option<Leaving>,
    /// The conversation each open session last showed.
    conversations: HashMap<u64, String>,
    /// Conversations already looked up on disk.
    looked_up: HashSet<String>,
    /// Waits until its agent is ready to open it.
    reopening: Vec<(Recent, Receiver<()>)>,
    /// Good news, and when it came.
    notice: Arc<Mutex<Option<(Instant, &'static str)>>>,
    /// Claude outlives the window. Not in tests, which would leave it behind.
    keep: bool,
    focus_terminal: bool,
    /// What agents and programs are showing.
    board: Arc<Mutex<Board>>,
    panel: Panel,
    /// Sessions whose display the user opened or closed.
    display: HashMap<u64, bool>,
    /// Notices what sessions do.
    watcher: Watcher,
    /// Sessions that finished or need the user, who has not looked yet. The
    /// longest wait comes first.
    unseen: Vec<(SessionKey, Change)>,
    /// A session whose notification was clicked.
    clicked: Arc<Mutex<Option<SessionKey>>>,
    usage: Arc<Mutex<Usage>>,
    /// Shared with the API.
    control: Arc<Control>,
    requests: Receiver<Request>,
    /// Sessions that agents started, and the session that asked.
    started_by: HashMap<u64, Option<SessionKey>>,
    /// What changed in the code, read for a session.
    changes: Vec<ReadChanges>,
    /// What the background is told about the shown session.
    signals: scene::Signals,
    /// The files of the user's themes when last looked at, and when that was.
    theme_files: (theme_files::Stamp, Option<Instant>),
}

struct ReadChanges {
    key: SessionKey,
    /// The user asked for it. Otherwise it only brings one on show up to date.
    show: bool,
    done: Receiver<Result<String, String>>,
}

impl Architect {
    pub fn new(cc: &eframe::CreationContext<'_>, folders: Vec<PathBuf>) -> Self {
        load_fonts(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let repaint: Repaint = Arc::new(move || ctx.request_repaint());
        let (registry, codex) = registry::watch_all(repaint.clone());
        let usage = usage::watch(repaint.clone());
        let (window, requests) = channel();
        let control = Control::new(window, repaint.clone(), codex.clone(), registry.clone());
        let control = Arc::new(control);
        let board = api::start(
            registry.clone(),
            control.clone(),
            usage.clone(),
            repaint.clone(),
        );
        let mut app = Self {
            board,
            panel: Panel::default(),
            display: HashMap::new(),
            watcher: Watcher::new(crate::board::now()),
            unseen: Vec::new(),
            clicked: Arc::default(),
            usage,
            control,
            requests,
            started_by: HashMap::new(),
            changes: Vec::new(),
            signals: scene::Signals::default(),
            theme_files: Default::default(),
            registry,
            codex,
            devices: Arc::default(),
            saved: cc
                .storage
                .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
                .unwrap_or_default(),
            repaint,
            sessions: Vec::new(),
            selected: None,
            next_id: 1,
            picker: None,
            mic: None,
            held: false,
            talk: None,
            message: None,
            command_problem: Arc::default(),
            confirm: None,
            settings: None,
            rename: None,
            names: HashMap::new(),
            expanded: HashSet::new(),
            closed: HashSet::new(),
            unchecked: HashSet::new(),
            unbriefed: HashSet::new(),
            leaving: None,
            conversations: HashMap::new(),
            looked_up: HashSet::new(),
            reopening: Vec::new(),
            notice: Arc::default(),
            keep: !cfg!(test),
            focus_terminal: false,
        };
        if let Some(state) = &cc.wgpu_render_state {
            scene::set_up(state);
        }
        if scene::stopped_by().is_some_and(|name| name == app.saved.theme) {
            app.message = Some(format!(
                "The Architect stopped while the theme {} was starting, so it is off. Choose it again in Settings to retry.",
                app.saved.theme
            ));
            app.saved.theme = THEMES[0].name.into();
        }
        theme::set_moves(app.saved.motion);
        app.panel.chosen_look = app.saved.look;
        app.refresh_themes(&cc.egui_ctx);
        theme::select(&app.saved.theme, &cc.egui_ctx);
        app.refresh_devices();
        for target in folders {
            match target.to_str().and_then(|t| t.parse().ok()) {
                Some(pid) => {
                    let cwd = registry::lookup(pid).map(|i| i.cwd).unwrap_or_default();
                    app.mirror(pid, Path::new(&cwd));
                }
                None => {
                    let unchecked = app.saved.unchecked;
                    let launch = Launch {
                        unchecked,
                        resume: None,
                        keep: app.keep,
                    };
                    app.open(Kind::Claude, &target, launch)
                }
            }
        }
        app
    }

    /// Shows what was open last time: Claudes that went on running, then the
    /// conversations that did not.
    pub fn restore(&mut self) {
        let running = registry::read();
        // At the same time, as one that is open in another window, and stays
        // there, takes a moment to say so.
        let tries: Vec<_> = running
            .iter()
            .map(|(&pid, info)| {
                let (id, folder) = (self.next_id, PathBuf::from(&info.cwd));
                self.next_id += 1;
                let repaint = self.repaint.clone();
                std::thread::spawn(move || Session::attach(id, pid, &folder, FIRST_SIZE, repaint))
            })
            .collect();
        for found in tries {
            if let Ok(Some(Ok(session))) = found.join() {
                let id = session.id;
                self.sessions.push(session);
                self.select(id);
            }
        }
        let is_running = |id: &String| running.values().any(|i| i.session_id.as_ref() == Some(id));
        let open: Vec<Recent> = self.saved.recent.iter().rev().cloned().collect();
        for recent in open.into_iter().filter(|r| r.open && !is_running(&r.id)) {
            self.reopen(recent);
        }
    }

    fn refresh_devices(&self) {
        let (devices, repaint) = (self.devices.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            let found = audio::input_devices();
            *lock(&devices) = found;
            repaint();
        });
    }

    fn open(&mut self, kind: Kind, folder: &Path, launch: Launch) {
        match self.add(kind, folder, launch) {
            Ok(id) => {
                self.select(id);
                // The dialog starts at the last project.
                if launch.resume.is_none() && chat_folder().as_deref() != Some(folder) {
                    self.saved.folder = Some(folder.to_owned());
                }
                self.message = None;
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// Starts a session without showing it.
    fn add(&mut self, kind: Kind, folder: &Path, launch: Launch) -> Result<u64, String> {
        if chat_folder().as_deref() == Some(folder) {
            std::fs::create_dir_all(folder)
                .map_err(|e| format!("Could not create {}: {e}", folder.display()))?;
        }
        // The first frame resizes it to fit.
        let session = Session::start(
            kind,
            self.next_id,
            folder,
            launch,
            FIRST_SIZE,
            self.repaint.clone(),
        )?;
        let id = session.id;
        self.next_id += 1;
        if kind == Kind::Codex && launch.resume.is_none() {
            self.unbriefed.insert(id);
        }
        if let Some(conversation) = launch.resume {
            self.conversations.insert(id, conversation.into());
        }
        self.sessions.push(session);
        Ok(id)
    }

    /// Does what the API asked for.
    fn answer_requests(&mut self) {
        self.control
            .allowed
            .store(self.saved.control, Ordering::SeqCst);
        while let Ok(request) = self.requests.try_recv() {
            match request {
                Request::Start {
                    kind,
                    folder,
                    by,
                    reply,
                } => {
                    let _ = reply.send(self.start_for(kind, &folder, by));
                }
                Request::Reach(who, reply) => {
                    let _ = reply.send(self.reach(&who));
                }
            }
        }
    }

    /// Starts an agent for another one. The user's place stays as it is.
    fn start_for(
        &mut self,
        kind: Kind,
        folder: &Path,
        by: Option<SessionKey>,
    ) -> Result<u64, String> {
        if !self.saved.control {
            return Err("The user has just turned this off".into());
        }
        let sessions = &self.sessions;
        self.started_by
            .retain(|id, _| sessions.iter().any(|s| s.id == *id && !s.exited()));
        if self.started_by.len() >= MAX_STARTED {
            return Err(format!(
                "{MAX_STARTED} agents started by agents are open already. Ask the user to close some."
            ));
        }
        let launch = Launch {
            unchecked: self.saved.unchecked,
            resume: None,
            keep: self.keep,
        };
        let id = self.add(kind, folder, launch)?;
        self.started_by.insert(id, by);
        Ok(id)
    }

    fn reach(&self, who: &Who) -> Option<Reach> {
        let registry = lock(&self.registry).sessions.clone();
        let id = |s: &Session| {
            let info = registry.get(&s.key(&registry))?;
            info.session_id.clone()
        };
        let session = self.sessions.iter().find(|s| match who {
            Who::Own(own) => s.id == *own,
            Who::Session(name) => !s.exited() && id(s).as_ref() == Some(name),
        })?;
        Some(Reach {
            session: id(session),
            kind: session.kind,
            exited: session.exited(),
            input: session.input.clone(),
            read: session.prompt_reader(),
            guard: session.guard(&self.codex),
        })
    }

    /// Tells new Codex sessions about The Architect, once Codex knows them.
    fn brief_new_ones(&mut self, registry: &Sessions) {
        for (key, session) in &keys(&self.sessions, registry) {
            let SessionKey::Codex(thread) = *key else {
                continue;
            };
            if self.unbriefed.remove(&session.id) {
                let (codex, problem) = (self.codex.clone(), self.command_problem.clone());
                std::thread::spawn(move || {
                    if let Err(e) = codex.brief(thread, BRIEFING.trim()) {
                        *lock(&problem) =
                            Some(format!("Codex was not told about The Architect. {e}"));
                    }
                });
            }
        }
    }

    /// The part that also runs while the window is minimized.
    fn work(&mut self, ctx: &egui::Context, in_front: bool) {
        self.answer_requests();
        self.refresh_themes(ctx);
        let registry = lock(&self.registry).sessions.clone();
        self.brief_new_ones(&registry);
        self.notice(&registry, in_front, ctx);
        self.finish_changes(&registry);
        let clicked = lock(&self.clicked).take();
        if let Some(key) = clicked {
            let session = keys(&self.sessions, &registry).get(&key).map(|s| s.id);
            if let Some(id) = session {
                self.select(id);
                self.panel.full = false;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    /// Follows changes to the user's theme files, and programs that ask for
    /// another theme.
    fn refresh_themes(&mut self, ctx: &egui::Context) {
        // An idle window would not look.
        ctx.request_repaint_after(Duration::from_secs(1));
        let (known, looked) = &mut self.theme_files;
        if looked.is_none_or(|at| at.elapsed() > Duration::from_secs(1)) {
            *looked = Some(Instant::now());
            let stamp = theme_files::stamp();
            if stamp != *known {
                *known = stamp;
                theme_files::reload();
                theme::select(&self.saved.theme, ctx);
            }
        }
        if let Some(name) = theme::asked_for() {
            theme::select(&name, ctx);
            self.saved.theme = name;
        }
    }

    /// Reports what sessions did, and calls the user to the ones open here.
    fn notice(&mut self, registry: &Sessions, in_front: bool, ctx: &egui::Context) {
        let changes = self.watcher.update(registry);
        let open: HashMap<SessionKey, u64> = keys(&self.sessions, registry)
            .into_iter()
            .map(|(key, s)| (key, s.id))
            .collect();
        for (key, change) in changes {
            let Some(info) = registry.get(&key) else {
                continue;
            };
            lock(&self.board).report(change.name(), key, info);
            if change == Change::Finished {
                self.refresh_changes(key, info);
            }
            let Some(id) = open.get(&key) else { continue };
            // The agent that started it is told instead.
            let expected = change == Change::Finished && self.started_by.contains_key(id);
            if change == Change::Finished && self.selected == Some(*id) {
                self.signals.finish();
            }
            let watched = in_front && self.selected == Some(*id);
            if change == Change::Started || expected || watched {
                continue;
            }
            self.unseen.retain(|(k, _)| *k != key);
            self.unseen.push((key, change));
            if in_front || !self.saved.notify || cfg!(test) {
                continue;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
            let agent = match key {
                SessionKey::Codex(_) => Kind::Codex.name(),
                _ => Kind::Claude.name(),
            };
            let title = match change {
                Change::NeedsYou => format!("{agent} needs you"),
                _ => format!("{agent} has finished"),
            };
            let folder = folder_name(Path::new(&info.cwd));
            let name = self.names.get(&key).or(info.name.as_ref());
            let text = name.map_or(folder.clone(), |n| format!("{n} · {folder}"));
            let (clicked, repaint) = (self.clicked.clone(), self.repaint.clone());
            std::thread::spawn(move || {
                let _ = alerts::notify(&title, &text, move || {
                    *lock(&clicked) = Some(key);
                    repaint();
                });
            });
        }
        let selected = self.selected.filter(|_| in_front);
        self.unseen.retain(|(key, change)| {
            let status = registry.get(key).and_then(|i| i.status.as_deref());
            let still = match change {
                Change::NeedsYou => status == Some("waiting"),
                _ => status != Some("busy") && status.is_some(),
            };
            let id = open.get(key);
            still && id.is_some() && id.copied() != selected
        });
    }

    /// Goes to the session that needs the user most: a question first, then
    /// one that finished.
    fn next_unseen(&mut self) {
        let first = self.unseen.iter().min_by_key(|(_, change)| *change);
        let Some((key, _)) = first.copied() else {
            return;
        };
        let registry = lock(&self.registry).sessions.clone();
        let id = keys(&self.sessions, &registry).get(&key).map(|s| s.id);
        if let Some(id) = id {
            self.select(id);
            self.panel.full = false;
            self.unseen.retain(|(k, _)| *k != key);
        }
    }

    /// Puts what changed in the selected session's folder on the display.
    fn show_changes(&mut self) {
        let registry = lock(&self.registry).sessions.clone();
        let Some(session) = self.current() else {
            return;
        };
        let key = session.key(&registry);
        let Some(info) = registry.get(&key) else {
            self.message = Some("Changes can be shown once the agent is running".into());
            return;
        };
        let folder = PathBuf::from(&info.cwd);
        self.message = None;
        self.read_changes(key, folder, true);
    }

    /// If they are on the display, brings them up to date in place.
    fn refresh_changes(&mut self, key: SessionKey, info: &Info) {
        let on_show = lock(&self.board)
            .items()
            .any(|i| i.key.as_deref() == Some(CHANGES) && i.belongs_to(key, Some(info)));
        if on_show {
            self.read_changes(key, PathBuf::from(&info.cwd), false);
        }
    }

    fn read_changes(&mut self, key: SessionKey, folder: PathBuf, show: bool) {
        let (tx, done) = channel();
        let repaint = self.repaint.clone();
        std::thread::spawn(move || {
            let _ = tx.send(changes::read(&folder));
            repaint();
        });
        self.changes.push(ReadChanges { key, show, done });
    }

    fn finish_changes(&mut self, registry: &Sessions) {
        let mut ready = Vec::new();
        self.changes.retain(|c| match c.done.try_recv() {
            Ok(result) => {
                ready.push((c.key, c.show, result));
                false
            }
            Err(e) => e == TryRecvError::Empty,
        });
        for (key, show, result) in ready {
            let text = match result {
                Ok(text) => text,
                Err(e) if show => {
                    self.message = Some(e);
                    continue;
                }
                Err(_) => continue,
            };
            let info = registry.get(&key);
            let data = match Content::new(serde_json::json!({ "diff": text }), None) {
                Ok(data) => data,
                Err(_) => {
                    self.message = Some("The changes are too large to show".into());
                    continue;
                }
            };
            let mut board = lock(&self.board);
            let old = board
                .items()
                .find(|i| i.key.as_deref() == Some(CHANGES) && i.belongs_to(key, info))
                .cloned();
            if show {
                let session = info.and_then(|i| i.session_id.clone());
                let new = New {
                    kind: "diff".into(),
                    title: "Uncommitted changes".into(),
                    key: Some(CHANGES.into()),
                    source: Some("git".into()),
                    session: session.map_or(Names::None, Names::One),
                    ..Default::default()
                };
                // It moves to the top, and must not be there twice.
                if let Some(old) = old {
                    board.remove(old.id);
                }
                board.add(new, data, registry);
                drop(board);
                // The user may have gone to another session meanwhile.
                let session = keys(&self.sessions, registry).get(&key).map(|s| s.id);
                self.display.extend(session.map(|id| (id, true)));
                if session == self.selected {
                    self.panel.follow();
                }
            } else if let Some(old) = old.filter(|o| o.data != data.data) {
                board.change(old.id, old.revision, Default::default(), data);
            }
        }
    }

    /// How much is left, at the bottom of the session list.
    fn usage_bars(&self, ui: &mut Ui) {
        let usage = lock(&self.usage).clone();
        let theme = theme::current();
        for (agent, limits) in [("Claude", &usage.claude), ("Codex", &usage.codex)] {
            if limits.is_empty() {
                continue;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let name = RichText::new(agent).small().color(theme.muted());
                let size = vec2(38.0, 16.0);
                ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_size(size);
                    ui.label(name);
                });
                for limit in limits.iter().take(2) {
                    let left = (100.0 - limit.used).clamp(0.0, 100.0) as f32;
                    let color = match left {
                        ..10.0 => theme.red(),
                        ..25.0 => theme.amber(),
                        _ => theme.green(),
                    };
                    let text = format!("{} {left:.0}% left", limit.name);
                    let whole = ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new(text).small());
                        let (rect, _) = ui.allocate_exact_size(vec2(78.0, 3.0), Sense::hover());
                        ui.painter().rect_filled(rect, 1.5, theme.raised(0.2));
                        let filled = rect.with_max_x(rect.left() + rect.width() * left / 100.0);
                        ui.painter().rect_filled(filled, 1.5, color);
                    });
                    let resets = (limit.resets_at * 1000).saturating_sub(crate::board::now());
                    let again = match limit.resets_at {
                        0 => String::new(),
                        _ => format!(" It starts again in {}.", in_words(resets / 60_000)),
                    };
                    whole.response.on_hover_text(format!(
                        "{agent}: {left:.0}% of the {} limit is left.{again}",
                        limit.name
                    ));
                }
            });
        }
    }

    fn select(&mut self, id: u64) {
        self.selected = Some(id);
        self.focus_terminal = true;
        if self.current().is_some_and(|s| s.kind == Kind::Codex) {
            self.codex.prepare();
        }
    }

    /// Closes a session for good: it is not offered again.
    fn close_and_forget(&mut self, id: u64) {
        if let Some(conversation) = self.conversations.get(&id) {
            self.saved.recent.retain(|r| r.id != *conversation);
        }
        if let Some(session) = self.sessions.iter().find(|s| s.id == id) {
            session.end();
        }
        self.close(id);
    }

    /// Notes which conversations are open here, to offer them again after a
    /// restart, or once Codex has put them away.
    fn remember(&mut self, registry: &Sessions) {
        let open: Vec<(u64, SessionKey, bool)> = keys(&self.sessions, registry)
            .iter()
            .map(|(key, s)| (s.id, *key, s.unchecked))
            .collect();
        for (session, key, unchecked) in open {
            let unchecked = unchecked || self.unchecked.contains(&key);
            if let Some(info) = registry.get(&key) {
                self.note(
                    session,
                    matches!(key, SessionKey::Codex(_)),
                    info,
                    unchecked,
                );
            }
        }
        let sessions = &self.sessions;
        self.conversations
            .retain(|id, _| sessions.iter().any(|s| s.id == *id));
        for recent in &mut self.saved.recent {
            recent.open = self.conversations.values().any(|id| *id == recent.id)
                || self.reopening.iter().any(|(r, _)| r.id == recent.id);
        }
    }

    fn note(&mut self, session: u64, codex: bool, info: &Info, unchecked: bool) {
        let Some(id) = info.session_id.clone() else {
            return;
        };
        self.conversations.insert(session, id.clone());
        let known = self.saved.recent.iter().position(|r| r.id == id);
        // Neither agent can resume a conversation in which nothing was said.
        let used = known.is_some()
            || if codex {
                !info.blank
            } else {
                info.status.as_deref() == Some("busy")
                    || self.looked_up.insert(id.clone()) && transcript::find(&id).is_some()
            };
        if !used {
            return;
        }
        let recent = Recent {
            codex,
            id,
            name: info.name.clone(),
            folder: PathBuf::from(&info.cwd),
            unchecked,
            open: true,
        };
        let list = &mut self.saved.recent;
        match known {
            Some(at) if list[at].open => list[at] = recent,
            Some(at) => {
                list.remove(at);
                list.insert(0, recent);
            }
            None => list.insert(0, recent),
        }
        // Open ones stay, however many there are.
        while list.len() > MAX_RECENT {
            let Some(oldest) = list.iter().rposition(|r| !r.open) else {
                break;
            };
            list.remove(oldest);
        }
    }

    /// Conversations to offer: known, but open neither here nor elsewhere.
    fn reopenable(&self, registry: &Sessions) -> Vec<Recent> {
        let running: HashSet<&String> = registry
            .values()
            .filter_map(|i| i.session_id.as_ref())
            .chain(self.conversations.values())
            .collect();
        let recent = self.saved.recent.iter();
        recent
            .filter(|r| !running.contains(&r.id))
            .cloned()
            .collect()
    }

    fn reopen(&mut self, recent: Recent) {
        if self.reopening.iter().any(|(r, _)| r.id == recent.id) {
            return;
        }
        self.message = None;
        let (tx, ready) = channel();
        let (codex, repaint, wait) = (self.codex.clone(), self.repaint.clone(), recent.codex);
        std::thread::spawn(move || {
            if wait {
                static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
                let _turn = lock(&ONE_AT_A_TIME);
                codex.start();
            }
            let _ = tx.send(());
            repaint();
        });
        self.reopening.push((recent, ready));
    }

    fn finish_reopening(&mut self) {
        let ready = |(_, ready): &mut (Recent, Receiver<()>)| ready.try_recv().is_ok();
        let done: Vec<_> = self.reopening.extract_if(.., ready).collect();
        for (recent, _) in done {
            let kind = if recent.codex {
                Kind::Codex
            } else {
                Kind::Claude
            };
            let launch = Launch {
                resume: Some(&recent.id),
                unchecked: recent.unchecked,
                keep: self.keep,
            };
            self.open(kind, &recent.folder, launch);
        }
    }

    fn close(&mut self, id: u64) {
        self.sessions.retain(|s| s.id != id);
        self.conversations.remove(&id);
        if self.selected == Some(id) {
            self.selected = None;
            if let Some(next) = self.sessions.last().map(|s| s.id) {
                self.select(next);
            }
        }
    }

    fn choose(&mut self, key: SessionKey, choice: Choice, registry: &Sessions) {
        let info = registry.get(&key);
        let session = keys(&self.sessions, registry).get(&key).map(|s| s.id);
        let session = self.sessions.iter().find(|s| Some(s.id) == session);
        let id = session.map(|s| s.id);
        let is_codex = matches!(key, SessionKey::Codex(_));
        match choice {
            Choice::Disconnect => id.into_iter().for_each(|id| self.close(id)),
            Choice::Close if session.is_some_and(Session::ends_on_close) => {
                self.confirm = id.map(Confirm::Close);
            }
            Choice::Close if is_codex || session.is_some_and(|s| s.exited() || info.is_none()) => {
                id.into_iter().for_each(|id| self.close_and_forget(id));
                if let Some(id) = info.and_then(|i| i.session_id.as_ref()) {
                    self.saved.recent.retain(|r| r.id != *id);
                }
                if is_codex {
                    self.closed.insert(key);
                }
            }
            Choice::Close => self.confirm = Some(Confirm::Leave(key, false)),
            Choice::Reload if is_codex => {
                let folder = info.map(|i| i.cwd.clone()).unwrap_or_default();
                let (codex, problem) = (self.codex.clone(), self.command_problem.clone());
                let repaint = self.repaint.clone();
                let notice = self.notice.clone();
                self.message = None;
                std::thread::spawn(move || {
                    let result = codex.reload(&folder);
                    if result.is_ok() {
                        let text = "Reloaded. Codex uses it from your next message.";
                        *lock(&notice) = Some((Instant::now(), text));
                    }
                    *lock(&problem) = result.err();
                    repaint();
                });
            }
            Choice::Reload if session.is_some_and(|s| !s.is_mirrored()) => self.leave(key, true),
            Choice::Reload => self.confirm = Some(Confirm::Leave(key, true)),
        }
    }

    /// Has Claude exit by itself, wherever it runs.
    fn leave(&mut self, key: SessionKey, reload: bool) {
        let registry = lock(&self.registry).sessions.clone();
        let SessionKey::Claude(pid) = key else { return };
        let Some(info) = registry.get(&key) else {
            return;
        };
        let folder = PathBuf::from(&info.cwd);
        if !self
            .sessions
            .iter()
            .any(|s| s.kind == Kind::Claude && s.pid == pid)
        {
            self.mirror(pid, &folder);
        }
        let ours = |s: &&Session| s.kind == Kind::Claude && s.pid == pid;
        let Some(session) = self.sessions.iter().find(ours) else {
            return;
        };
        let (id, leave) = (session.id, session.leaver(&self.codex));
        let (tx, done) = channel();
        let repaint = self.repaint.clone();
        std::thread::spawn(move || {
            let _ = tx.send(leave());
            repaint();
        });
        let session_id = info.session_id.clone().unwrap_or_default();
        let reload = reload.then_some((folder, session_id));
        self.leaving = Some(Leaving { id, reload, done });
        self.message = None;
        *lock(&self.command_problem) = None;
    }

    fn finish_leaving(&mut self) {
        let Some(result) = self.leaving.as_ref().and_then(|l| l.done.try_recv().ok()) else {
            return;
        };
        let Some(Leaving { id, reload, .. }) = self.leaving.take() else {
            return;
        };
        if let Err(e) = result {
            self.message = Some(e);
            return;
        }
        let unchecked = self.sessions.iter().any(|s| s.id == id && s.unchecked);
        if reload.is_none() {
            self.close_and_forget(id);
        } else {
            self.close(id);
        }
        if let Some((folder, session)) = reload {
            // Nothing is saved before the first message.
            let saved = transcript::find(&session).map(|_| session.as_str());
            let launch = Launch {
                resume: saved,
                unchecked,
                keep: self.keep,
            };
            self.open(Kind::Claude, &folder, launch);
        }
    }

    fn current(&self) -> Option<&Session> {
        self.sessions.iter().find(|s| Some(s.id) == self.selected)
    }

    fn talk_state(&self) -> Option<Talk> {
        self.talk.as_ref().map(|(_, t)| lock(t).clone())
    }

    /// Why the selected session cannot take voice right now.
    fn blocked(&self) -> Option<String> {
        let Some(s) = self.current() else {
            return Some("Open a session to talk".into());
        };
        if s.exited() {
            return Some("This session has ended".into());
        }
        if s.hook() == Hook::Pending {
            return Some("Starting…".into());
        }
        if self.voice_is_off() {
            return Some("Voice is off".into());
        }
        // Typing would act on an open question.
        let (registry, agent) = (lock(&self.registry), s.kind.name());
        match registry.sessions.get(&s.key(&registry.sessions)) {
            None => Some(format!("Waiting for {agent}'s prompt")),
            Some(i) if i.is_waiting() => Some(format!("Answer {agent}'s question first")),
            Some(_) => None,
        }
    }

    /// The Architect turns voice on for the sessions it starts. Others follow the
    /// user's own Claude settings.
    fn voice_is_off(&self) -> bool {
        self.current()
            .is_some_and(|s| s.is_mirrored() && !s.exited())
            && !lock(&self.registry).voice_hold
    }

    fn turn_on_voice(&mut self) {
        let Some(s) = self.current() else { return };
        let (guard, input, read) = (s.guard(&self.codex), s.input.clone(), s.prompt_reader());
        let prepare = s.voice_preparer();
        let (problem, repaint) = (self.command_problem.clone(), self.repaint.clone());
        *lock(&problem) = None;
        std::thread::spawn(move || {
            // Hook first: the command makes Claude load its audio module.
            let done = prepare().and_then(|_| voice::command(&guard, &input, &read, "/voice hold"));
            *lock(&problem) = done.err();
            repaint();
        });
        self.message = None;
        self.focus_terminal = true;
    }

    /// Opens a session that is running in another window.
    /// Shows a Claude that is already running.
    fn mirror(&mut self, pid: u32, folder: &Path) {
        let (id, repaint) = (self.next_id, self.repaint.clone());
        let attached = Session::attach(id, pid, folder, FIRST_SIZE, repaint.clone());
        match attached.unwrap_or_else(|| Session::mirror(id, pid, folder, repaint)) {
            Ok(session) => {
                let id = session.id;
                self.next_id += 1;
                self.sessions.push(session);
                self.select(id);
                self.message = None;
            }
            Err(e) => self.message = Some(e),
        }
    }

    fn start_talking(&mut self) {
        if self.mic.is_some()
            || self.talk_state().is_some_and(|t| t.is_active())
            || self.blocked().is_some()
        {
            return;
        }
        let Some(s) = self.current() else { return };
        let send = self.saved.send_on_release;
        let (id, target) = (s.id, s.voice(&self.codex));
        let (mic, samples) = Mic::open(self.saved.microphone.clone(), self.repaint.clone());
        self.mic = Some(mic);
        self.message = None;
        *lock(&self.command_problem) = None;
        let talk = voice::speak(target, samples, send, self.repaint.clone());
        self.talk = Some((id, talk));
    }

    /// Presses Enter in the selected session, unless a question has opened.
    fn send(&mut self) {
        let Some(s) = self.current() else { return };
        let (guard, input) = (s.guard(&self.codex), s.input.clone());
        let (problem, repaint) = (self.command_problem.clone(), self.repaint.clone());
        *lock(&problem) = None;
        std::thread::spawn(move || {
            *lock(&problem) = voice::press_enter(&input, &guard).err();
            repaint();
        });
    }

    /// A dialog or a name being typed has the keyboard.
    fn is_busy(&self) -> bool {
        self.confirm.is_some() || self.settings.is_some() || self.rename.is_some()
    }

    /// Carries names over between processes and conversations. A name that the
    /// conversation already has wins, so resuming one never renames it.
    fn sync_names(&mut self, registry: &Sessions) {
        let open: HashSet<SessionKey> = keys(&self.sessions, registry).into_keys().collect();
        self.names
            .retain(|key, _| registry.contains_key(key) || open.contains(key));
        for (key, info) in registry {
            let Some(id) = &info.session_id else { continue };
            if let Some(name) = self.saved.names.get(id) {
                self.names.insert(*key, name.clone());
            } else if let Some(name) = self.names.get(key) {
                self.saved.names.insert(id.clone(), name.clone());
            }
        }
    }

    fn set_name(&mut self, key: SessionKey, name: &str) {
        let name = name.trim();
        let registry = lock(&self.registry);
        let id = registry
            .sessions
            .get(&key)
            .and_then(|i| i.session_id.clone());
        if name.is_empty() {
            self.names.remove(&key);
            id.map(|id| self.saved.names.remove(&id));
        } else {
            self.names.insert(key, name.into());
            id.map(|id| self.saved.names.insert(id, name.into()));
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let theme = theme::current();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.heading("Sessions");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(self.picker.is_none(), |ui| {
                    ui.menu_button("+ New", |ui| {
                        let usual = self.saved.unchecked;
                        let agents = [Kind::Claude, Kind::Codex];
                        for kind in agents {
                            let checks = if usual { ", no permission checks" } else { "" };
                            let label = format!("{} chat{checks}", kind.name());
                            let new = ui
                                .add_enabled(kind.program().is_some(), Button::new(label))
                                .on_hover_text("Without choosing a folder")
                                .on_disabled_hover_text("Not installed");
                            if new.clicked() {
                                self.start_chat(kind, usual);
                                ui.close();
                            }
                        }
                        ui.separator();
                        let choices = [usual, !usual].map(|u| agents.map(|kind| (kind, u)));
                        for (kind, unchecked) in choices.into_iter().flatten() {
                            let label = match (unchecked, usual) {
                                (true, _) => format!("{}, no permission checks…", kind.name()),
                                (false, true) => {
                                    format!("{}, with permission checks…", kind.name())
                                }
                                (false, false) => format!("{} in a folder…", kind.name()),
                            };
                            let new = ui
                                .add_enabled(kind.program().is_some(), Button::new(label))
                                .on_disabled_hover_text("Not installed");
                            if new.clicked() {
                                self.pick_folder(kind, unchecked);
                                ui.close();
                            }
                        }
                    });
                });
                if ui.button("⚙").on_hover_text("Settings").clicked() {
                    self.settings = Some(Settings::default());
                }
            });
        });
        ui.add_space(6.0);

        if !self.unseen.is_empty() {
            let count = self.unseen.len();
            let verb = if count == 1 { "waits" } else { "wait" };
            let text = RichText::new(format!("{count} {verb} for you (F8)")).color(theme.accent());
            let go = ui.add(Button::new(text).min_size(vec2(ui.available_width(), 24.0)));
            if go.on_hover_text("Go to the next one").clicked() {
                self.next_unseen();
            }
            ui.add_space(4.0);
        }

        egui::Panel::bottom("usage")
            .show_separator_line(false)
            .show(ui, |ui| self.usage_bars(ui));

        let mut registry = lock(&self.registry).sessions.clone();
        // One that an agent asked for is shown below that agent.
        let started: Vec<_> = keys(&self.sessions, &registry)
            .iter()
            .filter_map(|(key, s)| Some((*key, (*self.started_by.get(&s.id)?)?)))
            .collect();
        for (key, by) in started {
            if let Some(info) = Arc::make_mut(&mut registry)
                .get_mut(&key)
                .filter(|_| key != by)
            {
                info.parent = Some(by);
            }
        }
        self.sync_names(&registry);
        self.remember(&registry);
        let earlier = self.reopenable(&registry);
        let (mut reopen, mut forget) = (None, None);
        let open = keys(&self.sessions, &registry);
        let title = |key: SessionKey, info: Option<&Info>, folder: String| {
            let own = self.names.get(&key).cloned();
            own.or_else(|| info.and_then(|i| i.name.clone()))
                .unwrap_or(folder)
        };
        let mut rename = self.rename.take();
        // The outcome of typing a name, and a session whose name to start on.
        let (mut named, mut start_rename, mut shown) = (None, None, false);
        let (mut select, mut close, mut toggle, mut chosen) = (None, None, None, None);
        self.unchecked.retain(|key| registry.contains_key(key));
        let marked = open.iter().filter(|(_, s)| s.unchecked);
        self.unchecked.extend(marked.map(|(key, _)| *key));
        // One that is used again comes back.
        self.closed.retain(|key| {
            registry
                .get(key)
                .is_some_and(|i| i.status.as_deref() == Some("idle"))
        });
        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut show = |ui: &mut Ui, key: SessionKey| {
                for line in tree::lines(key, &registry, &self.expanded) {
                    let key = match line.item {
                        Item::Session(key) => key,
                        Item::Agent(key, agent) => {
                            if agent_row(ui, &line, agent).clicked() {
                                select = Some(key);
                            }
                            continue;
                        }
                        Item::Finished(key, count) => {
                            let open = self.expanded.contains(&key);
                            if finished_row(ui, &line, count, open).clicked() {
                                toggle = Some(key);
                            }
                            continue;
                        }
                    };
                    let info = registry.get(&key);
                    let session = open.get(&key).copied();
                    let folder = match (session, info) {
                        (Some(s), _) => s.folder_name(),
                        (_, Some(i)) => folder_name(Path::new(&i.cwd)),
                        _ => continue,
                    };
                    let title = title(key, info, folder.clone());
                    if let Some(edit) = rename.as_mut().filter(|r| r.key == key) {
                        shown = true;
                        named = rename_row(ui, &line, edit).or(named);
                        continue;
                    }
                    let (dot, status) = match session {
                        Some(s) if s.exited() => (theme.muted(), "ended"),
                        _ if self.unseen.contains(&(key, Change::Finished)) => {
                            (theme.accent(), "finished")
                        }
                        _ => status(info),
                    };
                    let agent = match (session, key) {
                        (Some(s), _) => s.kind.name(),
                        (_, SessionKey::Codex(_)) => Kind::Codex.name(),
                        _ => Kind::Claude.name(),
                    };
                    let place = match session {
                        Some(s) if s.is_mirrored() => " · other window",
                        _ => "",
                    };
                    let detail = format!("{agent} · {status} · {folder}{place}");
                    let selected = session.is_some_and(|s| self.selected == Some(s.id));
                    let unchecked = self.unchecked.contains(&key);
                    let row = session_row(ui, &line, &title, &detail, dot, selected, unchecked);
                    if row.clicked() {
                        select = Some(key);
                    }
                    if row.middle_clicked() {
                        close = session.map(|s| s.id).or(close);
                    }
                    row.context_menu(|ui| {
                        // One its agent has not announced has no lasting id.
                        let known = !matches!(key, SessionKey::New(_));
                        let rename = Button::new("Rename");
                        if ui.add_enabled(known, rename).clicked() {
                            start_rename = Some((key, title.clone()));
                            ui.close();
                        }
                        let ended = session.is_some_and(Session::exited);
                        let own = session.is_some_and(Session::ends_on_close);
                        let is_idle = info.is_some_and(|i| i.status.as_deref() == Some("idle"));
                        let free = is_idle && self.leaving.is_none();
                        let busy = "Wait until it has finished, or stop it first";
                        let choices = [
                            (
                                "Reload",
                                Choice::Reload,
                                free && !ended,
                                "Picks up new skills and MCP servers. The conversation continues.",
                                busy,
                            ),
                            (
                                "Disconnect",
                                Choice::Disconnect,
                                session.is_some() && !ended,
                                "Stops showing it here. The agent keeps running.",
                                "It is not connected",
                            ),
                            (
                                "Close",
                                Choice::Close,
                                own || ended || free || (session.is_some() && info.is_none()),
                                "Ends the session. You can resume the conversation later.",
                                busy,
                            ),
                        ];
                        for (label, choice, enabled, help, why_not) in choices {
                            let button = ui
                                .add_enabled(enabled, Button::new(label))
                                .on_hover_text(help)
                                .on_disabled_hover_text(why_not);
                            if button.clicked() {
                                chosen = Some((key, choice));
                                ui.close();
                            }
                        }
                    });
                }
            };
            // A session started by another one is shown below that one.
            let is_root = |key: &SessionKey| !tree::is_nested(*key, &registry);
            let mut own: Vec<_> = open.iter().map(|(key, s)| (s.id, *key, s.kind)).collect();
            own.sort_by_key(|(id, ..)| *id);
            own.retain(|(_, key, _)| is_root(key));
            by_agent(ui, &own, |o| o.2, |ui, o| show(ui, o.1));
            if self.sessions.is_empty() {
                ui.label(RichText::new("No sessions yet").color(theme.muted()));
            }
            let others: Vec<SessionKey> = registry
                .iter()
                .filter(|(_, i)| !i.blank)
                .map(|(key, _)| *key)
                .filter(is_root)
                .filter(|key| !open.contains_key(key) && !self.closed.contains(key))
                .collect();
            if !others.is_empty() {
                ui.add_space(14.0);
                ui.label(
                    RichText::new("Running elsewhere")
                        .color(theme.muted())
                        .small(),
                )
                .on_hover_text("Click one to see it, type into it and talk to it");
                let kind = |key: &SessionKey| match key {
                    SessionKey::Codex(_) => Kind::Codex,
                    _ => Kind::Claude,
                };
                by_agent(ui, &others, kind, |ui, key| show(ui, *key));
            }
            if !earlier.is_empty() {
                ui.add_space(14.0);
                ui.label(RichText::new("Reopen").color(theme.muted()).small())
                    .on_hover_text("Conversations you had open here. Click one to continue it");
            }
            let kind = |recent: &Recent| match recent.codex {
                true => Kind::Codex,
                false => Kind::Claude,
            };
            by_agent(ui, &earlier, kind, |ui, recent| {
                let folder = folder_name(&recent.folder);
                let own = self.saved.names.get(&recent.id).or(recent.name.as_ref());
                let title = own.unwrap_or(&folder);
                let agent = kind(recent);
                let status = match self.reopening.iter().any(|(r, _)| r.id == recent.id) {
                    true => "opening…",
                    false => "not running",
                };
                let detail = format!("{} · {status} · {folder}", agent.name());
                for line in tree::lines(SessionKey::default(), &registry, &self.expanded) {
                    let dot = theme.raised(0.35);
                    let row = session_row(ui, &line, title, &detail, dot, false, recent.unchecked);
                    if row.clicked() {
                        reopen = Some(recent.clone());
                    }
                    row.context_menu(|ui| {
                        let remove = ui.button("Remove from list");
                        if remove
                            .on_hover_text("The conversation itself is kept by its agent")
                            .clicked()
                        {
                            forget = Some(recent.id.clone());
                            ui.close();
                        }
                    });
                }
            });
        });
        let select = select.map(|key| (key, open.get(&key).map(|s| s.id)));
        if let Some(key) = toggle {
            if !self.expanded.remove(&key) {
                self.expanded.insert(key);
            }
        }
        self.rename = rename.filter(|_| shown); // its session may be gone
        if let Some(keep) = named {
            if let Some(edit) = self.rename.take().filter(|_| keep) {
                self.set_name(edit.key, &edit.text);
            }
            self.focus_terminal = true;
        }
        if let Some((key, text)) = start_rename {
            self.rename = Some(Rename {
                key,
                text,
                fresh: true,
            });
        }
        if let Some((key, session)) = select {
            let cwd = registry.get(&key).map_or("", |i| &i.cwd);
            match (session, key) {
                (Some(id), _) => self.select(id),
                (None, SessionKey::Claude(pid)) => self.mirror(pid, Path::new(cwd)),
                (None, SessionKey::Codex(id)) => {
                    let id = codex::format_id(id);
                    // It keeps the permissions it has.
                    let launch = Launch {
                        resume: Some(&id),
                        unchecked: false,
                        keep: self.keep,
                    };
                    self.open(Kind::Codex, Path::new(cwd), launch)
                }
                (None, SessionKey::New(_)) => {}
            }
        }
        if let Some(recent) = reopen {
            self.reopen(recent);
        }
        if let Some(id) = forget {
            self.saved.recent.retain(|r| r.id != id);
        }
        if let Some((key, choice)) = chosen {
            self.choose(key, choice, &registry);
        }
        if let Some(id) = close {
            // Disconnecting leaves the agent running, so it needs no question.
            if self
                .sessions
                .iter()
                .any(|s| s.id == id && s.ends_on_close())
            {
                self.confirm = Some(Confirm::Close(id));
            } else {
                self.close(id);
            }
        }
    }

    fn pick_folder(&mut self, kind: Kind, unchecked: bool) {
        let start = self.saved.folder.clone();
        self.start_in(kind, unchecked, move || {
            let mut dialog =
                rfd::FileDialog::new().set_title(format!("Start {} in this folder", kind.name()));
            if let Some(dir) = start {
                dialog = dialog.set_directory(dir);
            }
            dialog.pick_folder()
        });
    }

    fn start_chat(&mut self, kind: Kind, unchecked: bool) {
        self.start_in(kind, unchecked, chat_folder);
    }

    /// Starts a session in the folder that `pick` gives, without holding up
    /// the window.
    fn start_in(
        &mut self,
        kind: Kind,
        unchecked: bool,
        pick: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    ) {
        let (tx, rx) = channel();
        let (codex, repaint) = (self.codex.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            let picked = pick();
            if kind == Kind::Codex && picked.is_some() {
                codex.start();
            }
            let _ = tx.send(picked);
            repaint();
        });
        self.picker = Some((kind, unchecked, rx));
    }

    fn voice_bar(&mut self, ui: &mut Ui) {
        let blocked = self.blocked();
        let talking = self.mic.is_some();
        ui.horizontal(|ui| {
            let theme = theme::current();
            let label = if talking {
                "● Listening".into()
            } else {
                format!("Hold to talk ({})", talk_key::label(self.saved.talk_key))
            };
            let mut button = Button::new(RichText::new(label).strong())
                .min_size(vec2(150.0, 30.0))
                .sense(Sense::click_and_drag());
            if talking {
                button = button.fill(theme.background().lerp_to_gamma(theme.red(), 0.4));
            }
            let button = ui.add_enabled(blocked.is_none() || talking, button);
            // A key press in the window counts only while it stays down.
            let held = button.is_pointer_button_down_on()
                || ui.input(|i| talk_key::is_down(self.saved.talk_key, i, self.held));
            let held = held && !self.is_busy();
            if held && !self.held {
                self.start_talking();
            } else if !held {
                if let Some(mic) = self.mic.take() {
                    self.message = mic.error();
                    self.focus_terminal = true;
                }
            }
            self.held = held;

            let level = self.mic.as_ref().map_or(0.0, Mic::level);
            let (rect, _) = ui.allocate_exact_size(vec2(90.0, 6.0), Sense::hover());
            ui.painter().rect_filled(rect, 3.0, theme.raised(0.2));
            ui.painter().rect_filled(
                rect.with_max_x(rect.left() + rect.width() * level.sqrt()),
                3.0,
                theme.green(),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let send = ui.add_enabled(
                    blocked.is_none() && !talking,
                    Button::new("Send").min_size(vec2(64.0, 30.0)),
                );
                if send
                    .on_hover_text("Press Enter in the selected session")
                    .clicked()
                {
                    self.send();
                    self.focus_terminal = true;
                }
                if self.voice_is_off() {
                    let on = ui.button("Turn on voice").on_hover_text(
                        "Types /voice hold into this session. Claude saves it for all your sessions.",
                    );
                    if on.clicked() {
                        self.turn_on_voice();
                    }
                }
                let (count, open) = (self.items(false).len(), self.shows_display());
                let label = if count == 0 { "Display".into() } else { format!("Display ({count})") };
                let display = ui.selectable_label(open, label).on_hover_text("Images, code and other things agents show");
                if let Some(id) = self.selected.filter(|_| display.clicked()) {
                    self.display.insert(id, !open);
                }
                let changes = ui.add_enabled(self.selected.is_some(), Button::new("Changes"));
                if changes
                    .on_hover_text("What is not committed in this session's folder")
                    .clicked()
                {
                    self.show_changes();
                }
                self.microphone_menu(ui);
                ui.checkbox(&mut self.saved.send_on_release, "Send on release")
                    .on_hover_text(
                        "Send as soon as your words are in the prompt. Turn off to check them first.",
                    );
                let (color, text) = self.voice_status(blocked);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
                });
            });
        });
    }

    /// The selected session's items, or all of them. Newest first.
    fn items(&self, all: bool) -> Vec<Arc<crate::board::Item>> {
        let sessions = lock(&self.registry).sessions.clone();
        let key = self.current().map(|s| s.key(&sessions));
        let ours = |i: &&Arc<crate::board::Item>| {
            all || key.is_some_and(|k| i.belongs_to(k, sessions.get(&k)))
        };
        lock(&self.board).items().filter(ours).cloned().collect()
    }

    /// Open once there is something to see, unless the user closed it.
    fn shows_display(&self) -> bool {
        let chosen = self.selected.and_then(|id| self.display.get(&id));
        chosen
            .copied()
            .unwrap_or_else(|| !self.items(false).is_empty())
    }

    fn display(&mut self, ui: &mut Ui) {
        let items = self.items(self.panel.all);
        let problem = lock(&self.board).problem.clone();
        let reply = self.panel.show(ui, &items, problem.as_deref());
        self.saved.look = self.panel.chosen_look;
        if let Some(reply) = reply {
            self.reply(reply);
        }
    }

    /// Passes a note about an item on: typed into the agent's session if that
    /// is open here, and always as an event that programs can read.
    fn reply(&mut self, reply: Reply) {
        let sessions = lock(&self.registry).sessions.clone();
        let session = self.sessions.iter().filter(|s| !s.exited()).find(|s| {
            let key = s.key(&sessions);
            reply.item.belongs_to(key, sessions.get(&key))
        });
        let session = session.map(|s| (s.input.clone(), s.prompt_reader(), s.guard(&self.codex)));
        let (board, status, repaint) = (
            self.board.clone(),
            self.panel.status.clone(),
            self.repaint.clone(),
        );
        *lock(&status) = Some(Ok("Sending…".into()));
        std::thread::spawn(move || {
            let Reply {
                item,
                target,
                about,
                note,
                area,
            } = reply;
            let marked = area.zip(item.picture.as_ref()).and_then(|(area, bytes)| {
                let path = picture::crop(bytes, area, crate::board::now()).ok()?;
                Some(path.display().to_string())
            });
            let mut text = format!(
                "[The Architect] About \"{}\" (item {})",
                item.title, item.id
            );
            if !about.is_empty() {
                text += &format!(", {about}");
            }
            text += &format!(": {note}");
            if let Some(path) = &marked {
                text += &format!(" (marked area: {path})");
            }
            let sent = session
                .map(|(input, read, guard)| voice::write_message(&input, &read, &guard, &text));
            let delivered = matches!(sent, Some(Ok(())));
            lock(&board).tell(&item, target, note, marked, delivered);
            *lock(&status) = Some(match sent {
                Some(Ok(())) => Ok("Sent to the agent".into()),
                Some(Err(e)) => Err(format!(
                    "{e} The agent can still read it with get_feedback."
                )),
                None => Ok("Saved. The sender gets it when it next checks.".into()),
            });
            repaint();
        });
    }

    fn voice_status(&self, blocked: Option<String>) -> (Color32, String) {
        let theme = theme::current();
        if let Some(e) = self
            .mic
            .as_ref()
            .and_then(Mic::error)
            .or(self.message.clone())
            .or(lock(&self.command_problem).clone())
        {
            return (theme.red(), e);
        }
        if self.leaving.is_some() {
            return (theme.amber(), "Waiting for Claude to exit…".into());
        }
        let fresh = |(at, _): &(Instant, &str)| at.elapsed() < Duration::from_secs(8);
        if let Some((_, text)) = lock(&self.notice).filter(fresh) {
            return (theme.green(), text.into());
        }
        let talk = self
            .talk
            .as_ref()
            .filter(|(id, _)| Some(*id) == self.selected);
        let agent = self.current().map_or("The agent", |s| s.kind.name());
        match (talk.map(|(_, t)| lock(t).clone()), blocked) {
            (Some(Talk::Failed(e)), _) => (theme.red(), e),
            (Some(Talk::Opening), _) => (
                theme.amber(),
                format!("Connecting to {agent}, keep talking…"),
            ),
            (Some(Talk::Talking), _) => (theme.green(), format!("{agent} is listening")),
            (Some(Talk::Finishing), _) => (theme.amber(), "Transcribing…".into()),
            (Some(Talk::Sent { text, busy: true }), _) => (
                theme.green(),
                format!("{agent} is busy and will read this at its next step: \"{text}\""),
            ),
            (Some(Talk::Sent { text, .. }), _) => (theme.green(), format!("Sent: \"{text}\"")),
            (_, Some(reason)) => (theme.muted(), reason),
            (Some(Talk::Done), None) => (theme.muted(), "Check the text, then send".into()),
            (None, None) => (theme.muted(), "Ready".into()),
        }
    }

    fn microphone_menu(&mut self, ui: &mut Ui) {
        let current = self
            .saved
            .microphone
            .clone()
            .unwrap_or_else(|| "Default microphone".into());
        let menu = egui::ComboBox::from_id_salt("microphone")
            .selected_text(current)
            .width(210.0)
            .truncate();
        let response = menu.show_ui(ui, |ui| {
            ui.selectable_value(&mut self.saved.microphone, None, "Default microphone");
            for name in lock(&self.devices).iter() {
                ui.selectable_value(&mut self.saved.microphone, Some(name.clone()), name);
            }
        });
        if response.response.clicked() {
            self.refresh_devices();
        }
    }

    fn settings(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.settings.take() else {
            return;
        };
        if state.capturing {
            match ctx.input_mut(|i| talk_key::capture(&mut i.events)) {
                Some(Capture::Set(key)) => {
                    self.saved.talk_key = key;
                    state = Settings::default();
                }
                Some(Capture::Refused(why)) => state.refused = Some(why),
                Some(Capture::Cancelled) => state = Settings::default(),
                None => {}
            }
        }
        let mut done = false;
        // A light backdrop, so a new theme can be judged behind the dialog.
        let modal = egui::Modal::new(egui::Id::unique("settings"))
            .backdrop_color(Color32::from_black_alpha(70))
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.heading("Settings");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        done = ui.button("Done").clicked();
                    });
                });
                ui.add_space(10.0);
                ui.strong("New sessions");
                ui.checkbox(&mut self.saved.unchecked, "Start without permission checks");
                ui.label(
                    RichText::new(
                        "Agents then never ask before running commands or changing files, and Codex runs \
                         without its sandbox. A mistake can reach anything your Windows account can.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(8.0);
                ui.strong("Agents");
                ui.checkbox(&mut self.saved.notify, "Notify me when one finishes or needs me");
                ui.checkbox(&mut self.saved.control, "Let agents start and message other agents");
                let how = if self.saved.unchecked {
                    "They start without permission checks, as set above."
                } else {
                    "They start with permission checks."
                };
                ui.label(
                    RichText::new(format!(
                        "For example, Claude can have Codex review its work. Any program that has the API key can do \
                         this too. {how}"
                    ))
                    .small()
                    .weak(),
                );
                ui.add_space(8.0);
                ui.strong("Voice key");
                ui.horizontal(|ui| {
                    let label = if state.capturing {
                        "Press a key…".into()
                    } else {
                        talk_key::label(self.saved.talk_key)
                    };
                    let button = Button::new(label)
                        .min_size(vec2(150.0, 28.0))
                        .selected(state.capturing);
                    if ui.add(button).clicked() {
                        state.capturing = !state.capturing;
                        state.refused = None;
                    }
                    if self.saved.talk_key != talk_key::DEFAULT && ui.button("Reset").clicked() {
                        self.saved.talk_key = talk_key::DEFAULT;
                        state = Settings::default();
                    }
                    let hint = if state.capturing {
                        "Esc to cancel"
                    } else {
                        "Click, then press the key to hold"
                    };
                    match state.refused {
                        Some(why) => ui.label(RichText::new(why).color(theme::current().red())),
                        None => ui.weak(hint),
                    };
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.strong("Theme");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let moving = ui.checkbox(&mut self.saved.motion, "Moving backgrounds");
                        if moving.changed() {
                            theme::set_moves(self.saved.motion);
                        }
                        let yours = ui.link("Your themes").on_hover_text(
                            "Opens the folder. Or ask an agent to make you a theme",
                        );
                        if let Some(folder) = theme_files::folder().filter(|_| yours.clicked()) {
                            let _ = std::fs::create_dir_all(&folder);
                            let _ = std::process::Command::new("explorer.exe").arg(folder).spawn();
                        }
                    });
                });
                for problem in theme::problems().into_iter().chain(scene::problem()) {
                    ui.label(RichText::new(problem).small().color(theme::current().red()));
                }
                let height = (ctx.content_rect().height() - 330.0).clamp(100.0, 400.0);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height) // or it grows into place
                    .show(ui, |ui| {
                        for group in theme::all().chunk_by(|a, b| a.group == b.group) {
                            ui.label(RichText::new(group[0].group).small().weak());
                            egui::Grid::new(group[0].group)
                                .spacing(vec2(8.0, 8.0))
                                .show(ui, |ui| {
                                    for (i, t) in group.iter().enumerate() {
                                        let chosen = theme::current().name == t.name;
                                        if swatch(ui, t, chosen).clicked() {
                                            self.saved.theme = t.name.into();
                                            theme::select(t.name, ctx);
                                        }
                                        if i % 3 == 2 {
                                            ui.end_row();
                                        }
                                    }
                                });
                            ui.add_space(6.0);
                        }
                    });
                ui.add_space(6.0);
                ui.weak("Agents pick some colours themselves. If they look wrong, run /theme in that session.");
            });
        if done || modal.should_close() {
            self.focus_terminal = true;
        } else {
            self.settings = Some(state);
        }
    }

    fn confirmation(&mut self, ctx: &egui::Context) {
        let Some(confirm) = &self.confirm else { return };
        const STOPS: &str = "Any work in progress stops. The conversation is kept: continue it with claude --resume.";
        let (title, action, text) = match confirm {
            Confirm::Close(_) => ("Close this session?", "Close session", STOPS),
            Confirm::Leave(_, false) => (
                "Close Claude in its other window?",
                "Close session",
                "It exits there. The conversation is kept: continue it with claude --resume.",
            ),
            Confirm::Leave(_, true) => (
                "Reload this session in The Architect?",
                "Reload",
                "Claude exits in its other window and the conversation continues here. Options it was started with, \
                 such as skipping permissions, do not carry over.",
            ),
        };
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading(title);
            ui.add_space(4.0);
            ui.label(text);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(action).clicked() {
                    decision = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    decision = Some(false);
                }
            });
        });
        if modal.should_close() {
            decision.get_or_insert(false);
        }
        let Some(yes) = decision else { return };
        match self.confirm.take() {
            Some(Confirm::Close(id)) if yes => self.close_and_forget(id),
            Some(Confirm::Leave(key, reload)) if yes => self.leave(key, reload),
            _ => self.focus_terminal = true,
        }
    }
}

impl eframe::App for Architect {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.work(ctx, alerts::in_front());
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.show(ui);
        self.panel.web.place(ui.ctx(), frame);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.saved);
    }

    fn on_exit(&mut self) {
        scene::mark(None);
    }
}

impl Architect {
    /// The theme's background, which follows the shown session.
    fn scene(&mut self, ui: &Ui) {
        let registry = lock(&self.registry);
        let session = self.current().map(|s| s.key(&registry.sessions));
        let info = session.and_then(|key| registry.sessions.get(&key));
        let status = info.and_then(|i| i.status.clone());
        let own = info.and_then(|i| i.effort.clone());
        let id = info.and_then(|i| i.session_id.clone());
        drop(registry);
        let noted = || {
            let usage = lock(&self.usage);
            usage.efforts.get(&id?).map(|(level, _)| level.clone())
        };
        let effort = scene::effort(own.or_else(noted).as_deref());
        let voice = self.mic.as_ref().map_or(0.0, Mic::level).sqrt();
        let now = ui.input(|i| i.time);
        self.signals.update(now, status.as_deref(), effort, voice);
        scene::draw(ui, ui.max_rect().expand(8.0), &self.signals);
    }

    fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // Even from a session that is not shown, or it would overwrite
        // something copied later.
        for text in self.sessions.iter().filter_map(Session::take_clipboard) {
            ctx.copy_text(text);
        }
        self.finish_leaving();
        self.finish_reopening();
        let next = |i: &mut egui::InputState| i.consume_key(egui::Modifiers::NONE, NEXT);
        if self.saved.talk_key.logical_key != NEXT && !self.is_busy() && ctx.input_mut(next) {
            self.next_unseen();
        }
        if let Some((kind, unchecked, picked)) = &self.picker {
            if let Ok(picked) = picked.try_recv() {
                let (kind, unchecked) = (*kind, *unchecked);
                self.picker = None;
                if let Some(folder) = picked {
                    let launch = Launch {
                        unchecked,
                        resume: None,
                        keep: self.keep,
                    };
                    self.open(kind, &folder, launch);
                }
            }
        }
        let theme = theme::current();
        let panel = Frame::new()
            .fill(theme.panel())
            .inner_margin(Margin::same(10));
        egui::Panel::left("sessions")
            .default_size(250.0)
            .frame(panel)
            .show(ui, |ui| self.sidebar(ui));
        egui::Panel::bottom("voice")
            .exact_size(52.0)
            .frame(panel)
            .show(ui, |ui| self.voice_bar(ui));
        let shown = self.selected.is_some() && self.shows_display();
        self.panel.full &= shown;
        if self.panel.full {
            let frame = panel.fill(self.panel.ground());
            egui::CentralPanel::default()
                .frame(frame)
                .show(ui, |ui| self.display(ui));
            let free = ctx.memory(|m| m.focused().is_none());
            let menu = egui::Popup::is_any_open(&ctx) || self.is_busy();
            if free && !menu && ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.panel.full = false;
            }
            // The terminal has the keyboard again once it is back.
            self.focus_terminal = true;
            self.settings(&ctx);
            self.confirmation(&ctx);
            return;
        }
        if shown {
            egui::Panel::right("display")
                .default_size(480.0)
                .min_size(260.0)
                .max_size((ui.available_width() - 320.0).max(260.0))
                .frame(panel.fill(self.panel.ground()))
                .show(ui, |ui| self.display(ui));
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme.background()).inner_margin(Margin::same(8)))
            .show(ui, |ui| {
                self.scene(ui);
                // Escape should only close an open menu, not stop the agent.
                let menu = egui::Popup::is_any_open(ui.ctx());
                let (selected, busy) = (self.selected, self.is_busy() || menu);
                let Some(session) = self.sessions.iter_mut().find(|s| Some(s.id) == selected)
                else {
                    let text = if theme.rains() {
                        "Wake up, Neo… Choose + New, or click a session running elsewhere"
                    } else {
                        "Choose + New to start Claude or Codex, or click a session running elsewhere"
                    };
                    let (area, cell) = (ui.max_rect(), vec2(9.0, 18.0));
                    let middle = (area.height() / cell.y / 2.0) as usize;
                    rain::draw(ui, area, cell, &egui::FontId::monospace(14.0), |_, y| {
                        y.abs_diff(middle) > 1
                    });
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(text)
                                .color(theme.muted())
                                .background_color(scene::behind_text(theme).unwrap_or_default()),
                        )
                    });
                    return;
                };
                if let Some(e) = session.link_error() {
                    ui.centered_and_justified(|ui| ui.label(RichText::new(e).color(theme.red())));
                    return;
                }
                let keys = terminal_view::Keyboard {
                    enabled: !busy,
                    talk_key: self.saved.talk_key,
                    talk_key_down: self.held,
                };
                let view = terminal_view::show(ui, session, keys);
                // Whatever is typed or pasted belongs here, unless something else
                // has the keyboard.
                let unclaimed = ui.memory(|m| m.focused().is_none());
                if (self.focus_terminal || unclaimed) && !busy {
                    view.request_focus();
                    self.focus_terminal = false;
                }
            });
        self.settings(&ctx);
        self.confirmation(&ctx);
    }
}

fn in_words(minutes: u64) -> String {
    match minutes {
        0..=1 => "a minute".into(),
        2..=119 => format!("{minutes} minutes"),
        120..=2879 => format!("{} hours", minutes / 60),
        _ => format!("{} days", minutes / 1440),
    }
}

/// The open sessions by their place in the list. If two show the same
/// conversation, the second gets a place of its own.
fn keys<'a>(sessions: &'a [Session], registry: &Sessions) -> HashMap<SessionKey, &'a Session> {
    let mut keys = HashMap::new();
    for s in sessions {
        let key = Some(s.key(registry)).filter(|k| !keys.contains_key(k));
        keys.insert(key.unwrap_or(SessionKey::New(s.id)), s);
    }
    keys
}

/// A preview of a theme, drawn in its own colours.
fn swatch(ui: &mut Ui, theme: &Theme, chosen: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(162.0, 50.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, theme.background());
    let border = if chosen {
        Stroke::new(2.0, theme::current().accent())
    } else if response.hovered() {
        Stroke::new(1.0, theme::current().muted())
    } else {
        Stroke::new(1.0, theme::current().raised(0.2))
    };
    painter.rect_stroke(rect, 6.0, border, StrokeKind::Inside);
    painter.text(
        rect.left_top() + vec2(10.0, 8.0),
        egui::Align2::LEFT_TOP,
        theme.name,
        egui::FontId::proportional(13.0),
        theme.foreground(),
    );
    for i in 1..=6 {
        let at = rect.left_bottom() + vec2(i as f32 * 15.0, -13.0);
        painter.circle_filled(at, 4.5, theme.terminal(i, false));
    }
    response
}

/// Shows the entries of each agent below its name and their number.
fn by_agent<T>(
    ui: &mut Ui,
    all: &[T],
    kind: impl Fn(&T) -> Kind,
    mut show: impl FnMut(&mut Ui, &T),
) {
    for agent in [Kind::Claude, Kind::Codex] {
        let count = all.iter().filter(|e| kind(e) == agent).count();
        if count == 0 {
            continue;
        }
        ui.add_space(4.0);
        let heading = format!("{} ({count})", agent.name());
        ui.label(
            RichText::new(heading)
                .color(theme::current().accent())
                .small(),
        );
        for entry in all.iter().filter(|e| kind(e) == agent) {
            show(ui, entry);
        }
    }
}

/// Types a session's name in place. Returns whether to keep it, once done.
fn rename_row(ui: &mut Ui, line: &Line, edit: &mut Rename) -> Option<bool> {
    let (rect, _) = line.show(ui, SESSION_HEIGHT, theme::current().accent(), false);
    let id = egui::Id::unique("rename");
    let field = TextEdit::singleline(&mut edit.text)
        .id(id)
        .char_limit(NAME_LENGTH)
        .hint_text("Empty for the usual name")
        .align(egui::Align2::LEFT_CENTER);
    let response = ui.put(rect.shrink2(vec2(0.0, 6.0)), field);
    if std::mem::take(&mut edit.fresh) {
        response.request_focus();
        if let Some(mut state) = TextEdit::load_state(ui.ctx(), id) {
            let all = egui::text::CCursorRange::select_all_str(&edit.text);
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
        }
        return None;
    }
    let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
    (cancelled || !response.has_focus()).then_some(!cancelled)
}

fn status(info: Option<&Info>) -> (Color32, &str) {
    let theme = theme::current();
    match info.map(|i| i.status.as_deref().unwrap_or("running")) {
        None => (theme.muted(), "starting"),
        Some("busy") => (theme.amber(), "working"),
        Some("waiting") => (theme.red(), "needs you"),
        Some("idle") => (theme.green(), "ready"),
        Some("error") => (theme.red(), "error"),
        Some(other) => (theme.green(), other),
    }
}

fn session_row(
    ui: &mut Ui,
    line: &Line,
    title: &str,
    detail: &str,
    dot: Color32,
    selected: bool,
    unchecked: bool,
) -> egui::Response {
    let (rect, response) = line.show(ui, SESSION_HEIGHT, dot, selected);
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(4.0, 5.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    inner.spacing_mut().item_spacing.y = 1.0;
    let title = RichText::new(title).strong();
    let detail = RichText::new(detail).small().weak();
    inner.add(egui::Label::new(title).truncate().selectable(false));
    inner.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if unchecked {
            let mark = RichText::new("No checks")
                .small()
                .color(theme::current().red());
            ui.add(egui::Label::new(mark).selectable(false));
        }
        ui.add(egui::Label::new(detail).truncate().selectable(false));
    });
    response
}

/// One line of text in the tree, with its end cut off if it is too long.
fn small_row(ui: &mut Ui, line: &Line, text: RichText, dot: Color32) -> egui::Response {
    let (rect, response) = line.show(ui, 22.0, dot, false);
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.with_max_x(rect.right() - 4.0))
            .layout(Layout::left_to_right(Align::Center)),
    );
    inner.add(egui::Label::new(text).truncate().selectable(false));
    response
}

fn agent_row(ui: &mut Ui, line: &Line, agent: &Agent) -> egui::Response {
    let theme = theme::current();
    let name = [&agent.description, &agent.kind]
        .into_iter()
        .find(|s| !s.is_empty())
        .map_or("Agent", |s| s);
    let text = RichText::new(name).size(12.0);
    let (text, dot, state) = if agent.running {
        (text, theme.amber(), "working")
    } else {
        (text.weak(), theme.raised(0.35), "finished")
    };
    small_row(ui, line, text, dot).on_hover_ui(|ui| {
        ui.strong(name);
        for detail in [&agent.kind, &agent.model] {
            if !detail.is_empty() {
                ui.label(detail);
            }
        }
        ui.weak(state);
    })
}

fn finished_row(ui: &mut Ui, line: &Line, count: usize, open: bool) -> egui::Response {
    let text = if open {
        "Hide finished agents".into()
    } else if count == 1 {
        "1 finished agent".into()
    } else {
        format!("{count} finished agents")
    };
    let theme = theme::current();
    small_row(
        ui,
        line,
        RichText::new(text).small().weak(),
        theme.raised(0.2),
    )
}

fn load_fonts(ctx: &egui::Context) {
    // Windows' terminal font, then its symbol and Japanese fonts for what that
    // lacks.
    let mut fonts = FontDefinitions::default();
    let dir = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()))
        .join("Fonts");
    for (i, file) in ["CascadiaMono.ttf", "seguisym.ttf", "msgothic.ttc"]
        .into_iter()
        .enumerate()
    {
        if let Ok(bytes) = std::fs::read(dir.join(file)) {
            fonts
                .font_data
                .insert(file.into(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(i, file.into());
        }
    }
    // For the e-ink look.
    let mut book = fonts.families[&FontFamily::Proportional].clone();
    for file in ["georgia.ttf", "times.ttf"] {
        if let Ok(bytes) = std::fs::read(dir.join(file)) {
            let data = Arc::new(FontData::from_owned(bytes));
            fonts.font_data.insert(file.into(), data);
            book.insert(0, file.into());
            break;
        }
    }
    let name = FontFamily::Name(crate::look::BOOK.into());
    fonts.families.insert(name, book);
    ctx.set_fonts(fonts);
}

/// Where chats without a project run, as an agent always needs a folder. They
/// share one, so each agent asks only once whether to trust it. Not the Temp
/// folder: that is cleaned up, and other programs write there.
fn chat_folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Architect\Chat"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line, Point};
    use eframe::egui::{pos2, Event, Modifiers, PointerButton, Pos2, RawInput, Rect};

    struct Window {
        ctx: egui::Context,
        app: Architect,
    }
    impl Window {
        fn frame(&mut self, events: Vec<Event>) {
            // Windows reports modifiers just before the key they apply to.
            let modifiers = events.iter().find_map(|e| match e {
                Event::Key { modifiers, .. } => Some(Event::ModifiersChanged(*modifiers)),
                _ => None,
            });
            let events = modifiers.into_iter().chain(events).collect();
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1180.0, 760.0))),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            app.work(&self.ctx, false);
            let _ = self.ctx.run_ui(input, |ui| app.show(ui));
            std::thread::sleep(Duration::from_millis(20));
        }
        fn until(&mut self, what: &str, done: impl Fn(&Architect) -> bool) {
            let start = Instant::now();
            while !done(&self.app) {
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "timed out: {what}\n{}",
                    self.app
                        .current()
                        .map_or(String::new(), |_| screen(&self.app))
                );
                self.frame(vec![]);
            }
        }
    }
    fn screen(app: &Architect) -> String {
        let t = app.current().unwrap().term();
        t.bounds_to_string(
            Point::new(Line(0), Column(0)),
            Point::new(t.bottommost_line(), t.last_column()),
        )
    }
    fn click(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    /// Where the live tests start Claude. It must be a folder Claude trusts,
    /// so another one can be given in ARCHITECT_TEST_FOLDER.
    fn live_folder() -> PathBuf {
        if let Some(folder) = std::env::var_os("ARCHITECT_TEST_FOLDER") {
            return folder.into();
        }
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .canonicalize()
            .unwrap();
        PathBuf::from(root.to_string_lossy().trim_start_matches(r"\\?\"))
    }

    #[derive(Default)]
    struct Memory(HashMap<String, String>);
    impl eframe::Storage for Memory {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    /// A window that sees one made-up session instead of the real ones.
    fn window_with(pid: u32, storage: Option<&dyn eframe::Storage>) -> Window {
        let ctx = egui::Context::default();
        let mut cc = eframe::CreationContext::_new_kittest(ctx.clone());
        cc.storage = storage;
        let mut app = Architect::new(&cc, vec![]);
        let info = Info {
            pid,
            cwd: r"C:\work".into(),
            name: Some("automatic".into()),
            session_id: Some("conversation".into()),
            ..Default::default()
        };
        app.registry = Arc::new(Mutex::new(Snapshot {
            sessions: Arc::new([(SessionKey::Claude(pid), info)].into()),
            voice_hold: true,
        }));
        let mut w = Window { ctx, app };
        w.frame(vec![]);
        w.frame(vec![]);
        w
    }

    fn start_renaming(w: &mut Window) {
        let row = pos2(120.0, 112.0);
        let right = |pressed| Event::PointerButton {
            pos: row,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        w.frame(vec![Event::PointerMoved(row)]);
        w.frame(vec![right(true)]);
        w.frame(vec![right(false)]);
        w.frame(vec![]);
        let item = row + vec2(20.0, 16.0);
        w.frame(vec![Event::PointerMoved(item)]);
        w.frame(vec![click(item, true)]);
        w.frame(vec![click(item, false)]);
        w.frame(vec![]);
        w.frame(vec![]);
        assert!(w.app.rename.is_some(), "the menu did not start renaming");
    }

    #[test]
    fn calls_the_user_to_sessions() {
        let mut w = window_with(1, None);
        for id in [1, 2] {
            w.app.sessions.push(Session::for_tests(id, id as u32));
        }
        let say = |w: &mut Window, pid: u32, status: &str| {
            let info = Info {
                pid,
                session_id: Some(format!("conversation {pid}")),
                status: Some(status.into()),
                ..Default::default()
            };
            let key = SessionKey::Claude(pid);
            Arc::make_mut(&mut lock(&w.app.registry).sessions).insert(key, info);
            w.frame(vec![]);
        };
        for pid in [1, 2] {
            say(&mut w, pid, "idle");
            say(&mut w, pid, "busy");
        }
        assert!(w.app.unseen.is_empty());
        say(&mut w, 1, "idle");
        say(&mut w, 2, "waiting");
        assert_eq!(w.app.unseen.len(), 2);
        // The question comes first.
        w.frame(vec![key(NEXT, true, Modifiers::NONE)]);
        assert_eq!((w.app.selected, w.app.unseen.len()), (Some(2), 1));
        w.frame(vec![key(NEXT, true, Modifiers::NONE)]);
        assert_eq!((w.app.selected, w.app.unseen.len()), (Some(1), 0));
        // Nothing waits any more, so the place stays.
        w.frame(vec![key(NEXT, true, Modifiers::NONE)]);
        assert_eq!(w.app.selected, Some(1));

        let kinds = ["finished", "needs_you", "started"].map(String::from);
        let events = lock(&w.app.board).events(0, &kinds, &Default::default());
        let names: Vec<_> = events.iter().map(|e| e.kind).collect();
        assert_eq!(names, ["finished", "needs_you"]);
        // Working again takes it off the list.
        say(&mut w, 2, "busy");
        say(&mut w, 2, "idle");
        assert_eq!(w.app.unseen.len(), 1);
        say(&mut w, 2, "busy");
        assert!(w.app.unseen.is_empty());
    }

    /// Starts a real agent, as another agent would, and talks with it. Uses a
    /// little of the user's allowance.
    fn works_for_another_agent(kind: Kind) {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = Architect::new(&cc, vec![]);
        let mut w = Window { ctx, app };
        w.app.saved.control = true;
        w.frame(vec![]);
        let control = w.app.control.clone();
        let done = std::thread::spawn(move || {
            let text = |r: crate::control::Refusal| r.1;
            let answer = |id: &str| {
                let started = Instant::now();
                loop {
                    if let (_, Some(text)) = control.answer(id).map_err(text)? {
                        return Ok::<_, String>(text);
                    }
                    if started.elapsed() > Duration::from_secs(90) {
                        return Err("no answer".into());
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            };
            let ask = "Reply with one word and use no tools: the animal in this list.\nstone\nelephant\nspoon";
            let id = control.start(kind, live_folder(), ask, &[]).map_err(text)?;
            let first = answer(&id)?;
            let ask =
                "/exit is not a command here. Reply with one word: the first thing in my list.";
            control.send(&id, ask, &[]).map_err(text)?;
            Ok::<_, String>((first, answer(&id)?))
        });
        while !done.is_finished() {
            w.frame(vec![]);
        }
        let selected = w.app.selected;
        let screen = {
            w.app.selected = w.app.sessions.first().map(|s| s.id);
            w.app.current().map(|_| screen(&w.app))
        };
        let (first, second) = done
            .join()
            .unwrap()
            .unwrap_or_else(|e| panic!("{e}\n{screen:?}"));
        assert!(first.to_lowercase().contains("elephant"), "{first}");
        assert!(second.to_lowercase().contains("stone"), "{second}");
        assert_eq!(selected, None, "the user's place changed");
    }
    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn chats_without_a_folder() {
        let mut w = window_with(1, None);
        w.app.saved.folder = Some(r"C:\work".into());
        w.app.start_chat(Kind::Claude, false);
        w.until("a prompt or the trust question", |a| {
            a.current()
                .is_some_and(|_| screen(a).contains("Chat") || screen(a).contains("trust"))
        });
        let chat = chat_folder().unwrap();
        assert_eq!(w.app.current().unwrap().cwd, chat);
        assert!(chat.is_dir());
        // The next dialog still starts at the project.
        assert_eq!(w.app.saved.folder.as_deref(), Some(Path::new(r"C:\work")));
    }

    #[test]
    #[ignore = "starts Claude; run with --ignored"]
    fn claude_works_for_another_agent() {
        works_for_another_agent(Kind::Claude);
    }
    #[test]
    #[ignore = "starts Codex; run with --ignored"]
    fn codex_works_for_another_agent() {
        works_for_another_agent(Kind::Codex);
    }

    #[test]
    fn renames_from_the_menu_and_remembers() {
        let mut w = window_with(1, None);
        start_renaming(&mut w);
        assert_eq!(w.app.rename.as_ref().unwrap().text, "automatic");
        // The old name is selected, so typing replaces it.
        w.frame(vec![Event::Text("Billing bot".into())]);
        w.frame(vec![key(Key::Enter, true, Modifiers::NONE)]);
        w.frame(vec![]);
        w.frame(vec![]);
        assert!(w.app.rename.is_none());
        assert_eq!(w.app.names[&SessionKey::Claude(1)], "Billing bot");

        start_renaming(&mut w);
        w.frame(vec![Event::Text("oops".into())]);
        w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
        w.frame(vec![]);
        assert!(w.app.rename.is_none());
        assert_eq!(
            w.app.names[&SessionKey::Claude(1)],
            "Billing bot",
            "Esc must not rename"
        );

        // The Architect restarts, and the conversation resumes in a new process.
        let mut store = Memory::default();
        eframe::App::save(&mut w.app, &mut store);
        let mut w = window_with(2, Some(&store));
        assert_eq!(w.app.names[&SessionKey::Claude(2)], "Billing bot");

        // An empty name goes back to Claude's own.
        start_renaming(&mut w);
        w.frame(vec![key(Key::Backspace, true, Modifiers::NONE)]);
        w.frame(vec![key(Key::Enter, true, Modifiers::NONE)]);
        w.frame(vec![]);
        w.frame(vec![]);
        assert!(w.app.names.is_empty() && w.app.saved.names.is_empty());
    }

    #[test]
    fn resuming_a_named_conversation_keeps_its_name() {
        let mut w = window_with(1, None);
        w.app.set_name(SessionKey::Claude(1), "Billing bot");
        w.app.saved.names.insert("other".into(), "Docs".into());
        let switch = |w: &mut Window, id: &str| {
            let mut registry = lock(&w.app.registry);
            Arc::make_mut(&mut registry.sessions)
                .values_mut()
                .next()
                .unwrap()
                .session_id = Some(id.into());
            drop(registry);
            w.frame(vec![]);
        };
        switch(&mut w, "other");
        assert_eq!(w.app.names[&SessionKey::Claude(1)], "Docs");
        assert_eq!(w.app.saved.names["conversation"], "Billing bot");
        switch(&mut w, "after /clear");
        assert_eq!(w.app.saved.names["after /clear"], "Docs");
        assert_eq!(w.app.saved.names["other"], "Docs");
    }

    #[test]
    fn settings_change_and_persist() {
        let mut w = window_with(1, None);
        w.app.settings = Some(Settings {
            capturing: true,
            refused: None,
        });
        w.frame(vec![key(Key::G, true, Modifiers::NONE)]);
        let state = w.app.settings.as_ref().unwrap();
        assert!(state.capturing && state.refused.is_some());
        w.frame(vec![key(Key::F8, true, Modifiers::NONE)]);
        assert!(!w.app.settings.as_ref().unwrap().capturing);
        w.frame(vec![key(Key::F8, false, Modifiers::NONE)]);
        w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
        w.frame(vec![]);
        assert!(w.app.settings.is_none(), "Esc should close settings");

        w.app.saved.theme = "Nord".into();
        let mut store = Memory::default();
        eframe::App::save(&mut w.app, &mut store);
        let w = window_with(1, Some(&store));
        assert_eq!(w.app.saved.talk_key.logical_key, Key::F8);
        assert_eq!(w.app.saved.theme, "Nord");
    }

    #[test]
    fn clicking_a_theme_applies_it() {
        let mut w = window_with(1, None);
        let press = |w: &mut Window, at: Pos2| {
            w.frame(vec![Event::PointerMoved(at)]);
            w.frame(vec![click(at, true)]);
            w.frame(vec![click(at, false)]);
            w.frame(vec![]);
        };
        press(&mut w, pos2(176.0, 25.0));
        assert!(w.app.settings.is_some(), "the gear did not open settings");
        w.frame(vec![]);
        // The dialog is centred, with three themes to a row.
        for (at, name) in [
            (pos2(590.0, 334.0), "Amber Terminal"),
            (pos2(760.0, 334.0), "Night City"),
        ] {
            press(&mut w, at);
            assert!(w.app.settings.is_some(), "{name} closed settings");
            assert_eq!(w.app.saved.theme, name);
            let fill = w.ctx.global_style().visuals.extreme_bg_color;
            let theme = THEMES.iter().find(|t| t.name == name).unwrap();
            assert_eq!(fill, theme.background());
        }
        press(&mut w, pos2(5.0, 5.0));
        assert!(w.app.settings.is_none(), "clicking outside should close it");
    }

    #[test]
    fn older_saved_settings_still_load() {
        let mut store = Memory::default();
        let old = r#"(folder:Some("C:\\work"),microphone:Some("Mic"),send_on_release:false)"#;
        eframe::Storage::set_string(&mut store, eframe::APP_KEY, old.into());
        let saved: Saved = eframe::get_value(&store, eframe::APP_KEY).unwrap();
        assert_eq!(saved.microphone.as_deref(), Some("Mic"));
        assert!(!saved.send_on_release);
        assert_eq!(saved.talk_key, talk_key::DEFAULT);
    }

    /// Clicks a "Running elsewhere" row for a Claude in its own console.
    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn connects_to_another_window() {
        let pid = claude_in_a_window();

        let result = std::panic::catch_unwind(|| {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut w = Window {
                ctx,
                app: Architect::new(&cc, vec![]),
            };
            w.until("listed", |a| {
                lock(&a.registry)
                    .sessions
                    .contains_key(&SessionKey::Claude(pid))
            });
            // Only this one, so it is the first row whatever else is running.
            let mut only = lock(&w.app.registry).clone();
            Arc::make_mut(&mut only.sessions).retain(|k, _| *k == SessionKey::Claude(pid));
            w.app.registry = Arc::new(Mutex::new(only));
            w.frame(vec![]);
            let row = pos2(120.0, 134.0);
            w.frame(vec![Event::PointerMoved(row)]);
            w.frame(vec![click(row, true)]);
            w.frame(vec![click(row, false)]);
            w.frame(vec![]);
            assert_eq!(
                w.app.current().map(|s| s.pid),
                Some(pid),
                "click did not connect"
            );
            w.until("its screen", |a| {
                screen(a).contains("mode on") || screen(a).contains("shortcuts")
            });
            w.frame(vec![Event::Text("from architect".into())]);
            w.until("typing", |a| {
                a.current().unwrap().prompt_reader()().text == "from architect"
            });

            // A draft must survive "Turn on voice", which must not press Enter.
            w.app.turn_on_voice();
            w.until("refusal", |a| lock(&a.command_problem).is_some());
            w.until("draft kept", |a| {
                a.current().unwrap().prompt_reader()().text == "from architect"
            });
            // On an empty prompt the command reads back exactly.
            w.app.current().unwrap().input.send(*b"\x15");
            w.until("cleared", |a| {
                a.current().unwrap().prompt_reader()().text.is_empty()
            });
            w.app.current().unwrap().input.send(*b"/voice hold");
            w.until("command", |a| {
                a.current().unwrap().prompt_reader()().text == "/voice hold"
            });
            let (guard, input, read) = {
                let s = w.app.current().unwrap();
                s.input.send(*b"\x15");
                (s.guard(&w.app.codex), s.input.clone(), s.prompt_reader())
            };
            w.until("cleared again", |a| {
                a.current().unwrap().prompt_reader()().text.is_empty()
            });
            // Several lines arrive as one message.
            let ask = "Reply with one word and use no tools: the last thing in this list.\nstone\nelephant\nspoon";
            voice::write_message(&input, &read, &guard, ask).unwrap();
            let said = || {
                let id = registry::lookup(pid)?.session_id?;
                transcript::answer(&id, 0)
            };
            w.until("answer", |_| said().is_some());
            let answer = said().unwrap();
            assert!(answer.to_lowercase().contains("spoon"), "{answer}");
            w.until("idle", |_| {
                guard().is_ok_and(|i| i.status.as_deref() == Some("idle"))
            });
            // The same path end to end, with a command that changes nothing.
            voice::command(&guard, &input, &read, "/help").unwrap();
            w.until("help opened", |a| {
                !screen(a).contains("❯\u{a0}/help") && screen(a).contains("help")
            });

            let id = w.app.selected.unwrap();
            w.app.close(id);
            assert!(w.app.sessions.is_empty());
        });
        let alive = registry::read().contains_key(&pid);
        let _ = std::process::Command::new("taskkill")
            .args(["/f", "/pid", &pid.to_string()])
            .output();
        if let Err(e) = result {
            std::panic::resume_unwind(e);
        }
        assert!(alive, "disconnecting ended the other Claude");
    }

    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn scrolls_back() {
        use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = Architect::new(&cc, vec![live_folder()]);
        let mut w = Window { ctx, app };
        w.until("prompt", |a| screen(a).contains('❯'));
        for _ in 0..40 {
            w.frame(vec![]);
        }
        let text: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
        let session = w.app.current().unwrap();
        Processor::<StdSyncHandler>::new().advance(&mut *session.term(), text.as_bytes());
        w.frame(vec![]);
        let offset = |w: &Window| w.app.current().unwrap().term().grid().display_offset();
        let history = w.app.current().unwrap().term().history_size();
        let bar = |y| pos2(1167.0, y);
        w.frame(vec![Event::PointerMoved(bar(9.0))]);
        w.frame(vec![click(bar(9.0), true)]);
        assert_eq!(offset(&w), history, "a click at the top shows the start");
        w.frame(vec![Event::PointerMoved(bar(350.0))]);
        assert!(
            (1..history).contains(&offset(&w)),
            "dragging moves the view"
        );
        w.frame(vec![click(bar(350.0), false)]);
        w.frame(vec![key(Key::End, true, Modifiers::SHIFT)]);
        assert_eq!(offset(&w), 0);
        w.frame(vec![key(Key::PageUp, true, Modifiers::SHIFT)]);
        assert!(offset(&w) > 0);
        w.frame(vec![Event::Text("x".into())]);
        assert_eq!(offset(&w), 0, "typing returns to the prompt");
    }

    fn put(w: &Window, kind: &str, data: serde_json::Value, session: &str) {
        use crate::board::{load, Names, New};
        let content = load(kind, data, None, None).unwrap();
        let new = New {
            kind: kind.into(),
            title: format!("A {kind}"),
            session: Names::One(session.into()),
            ..Default::default()
        };
        let sessions = lock(&w.app.registry).sessions.clone();
        lock(&w.app.board).add(new, content, &sessions);
    }
    fn press(w: &mut Window, at: Pos2) {
        w.frame(vec![Event::PointerMoved(at)]);
        w.frame(vec![click(at, true)]);
        w.frame(vec![click(at, false)]);
        w.frame(vec![]);
    }
    fn send_note(w: &mut Window, note: &str) {
        press(w, pos2(850.0, 685.0));
        w.frame(vec![Event::Text(note.into())]);
        w.frame(vec![key(Key::Enter, true, Modifiers::NONE)]);
        w.frame(vec![]);
    }
    #[test]
    fn full_screen_ends_with_escape_or_the_display() {
        let mut w = window_with(1, None);
        let id = 1;
        w.app.selected = Some(id);
        for by_escape in [true, false] {
            w.app.display.insert(id, true);
            w.app.panel.full = true;
            w.frame(vec![]);
            w.frame(vec![]);
            assert!(w.app.panel.full);
            if by_escape {
                w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
                w.frame(vec![key(Key::Escape, false, Modifiers::NONE)]);
            } else {
                w.app.display.insert(id, false);
                w.frame(vec![]);
            }
            assert!(!w.app.panel.full);
        }
    }

    fn events(app: &Architect) -> Vec<crate::board::Event> {
        lock(&app.board).events(0, &[crate::board::NOTE.into()], &Default::default())
    }

    #[test]
    fn displays_and_asks_about_everything() {
        use serde_json::json;
        let mut w = window_with(4242, None);
        w.app.selected = Some(1);
        w.app.display.insert(1, true);
        w.app.panel.all = true;
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(400, 300)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 90 60"><text y="20">hi</text></svg>"#;
        let lines = "mov eax, 1\n".repeat(200);
        let rows: Vec<_> = (0..100).map(|i| json!([format!("f{i}"), i])).collect();
        // Each with a part of what clicking its middle picks.
        let kinds = [
            ("image", json!({ "base64": png }), "null"),
            ("drawing", json!({ "svg": svg }), "null"),
            (
                "code",
                json!({"panes": [{"title": "asm", "text": lines, "notes": {"3": "x"}}]}),
                "lines",
            ),
            (
                "table",
                json!({"columns": ["name", "size"], "rows": rows}),
                "values",
            ),
            (
                "graph",
                json!({"nodes": [{"id": "main", "color": "green"}]}),
                "main",
            ),
            ("progress", json!({"value": 0.5, "status": "half"}), "null"),
            ("text", json!({"text": "hello"}), "null"),
            ("file", json!({"path": r"C:\Windows\win.ini"}), "null"),
            ("hologram", json!({"any": 1}), "null"),
        ];
        for (n, (kind, data, picks)) in kinds.into_iter().enumerate() {
            put(&w, kind, data, "conversation");
            for _ in 0..12 {
                w.frame(vec![]);
            }
            press(&mut w, pos2(940.0, 425.0));
            send_note(&mut w, "why?");
            w.until(kind, |a| events(a).len() == n + 1);
            let event = events(&w.app).pop().unwrap();
            assert_eq!((&*event.note, event.delivered), ("why?", false), "{kind}");
            let target = event.target.to_string();
            assert!(target.contains(picks), "{kind}: {target}");
        }
    }

    #[test]
    fn marks_part_of_a_picture() {
        let mut w = window_with(4242, None);
        w.app.selected = Some(1);
        w.app.display.insert(1, true);
        w.app.panel.all = true;
        let path = std::env::temp_dir().join("architect-test-mark.png");
        image::RgbaImage::new(400, 300).save(&path).unwrap();
        put(
            &w,
            "image",
            serde_json::json!({ "path": path }),
            "conversation",
        );
        for _ in 0..12 {
            w.frame(vec![]);
        }
        let (from, to) = (pos2(920.0, 380.0), pos2(960.0, 410.0));
        w.frame(vec![Event::PointerMoved(from)]);
        w.frame(vec![click(from, true)]);
        w.frame(vec![Event::PointerMoved(pos2(940.0, 395.0))]);
        w.frame(vec![Event::PointerMoved(to)]);
        w.frame(vec![click(to, false)]);
        w.frame(vec![]);
        send_note(&mut w, "too dark");
        w.until("sent", |a| events(a).len() == 1);
        let event = events(&w.app).pop().unwrap();
        let marked = image::open(event.picture.unwrap()).unwrap();
        assert_eq!(event.target["width"], marked.width());
        assert!((20..200).contains(&marked.width()), "{}", event.target);
        std::fs::remove_file(path).unwrap();
    }

    /// A question about a box in a graph reaches the agent that drew it.
    fn ask_about_a_box(w: &mut Window, session: &str) {
        assert!(!w.app.shows_display());
        let graph = serde_json::json!({"nodes": [{"id": "FUN_1400"}]});
        put(w, "graph", graph, session);
        assert!(w.app.shows_display(), "opens by itself");
        for _ in 0..40 {
            w.frame(vec![]);
        }
        press(w, pos2(940.0, 400.0));
        send_note(w, "This is a test. Reply with only: ok");
        w.until("delivered", |a| events(a).len() == 1);
        let status = lock(&w.app.panel.status).clone();
        assert!(events(&w.app)[0].delivered, "{status:?}");
        w.until("the agent has it", |a| {
            let text = screen(a);
            text.contains("FUN_1400") && text.contains("only: ok")
        });
    }

    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn sends_a_note_to_claude() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = Architect::new(&cc, vec![live_folder()]);
        let mut w = Window { ctx, app };
        w.until("ready to talk", |a| a.blocked().is_none());
        w.until("prompt", |a| screen(a).contains('❯'));
        let pid = w.app.current().unwrap().pid;
        let id = registry::lookup(pid).unwrap().session_id.unwrap();
        ask_about_a_box(&mut w, &id);
    }

    fn claude_in_a_window() -> u32 {
        // Start-Process gives Claude a console of its own, unlike a plain child.
        let script = r#"Start-Process "$HOME\.local\bin\claude.exe" -WindowStyle Hidden -PassThru |
            ForEach-Object { $_.Id }"#;
        let mut cmd = std::process::Command::new("powershell");
        cmd.args(["-NoProfile", "-Command", script]);
        for (name, _) in std::env::vars().filter(|(n, _)| n.starts_with("CLAUDE")) {
            cmd.env_remove(name);
        }
        cmd.current_dir(live_folder());
        let out = cmd.output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }

    /// A conversation continues in a new process, with the same id.
    fn reload_claude(w: &mut Window, pid: u32, text: &str, answer: &str) {
        let status = |pid| {
            registry::lookup(pid)
                .and_then(|i| i.status)
                .unwrap_or_default()
        };
        let (input, read, guard) = {
            let s = w.app.current().unwrap();
            (s.input.clone(), s.prompt_reader(), s.guard(&w.app.codex))
        };
        w.until("idle", |_| status(pid) == "idle");
        voice::write_message(&input, &read, &guard, text).unwrap();
        w.until("answering", |_| status(pid) == "busy");
        w.until("answered", |_| status(pid) == "idle");
        let id = registry::lookup(pid).unwrap().session_id;
        w.until("listed as idle", |a| {
            let registry = lock(&a.registry);
            let info = registry.sessions.get(&SessionKey::Claude(pid));
            info.is_some_and(|i| i.status.as_deref() == Some("idle"))
        });
        w.app.leave(SessionKey::Claude(pid), true);
        w.until("reloaded", |a| {
            a.current().is_some_and(|s| s.pid != pid) || a.message.is_some()
        });
        assert_eq!(w.app.message, None);
        let now = w.app.current().unwrap().pid;
        w.until("the same conversation", |a| {
            registry::lookup(now).is_some_and(|i| i.session_id == id) && screen(a).contains(answer)
        });
        assert!(registry::lookup(pid).is_none() && w.app.sessions.len() == 1);
        assert!(!w.app.current().unwrap().is_mirrored());
    }

    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn reloads_its_own_session() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = Architect::new(&cc, vec![]);
        let mut w = Window { ctx, app };
        let launch = Launch {
            unchecked: true,
            resume: None,
            keep: false,
        };
        w.app.open(Kind::Claude, &live_folder(), launch);
        w.until("ready to talk", |a| a.blocked().is_none());
        let pid = w.app.current().unwrap().pid;
        // It can only know this from the briefing.
        let text =
            "This is a test, use no tools. Which file holds the display's address? Name only.";
        reload_claude(&mut w, pid, text, "api.json");
        assert!(w.app.current().unwrap().unchecked, "keeps its mode");
        w.until("no checks", |a| screen(a).contains("bypass permissions on"));
    }

    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn reloads_a_session_from_another_window() {
        let pid = claude_in_a_window();
        let result = std::panic::catch_unwind(|| {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let app = Architect::new(&cc, vec![]);
            let mut w = Window { ctx, app };
            w.until("listed", |a| {
                lock(&a.registry)
                    .sessions
                    .contains_key(&SessionKey::Claude(pid))
            });
            w.app.mirror(pid, &live_folder());
            w.until("its screen", |a| screen(a).contains('❯'));
            reload_claude(
                &mut w,
                pid,
                "This is a test. Reply with only: ok",
                "only: ok",
            );
            assert!(!w.app.current().unwrap().unchecked);
        });
        if let Err(e) = result {
            let _ = std::process::Command::new("taskkill")
                .args(["/F", "/PID", &pid.to_string()])
                .output();
            std::panic::resume_unwind(e);
        }
    }

    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn pastes_after_using_a_menu() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = Architect::new(&cc, vec![live_folder()]);
        let mut w = Window { ctx, app };
        w.until("ready to talk", |a| a.blocked().is_none());
        w.until("prompt", |a| screen(a).contains('❯'));
        let menu = |w: &mut Window, at: Pos2| {
            w.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                w.frame(vec![Event::PointerButton {
                    pos: at,
                    button: PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
            w.frame(vec![]);
            assert!(egui::Popup::is_any_open(&w.ctx), "no menu at {at}");
        };
        for at in [pos2(120.0, 70.0), pos2(700.0, 300.0)] {
            menu(&mut w, at);
            // Closes the menu, and does not reach Claude.
            w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
            w.frame(vec![key(Key::Escape, false, Modifiers::NONE)]);
            w.frame(vec![]);
            w.frame(vec![]);
            assert!(!egui::Popup::is_any_open(&w.ctx));
            w.frame(vec![Event::Paste("pasted words".into())]);
            w.until("paste", |a| {
                a.current().unwrap().prompt_reader()().text == "pasted words"
            });
            w.app.current().unwrap().input.send(vec![0x7f; 12]);
            w.until("cleared", |a| {
                a.current().unwrap().prompt_reader()().text.is_empty()
            });
        }
    }

    #[test]
    fn offers_earlier_conversations_after_a_restart() {
        let mut w = window_with(1, None);
        let info = |id: &str, status: &str| Info {
            cwd: r"C:\no such folder".into(),
            name: Some("Handover".into()),
            session_id: Some(id.into()),
            status: Some(status.into()),
            ..Default::default()
        };
        w.app.note(8, false, &info("empty", "idle"), false);
        w.app.note(7, true, &info("used", "idle"), true);
        w.app.note(9, false, &info("other", "busy"), false);
        for i in 0..MAX_RECENT {
            w.app
                .note(10, true, &info(&format!("later {i}"), "idle"), false);
            w.app.saved.recent[0].open = false;
        }
        assert_eq!(w.app.saved.recent.len(), MAX_RECENT);
        w.app.conversations.remove(&10);
        w.app.saved.recent.retain(|r| r.open);
        let none = Sessions::new();
        assert!(w.app.reopenable(&none).is_empty(), "still open");
        let mut storage = Memory::default();
        eframe::App::save(&mut w.app, &mut storage);

        let mut w = window_with(1, Some(&storage));
        let ids = |a: &Architect, r: &Sessions| -> Vec<String> {
            a.reopenable(r).into_iter().map(|r| r.id).collect()
        };
        assert_eq!(ids(&w.app, &none), ["other", "used"]);
        assert!(w.app.reopenable(&none)[1].unchecked);
        let elsewhere = [(SessionKey::Claude(3), info("other", "idle"))].into();
        assert_eq!(ids(&w.app, &elsewhere), ["used"]);

        // Its folder is gone, so opening it fails with a reason.
        let row = pos2(120.0, 212.0);
        w.frame(vec![Event::PointerMoved(row)]);
        w.frame(vec![click(row, true)]);
        w.frame(vec![click(row, false)]);
        let clicked = w.app.reopening.first().map(|(r, _)| r.id.clone());
        assert_eq!(clicked.as_deref(), Some("other"));
        w.until("tried", |a| a.reopening.is_empty());
        assert!(w.app.message.is_some() && w.app.sessions.is_empty());
        w.app.conversations.insert(5, "other".into());
        w.app.close_and_forget(5);
        assert_eq!(ids(&w.app, &none), ["used"]);
    }

    /// The whole way round: say something, close the window, open it again.
    fn restart_and_reopen(kind: Kind, keep: bool) {
        let mut w = window_with(4242, None);
        (w.app.registry, w.app.codex) = registry::watch_all(Arc::new(|| {}));
        w.app.codex.start();
        w.app.keep = keep;
        let launch = Launch {
            keep,
            ..Default::default()
        };
        w.app.open(kind, &live_folder(), launch);
        let pid = w.app.current().unwrap().pid;
        // Its file alone proves nothing: it can stay behind.
        let runs = || registry::read().contains_key(&pid);
        w.until("ready", |a| {
            a.blocked().is_none() && screen(a).contains(['❯', '›'])
        });
        for _ in 0..60 {
            w.frame(vec![]);
        }
        let s = w.app.current().unwrap();
        let (input, read, guard) = (s.input.clone(), s.prompt_reader(), s.guard(&w.app.codex));
        voice::write_message(&input, &read, &guard, "Reply with only the word pineapple.").unwrap();
        w.until("remembered", |a| !a.saved.recent.is_empty());
        w.until("answered", |a| {
            let sessions = lock(&a.registry).sessions.clone();
            let info = sessions.get(&a.current().unwrap().key(&sessions));
            info.is_some_and(|i| i.status.as_deref() == Some("idle"))
                && screen(a).to_lowercase().matches("pineapple").count() > 1
        });
        let mut storage = Memory::default();
        eframe::App::save(&mut w.app, &mut storage);
        drop(w);

        // Codex puts it away a minute after its last window closes.
        std::thread::sleep(Duration::from_secs(if kind == Kind::Codex {
            75
        } else {
            4
        }));
        let mut w = window_with(4242, Some(&storage));
        (w.app.registry, w.app.codex) = registry::watch_all(Arc::new(|| {}));
        std::thread::sleep(Duration::from_secs(3));
        w.frame(vec![]);
        let id = w.app.saved.recent[0].id.clone();
        if keep {
            assert!(runs(), "Claude did not outlive the window");
            w.app.mirror(pid, &live_folder());
            assert_eq!(w.app.message, None);
        } else {
            assert!(kind == Kind::Codex || !runs());
            let sessions = lock(&w.app.registry).sessions.clone();
            let recent = w.app.reopenable(&sessions).remove(0);
            w.app.reopen(recent);
        }
        w.until("reopened", |a| {
            a.current().is_some() && screen(a).to_lowercase().contains("pineapple")
        });
        w.until("listed", |a| a.blocked().is_none());
        assert_eq!(w.app.conversations.values().next(), Some(&id));
        if keep {
            let now = w.app.current().unwrap();
            assert!(now.pid == pid && !now.is_mirrored());
            now.input.send("typed again");
            w.until("typing", |a| {
                a.current().unwrap().prompt_reader()().text == "typed again"
            });
            assert_eq!(w.app.items(false).len(), 0);
        }
        w.app.close_and_forget(w.app.sessions[0].id);
        assert!(w.app.saved.recent.is_empty());
        if keep {
            let started = Instant::now();
            while runs() {
                assert!(
                    started.elapsed() < Duration::from_secs(10),
                    "Close did not end it"
                );
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if kind == Kind::Codex {
            let _ = registry::hidden(&codex::find().unwrap())
                .args(["delete", "--force", &id])
                .output();
        }
    }
    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn reopens_claude() {
        restart_and_reopen(Kind::Claude, false);
    }
    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn claude_outlives_the_window() {
        restart_and_reopen(Kind::Claude, true);
    }
    #[test]
    #[ignore = "starts Codex; run with --ignored"]
    fn reopens_codex() {
        restart_and_reopen(Kind::Codex, false);
    }

    #[test]
    fn a_closed_codex_session_leaves_the_list() {
        let mut w = window_with(4242, None);
        let key = SessionKey::Codex(7);
        let set = |w: &Window, status: &str| {
            let info = Info {
                cwd: r"C:\work".into(),
                status: Some(status.into()),
                ..Default::default()
            };
            Arc::make_mut(&mut lock(&w.app.registry).sessions).insert(key, info);
        };
        set(&w, "idle");
        let registry = lock(&w.app.registry).sessions.clone();
        w.app.choose(key, Choice::Close, &registry);
        w.frame(vec![]);
        assert!(w.app.closed.contains(&key));
        set(&w, "busy");
        w.frame(vec![]);
        assert!(!w.app.closed.contains(&key), "used again");
    }

    /// Codex in the real window code: listed, typed into, named and closed.
    #[test]
    #[ignore = "starts Codex; run with --ignored"]
    fn runs_codex() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = Architect::new(&cc, vec![]);
        let mut w = Window { ctx, app };
        w.app.codex.start();
        w.app.open(Kind::Codex, &live_folder(), Launch::default());
        w.until("ready to talk", |a| a.blocked().is_none());
        w.until("prompt", |a| screen(a).contains('›'));
        for _ in 0..40 {
            w.frame(vec![]);
        }
        let registry = lock(&w.app.registry).sessions.clone();
        let key = *keys(&w.app.sessions, &registry).keys().next().unwrap();
        let SessionKey::Codex(id) = key else {
            panic!("not recognised: {key:?}")
        };
        w.frame(vec![Event::Text("typed words".into())]);
        w.until("typing", |a| {
            a.current().unwrap().prompt_reader()().text == "typed words"
        });
        w.app.set_name(key, "My Codex");
        w.frame(vec![]);
        assert_eq!(w.app.saved.names[&codex::format_id(id)], "My Codex");
        assert!(!w.app.sessions[0].ends_on_close() && !w.app.voice_is_off());
        w.app.current().unwrap().input.send(vec![0x7f; 11]);
        w.until("cleared", |a| {
            a.current().unwrap().prompt_reader()().text.is_empty()
        });
        ask_about_a_box(&mut w, &codex::format_id(id));
        w.app.close(w.app.sessions[0].id);
        let _ = registry::hidden(&codex::find().unwrap())
            .args(["delete", "--force", &codex::format_id(id)])
            .output();
    }

    fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        }
    }

    /// Drives the real window code and a real Claude session. It names a
    /// microphone that does not exist, so nothing is ever recorded.
    #[test]
    #[ignore = "starts Claude Code; run with --ignored"]
    fn types_and_talks() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut w = Window {
            ctx,
            app: Architect::new(&cc, vec![live_folder()]),
        };
        w.app.saved.microphone = Some("no such microphone".into());
        w.until("prompt", |a| {
            a.blocked().is_none() && screen(a).contains('❯')
        });
        for _ in 0..40 {
            w.frame(vec![]);
        }

        w.frame(vec![Event::Text("typed words".into())]);
        w.until("typing", |a| screen(a).contains("typed words"));
        w.frame(vec![key(Key::Backspace, true, Modifiers::NONE)]);
        w.until("backspace", |a| {
            !screen(a).contains("typed words") && screen(a).contains("typed word")
        });
        w.frame(vec![Event::Paste("one\ntwo".into())]);
        w.until("paste", |a| screen(a).contains("two"));
        w.frame(vec![key(Key::U, true, Modifiers::CTRL)]);
        w.frame(vec![key(Key::U, true, Modifiers::CTRL)]);
        w.frame(vec![key(Key::U, true, Modifiers::CTRL)]);
        w.until("ctrl+u", |a| !screen(a).contains("typed"));

        let button = pos2(335.0, 734.0);
        let presses = [
            (
                "F9",
                key(talk_key::DEFAULT.logical_key, true, Modifiers::NONE),
                key(talk_key::DEFAULT.logical_key, false, Modifiers::NONE),
            ),
            ("button", click(button, true), click(button, false)),
            (
                "Ctrl+Space",
                key(Key::Space, true, Modifiers::CTRL),
                key(Key::Space, false, Modifiers::NONE),
            ),
        ];
        w.frame(vec![Event::PointerMoved(button)]);
        for (what, down, up) in presses {
            if what == "Ctrl+Space" {
                w.app.saved.talk_key = KeyboardShortcut::new(Modifiers::CTRL, Key::Space);
                w.frame(vec![key(Key::F9, true, Modifiers::NONE)]);
                w.frame(vec![key(Key::F9, false, Modifiers::NONE)]);
                assert!(w.app.mic.is_none(), "the old key still talks");
            }
            w.app.message = None;
            w.frame(vec![down]);
            w.frame(vec![]);
            assert!(w.app.mic.is_some(), "{what} did not start talking");
            w.until("microphone error", |a| {
                a.mic.as_ref().unwrap().error().is_some()
            });
            w.frame(vec![up]);
            w.frame(vec![]);
            assert!(w.app.mic.is_none(), "{what} did not stop talking");
            assert!(w.app.message.as_ref().unwrap().contains("not connected"));
            w.until("voice idle", |a| !a.talk_state().unwrap().is_active());
        }

        // Closing a live session asks first.
        w.app.confirm = Some(Confirm::Close(w.app.selected.unwrap()));
        w.frame(vec![]);
        w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
        w.until("cancelled", |a| a.confirm.is_none());
        assert_eq!(w.app.sessions.len(), 1);
    }
}
