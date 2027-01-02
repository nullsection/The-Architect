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

    /// The session of the call that goes through this window.
    pub(super) fn call_with(&self) -> Option<u64> {
        self.call.as_ref().map(|(id, _)| *id)
    }

    /// Whether another program is on a call with this session.
    pub(super) fn is_called(&self, key: SessionKey) -> bool {
        matches!(key, SessionKey::Claude(pid) if self.control.is_carried(pid))
    }

    fn caller(&self, id: u64, key: SessionKey) -> Option<Caller> {
        let SessionKey::Claude(claude) = key else {
            return None;
        };
        let s = self.sessions.iter().find(|s| s.id == id)?;
        Some(Caller {
            claude,
            guard: s.guard(&self.codex),
            input: s.input.clone(),
            read: s.prompt_reader(),
        })
    }

    pub(super) fn start_call(&mut self, id: u64, key: SessionKey) {
        let Some(caller) = self.caller(id, key) else {
            return;
        };
        // What a hang-up before this one still has to say is old by now.
        self.command_problem = Arc::default();
        self.message = None;
        let microphone = self.saved.microphone.clone();
        let call = Call::open(caller, microphone, self.repaint.clone());
        self.call = Some((id, call));
        self.select(id);
    }

    pub(super) fn hang_up(&mut self, id: u64, key: SessionKey) {
        let Some(caller) = self.caller(id, key) else {
            return;
        };
        // Closes the microphone at once, whatever becomes of the command.
        let own = self.call.take_if(|(with, _)| *with == id).is_some();
        self.command_problem = Arc::default();
        self.focus_terminal = true;
        let (problem, repaint) = (self.command_problem.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            *lock(&problem) = caller.hang_up().err().map(|e| match own {
                true => format!("Your microphone is off, and the call ends in 30 s. {e}"),
                false => e,
            });
            repaint();
        });
    }

    /// How loud the microphone is, if it is open.
    pub(super) fn level(&self) -> f32 {
        let call = self.call.as_ref().map(|(_, c)| c.level());
        call.or(self.mic.as_ref().map(Mic::level)).unwrap_or(0.0)
    }

    /// Forgets a call that is over, and says why it ended.
    pub(super) fn follow_call(&mut self) {
        let state = self.call.as_ref().map(|(_, c)| c.state());
        if let Some(call::State::Over(why)) = state {
            self.call = None;
            self.message = why.or(self.message.take());
        }
    }

    /// Why this session cannot be called right now.
    pub(super) fn cannot_call(&self, session: Option<&Session>) -> Option<&'static str> {
        let Some(s) = session else {
            return Some("Open a Claude session to call");
        };
        if s.kind != Kind::Claude {
            return Some("Only Claude takes voice calls");
        }
        if s.exited() {
            return Some("This session has ended");
        }
        // Both would type into the prompt.
        if self.mic.is_some() || self.talk_state().is_some_and(|t| t.is_active()) {
            return Some("Wait until your words are in the prompt");
        }
        let registry = lock(&self.registry);
        match registry.sessions.get(&s.key(&registry.sessions)) {
            None => Some("Waiting for Claude's prompt"),
            Some(i) if i.is_waiting() => Some("Answer Claude's question first"),
            Some(_) => None,
        }
    }

    fn call_button(&mut self, ui: &mut Ui) {
        let size = vec2(72.0, 30.0);
        let registry = lock(&self.registry).sessions.clone();
        let own = self.call.as_ref().map(|(id, c)| (*id, c.state()));
        let with = own.as_ref().map(|(id, _)| *id).or(self.selected);
        let with = self.sessions.iter().find(|s| Some(s.id) == with);
        let with = with.map(|s| (s.id, s.key(&registry)));
        if own.is_some() || with.is_some_and(|(_, key)| self.is_called(key)) {
            let theme = theme::current();
            let button = Button::new("Hang up")
                .min_size(size)
                .fill(theme.background().lerp_to_gamma(theme.red(), 0.4));
            let ready = own.is_none_or(|(_, state)| state == call::State::On);
            if let (true, Some((id, key))) = (ui.add_enabled(ready, button).clicked(), with) {
                self.hang_up(id, key);
            }
            return;
        }
        let why_not = self.cannot_call(self.current());
        let button = ui
            .add_enabled(why_not.is_none(), Button::new("Call").min_size(size))
            .on_hover_text("Talk with Claude out loud. Your microphone stays on until you hang up")
            .on_disabled_hover_text(why_not.unwrap_or_default());
        if let (true, Some((id, key))) = (button.clicked(), with) {
            self.start_call(id, key);
        }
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
        let (mic, samples) = Mic::open(
            self.saved.microphone.clone(),
            voice::SAMPLE_RATE as u32,
            self.repaint.clone(),
        );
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
        self.follow_call();
        let blocked = self.blocked();
        // One voice at a time.
        let on_call = self.call.is_some();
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
            let button = ui.add_enabled((blocked.is_none() && !on_call) || talking, button);
            // A key press in the window counts only while it stays down.
            let held = button.is_pointer_button_down_on()
                || ui.input(|i| talk_key::is_down(self.saved.talk_key, i, self.held));
            let held = held && !self.is_busy() && !on_call;
            if held && !self.held {
                self.start_talking();
            } else if !held {
                if let Some(mic) = self.mic.take() {
                    self.message = mic.error();
                    self.focus_terminal = true;
                }
            }
            self.held = held;

            let level = self.level();
            let (rect, _) = ui.allocate_exact_size(vec2(60.0, 6.0), Sense::hover());
            ui.painter().rect_filled(rect, 3.0, theme.raised(0.2));
            ui.painter().rect_filled(
                rect.with_max_x(rect.left() + rect.width() * level.sqrt()),
                3.0,
                theme.green(),
            );
            self.call_button(ui);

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
        if let Some((_, call)) = &self.call {
            return match call.state() {
                call::State::Starting => (theme.amber(), "Calling Claude…".into()),
                _ => (theme.green(), "On a call with Claude".into()),
            };
        }
        let registry = lock(&self.registry).sessions.clone();
        if (self.current()).is_some_and(|s| self.is_called(s.key(&registry))) {
            let text = "Another program is on a call with Claude";
            return (theme.amber(), text.into());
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
            .width(150.0)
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
