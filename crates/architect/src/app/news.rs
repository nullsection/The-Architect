//! Tells the user what sessions did while they looked elsewhere.

use super::*;

impl Architect {
    /// Reports what sessions did, and calls the user to the ones open here.
    pub(super) fn notice(&mut self, registry: &Sessions, in_front: bool, ctx: &egui::Context) {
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
            let agent = key.kind().name();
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
    pub(super) fn next_unseen(&mut self) {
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
}
