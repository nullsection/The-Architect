//! The Architect window.

mod direct;
mod display;
mod lifecycle;
mod news;
mod settings;
mod sidebar;
mod talk;
#[cfg(test)]
mod tests;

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
use crate::backdrop;
use crate::board::{Board, Content, Names, New};
use crate::call::{self, Call, Caller};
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
const SESSION_HEIGHT: f32 = 44.0;
/// The fonts of the session list: those of Windows itself.
const LIST: &str = "list";
const LIST_STRONG: &str = "list strong";
/// Until the first frame fits a terminal to the window.
const FIRST_SIZE: Size = Size {
    cols: 100,
    rows: 30,
};
const MAX_RECENT: usize = 20;
/// How long good news is shown.
const NOTICE: Duration = Duration::from_secs(8);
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
    /// Let programs carry voice calls.
    calls: bool,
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
            calls: false,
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

/// A Claude in another window that is being opened here.
struct Connecting {
    pid: u32,
    /// Then close it, or reload it if true.
    leave: Option<bool>,
    done: Receiver<Result<Session, String>>,
}

/// What the user chose in a session's menu.
#[derive(Clone, Copy)]
enum Choice {
    Close,
    Disconnect,
    Reload,
    Call,
    HangUp,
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
    /// A voice call, and the session it is with.
    call: Option<(u64, Call)>,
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
    connecting: Vec<Connecting>,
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
    /// How long the processor took for the last frame.
    frame: Duration,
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
            frame: Duration::ZERO,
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
            call: None,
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
            connecting: Vec::new(),
            conversations: HashMap::new(),
            looked_up: HashSet::new(),
            reopening: Vec::new(),
            notice: Arc::default(),
            keep: !cfg!(test),
            focus_terminal: false,
        };
        if let Some(state) = &cc.wgpu_render_state {
            backdrop::set_up(state);
        }
        if backdrop::stopped_by().is_some_and(|name| name == app.saved.theme) {
            app.message = Some(format!(
                "The Architect stopped while the theme {} was starting, so it is off. Choose it again in Settings to retry.",
                app.saved.theme
            ));
            app.saved.theme = THEMES[0].name.into();
        }
        theme::set_moves(app.saved.motion);
        app.panel.chosen_look = app.saved.look;
        lock(&app.board).look = app.saved.look;
        theme_files::watch(app.repaint.clone());
        theme::select(&app.saved.theme, &cc.egui_ctx);
        app.refresh_devices();
        for target in folders {
            match target.to_str().and_then(|t| t.parse().ok()) {
                Some(pid) => {
                    let cwd = registry::lookup(pid).map(|i| i.cwd).unwrap_or_default();
                    app.mirror(pid, Path::new(&cwd), None);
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

    fn refresh_devices(&self) {
        let (devices, repaint) = (self.devices.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            let found = audio::input_devices();
            *lock(&devices) = found;
            repaint();
        });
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

    /// Follows changes to the user's themes, and programs that ask for another.
    fn refresh_themes(&mut self, ctx: &egui::Context) {
        if theme::changed() {
            theme::select(&self.saved.theme, ctx);
        }
        if let Some(name) = theme::asked_for() {
            theme::select(&name, ctx);
            self.saved.theme = name;
        }
    }

    fn select(&mut self, id: u64) {
        self.selected = Some(id);
        self.focus_terminal = true;
        if self.current().is_some_and(|s| s.kind == Kind::Codex) {
            self.codex.prepare();
        }
    }

    fn current(&self) -> Option<&Session> {
        self.sessions.iter().find(|s| Some(s.id) == self.selected)
    }

    /// A dialog or a name being typed has the keyboard.
    fn is_busy(&self) -> bool {
        self.confirm.is_some() || self.settings.is_some() || self.rename.is_some()
    }
}

impl eframe::App for Architect {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.work(ctx, alerts::in_front());
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.frame = Duration::from_secs_f32(frame.info().cpu_usage.unwrap_or(0.0).max(0.0));
        self.show(ui);
        self.panel.web.place(ui.ctx(), frame);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.saved);
    }

    fn on_exit(&mut self) {
        backdrop::mark(None);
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
        let voice = self.level().sqrt();
        let now = ui.input(|i| i.time);
        self.signals.update(now, status.as_deref(), effort, voice);
        let area = ui.max_rect().expand(8.0);
        scene::draw(ui, area, &self.signals, self.frame);
    }

    fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // Even from a session that is not shown, or it would overwrite
        // something copied later.
        for text in self.sessions.iter().filter_map(Session::take_clipboard) {
            ctx.copy_text(text);
        }
        self.finish_leaving();
        self.finish_connecting();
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
            .min_size(200.0)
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
    for (name, file) in [(LIST, "segoeui.ttf"), (LIST_STRONG, "seguisb.ttf")] {
        let mut family = fonts.families[&FontFamily::Proportional].clone();
        if let Ok(bytes) = std::fs::read(dir.join(file)) {
            let data = Arc::new(FontData::from_owned(bytes));
            fonts.font_data.insert(file.into(), data);
            family.insert(0, file.into());
        }
        fonts.families.insert(FontFamily::Name(name.into()), family);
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
