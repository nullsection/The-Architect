//! The display beside the terminal, and the changes that are shown on it.

use super::*;

impl Architect {
    /// Puts what changed in the selected session's folder on the display.
    pub(super) fn show_changes(&mut self) {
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
    pub(super) fn refresh_changes(&mut self, key: SessionKey, info: &Info) {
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

    pub(super) fn finish_changes(&mut self, registry: &Sessions) {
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

    /// The selected session's items, or all of them. Newest first.
    pub(super) fn items(&self, all: bool) -> Vec<Arc<crate::board::Item>> {
        let sessions = lock(&self.registry).sessions.clone();
        let key = self.current().map(|s| s.key(&sessions));
        let ours = |i: &&Arc<crate::board::Item>| {
            all || key.is_some_and(|k| i.belongs_to(k, sessions.get(&k)))
        };
        lock(&self.board).items().filter(ours).cloned().collect()
    }

    /// Open once there is something to see, unless the user closed it.
    pub(super) fn shows_display(&self) -> bool {
        let chosen = self.selected.and_then(|id| self.display.get(&id));
        chosen
            .copied()
            .unwrap_or_else(|| !self.items(false).is_empty())
    }

    pub(super) fn display(&mut self, ui: &mut Ui) {
        let items = self.items(self.panel.all);
        let problem = lock(&self.board).problem.clone();
        let reply = self.panel.show(ui, &items, problem.as_deref());
        self.saved.look = self.panel.chosen_look;
        lock(&self.board).look = self.saved.look;
        if let Some(reply) = reply {
            self.reply(reply);
        }
    }

    /// Passes a note about an item on: typed into the agent's session if that
    /// is open here, and always as an event that programs can read.
    pub(super) fn reply(&mut self, reply: Reply) {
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
}
