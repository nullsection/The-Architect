//! The bar at the bottom: the microphone, and what became of what was said.

use super::*;

impl Architect {
    pub(super) fn talk_state(&self) -> Option<Talk> {
        self.talk.as_ref().map(|(_, t)| lock(t).clone())
    }

    /// Why the selected session cannot take voice right now.
    pub(super) fn blocked(&self) -> Option<String> {
        let Some(s) = self.current() else {
            return Some("Open a session to talk".into());
        };
        if s.exited() {
            return Some("This session has ended".into());
        }
        if s.hook() == Hook::Pending {
            return Some("Starting…".into());
        }
        if self.voice_is_off() {
            return Some("Voice is off".into());
        }
        // Typing would act on an open question.
        let (registry, agent) = (lock(&self.registry), s.kind.name());
        match registry.sessions.get(&s.key(&registry.sessions)) {
            None => Some(format!("Waiting for {agent}'s prompt")),
            Some(i) if i.is_waiting() => Some(format!("Answer {agent}'s question first")),
            Some(_) => None,
        }
    }

    /// The Architect turns voice on for the sessions it starts. Others follow the
    /// user's own Claude settings.
    pub(super) fn voice_is_off(&self) -> bool {
        self.current()
            .is_some_and(|s| s.is_mirrored() && !s.exited())
            && !lock(&self.registry).voice_hold
    }

    pub(super) fn turn_on_voice(&mut self) {
        let Some(s) = self.current() else { return };
        let (guard, input, read) = (s.guard(&self.codex), s.input.clone(), s.prompt_reader());
        let prepare = s.voice_preparer();
        let (problem, repaint) = (self.command_problem.clone(), self.repaint.clone());
        *lock(&problem) = None;
        std::thread::spawn(move || {
            // Hook first: the command makes Claude load its audio module.
            let done = prepare().and_then(|_| voice::command(&guard, &input, &read, "/voice hold"));
            *lock(&problem) = done.err();
            repaint();
        });
        self.message = None;
        self.focus_terminal = true;
    }

    fn start_talking(&mut self) {
        if self.mic.is_some()
            || self.talk_state().is_some_and(|t| t.is_active())
            || self.blocked().is_some()
        {
            return;
        }
        let Some(s) = self.current() else { return };
        let send = self.saved.send_on_release;
        let (id, target) = (s.id, s.voice(&self.codex));
        let (mic, samples) = Mic::open(self.saved.microphone.clone(), self.repaint.clone());
        self.mic = Some(mic);
        self.message = None;
        *lock(&self.command_problem) = None;
        let talk = voice::speak(target, samples, send, self.repaint.clone());
        self.talk = Some((id, talk));
    }

    /// Presses Enter in the selected session, unless a question has opened.
    pub(super) fn send(&mut self) {
        let Some(s) = self.current() else { return };
        let (guard, input) = (s.guard(&self.codex), s.input.clone());
        let (problem, repaint) = (self.command_problem.clone(), self.repaint.clone());
        *lock(&problem) = None;
        std::thread::spawn(move || {
            *lock(&problem) = voice::press_enter(&input, &guard).err();
            repaint();
        });
    }

    pub(super) fn voice_bar(&mut self, ui: &mut Ui) {
        let blocked = self.blocked();
        let talking = self.mic.is_some();
        ui.horizontal(|ui| {
            let theme = theme::current();
            let label = if talking {
                "● Listening".into()
            } else {
                format!("Hold to talk ({})", talk_key::label(self.saved.talk_key))
            };
            let mut button = Button::new(RichText::new(label).strong())
                .min_size(vec2(150.0, 30.0))
                .sense(Sense::click_and_drag());
            if talking {
                button = button.fill(theme.background().lerp_to_gamma(theme.red(), 0.4));
            }
            let button = ui.add_enabled(blocked.is_none() || talking, button);
            // A key press in the window counts only while it stays down.
            let held = button.is_pointer_button_down_on()
                || ui.input(|i| talk_key::is_down(self.saved.talk_key, i, self.held));
            let held = held && !self.is_busy();
            if held && !self.held {
                self.start_talking();
            } else if !held {
                if let Some(mic) = self.mic.take() {
                    self.message = mic.error();
                    self.focus_terminal = true;
                }
            }
            self.held = held;

            let level = self.mic.as_ref().map_or(0.0, Mic::level);
            let (rect, _) = ui.allocate_exact_size(vec2(90.0, 6.0), Sense::hover());
            ui.painter().rect_filled(rect, 3.0, theme.raised(0.2));
            ui.painter().rect_filled(
                rect.with_max_x(rect.left() + rect.width() * level.sqrt()),
                3.0,
                theme.green(),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let send = ui.add_enabled(
                    blocked.is_none() && !talking,
                    Button::new("Send").min_size(vec2(64.0, 30.0)),
                );
                if send
                    .on_hover_text("Press Enter in the selected session")
                    .clicked()
                {
                    self.send();
                    self.focus_terminal = true;
                }
                if self.voice_is_off() {
                    let on = ui.button("Turn on voice").on_hover_text(
                        "Types /voice hold into this session. Claude saves it for all your sessions.",
                    );
                    if on.clicked() {
                        self.turn_on_voice();
                    }
                }
                let (count, open) = (self.items(false).len(), self.shows_display());
                let label = if count == 0 { "Display".into() } else { format!("Display ({count})") };
                let display = ui.selectable_label(open, label).on_hover_text("Images, code and other things agents show");
                if let Some(id) = self.selected.filter(|_| display.clicked()) {
                    self.display.insert(id, !open);
                }
                let changes = ui.add_enabled(self.selected.is_some(), Button::new("Changes"));
                if changes
                    .on_hover_text("What is not committed in this session's folder")
                    .clicked()
                {
                    self.show_changes();
                }
                self.microphone_menu(ui);
                ui.checkbox(&mut self.saved.send_on_release, "Send on release")
                    .on_hover_text(
                        "Send as soon as your words are in the prompt. Turn off to check them first.",
                    );
                let (color, text) = self.voice_status(blocked);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
                });
            });
        });
    }

    fn voice_status(&self, blocked: Option<String>) -> (Color32, String) {
        let theme = theme::current();
        if let Some(e) = self
            .mic
            .as_ref()
            .and_then(Mic::error)
            .or(self.message.clone())
            .or(lock(&self.command_problem).clone())
        {
            return (theme.red(), e);
        }
        if self.leaving.is_some() {
            return (theme.amber(), "Waiting for Claude to exit…".into());
        }
        let fresh = |(at, _): &(Instant, &str)| at.elapsed() < NOTICE;
        if let Some((_, text)) = lock(&self.notice).filter(fresh) {
            return (theme.green(), text.into());
        }
        let talk = self
            .talk
            .as_ref()
            .filter(|(id, _)| Some(*id) == self.selected);
        let agent = self.current().map_or("The agent", |s| s.kind.name());
        match (talk.map(|(_, t)| lock(t).clone()), blocked) {
            (Some(Talk::Failed(e)), _) => (theme.red(), e),
            (Some(Talk::Opening), _) => (
                theme.amber(),
                format!("Connecting to {agent}, keep talking…"),
            ),
            (Some(Talk::Talking), _) => (theme.green(), format!("{agent} is listening")),
            (Some(Talk::Finishing), _) => (theme.amber(), "Transcribing…".into()),
            (Some(Talk::Sent { text, busy: true }), _) => (
                theme.green(),
                format!("{agent} is busy and will read this at its next step: \"{text}\""),
            ),
            (Some(Talk::Sent { text, .. }), _) => (theme.green(), format!("Sent: \"{text}\"")),
            (_, Some(reason)) => (theme.muted(), reason),
            (Some(Talk::Done), None) => (theme.muted(), "Check the text, then send".into()),
            (None, None) => (theme.muted(), "Ready".into()),
        }
    }

    fn microphone_menu(&mut self, ui: &mut Ui) {
        let current = self
            .saved
            .microphone
            .clone()
            .unwrap_or_else(|| "Default microphone".into());
        let menu = egui::ComboBox::from_id_salt("microphone")
            .selected_text(current)
            .width(210.0)
            .truncate();
        let response = menu.show_ui(ui, |ui| {
            ui.selectable_value(&mut self.saved.microphone, None, "Default microphone");
            for name in lock(&self.devices).iter() {
                ui.selectable_value(&mut self.saved.microphone, Some(name.clone()), name);
            }
        });
        if response.response.clicked() {
            self.refresh_devices();
        }
    }
}
