//! One agent in a terminal: Claude Code, with the voice hook, or Codex.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::codex;
use crate::console;
use crate::host::{self, News};
use crate::prompt::{self, Prompt};
use crate::registry::{self, find_program, Guard, Key, Sessions};
use crate::theme;
use crate::usage;
use crate::voice::{self, Engine, Prepare, Target};
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Processor, Rgb};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::process::Stdio;

pub type PromptReader = Box<dyn Fn() -> Prompt + Send + Sync>;
pub type Repaint = Arc<dyn Fn() + Send + Sync>;

/// Hold mode leaves the transcript in the prompt for the user to check.
const VOICE: &str = r#"{"enabled":true,"mode":"hold","autoSubmit":false}"#;

/// Set by a parent Claude session; a nested one must not inherit them.
pub const PARENT_SESSION_VARS: [&str; 11] = [
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_SESSION_ATTENDED",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Claude,
    Codex,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
        }
    }
    pub fn program(self) -> Option<PathBuf> {
        match self {
            Self::Claude => {
                let native = std::env::home_dir().map(|h| h.join(r".local\bin\claude.exe"));
                find_program("claude.exe", native)
            }
            Self::Codex => codex::find(),
        }
    }
}

/// Queues keystrokes, so a busy terminal never blocks the UI.
#[derive(Clone)]
pub struct Input(Sender<Vec<u8>>);
impl Input {
    pub fn send(&self, bytes: impl Into<Vec<u8>>) {
        let _ = self.0.send(bytes.into());
    }
}

pub struct Listener {
    input: Input,
    clipboard: Arc<Mutex<Option<String>>>,
    title: Arc<Mutex<String>>,
    /// False while earlier output is drawn again. Its questions were answered
    /// long ago, and what it copied is no longer wanted.
    live: Arc<AtomicBool>,
}
impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let live = self.live.load(Ordering::SeqCst);
        match event {
            Event::Title(title) => *lock(&self.title) = title,
            _ if !live => {}
            Event::PtyWrite(reply) => self.input.send(reply),
            Event::ColorRequest(index, format) => {
                let theme = theme::current();
                let c = if index == 257 {
                    theme.background()
                } else {
                    theme.foreground()
                };
                let (r, g, b) = (c.r(), c.g(), c.b());
                self.input.send(format(Rgb { r, g, b }));
            }
            // Reading the clipboard is deliberately not offered to programs.
            Event::ClipboardStore(_, text) => *lock(&self.clipboard) = Some(text),
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}
impl From<Size> for PtySize {
    fn from(s: Size) -> Self {
        PtySize {
            rows: s.rows,
            cols: s.cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hook {
    /// Put in place when next spoken to: in mirrored sessions, and as another
    /// try after a failure.
    OnDemand,
    Pending,
    /// In place, or not needed.
    Ready,
}

/// How to start an agent.
#[derive(Clone, Copy, Default)]
pub struct Launch<'a> {
    /// Continues this conversation. A Codex one may be open elsewhere too.
    pub resume: Option<&'a str>,
    /// Without permission checks, and for Codex without its sandbox.
    /// Otherwise the user's own settings apply.
    pub unchecked: bool,
    /// Claude goes on running after its window has closed. Codex always does.
    pub keep: bool,
}

/// Tells an agent where it runs and what it can do with that. Codex's shared
/// service ignores instructions on the command line, so it gets this through
/// `codex::Service::brief`.
pub const BRIEFING: &str = include_str!("briefing.md");

/// Added to the user's own settings for Claude.
fn settings(folder: &Path) -> String {
    let status = companion("architect.exe").and_then(|exe| usage::status_line(&exe, folder));
    let status = status.map_or(String::new(), |s| format!(r#","statusLine":{s}"#));
    format!(r#"{{"voice":{VOICE}{status}}}"#)
}

/// The command line for an agent.
fn arguments(kind: Kind, folder: &Path, launch: Launch) -> Vec<String> {
    let mut args: Vec<String> = match kind {
        Kind::Claude => vec!["--settings".into(), settings(folder)],
        Kind::Codex => codex::ARGUMENTS.map(String::from).into(),
    };
    if kind == Kind::Claude {
        args.extend(["--append-system-prompt".into(), BRIEFING.trim().into()]);
    }
    if launch.unchecked {
        args.push(match kind {
            Kind::Claude => "--dangerously-skip-permissions".into(),
            Kind::Codex => "--dangerously-bypass-approvals-and-sandbox".into(),
        });
    }
    if let Some(id) = launch.resume {
        let resume = match kind {
            Kind::Claude => "--resume",
            Kind::Codex => "resume",
        };
        args.extend([resume.into(), id.into()]);
    }
    args
}

pub struct Session {
    pub id: u64,
    /// Started without permission checks.
    pub unchecked: bool,
    pub kind: Kind,
    pub cwd: PathBuf,
    pub pid: u32,
    pub input: Input,
    term: Arc<Mutex<Term<Listener>>>,
    clipboard: Arc<Mutex<Option<String>>>,
    /// Set by Codex to its conversation's id.
    title: Arc<Mutex<String>>,
    hook: Arc<Mutex<Hook>>,
    exited: Arc<AtomicBool>,
    link: Link,
    size: Size,
    live: Arc<AtomicBool>,
}

enum Link {
    /// Claude, whose terminal belongs to a host that outlives this window.
    Hosted(host::Connection),
    /// The Architect started this program and owns its terminal.
    Owned {
        master: Box<dyn MasterPty + Send>,
        killer: Box<dyn ChildKiller + Send + Sync>,
    },
    /// Claude runs in another window; the helper mirrors that console.
    Mirrored {
        helper: std::process::Child,
        error: Arc<Mutex<Option<String>>>,
    },
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Session {
    /// Codex needs its background service, see `codex::Service::start`.
    pub fn start(
        kind: Kind,
        id: u64,
        cwd: &Path,
        launch: Launch,
        size: Size,
        repaint: Repaint,
    ) -> Result<Self, String> {
        let program = kind.program().ok_or(match kind {
            Kind::Claude => "claude.exe was not found. Install the native Claude Code build.",
            Kind::Codex => "codex.exe was not found. Install the Codex CLI.",
        })?;
        if !cwd.is_dir() {
            return Err(format!("{} is not a folder", cwd.display()));
        }
        if kind == Kind::Claude {
            let start = host::Start {
                program,
                args: arguments(kind, cwd, launch),
                folder: cwd.to_owned(),
                cols: size.cols,
                rows: size.rows,
                unchecked: launch.unchecked,
                keep: launch.keep,
            };
            let exe = companion("architect.exe").ok_or("architect.exe was not found")?;
            let pid = host::start(&exe, &start)?;
            let session = Self::attach(id, pid, cwd, size, repaint.clone())
                .unwrap_or_else(|| Err("Claude exited while starting".into()))?;
            let (hook, exited) = (session.hook.clone(), session.exited.clone());
            *lock(&hook) = Hook::Pending;
            std::thread::spawn(move || {
                *lock(&hook) = match inject(pid, &exited) {
                    Ok(()) => Hook::Ready,
                    // Tried again, and reported, when the user talks.
                    Err(_) => Hook::OnDemand,
                };
                repaint();
            });
            return Ok(session);
        }
        let mut cmd = CommandBuilder::new(program);
        cmd.args(arguments(kind, cwd, launch));
        cmd.cwd(cwd);
        for name in PARENT_SESSION_VARS {
            cmd.env_remove(name);
        }
        cmd.env("COLORTERM", "truecolor");

        let text = |e: &dyn std::fmt::Display| e.to_string();
        let pty = native_pty_system()
            .openpty(size.into())
            .map_err(|e| text(&e))?;
        let mut reader = pty.master.try_clone_reader().map_err(|e| text(&e))?;
        let mut writer = pty.master.take_writer().map_err(|e| text(&e))?;

        let (tx, rx) = channel::<Vec<u8>>();
        let input = Input(tx);
        std::thread::spawn(move || {
            for bytes in rx {
                if writer
                    .write_all(&bytes)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });

        let clipboard = Arc::new(Mutex::new(None));
        let title = Arc::new(Mutex::new(String::new()));
        let listener = Listener {
            input: input.clone(),
            clipboard: clipboard.clone(),
            title: title.clone(),
            live: Arc::new(AtomicBool::new(true)),
        };
        let term = Arc::new(Mutex::new(Term::new(Config::default(), &size, listener)));
        {
            let (term, repaint) = (term.clone(), repaint.clone());
            std::thread::spawn(move || {
                let mut parser: Processor = Processor::new();
                let mut buf = [0u8; 16384];
                while let Ok(n @ 1..) = reader.read(&mut buf) {
                    parser.advance(&mut *lock(&term), &buf[..n]);
                    repaint();
                }
            });
        }

        let mut child = pty.slave.spawn_command(cmd).map_err(|e| text(&e))?;
        let killer = child.clone_killer();
        let Some(pid) = child.process_id() else {
            let _ = child.kill();
            return Err(format!("{} exited while starting", kind.name()));
        };
        let exited = Arc::new(AtomicBool::new(false));
        {
            let (exited, repaint) = (exited.clone(), repaint.clone());
            std::thread::spawn(move || {
                let _ = child.wait();
                exited.store(true, Ordering::SeqCst);
                repaint();
            });
        }

        Ok(Self {
            id,
            unchecked: launch.unchecked,
            kind,
            cwd: cwd.to_owned(),
            pid,
            input,
            term,
            clipboard,
            title,
            hook: Arc::new(Mutex::new(Hook::Ready)),
            exited,
            live: Arc::default(),
            link: Link::Owned {
                master: pty.master,
                killer,
            },
            size,
        })
    }

    /// Connects to a Claude that an Architect window started, now or earlier.
    /// `None` if it was started in another way.
    pub fn attach(
        id: u64,
        pid: u32,
        cwd: &Path,
        size: Size,
        repaint: Repaint,
    ) -> Option<Result<Self, String>> {
        let (tx, rx) = channel::<Vec<u8>>();
        let input = Input(tx);
        let clipboard = Arc::new(Mutex::new(None));
        let title = Arc::new(Mutex::new(String::new()));
        let live = Arc::new(AtomicBool::new(false));
        let listener = Listener {
            input: input.clone(),
            clipboard: clipboard.clone(),
            title: title.clone(),
            live: live.clone(),
        };
        let term = Arc::new(Mutex::new(Term::new(Config::default(), &size, listener)));
        let exited = Arc::new(AtomicBool::new(false));
        let (drawn, ended, redraw) = (term.clone(), exited.clone(), repaint.clone());
        let shown = live.clone();
        let mut parser: Processor = Processor::new();
        let news = move |news| match news {
            News::Live => {
                live.store(true, Ordering::SeqCst);
                redraw(); // which also fits it to the window
            }
            News::Output(size, bytes) => {
                let mut term = lock(&drawn);
                // Earlier output is drawn in the size it was made for.
                if !live.load(Ordering::SeqCst)
                    && (term.columns(), term.screen_lines())
                        != (size.columns(), size.screen_lines())
                {
                    term.resize(size);
                }
                parser.advance(&mut *term, &bytes);
                drop(term);
                redraw();
            }
        };
        let over = move || {
            ended.store(true, Ordering::SeqCst);
            repaint();
        };
        let connection = match host::connect(pid, news, over)? {
            Ok(connection) => connection,
            Err(e) => return Some(Err(e)),
        };
        let send = connection.typist();
        std::thread::spawn(move || rx.into_iter().all(send));
        Some(Ok(Self {
            id,
            unchecked: connection.unchecked,
            kind: Kind::Claude,
            cwd: cwd.to_owned(),
            pid,
            input,
            term,
            clipboard,
            title,
            hook: Arc::new(Mutex::new(Hook::OnDemand)),
            exited,
            live: shown,
            link: Link::Hosted(connection),
            // Unlike any other, so that the first frame fits it to the window.
            size: Size { cols: 0, rows: 0 },
        }))
    }
    /// Ends a Claude that runs in a host. Dropping the session does not.
    pub fn end(&self) {
        if let Link::Hosted(connection) = &self.link {
            connection.end();
        }
    }

    pub fn term(&self) -> MutexGuard<'_, Term<Listener>> {
        lock(&self.term)
    }
    /// Connects to a Claude that is already running in another window.
    pub fn mirror(id: u64, pid: u32, cwd: &Path, repaint: Repaint) -> Result<Self, String> {
        let exe = companion("architect.exe").ok_or("architect.exe was not found")?;
        let mut helper = registry::hidden(&exe)
            .args([console::ARGUMENT, &pid.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let (Some(mut keys), Some(mut frames), Some(mut errors)) = (
            helper.stdin.take(),
            helper.stdout.take(),
            helper.stderr.take(),
        ) else {
            return Err("The helper did not start".into());
        };
        let (tx, rx) = channel::<Vec<u8>>();
        let input = Input(tx);
        std::thread::spawn(move || {
            for bytes in rx {
                if keys.write_all(&bytes).and_then(|_| keys.flush()).is_err() {
                    break;
                }
            }
        });
        let size = Size { cols: 80, rows: 25 }; // until the first frame
        let clipboard = Arc::new(Mutex::new(None));
        let title = Arc::new(Mutex::new(String::new()));
        // The other window's terminal answers Claude's queries, not this one.
        let listener = Listener {
            input: Input(channel().0),
            clipboard: clipboard.clone(),
            title: title.clone(),
            live: Arc::new(AtomicBool::new(true)),
        };
        let term = Arc::new(Mutex::new(Term::new(Config::default(), &size, listener)));
        let exited = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        {
            let (term, exited, error) = (term.clone(), exited.clone(), error.clone());
            std::thread::spawn(move || {
                let mut parser: Processor = Processor::new();
                while let Ok((cols, rows, body)) = console::read_frame(&mut frames) {
                    let mut term = lock(&term);
                    let size = Size { cols, rows };
                    if (term.columns(), term.screen_lines())
                        != (size.columns(), size.screen_lines())
                    {
                        term.resize(size);
                    }
                    parser.advance(&mut *term, &body);
                    drop(term);
                    repaint();
                }
                let mut text = String::new();
                let _ = errors.read_to_string(&mut text);
                if !text.trim().is_empty() {
                    *lock(&error) = Some(text.trim().to_owned());
                }
                exited.store(true, Ordering::SeqCst);
                repaint();
            });
        }
        Ok(Self {
            id,
            unchecked: false,
            kind: Kind::Claude,
            cwd: cwd.to_owned(),
            pid,
            input,
            term,
            clipboard,
            title,
            hook: Arc::new(Mutex::new(Hook::OnDemand)),
            exited,
            live: Arc::default(),
            link: Link::Mirrored { helper, error },
            size,
        })
    }

    fn term_is_live(&self) -> bool {
        self.live.load(Ordering::SeqCst)
    }
    pub fn is_mirrored(&self) -> bool {
        matches!(self.link, Link::Mirrored { .. })
    }
    /// Why a mirrored session was lost, if it did not simply end.
    pub fn link_error(&self) -> Option<String> {
        match &self.link {
            Link::Mirrored { error, .. } => lock(error).clone(),
            _ => None,
        }
    }
    /// Whether closing it here stops the agent. Codex works on in its
    /// background service, and a mirrored Claude in its own window.
    pub fn ends_on_close(&self) -> bool {
        self.kind == Kind::Claude && !self.is_mirrored() && !self.exited()
    }
    /// Where this session is in the list, once its agent has announced it.
    pub fn key(&self, sessions: &Sessions) -> Key {
        match self.kind {
            Kind::Claude => Key::Claude(self.pid),
            Kind::Codex => {
                let title = lock(&self.title);
                let shown =
                    |k: &&Key| matches!(k, Key::Codex(id) if codex::title_shows(&title, *id));
                *sessions.keys().find(shown).unwrap_or(&Key::New(self.id))
            }
        }
    }
    /// Checks that a key press cannot answer an open question. Can take a
    /// moment, so call it off the UI thread.
    pub fn guard(&self, service: &Arc<codex::Service>) -> Guard {
        let (pid, title, service) = (self.pid, self.title.clone(), service.clone());
        match self.kind {
            Kind::Claude => registry::guard("Claude", move || registry::lookup(pid)),
            Kind::Codex => registry::guard("Codex", move || {
                let title = lock(&title).clone();
                service.lookup(&title)
            }),
        }
    }
    pub fn voice(&self, service: &Arc<codex::Service>) -> Target {
        Target {
            agent: self.kind.name(),
            engine: match self.kind {
                Kind::Claude => Engine::Hook {
                    pid: self.pid,
                    prepare: self.voice_preparer(),
                },
                Kind::Codex => Engine::Transcribe(service.clone()),
            },
            input: self.input.clone(),
            read: self.prompt_reader(),
            guard: self.guard(service),
        }
    }
    /// Makes sure the voice hook is in place. Runs on the voice thread.
    pub fn voice_preparer(&self) -> Prepare {
        let (hook, exited, pid) = (self.hook.clone(), self.exited.clone(), self.pid);
        Box::new(move || {
            if *lock(&hook) == Hook::OnDemand {
                inject(pid, &exited)?;
                *lock(&hook) = Hook::Ready;
            }
            Ok(())
        })
    }

    /// Shows nothing and runs no agent.
    #[cfg(test)]
    pub fn for_tests(id: u64, pid: u32) -> Self {
        let size = Size { cols: 80, rows: 25 };
        let input = Input(channel().0);
        let listener = Listener {
            input: input.clone(),
            clipboard: Arc::default(),
            title: Arc::default(),
            live: Arc::default(),
        };
        let mut helper = registry::hidden(Path::new("cmd.exe"));
        let helper = helper.stdin(Stdio::piped()).stdout(Stdio::null());
        Self {
            id,
            unchecked: false,
            kind: Kind::Claude,
            cwd: std::env::temp_dir(),
            pid,
            input,
            term: Arc::new(Mutex::new(Term::new(Config::default(), &size, listener))),
            clipboard: Arc::default(),
            title: Arc::default(),
            hook: Arc::new(Mutex::new(Hook::OnDemand)),
            exited: Arc::default(),
            live: Arc::default(),
            link: Link::Mirrored {
                helper: helper.spawn().unwrap(),
                error: Arc::default(),
            },
            size,
        }
    }

    /// Asks Claude to exit, and waits until it has. Its terminal is left in
    /// order and its conversation saved, unlike when the process is ended.
    pub fn leaver(&self, service: &Arc<codex::Service>) -> Prepare {
        let (guard, input, read) = (
            self.guard(service),
            self.input.clone(),
            self.prompt_reader(),
        );
        let (term, exited) = (self.term.clone(), self.exited.clone());
        Box::new(move || {
            let wait = |done: &dyn Fn() -> bool, seconds| {
                let started = Instant::now();
                while !done() && started.elapsed() < Duration::from_secs(seconds) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                done()
            };
            // One that was only just connected to has no screen yet.
            let shown = || {
                let term = lock(&term);
                let mut cells = term.renderable_content().display_iter;
                cells.any(|c| c.c != ' ')
            };
            if !wait(&shown, 5) {
                return Err("Could not read Claude's screen".into());
            }
            voice::command(&guard, &input, &read, "/exit")?;
            if !wait(&|| exited.load(Ordering::SeqCst), 15) {
                return Err("Claude did not exit. It may be asking something.".into());
            }
            Ok(())
        })
    }

    /// Reads the prompt box, from any thread.
    pub fn prompt_reader(&self) -> PromptReader {
        let term = self.term.clone();
        Box::new(move || prompt::read(&lock(&term)))
    }
    /// The window title set by the program.
    pub fn title(&self) -> String {
        lock(&self.title).clone()
    }
    pub fn hook(&self) -> Hook {
        lock(&self.hook).clone()
    }
    pub fn exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }
    /// Text a program in the terminal asked to copy.
    pub fn take_clipboard(&self) -> Option<String> {
        lock(&self.clipboard).take()
    }
    /// Fits an owned terminal to the window. A mirrored one keeps its own size.
    pub fn resize(&mut self, size: Size) {
        if size == self.size {
            return;
        }
        match &self.link {
            // Until then, it is still drawing output of another size.
            Link::Hosted(_) if !self.term_is_live() => return,
            Link::Hosted(connection) => connection.resize(size),
            Link::Owned { master, .. } => {
                let _ = master.resize(size.into());
            }
            Link::Mirrored { .. } => return,
        }
        self.size = size;
        self.term().resize(size);
    }
    pub fn term_size(&self) -> Size {
        let term = self.term();
        Size {
            cols: term.columns() as u16,
            rows: term.screen_lines() as u16,
        }
    }
    pub fn folder_name(&self) -> String {
        folder_name(&self.cwd)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let exited = self.exited();
        match &mut self.link {
            Link::Owned { killer, .. } if !exited => {
                let _ = killer.kill();
            }
            Link::Owned { .. } | Link::Hosted(_) => {}
            // Ends only the helper. Claude and its window carry on.
            Link::Mirrored { helper, .. } => {
                let _ = helper.kill();
                let _ = helper.wait();
            }
        }
    }
}

pub fn folder_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// A file next to the executable, or in the build output for tests and examples.
pub(crate) fn companion(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?;
    if cfg!(test) {
        dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/release"));
    } else if dir.ends_with("examples") {
        dir = dir.parent()?;
    }
    Some(dir.join(name)).filter(|p| p.exists())
}

/// A process that has only just been created can refuse for a moment.
fn inject(pid: u32, exited: &AtomicBool) -> Result<(), String> {
    let dll = companion("architect_voice_hook.dll")
        .ok_or("architect_voice_hook.dll is missing next to architect.exe")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match architect_injector::inject(pid, &dll) {
            Ok(_) => return Ok(()),
            Err(architect_injector::Error::Io(..))
                if Instant::now() < deadline && !exited.load(Ordering::SeqCst) =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("Voice is unavailable: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_checks_only_when_asked() {
        for kind in [Kind::Claude, Kind::Codex] {
            let args = |unchecked, resume| {
                arguments(
                    kind,
                    Path::new(r"C:\none"),
                    Launch {
                        resume,
                        unchecked,
                        keep: false,
                    },
                )
            };
            let danger = |args: Vec<String>| args.iter().any(|a| a.starts_with("--dangerously"));
            assert!(!danger(args(false, None)) && !danger(args(false, Some("id"))));
            assert!(danger(args(true, None)));
            assert_eq!(args(true, Some("id")).last().unwrap(), "id");
        }
    }
}
