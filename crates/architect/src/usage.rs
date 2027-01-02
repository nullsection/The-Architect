//! How much of the agents' limits is used, and how hard Claude thinks.
//!
//! Claude Code gives this to the user's status line command, so The Architect
//! sets `architect.exe --status` as that command for the sessions it starts,
//! unless the user has one of their own. It saves the numbers in a file that
//! every window reads. Codex's service is asked. No sign-in file is read.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

use crate::board::now;
use crate::session::{lock, Repaint};
use crate::{codex, registry};

pub const ARGUMENT: &str = "--status";
/// Codex asks its server each time.
const ASK_CODEX: Duration = Duration::from_secs(120);
/// After this, a lower number is believed too: the user may have signed in
/// with another account.
const STALE: u64 = 10 * 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    /// The period it covers, such as "5 h" or "week".
    pub name: String,
    /// In percent.
    pub used: f64,
    /// When it starts again, in seconds since 1970. Zero if unknown.
    pub resets_at: u64,
    /// When this was learned, in milliseconds since 1970.
    pub seen: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Usage {
    pub claude: Vec<Limit>,
    pub codex: Vec<Limit>,
    #[serde(skip)]
    pub efforts: Efforts,
}

/// The effort level of Claude sessions, such as "high", by session id, and
/// when it was set.
type Efforts = HashMap<String, (String, u64)>;
const MAX_EFFORTS: usize = 50;

fn file(name: &str) -> Option<PathBuf> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(local.join("Architect").join(name))
}
const LIMITS: &str = "usage.json";
const EFFORTS: &str = "effort.json";

/// What Claude runs for its status line. Prints nothing, so none is shown.
pub fn run() -> i32 {
    let mut text = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut text);
    let status: Value = serde_json::from_slice(&text).unwrap_or_default();
    let new = claude_limits(&status, now());
    if !new.is_empty() {
        change(LIMITS, |old| merge(old, new));
    }
    change(EFFORTS, |old| note_effort(old, &status, now()));
    0
}

fn change<T: Clone + Default + PartialEq + Serialize + DeserializeOwned>(
    name: &str,
    with: impl FnOnce(T) -> T,
) {
    let Some(file) = file(name) else { return };
    let old: T = load(&file);
    let new = with(old.clone());
    if new != old {
        // Replaced in one step, as several sessions may do this at once.
        let own = file.with_extension(std::process::id().to_string());
        let text = serde_json::to_vec(&new).unwrap_or_default();
        if std::fs::write(&own, text).is_err() || std::fs::rename(&own, &file).is_err() {
            let _ = std::fs::remove_file(&own);
        }
    }
}

fn load<T: Default + DeserializeOwned>(file: &Path) -> T {
    let bytes = std::fs::read(file).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn note_effort(mut known: Efforts, status: &Value, now: u64) -> Efforts {
    let (id, level) = (&status["session_id"], &status["effort"]["level"]);
    let (Some(id), Some(level)) = (id.as_str(), level.as_str()) else {
        return known;
    };
    if known.get(id).is_none_or(|(old, _)| old != level) {
        known.insert(id.into(), (level.into(), now));
    }
    while known.len() > MAX_EFFORTS {
        let oldest = known.iter().min_by_key(|(_, (_, at))| *at);
        let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
            break;
        };
        known.remove(&oldest);
    }
    known
}

fn claude_limits(status: &Value, seen: u64) -> Vec<Limit> {
    let names = [
        ("five_hour", "5 h"),
        ("seven_day", "week"),
        ("spend_limit", "spend"),
    ];
    let limit = |(field, name): (&str, &str)| {
        let limit = &status["rate_limits"][field];
        Some(Limit {
            name: name.into(),
            used: limit["used_percentage"].as_f64()?,
            resets_at: limit["resets_at"].as_f64().unwrap_or(0.0) as u64,
            seen,
        })
    };
    names.into_iter().filter_map(limit).collect()
}

/// A session that was idle for long still reports what it last heard, so
/// within one period the higher number is the newer one.
fn merge(mut known: Vec<Limit>, new: Vec<Limit>) -> Vec<Limit> {
    for limit in new {
        match known.iter_mut().find(|k| k.name == limit.name) {
            Some(old) => {
                let newer = (limit.resets_at, limit.used) >= (old.resets_at, old.used)
                    || limit.resets_at == 0;
                if newer || limit.seen > old.seen + STALE {
                    *old = limit;
                }
            }
            None => known.push(limit),
        }
    }
    known
}

fn codex_limits(answer: &Value, seen: u64) -> Vec<Limit> {
    let limit = |window: &Value| {
        let minutes = window["windowDurationMins"].as_u64().unwrap_or(0);
        Some(Limit {
            name: match minutes {
                0 => "limit".into(),
                10080 => "week".into(),
                m if m % 1440 == 0 => format!("{} days", m / 1440),
                m => format!("{} h", m.div_ceil(60)),
            },
            used: window["usedPercent"].as_f64()?,
            resets_at: window["resetsAt"].as_u64().unwrap_or(0),
            seen,
        })
    };
    let limits = &answer["rateLimits"];
    ["primary", "secondary"]
        .into_iter()
        .filter_map(|w| limit(&limits[w]))
        .collect()
}

/// Leaves out periods that are over. Nothing is known about the next one yet.
fn current(mut limits: Vec<Limit>) -> Vec<Limit> {
    let now = now() / 1000;
    limits.retain(|l| l.resets_at == 0 || l.resets_at > now);
    limits
}

pub fn watch(repaint: Repaint) -> Arc<Mutex<Usage>> {
    let shared = Arc::new(Mutex::new(Usage::default()));
    if cfg!(test) {
        return shared;
    }
    let weak = Arc::downgrade(&shared);
    std::thread::spawn(move || {
        let mut codex = Vec::new();
        let mut asked: Option<Instant> = None;
        while let Some(shared) = weak.upgrade() {
            if asked.is_none_or(|a| a.elapsed() > ASK_CODEX) {
                // Its last answer stands if its service is not running now.
                if let Ok(answer) = codex::limits() {
                    codex = codex_limits(&answer, now());
                }
                asked = Some(Instant::now());
            }
            let found = Usage {
                claude: current(file(LIMITS).map(|f| load(&f)).unwrap_or_default()),
                codex: current(codex.clone()),
                efforts: file(EFFORTS).map(|f| load(&f)).unwrap_or_default(),
            };
            if std::mem::replace(&mut *lock(&shared), found.clone()) != found {
                repaint();
            }
            drop(shared);
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    shared
}

/// The setting that makes Claude run `architect.exe --status`, for a session in
/// this folder. `None` if the user has a status line, which this would replace.
pub fn status_line(exe: &Path, folder: &Path) -> Option<Value> {
    let files = [
        registry::root()?.join("settings.json"),
        folder.join(r".claude\settings.json"),
        folder.join(r".claude\settings.local.json"),
    ];
    let has_one = |file: &PathBuf| {
        let settings = std::fs::read(file).unwrap_or_default();
        let settings: Value = serde_json::from_slice(&settings).unwrap_or_default();
        !settings["statusLine"].is_null()
    };
    if files.iter().any(has_one) {
        return None;
    }
    Some(json!({"type": "command", "command": format!("{} {ARGUMENT}", plain(exe)?)}))
}

/// Claude runs the command in Git Bash or PowerShell, which quote programs
/// differently. A path without spaces and backslashes works in both.
fn plain(exe: &Path) -> Option<String> {
    let mut path = exe.to_str()?.to_owned();
    let simple = |p: &str| {
        p.chars()
            .all(|c| c.is_alphanumeric() || r":\/._-~".contains(c))
    };
    if !simple(&path) {
        let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let mut short = [0u16; 1024];
        let len = unsafe { GetShortPathNameW(wide.as_ptr(), short.as_mut_ptr(), 1024) } as usize;
        path = String::from_utf16_lossy(short.get(..len)?);
    }
    (simple(&path) && !path.is_empty()).then(|| path.replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_the_effort_of_sessions() {
        let status = |id: usize, level: &str| json!({"session_id": id.to_string(), "effort": {"level": level}});
        let mut all = Efforts::new();
        for i in 0..60 {
            all = note_effort(all, &status(i, "high"), i as u64);
        }
        all = note_effort(all, &status(59, "max"), 100);
        assert_eq!((all.len(), all["59"].0.as_str()), (MAX_EFFORTS, "max"));
        assert!(!all.contains_key("0"), "the oldest goes first");
        // Some models have no levels.
        assert_eq!(
            note_effort(all.clone(), &json!({"session_id": "1"}), 101),
            all
        );
    }

    #[test]
    fn reads_both_agents() {
        let status = json!({"rate_limits": {
            "five_hour": {"used_percentage": 23.5, "resets_at": 1900000000},
            "seven_day": {"used_percentage": 41, "resets_at": 1900500000}}});
        let claude = claude_limits(&status, 1);
        let shown: Vec<_> = claude.iter().map(|l| (&*l.name, l.used)).collect();
        assert_eq!(shown, [("5 h", 23.5), ("week", 41.0)]);
        assert!(claude_limits(&json!({"model": {}}), 1).is_empty());

        let answer = json!({"rateLimits": {
            "primary": {"usedPercent": 7, "windowDurationMins": 300, "resetsAt": 1900000000},
            "secondary": null}});
        let codex = codex_limits(&answer, 1);
        assert_eq!(
            (&*codex[0].name, codex[0].used, codex.len()),
            ("5 h", 7.0, 1)
        );
    }

    #[test]
    fn an_idle_session_does_not_turn_it_back() {
        let limit = |used, resets_at, seen| Limit {
            name: "5 h".into(),
            used,
            resets_at,
            seen,
        };
        let after =
            |old: &Limit, new: &Limit| merge(vec![old.clone()], vec![new.clone()]).remove(0);
        let known = limit(50.0, 100, 1000);
        let lower = limit(20.0, 100, 2000);
        assert_eq!(after(&known, &lower), known);
        assert_eq!(after(&known, &limit(20.0, 90, 2000)), known);
        let next = limit(1.0, 200, 2000);
        assert_eq!(after(&known, &next), next);
        let much_later = limit(20.0, 100, 1000 + STALE + 1);
        assert_eq!(after(&known, &much_later), much_later);
    }

    #[test]
    fn the_command_works_in_any_shell() {
        let plain = plain(Path::new(r"C:\Tools\architect.exe")).unwrap();
        assert_eq!(plain, "C:/Tools/architect.exe");
        assert_eq!(super::plain(Path::new(r"C:\no such\a & b.exe")), None);
    }
}
