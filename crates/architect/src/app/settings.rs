//! The settings, and questions the user has to answer.

use super::*;

impl Architect {
    pub(super) fn settings(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.settings.take() else {
            return;
        };
        if state.capturing {
            match ctx.input_mut(|i| talk_key::capture(&mut i.events)) {
                Some(Capture::Set(key)) => {
                    self.saved.talk_key = key;
                    state = Settings::default();
                }
                Some(Capture::Refused(why)) => state.refused = Some(why),
                Some(Capture::Cancelled) => state = Settings::default(),
                None => {}
            }
        }
        let mut done = false;
        // A light backdrop, so a new theme can be judged behind the dialog.
        let modal = egui::Modal::new(egui::Id::unique("settings"))
            .backdrop_color(Color32::from_black_alpha(70))
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.heading("Settings");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        done = ui.button("Done").clicked();
                    });
                });
                ui.add_space(10.0);
                ui.strong("New sessions");
                ui.checkbox(&mut self.saved.unchecked, "Start without permission checks");
                ui.label(
                    RichText::new(
                        "Agents then never ask before running commands or changing files, and Codex runs \
                         without its sandbox. A mistake can reach anything your Windows account can.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(8.0);
                ui.strong("Agents");
                ui.checkbox(&mut self.saved.notify, "Notify me when one finishes or needs me");
                ui.checkbox(&mut self.saved.control, "Let agents start and message other agents");
                let how = if self.saved.unchecked {
                    "They start without permission checks, as set above."
                } else {
                    "They start with permission checks."
                };
                ui.label(
                    RichText::new(format!(
                        "For example, Claude can have Codex review its work. Any program that has the API key can do \
                         this too. {how}"
                    ))
                    .small()
                    .weak(),
                );
                ui.add_space(8.0);
                ui.strong("Voice calls");
                ui.checkbox(&mut self.saved.calls, "Let other programs carry voice calls");
                ui.label(
                    RichText::new(
                        "For example, to talk with Claude from a phone. Any program that has the API key can then \
                         start a call and speak as you.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(8.0);
                ui.strong("Voice key");
                ui.horizontal(|ui| {
                    let label = if state.capturing {
                        "Press a key…".into()
                    } else {
                        talk_key::label(self.saved.talk_key)
                    };
                    let button = Button::new(label)
                        .min_size(vec2(150.0, 28.0))
                        .selected(state.capturing);
                    if ui.add(button).clicked() {
                        state.capturing = !state.capturing;
                        state.refused = None;
                    }
                    if self.saved.talk_key != talk_key::DEFAULT && ui.button("Reset").clicked() {
                        self.saved.talk_key = talk_key::DEFAULT;
                        state = Settings::default();
                    }
                    let hint = if state.capturing {
                        "Esc to cancel"
                    } else {
                        "Click, then press the key to hold"
                    };
                    match state.refused {
                        Some(why) => ui.label(RichText::new(why).color(theme::current().red())),
                        None => ui.weak(hint),
                    };
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.strong("Theme");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let can = theme::can_move();
                        let moving = egui::Checkbox::new(&mut self.saved.motion, "Moving backgrounds");
                        let moving = ui.add_enabled(can, moving).on_disabled_hover_text(
                            "Off, as Windows has no graphics card to draw them with",
                        );
                        if moving.changed() {
                            theme::set_moves(self.saved.motion);
                        }
                        let yours = ui.link("Your themes").on_hover_text(
                            "Opens the folder. Or ask an agent to make you a theme",
                        );
                        if let Some(folder) = theme_files::folder().filter(|_| yours.clicked()) {
                            let _ = std::fs::create_dir_all(&folder);
                            let _ = std::process::Command::new("explorer.exe").arg(folder).spawn();
                        }
                    });
                });
                for problem in theme::problems().into_iter().chain(backdrop::problem()) {
                    ui.label(RichText::new(problem).small().color(theme::current().red()));
                }
                let height = (ctx.content_rect().height() - 405.0).clamp(100.0, 400.0);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height) // or it grows into place
                    .show(ui, |ui| {
                        for group in theme::all().chunk_by(|a, b| a.group == b.group) {
                            ui.label(RichText::new(group[0].group).small().weak());
                            egui::Grid::new(group[0].group)
                                .spacing(vec2(8.0, 8.0))
                                .show(ui, |ui| {
                                    for (i, t) in group.iter().enumerate() {
                                        let chosen = theme::current().name == t.name;
                                        if swatch(ui, t, chosen).clicked() {
                                            self.saved.theme = t.name.into();
                                            theme::select(t.name, ctx);
                                        }
                                        if i % 3 == 2 {
                                            ui.end_row();
                                        }
                                    }
                                });
                            ui.add_space(6.0);
                        }
                    });
                ui.add_space(6.0);
                ui.weak("Agents pick some colours themselves. If they look wrong, run /theme in that session.");
            });
        if done || modal.should_close() {
            self.focus_terminal = true;
        } else {
            self.settings = Some(state);
        }
    }

    pub(super) fn confirmation(&mut self, ctx: &egui::Context) {
        let Some(confirm) = &self.confirm else { return };
        const STOPS: &str = "Any work in progress stops. The conversation is kept: continue it with claude --resume.";
        let (title, action, text) = match confirm {
            Confirm::Close(_) => ("Close this session?", "Close session", STOPS),
            Confirm::Leave(_, false) => (
                "Close Claude in its other window?",
                "Close session",
                "It exits there. The conversation is kept: continue it with claude --resume.",
            ),
            Confirm::Leave(_, true) => (
                "Reload this session in The Architect?",
                "Reload",
                "Claude exits in its other window and the conversation continues here. Options it was started with, \
                 such as skipping permissions, do not carry over.",
            ),
        };
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading(title);
            ui.add_space(4.0);
            ui.label(text);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(action).clicked() {
                    decision = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    decision = Some(false);
                }
            });
        });
        if modal.should_close() {
            decision.get_or_insert(false);
        }
        let Some(yes) = decision else { return };
        match self.confirm.take() {
            Some(Confirm::Close(id)) if yes => self.close_and_forget(id),
            Some(Confirm::Leave(key, reload)) if yes => self.leave(key, reload),
            _ => self.focus_terminal = true,
        }
    }
}

/// A preview of a theme, drawn in its own colours.
fn swatch(ui: &mut Ui, theme: &Theme, chosen: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(162.0, 50.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, theme.background());
    let border = if chosen {
        Stroke::new(2.0, theme::current().accent())
    } else if response.hovered() {
        Stroke::new(1.0, theme::current().muted())
    } else {
        Stroke::new(1.0, theme::current().raised(0.2))
    };
    painter.rect_stroke(rect, 6.0, border, StrokeKind::Inside);
    painter.text(
        rect.left_top() + vec2(10.0, 8.0),
        egui::Align2::LEFT_TOP,
        theme.name,
        egui::FontId::proportional(13.0),
        theme.foreground(),
    );
    for i in 1..=6 {
        let at = rect.left_bottom() + vec2(i as f32 * 15.0, -13.0);
        painter.circle_filled(at, 4.5, theme.terminal(i, false));
    }
    response
}
