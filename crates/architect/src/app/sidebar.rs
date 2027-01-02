//! The list of sessions, with their names, agents and what they have used up.

use super::*;

impl Architect {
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

    pub(super) fn set_name(&mut self, key: SessionKey, name: &str) {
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

    pub(super) fn sidebar(&mut self, ui: &mut Ui) {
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
                        (None, key) => key.kind().name(),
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
                        let own_call = session.is_some_and(|s| self.call_with() == Some(s.id));
                        let on_call = own_call || (session.is_some() && self.is_called(key));
                        let why_not = match self.call.is_some() {
                            true => Some("You are on a call already"),
                            false => self.cannot_call(session),
                        };
                        let choices = [
                            (
                                "Reload",
                                Choice::Reload,
                                free && !ended,
                                "Picks up new skills and MCP servers. The conversation continues.",
                                busy,
                            ),
                            match on_call {
                                true => (
                                    "Hang up",
                                    Choice::HangUp,
                                    true,
                                    "Ends the voice call.",
                                    "",
                                ),
                                false => (
                                    "Call",
                                    Choice::Call,
                                    why_not.is_none(),
                                    "Talk with Claude out loud, through your microphone and speaker.",
                                    why_not.unwrap_or_default(),
                                ),
                            },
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
                by_agent(ui, &others, |key| key.kind(), |ui, key| show(ui, *key));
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
                (None, SessionKey::Claude(pid)) => self.mirror(pid, Path::new(cwd), None),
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
}

fn in_words(minutes: u64) -> String {
    match minutes {
        0..=1 => "a minute".into(),
        2..=119 => format!("{minutes} minutes"),
        120..=2879 => format!("{} hours", minutes / 60),
        _ => format!("{} days", minutes / 1440),
    }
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
