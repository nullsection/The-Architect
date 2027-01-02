//! Opens, closes, reloads and remembers sessions.

use super::*;

impl Architect {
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

    pub(super) fn open(&mut self, kind: Kind, folder: &Path, launch: Launch) {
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
    pub(super) fn add(&mut self, kind: Kind, folder: &Path, launch: Launch) -> Result<u64, String> {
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

    /// Closes a session for good: it is not offered again.
    pub(super) fn close_and_forget(&mut self, id: u64) {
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
    pub(super) fn remember(&mut self, registry: &Sessions) {
        let open: Vec<(u64, SessionKey, bool)> = keys(&self.sessions, registry)
            .iter()
            .map(|(key, s)| (s.id, *key, s.unchecked))
            .collect();
        for (session, key, unchecked) in open {
            let unchecked = unchecked || self.unchecked.contains(&key);
            if let Some(info) = registry.get(&key) {
                self.note(session, key.kind() == Kind::Codex, info, unchecked);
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

    pub(super) fn note(&mut self, session: u64, codex: bool, info: &Info, unchecked: bool) {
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
    pub(super) fn reopenable(&self, registry: &Sessions) -> Vec<Recent> {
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

    pub(super) fn reopen(&mut self, recent: Recent) {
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

    pub(super) fn finish_reopening(&mut self) {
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

    pub(super) fn close(&mut self, id: u64) {
        self.sessions.retain(|s| s.id != id);
        self.conversations.remove(&id);
        self.display.remove(&id);
        self.unbriefed.remove(&id);
        self.call.take_if(|(with, _)| *with == id);
        if self.selected == Some(id) {
            self.selected = None;
            if let Some(next) = self.sessions.last().map(|s| s.id) {
                self.select(next);
            }
        }
    }

    pub(super) fn choose(&mut self, key: SessionKey, choice: Choice, registry: &Sessions) {
        let info = registry.get(&key);
        let session = keys(&self.sessions, registry).get(&key).map(|s| s.id);
        let session = self.sessions.iter().find(|s| Some(s.id) == session);
        let id = session.map(|s| s.id);
        let is_codex = key.kind() == Kind::Codex;
        match choice {
            Choice::Disconnect => id.into_iter().for_each(|id| self.close(id)),
            Choice::Call => id.into_iter().for_each(|id| self.start_call(id, key)),
            Choice::HangUp => id.into_iter().for_each(|id| self.hang_up(id, key)),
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
                    let worked = result.is_ok();
                    if worked {
                        let text = "Reloaded. Codex uses it from your next message.";
                        *lock(&notice) = Some((Instant::now(), text));
                    }
                    *lock(&problem) = result.err();
                    repaint();
                    if worked {
                        std::thread::sleep(NOTICE);
                        repaint(); // it is old now
                    }
                });
            }
            Choice::Reload if session.is_some_and(|s| !s.is_mirrored()) => self.leave(key, true),
            Choice::Reload => self.confirm = Some(Confirm::Leave(key, true)),
        }
    }

    /// Has Claude exit by itself, wherever it runs.
    pub(super) fn leave(&mut self, key: SessionKey, reload: bool) {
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
            return self.mirror(pid, &folder, Some(reload));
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

    pub(super) fn finish_leaving(&mut self) {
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

    /// Opens a Claude that is already running. That can take a second, so the
    /// window goes on meanwhile. Then it may be asked to exit, or reload.
    pub(super) fn mirror(&mut self, pid: u32, folder: &Path, leave: Option<bool>) {
        if self.connecting.iter().any(|c| c.pid == pid) {
            return;
        }
        let (id, folder) = (self.next_id, folder.to_owned());
        self.next_id += 1;
        let (tx, done) = channel();
        let repaint = self.repaint.clone();
        std::thread::spawn(move || {
            let attached = Session::attach(id, pid, &folder, FIRST_SIZE, repaint.clone());
            let session =
                attached.unwrap_or_else(|| Session::mirror(id, pid, &folder, repaint.clone()));
            let _ = tx.send(session);
            repaint();
        });
        self.connecting.push(Connecting { pid, leave, done });
    }

    pub(super) fn finish_connecting(&mut self) {
        let mut ready = Vec::new();
        self.connecting.retain(|c| match c.done.try_recv() {
            Ok(session) => {
                ready.push((c.pid, c.leave, session));
                false
            }
            Err(e) => e == TryRecvError::Empty,
        });
        for (pid, leave, session) in ready {
            match session {
                Ok(session) => {
                    let id = session.id;
                    self.sessions.push(session);
                    self.select(id);
                    self.message = None;
                    if let Some(reload) = leave {
                        self.leave(SessionKey::Claude(pid), reload);
                    }
                }
                Err(e) => self.message = Some(e),
            }
        }
    }

    pub(super) fn pick_folder(&mut self, kind: Kind, unchecked: bool) {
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

    pub(super) fn start_chat(&mut self, kind: Kind, unchecked: bool) {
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
}

/// Where chats without a project run, as an agent always needs a folder. They
/// share one, so each agent asks only once whether to trust it. Not the Temp
/// folder: that is cleaned up, and other programs write there.
pub(super) fn chat_folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Architect\Chat"))
}
