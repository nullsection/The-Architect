//! The list of sessions, with their names, agents and what they have used up.

use eframe::egui::{pos2, Align2, FontId, Rect, Role, TextStyle, WidgetInfo};

use super::*;

impl Architect {
    /// How much is left, at the bottom of the session list.
    fn usage_bars(&self, ui: &mut Ui) {
        let usage = lock(&self.usage).clone();
        if usage.claude.is_empty() && usage.codex.is_empty() {
            return;
        }
        let theme = theme::current();
        ui.spacing_mut().item_spacing.y = 0.0;
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, theme.raised(0.12));
        ui.add_space(8.0);
        heading(ui, "Usage left", None, None);
        for (agent, limits) in [("Claude", &usage.claude), ("Codex", &usage.codex)] {
            for (i, limit) in limits.iter().take(2).enumerate() {
                let left = (100.0 - limit.used).clamp(0.0, 100.0) as f32;
                let color = match left {
                    ..10.0 => theme.red(),
                    ..25.0 => theme.amber(),
                    _ => theme.raised(0.55),
                };
                let size = vec2(ui.available_width(), 20.0);
                let (row, response) = ui.allocate_exact_size(size, Sense::hover());
                let (painter, middle) = (ui.painter(), row.center().y);
                let write = |x: f32, align, text: String, color| {
                    painter.text(pos2(x, middle), align, text, list_font(12.0), color);
                };
                if i == 0 {
                    let x = row.left() + 4.0;
                    write(x, Align2::LEFT_CENTER, agent.into(), theme.foreground());
                }
                let period = row.left() + 52.0;
                write(
                    period,
                    Align2::LEFT_CENTER,
                    limit.name.clone(),
                    theme.muted(),
                );
                let end = row.right() - 4.0;
                write(
                    end,
                    Align2::RIGHT_CENTER,
                    format!("{left:.0}%"),
                    theme.foreground(),
                );
                let bar = Rect::from_min_max(
                    pos2(row.left() + 98.0, middle - 2.0),
                    pos2(row.right() - 42.0, middle + 2.0),
                );
                painter.rect_filled(bar, 2.0, theme.raised(0.14));
                let filled = bar.with_max_x(bar.left() + bar.width() * left / 100.0);
                painter.rect_filled(filled, 2.0, color);
                let resets = (limit.resets_at * 1000).saturating_sub(crate::board::now());
                let again = match limit.resets_at {
                    0 => String::new(),
                    _ => format!(" It starts again in {}.", in_words(resets / 60_000)),
                };
                let whole = format!(
                    "{agent}: {left:.0}% of the {} limit is left.{again}",
                    limit.name
                );
                is_read_as(&response, Role::Label, &whole);
                response.on_hover_text(whole);
            }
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
        for (style, size) in [
            (TextStyle::Body, 13.0),
            (TextStyle::Button, 13.0),
            (TextStyle::Small, 11.5),
        ] {
            ui.style_mut().text_styles.insert(style, list_font(size));
        }
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            ui.add_space(4.0);
            ui.label(RichText::new("Sessions").font(strong_font(16.0)).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(self.picker.is_none(), |ui| {
                    let new = Button::new("+  New").min_size(vec2(62.0, 26.0));
                    egui::containers::menu::MenuButton::from_button(new).ui(ui, |ui| {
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
                if gear(ui).on_hover_text("Settings").clicked() {
                    self.settings = Some(Settings::default());
                }
            });
        });
        ui.add_space(8.0);

        if !self.unseen.is_empty() {
            let count = self.unseen.len();
            let verb = if count == 1 { "waits" } else { "wait" };
            let text = RichText::new(format!("{count} {verb} for you (F8)")).color(theme.accent());
            let fill = theme.panel().lerp_to_gamma(theme.accent(), 0.14);
            let size = vec2(ui.available_width(), 28.0);
            let go = ui.add(Button::new(text).fill(fill).min_size(size));
            if go.on_hover_text("Go to the next one").clicked() {
                self.next_unseen();
            }
            ui.add_space(4.0);
        }

        egui::Panel::bottom("usage")
            .show_separator_line(false)
            .frame(Frame::NONE)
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
                    let detail = format!("{folder}{place}");
                    let path = info.map_or("", |i| &i.cwd);
                    let selected = session.is_some_and(|s| self.selected == Some(s.id));
                    let unchecked = self.unchecked.contains(&key);
                    let looks = Row {
                        title: &title,
                        detail: &detail,
                        // Ready is the usual state, and its dot says so.
                        status: Some(status).filter(|s| !matches!(*s, "ready" | "running")),
                        dot,
                        selected,
                        unchecked,
                    };
                    let row = session_row(ui, &line, looks).on_hover_ui(|ui| {
                        ui.strong(&title);
                        ui.label(format!("{agent}, {status}{place}"));
                        if !path.is_empty() {
                            ui.weak(path);
                        }
                    });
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
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    ui.label(RichText::new("No sessions open").color(theme.muted()));
                });
            }
            let others: Vec<SessionKey> = registry
                .iter()
                .filter(|(_, i)| !i.blank)
                .map(|(key, _)| *key)
                .filter(is_root)
                .filter(|key| !open.contains_key(key) && !self.closed.contains(key))
                .collect();
            if !others.is_empty() {
                section(ui, "Running elsewhere").on_hover_text("Click one to see it, type into it and talk to it");
                by_agent(ui, &others, |key| key.kind(), |ui, key| show(ui, *key));
            }
            if !earlier.is_empty() {
                section(ui, "Reopen").on_hover_text("Conversations you had open here. Click one to continue it");
            }
            let kind = |recent: &Recent| match recent.codex {
                true => Kind::Codex,
                false => Kind::Claude,
            };
            by_agent(ui, &earlier, kind, |ui, recent| {
                let folder = folder_name(&recent.folder);
                let own = self.saved.names.get(&recent.id).or(recent.name.as_ref());
                let title = own.unwrap_or(&folder);
                let status = match self.reopening.iter().any(|(r, _)| r.id == recent.id) {
                    true => Some("opening…"),
                    false => None,
                };
                for line in tree::lines(SessionKey::default(), &registry, &self.expanded) {
                    let looks = Row {
                        title,
                        detail: &folder,
                        status,
                        dot: theme.raised(0.35),
                        selected: false,
                        unchecked: recent.unchecked,
                    };
                    let row = session_row(ui, &line, looks).on_hover_ui(|ui| {
                        ui.strong(title);
                        let status = status.unwrap_or("not running");
                        ui.label(format!("{}, {status}", kind(recent).name()));
                        ui.weak(recent.folder.to_string_lossy());
                    });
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

fn list_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(LIST.into()))
}
fn strong_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(LIST_STRONG.into()))
}

/// Tells screen readers what something is that is only painted.
fn is_read_as(response: &egui::Response, what: Role, text: &str) {
    response.widget_info(|| WidgetInfo::labeled(what, true, text));
}

/// The button for the settings. Drawn, as the character is a coloured picture
/// that does not follow the theme.
fn gear(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    is_read_as(&response, Role::Button, "Settings");
    let theme = theme::current();
    let lit = response.hovered() || response.has_focus();
    let color = match lit {
        true => theme.foreground(),
        false => theme.muted(),
    };
    let (painter, at) = (ui.painter(), rect.center());
    if lit {
        painter.rect_filled(rect, 6.0, theme.raised(0.1));
    }
    painter.circle_stroke(at, 4.6, Stroke::new(1.5, color));
    painter.circle_filled(at, 1.5, color);
    for i in 0..8 {
        let way = egui::Vec2::angled(std::f32::consts::TAU * (i as f32 + 0.5) / 8.0);
        painter.line_segment([at + way * 4.8, at + way * 7.2], Stroke::new(2.2, color));
    }
    response
}

/// Begins a part of the list, below a line.
fn section(ui: &mut Ui, title: &str) -> egui::Response {
    let theme = theme::current();
    ui.add_space(10.0);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    is_read_as(&response, Role::Label, title);
    let line = Rect::from_min_size(rect.min, vec2(rect.width(), 1.0));
    ui.painter().rect_filled(line, 0.0, theme.raised(0.12));
    ui.painter().text(
        rect.left_bottom() + vec2(4.0, -2.0),
        Align2::LEFT_BOTTOM,
        title,
        strong_font(12.5),
        theme.foreground(),
    );
    response
}

/// A small heading, with an agent's mark and a number at the end.
fn heading(ui: &mut Ui, text: &str, agent: Option<Kind>, count: Option<usize>) {
    let theme = theme::current();
    let size = vec2(ui.available_width(), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let read = count.map_or(text.into(), |n| format!("{text} ({n})"));
    is_read_as(&response, Role::Label, &read);
    let (painter, middle) = (ui.painter(), rect.center().y);
    let mut x = rect.left() + 4.0;
    if let Some(agent) = agent {
        mark(painter, pos2(x + 8.0, middle), agent, theme.muted());
        x += 22.0;
    }
    let font = strong_font(12.0);
    let (at, color) = (pos2(x, middle), theme.muted());
    painter.text(at, Align2::LEFT_CENTER, text, font, color);
    if let Some(count) = count {
        let at = pos2(rect.right() - 8.0, middle);
        painter.text(at, Align2::RIGHT_CENTER, count, list_font(12.0), color);
    }
}

/// Tells the agents apart at a glance: a spark, and a prompt.
fn mark(painter: &egui::Painter, at: egui::Pos2, agent: Kind, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    match agent {
        Kind::Claude => {
            for i in 0..8 {
                let way = egui::Vec2::angled(std::f32::consts::TAU * i as f32 / 8.0);
                painter.line_segment([at + way * 1.6, at + way * 5.5], stroke);
            }
        }
        Kind::Codex => {
            let frame = Rect::from_center_size(at, vec2(12.0, 11.0));
            painter.rect_stroke(frame, 2.5, Stroke::new(1.2, color), StrokeKind::Inside);
            let arrow = [vec2(-3.0, -2.2), vec2(-0.8, 0.0), vec2(-3.0, 2.2)];
            painter.line(arrow.map(|v| at + v).to_vec(), Stroke::new(1.2, color));
            painter.line_segment([at + vec2(0.6, 2.2), at + vec2(3.2, 2.2)], stroke);
        }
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
        heading(ui, agent.name(), Some(agent), Some(count));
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
    let response = ui.put(rect.shrink2(vec2(0.0, 7.0)), field);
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

struct Row<'a> {
    title: &'a str,
    detail: &'a str,
    /// Shown at the end, in the colour of the dot.
    status: Option<&'a str>,
    dot: Color32,
    selected: bool,
    unchecked: bool,
}

fn session_row(ui: &mut Ui, line: &Line, row: Row) -> egui::Response {
    let theme = theme::current();
    let (rect, response) = line.show(ui, SESSION_HEIGHT, row.dot, row.selected);
    let inside = rect.with_max_x(rect.right() - 8.0);
    let mut half = |from: f32, to: f32, add: &mut dyn FnMut(&mut Ui)| {
        let y = rect.top() + from..=rect.top() + to;
        let area = Rect::from_x_y_ranges(inside.x_range(), y);
        let layout = Layout::right_to_left(Align::Center);
        add(&mut ui.new_child(egui::UiBuilder::new().max_rect(area).layout(layout)));
    };
    // What is at the end comes first, and the name gets the room that is left.
    let text = |ui: &mut Ui, text: RichText| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(text).truncate().selectable(false));
        });
    };
    half(5.0, 24.0, &mut |ui| {
        if let Some(status) = row.status {
            let status = RichText::new(status).small().color(row.dot);
            ui.add(egui::Label::new(status).selectable(false));
        }
        let title = RichText::new(row.title).font(strong_font(13.0)).strong();
        text(ui, title);
    });
    half(23.0, 39.0, &mut |ui| {
        if row.unchecked {
            let mark = RichText::new("No checks").small().color(theme.red());
            ui.add(egui::Label::new(mark).selectable(false));
        }
        text(ui, RichText::new(row.detail).small().color(theme.muted()));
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
    let text = RichText::new(name).size(12.5);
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
    let text = RichText::new(text).small().weak();
    let response = small_row(ui, line, text, Color32::TRANSPARENT);
    let at = pos2(line.dot(response.rect), response.rect.center().y);
    let arrow = match open {
        true => [vec2(-3.5, -1.5), vec2(0.0, 2.0), vec2(3.5, -1.5)],
        false => [vec2(-1.5, -3.5), vec2(2.0, 0.0), vec2(-1.5, 3.5)],
    };
    let stroke = Stroke::new(1.3, theme.muted());
    ui.painter().line(arrow.map(|v| at + v).to_vec(), stroke);
    response
}
