//! The live sessions of every agent.
//!
//! Claude's come from its own list (`~/.claude/sessions/<pid>.json`). The
//! files are undocumented, so every field is optional and a missing list only
//! costs names and statuses. The neighbouring `.key` files are never read.
//! Codex's come from its background service, see `codex`.

use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, CREATE_NO_WINDOW, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::agents::{self, Agent, Tracker};
use crate::codex;
use crate::session::{lock, Kind, Repaint};

/// Identifies a session in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    /// A Claude process.
    Claude(u32),
    /// A Codex conversation, whichever windows show it.
    Codex(u128),
    /// Opened here, but not known to its agent yet. Holds our own id.
    New(u64),
}
impl Key {
    /// A new session has no agent's id yet. Its `Session` knows which it is.
    pub fn kind(self) -> Kind {
        match self {
            Self::Codex(_) => Kind::Codex,
            _ => Kind::Claude,
        }
    }
}
impl Default for Key {
    fn default() -> Self {
        Self::New(0)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Info {
    /// Zero for Codex, where one process serves every conversation.
    pub pid: u32,
    pub cwd: String,
    pub name: Option<String>,
    /// Stays the same when the conversation is resumed in a new process.
    pub session_id: Option<String>,
    /// When this process started, in milliseconds since 1970.
    pub started_at: u64,
    /// The session whose commands started this one.
    #[serde(skip)]
    pub parent: Option<Key>,
    #[serde(skip)]
    pub agents: Vec<Agent>,
    /// "idle", "busy" or "waiting", in Claude's words.
    pub status: Option<String>,
    /// When the user last sent something, and when the status last changed.
    /// Only Claude says.
    pub prompted_at: u64,
    pub status_updated_at: u64,
    /// How hard it thinks, such as "high". Only Codex says it here; see
    /// `usage` for Claude.
    #[serde(skip)]
    pub effort: Option<String>,
    /// Nothing has been said in it yet.
    #[serde(skip)]
    pub blank: bool,
}

pub type Sessions = BTreeMap<Key, Info>;
pub type ByPid = BTreeMap<u32, Info>;

#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
    /// Shared, as the window takes a copy for each frame.
    pub sessions: Arc<Sessions>,
    /// Hold-to-talk is on in the user's Claude settings. Sessions started
    /// outside The Architect depend on it.
    pub voice_hold: bool,
}
impl Snapshot {
    /// Replaces one agent's sessions. Returns whether that changed anything.
    pub fn replace(&mut self, own: impl Fn(&Key) -> bool, now: Sessions) -> bool {
        if self.sessions.iter().filter(|(k, _)| own(k)).eq(now.iter()) {
            return false;
        }
        let sessions = Arc::make_mut(&mut self.sessions);
        sessions.retain(|k, _| !own(k));
        sessions.extend(now);
        true
    }
}

/// Polls Claude's list once a second and repaints only when something changed.
pub fn watch(repaint: Repaint) -> Arc<Mutex<Snapshot>> {
    let shared = Arc::new(Mutex::new(Snapshot::default()));
    let weak = Arc::downgrade(&shared);
    std::thread::spawn(move || {
        let mut tracker = Tracker::default();
        let mut last = ByPid::new();
        while let Some(shared) = weak.upgrade() {
            last = read_after(&last);
            let mut sessions = last.clone();
            if let Some(root) = root() {
                tracker.update(&root, &mut sessions);
            }
            let sessions = sessions
                .into_iter()
                .map(|(pid, i)| (Key::Claude(pid), i))
                .collect();
            let voice_hold = voice_hold();
            let changed = {
                let mut now = lock(&shared);
                let voice = std::mem::replace(&mut now.voice_hold, voice_hold) != voice_hold;
                now.replace(|k| matches!(k, Key::Claude(_)), sessions) || voice
            };
            if changed {
                repaint();
            }
            drop(shared);
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    shared
}

fn voice_hold() -> bool {
    let settings = root()
        .and_then(|r| std::fs::read(r.join("settings.json")).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .unwrap_or_default();
    let voice = &settings["voice"];
    voice["enabled"] == true && voice["mode"].as_str().unwrap_or("hold") == "hold"
}

pub fn root() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".claude")))
}
fn folder() -> Option<PathBuf> {
    root().map(|r| r.join("sessions"))
}

impl Info {
    /// The agent has a question or permission prompt open.
    pub fn is_waiting(&self) -> bool {
        self.status.as_deref() == Some("waiting")
    }
}

/// Checks, right now, that a key press cannot answer an open question.
/// Returns the session's state.
pub type Guard = Arc<dyn Fn() -> Result<Info, String> + Send + Sync>;

pub fn guard(
    agent: &'static str,
    look: impl Fn() -> Option<Info> + Send + Sync + 'static,
) -> Guard {
    Arc::new(move || match look() {
        Some(info) if info.is_waiting() => Err(format!("{agent} has a question. Answer it first.")),
        Some(info) => Ok(info),
        // It may be asking something, so do not press anything.
        None => Err(format!("{agent}'s state is unknown. Try again.")),
    })
}

/// The current state of one Claude session, straight from disk.
pub fn lookup(pid: u32) -> Option<Info> {
    load(&folder()?.join(format!("{pid}.json")))
}

/// Claude rewrites the file in place, so a read can catch it half-written.
fn load(path: &Path) -> Option<Info> {
    for _ in 0..5 {
        match std::fs::read(path) {
            Ok(bytes) => {
                if let Ok(info) = serde_json::from_slice(&bytes) {
                    return Some(info);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

pub fn read() -> ByPid {
    read_after(&ByPid::new())
}

/// A file that cannot be read keeps the version in `last`.
fn read_after(last: &ByPid) -> ByPid {
    let Some(files) = folder().and_then(|f| std::fs::read_dir(f).ok()) else {
        return ByPid::new();
    };
    files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| {
            let known = || last.get(&p.file_stem()?.to_str()?.parse().ok()?).cloned();
            load(&p).or_else(known)
        })
        .filter(is_claude)
        .map(|i| (i.pid, i))
        .collect()
}

/// Claude can die without removing its file, and Windows reuses process ids.
fn is_claude(info: &Info) -> bool {
    image_name(info.pid).is_some_and(|n| is_claude_file(&n))
        && agents::created_ms(info.pid)
            .is_some_and(|made| info.started_at == 0 || made <= info.started_at + 1000)
}
/// An update renames the running program to `claude.exe.old.<number>`.
fn is_claude_file(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or_default();
    name.to_lowercase().starts_with("claude.exe")
}

fn image_name(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let (mut name, mut len) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        ok.then(|| String::from_utf16_lossy(&name[..len as usize]))
    }
}

/// A program on PATH, looked for in `usual` first.
pub fn find_program(name: &str, usual: Option<PathBuf>) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path: Vec<PathBuf> = std::env::split_paths(&path).map(|d| d.join(name)).collect();
    usual.into_iter().chain(on_path).find(|p| p.is_file())
}

/// A helper program that must not flash a console window.
pub fn hidden(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// Also follows Codex, if it is installed.
pub fn watch_all(repaint: Repaint) -> (Arc<Mutex<Snapshot>>, Arc<codex::Service>) {
    let shared = watch(repaint.clone());
    let service = codex::watch(&shared, repaint);
    (shared, service)
}

/// The running session with this id, as the agent itself gives it.
pub fn find<'a>(sessions: &'a Sessions, name: &str) -> Option<(Key, &'a Info)> {
    let codex = codex::parse_id(name).map(Key::Codex);
    let same = |(key, info): &(&Key, &Info)| {
        info.session_id.as_deref() == Some(name) || Some(**key) == codex
    };
    sessions.iter().find(same).map(|(key, info)| (*key, info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_itself_counts() {
        assert!(is_claude_file(r"C:\Users\me\.local\bin\claude.exe"));
        assert!(is_claude_file(r"C:\bin\Claude.exe.old.1767"));
        assert!(!is_claude_file(r"C:\work\claude\architect.exe"));
        // This process is alive, but it is not Claude.
        let me = Info {
            pid: std::process::id(),
            ..Default::default()
        };
        assert!(!is_claude(&me));
    }

    #[test]
    fn a_half_written_file_is_not_taken_as_no_question() {
        let path = std::env::temp_dir().join(format!("architect-reg-{}.json", std::process::id()));
        std::fs::write(&path, r#"{"pid":1,"stat"#).unwrap();
        let writer = {
            let path = path.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(15));
                std::fs::write(path, r#"{"pid":1,"status":"waiting"}"#).unwrap();
            })
        };
        // On a busy PC the rest can come too late. Then nothing is known, and
        // nothing may be typed.
        let seen = load(&path);
        assert!(seen.is_none_or(|i| i.is_waiting()));
        writer.join().unwrap();
        assert!(load(&path).is_some_and(|i| i.is_waiting()));
        std::fs::remove_file(&path).unwrap();
        assert!(guard("Claude", || None)().is_err());
    }

    #[test]
    fn agents_do_not_disturb_each_other() {
        let mut s = Snapshot::default();
        let claude = |k: &Key| matches!(k, Key::Claude(_));
        let codex = |k: &Key| matches!(k, Key::Codex(_));
        assert!(s.replace(claude, [(Key::Claude(1), Info::default())].into()));
        assert!(s.replace(codex, [(Key::Codex(2), Info::default())].into()));
        assert!(!s.replace(claude, [(Key::Claude(1), Info::default())].into()));
        assert!(s.replace(claude, Sessions::new()));
        assert_eq!(s.sessions.len(), 1);
    }
}
