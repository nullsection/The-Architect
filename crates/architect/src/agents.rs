//! What a session has started: its subagents, and other Claude sessions.
//!
//! Claude keeps a small undocumented file per subagent, at
//! `~/.claude/projects/<project>/<session id>/subagents/agent-<id>.meta.json`.
//! Anything missing or unreadable only leaves the agent out of the list.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::registry::{ByPid, Key};

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub id: String,
    /// The agent that started this one; none if the session did.
    pub parent: Option<String>,
    pub kind: String,
    pub description: String,
    pub model: String,
    pub running: bool,
    pub started: SystemTime,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Meta {
    agent_type: String,
    description: String,
    model: String,
    parent_agent_id: Option<String>,
    /// Cleared again when the agent is given more work.
    finished: bool,
}

/// Remembers what was read, so each poll touches only what changed.
#[derive(Default)]
pub struct Tracker {
    folders: HashMap<String, PathBuf>,
    files: HashMap<PathBuf, (SystemTime, Agent)>,
    parents: HashMap<u32, Option<u32>>,
}

impl Tracker {
    pub fn update(&mut self, claude: &Path, sessions: &mut ByPid) {
        self.parents.retain(|pid, _| sessions.contains_key(pid));
        if sessions.keys().any(|p| !self.parents.contains_key(p)) {
            // Looked up once, while the processes in between still exist.
            let processes = processes();
            for &pid in sessions.keys() {
                self.parents
                    .entry(pid)
                    .or_insert_with(|| ancestor(pid, &processes, |p| sessions.contains_key(&p)));
            }
        }
        for (pid, info) in sessions.iter_mut() {
            info.parent = self.parents.get(pid).copied().flatten().map(Key::Claude);
            let began = UNIX_EPOCH + Duration::from_millis(info.started_at);
            if let Some(id) = &info.session_id {
                info.agents = self.agents(&claude.join("projects"), id, began);
            }
        }
    }

    fn agents(&mut self, projects: &Path, session: &str, began: SystemTime) -> Vec<Agent> {
        if !self.folders.contains_key(session) {
            // The project folder's name depends on where the session began.
            let found = std::fs::read_dir(projects)
                .into_iter()
                .flatten()
                .flatten()
                .map(|p| p.path().join(session).join("subagents"))
                .find(|p| p.is_dir());
            let Some(found) = found else { return vec![] };
            self.folders.insert(session.into(), found);
        }
        let files = std::fs::read_dir(&self.folders[session]);
        let mut agents: Vec<Agent> = files
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|f| self.agent(&f, began))
            .collect();
        agents.sort_by(|a, b| (a.started, &a.id).cmp(&(b.started, &b.id)));
        agents
    }

    fn agent(&mut self, file: &std::fs::DirEntry, began: SystemTime) -> Option<Agent> {
        let name = file.file_name();
        let id = name.to_str()?.strip_prefix("agent-")?;
        let id = id.strip_suffix(".meta.json")?;
        let (path, about) = (file.path(), file.metadata().ok()?);
        let changed = about.modified().ok()?;
        if self
            .files
            .get(&path)
            .is_none_or(|(seen, _)| *seen != changed)
        {
            let bytes = std::fs::read(&path).ok();
            // While Claude is writing the file, the last good version stands.
            if let Some(meta) = bytes.and_then(|b| serde_json::from_slice::<Meta>(&b).ok()) {
                let agent = Agent {
                    id: id.into(),
                    parent: meta.parent_agent_id,
                    kind: meta.agent_type,
                    description: meta.description,
                    model: meta.model,
                    running: !meta.finished,
                    started: about.created().unwrap_or(changed),
                };
                self.files.insert(path.clone(), (changed, agent));
            }
        }
        let (seen, agent) = self.files.get(&path)?;
        let mut agent = agent.clone();
        // Left unfinished by an earlier process of a resumed session.
        agent.running &= *seen >= began;
        Some(agent)
    }
}

struct Process {
    parent: u32,
    name: String,
}

fn processes() -> HashMap<u32, Process> {
    let mut found = HashMap::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let process = Process {
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase(),
            };
            found.insert(entry.th32ProcessID, process);
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

/// The process that started this one, if it still runs.
pub fn parent(pid: u32) -> Option<u32> {
    let parent = processes().get(&pid)?.parent;
    (created(parent)? <= created(pid)?).then_some(parent)
}

/// The processes of this program that `pid` started itself.
pub fn children(pid: u32, program: &str) -> Vec<u32> {
    let Some(born) = created(pid) else {
        return Vec::new();
    };
    processes()
        .iter()
        .filter(|(_, p)| p.parent == pid && p.name == program)
        .map(|(id, _)| *id)
        .filter(|id| created(*id).is_some_and(|c| c >= born))
        .collect()
}

/// The session a process was started from, directly or not.
pub fn session_above(pid: u32, is_session: impl Fn(u32) -> bool) -> Option<u32> {
    ancestor(pid, &processes(), is_session)
}

/// The nearest session among a process's ancestors.
fn ancestor(
    pid: u32,
    processes: &HashMap<u32, Process>,
    is_session: impl Fn(u32) -> bool,
) -> Option<u32> {
    let (mut at, mut born) = (pid, created(pid)?);
    loop {
        let parent = processes.get(&at)?.parent;
        // Windows reuses ids: a parent younger than its child is a stranger.
        let earlier = created(parent).filter(|c| *c <= born)?;
        if is_session(parent) {
            return Some(parent);
        }
        // Sessions opened in The Architect are the user's, whoever started it.
        if parent == at || processes.get(&parent)?.name == "architect.exe" {
            return None;
        }
        (at, born) = (parent, earlier);
    }
}

/// When a process started, in milliseconds since 1970.
pub fn created_ms(pid: u32) -> Option<u64> {
    const FROM_1601: u64 = 11_644_473_600_000;
    (created(pid)? / 10_000).checked_sub(FROM_1601)
}

/// In Windows' units: 100 ns since 1601.
fn created(pid: u32) -> Option<u64> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [created, exited, kernel, user] = &mut times;
        let ok = GetProcessTimes(process, created, exited, kernel, user) != 0;
        CloseHandle(process);
        let t = times[0];
        ok.then_some((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Info;

    #[test]
    fn reads_agents_and_survives_bad_files() {
        let root = std::env::temp_dir().join(format!("architect-agents-{}", std::process::id()));
        let folder = root.join("projects/some-project/abc/subagents");
        std::fs::create_dir_all(&folder).unwrap();
        let write = |id: &str, text: &str| {
            std::fs::write(folder.join(format!("agent-{id}.meta.json")), text).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        };
        write(
            "one",
            r#"{"agentType":"Explore","description":"Outer","spawnDepth":1}"#,
        );
        write(
            "two",
            r#"{"agentType":"fork","parentAgentId":"one","finished":true}"#,
        );
        write("bad", "\0\0\0");
        std::fs::write(folder.join("agent-one.jsonl"), "{}").unwrap();

        let info = Info {
            session_id: Some("abc".into()),
            ..Default::default()
        };
        let mut sessions: ByPid = [(1, info)].into();
        let mut tracker = Tracker::default();
        tracker.update(&root, &mut sessions);
        let list = |s: &ByPid| -> Vec<(String, bool)> {
            let agents = s[&1].agents.iter();
            agents.map(|a| (a.id.clone(), a.running)).collect()
        };
        assert_eq!(
            list(&sessions),
            [("one".into(), true), ("two".into(), false)]
        );
        assert_eq!(sessions[&1].agents[1].parent.as_deref(), Some("one"));

        write("one", "{ half writ"); // keeps what it knew
        tracker.update(&root, &mut sessions);
        assert_eq!(sessions[&1].agents[0].description, "Outer");

        // The session was resumed later, so an unfinished agent is not running.
        let later = SystemTime::now() + Duration::from_secs(60);
        sessions.get_mut(&1).unwrap().started_at =
            later.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        tracker.update(&root, &mut sessions);
        assert!(!sessions[&1].agents[0].running);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn knows_when_a_process_started() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let mine = created_ms(std::process::id()).unwrap();
        assert!((0..600_000).contains(&(now.as_millis() as i64 - mine as i64)));
    }

    #[test]
    fn finds_the_session_that_started_a_process() {
        // This test, a shell it starts, and a program that shell starts.
        let mut shell = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 >nul"])
            .spawn()
            .unwrap();
        let me = std::process::id();
        let mut found = None;
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(50));
            let all = processes();
            let ping = all
                .iter()
                .find(|(_, p)| p.parent == shell.id() && p.name == "ping.exe");
            if let Some((&ping, _)) = ping {
                found = Some((ping, ancestor(ping, &all, |p| p == me)));
                break;
            }
        }
        let (ping, parent) = found.expect("ping did not start");
        let _ = std::process::Command::new("taskkill")
            .args(["/f", "/pid", &ping.to_string()])
            .output();
        let _ = shell.wait();
        assert_eq!(parent, Some(me));
    }
}
