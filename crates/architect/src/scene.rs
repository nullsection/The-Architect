//! Animated backgrounds: a theme's own shader, drawn behind the terminal.
//!
//! A shader only turns a place and a few numbers into a colour. It cannot
//! read files or the screen. It can keep the graphics card busy, though, so
//! a theme that stops the window is not started a second time.

use std::sync::LazyLock;
use std::time::Duration;

use eframe::egui::{Color32, Id, Rect, Ui};
use eframe::egui_wgpu;

use crate::backdrop::{self, Picture};
use crate::board::now;
use crate::theme::{self, Theme};

/// About 60 pictures a second.
const FRAME: Duration = Duration::from_millis(15);
/// While the user works in another window.
pub const SLOW_FRAME: Duration = Duration::from_millis(100);
/// Motion may take a fifth of one processor core.
const SHARE: u32 = 5;
/// How long the signal that an agent has finished takes to fade.
const FINISHED: f32 = 3.0;
pub const MAX_SHADER: usize = 64 * 1024;
/// What a theme's code can use.
pub const HELPERS: &str = include_str!("scene_helpers.wgsl");
const FRAME_CODE: &str = include_str!("scene.wgsl");
/// Colours start at a multiple of 4.
const COLORS: usize = 12;
pub const NUMBERS: usize = COLORS + 4 * 18;
/// What the shader gets as `scene`, in the order of `scene_helpers.wgsl`.
pub type Numbers = [f32; NUMBERS];

/// The theme's code comes first, so that line numbers in errors are its own.
pub fn source(shader: &str) -> String {
    format!("{shader}\n{HELPERS}\n{FRAME_CODE}")
}

/// Checks a shader without a graphics card.
pub fn check(shader: &str) -> Result<(), String> {
    if shader.len() > MAX_SHADER {
        return Err(format!("The shader is over {} KB", MAX_SHADER / 1024));
    }
    let source = source(shader);
    let lines = shader.lines().count() as u32;
    let explain = |text: String, line: Option<u32>| {
        match line {
        Some(line) if line <= lines => format!("Line {line} of the shader: {text}"),
        _ => format!(
            "{text}. The shader must have: fn background(pixel: vec2f) -> vec3f. It must not define names of scene_helpers.wgsl again"
        ),
    }
    };
    let module = naga::front::wgsl::parse_str(&source).map_err(|e| {
        let line = e.location(&source).map(|l| l.line_number);
        explain(e.to_string(), line)
    })?;
    let bound = module.global_variables.iter();
    if module.entry_points.len() != 2 || bound.filter(|(_, v)| v.binding.is_some()).count() != 1 {
        return Err("The shader must not have entry points or bindings of its own".into());
    }
    if !module.overrides.is_empty() {
        return Err("The shader must not use override; use const".into());
    }
    let flags = naga::valid::ValidationFlags::all();
    naga::valid::Validator::new(flags, naga::valid::Capabilities::empty())
        .validate(&module)
        .map_err(|e| {
            use std::error::Error;
            let line = e.location(&source).map(|l| l.line_number);
            let mut why: &dyn Error = e.as_inner();
            while let Some(deeper) = why.source() {
                why = deeper;
            }
            explain(why.to_string(), line)
        })?;
    Ok(())
}

/// The time for backgrounds: another start each time the program runs, so that
/// chance differs. It wraps, as the graphics card loses detail in large numbers.
pub fn clock(time: f64) -> f64 {
    static START: LazyLock<f64> = LazyLock::new(|| (now() / 1000 % 20_000) as f64);
    (time + *START) % 21_600.0
}

/// An effort level as a number from 0 to 1.
pub fn effort(level: Option<&str>) -> f32 {
    match level {
        Some("none" | "minimal") => 0.1,
        Some("low") => 0.2,
        Some("high") => 0.6,
        Some("xhigh") => 0.8,
        Some("max" | "ultra") => 1.0,
        _ => 0.4,
    }
}

/// What the shown agent is doing, smoothed so that nothing jumps.
#[derive(Clone, Copy, Default)]
pub struct Signals {
    effort: f32,
    /// Like `work`, but faster with more effort.
    rush: f32,
    time: f64,
    work: f32,
    busy: f32,
    waiting: f32,
    finished: f32,
    voice: f32,
}
impl Signals {
    pub fn finish(&mut self) {
        self.finished = 1.0;
    }
    /// How much is going on, from 0 to 1.
    pub fn power(&self) -> f32 {
        self.busy * self.effort
    }
    pub fn rush(&self) -> f32 {
        self.rush
    }
    pub fn finished(&self) -> f32 {
        self.finished
    }
    pub fn waiting(&self) -> f32 {
        self.waiting
    }
    pub fn update(&mut self, now: f64, status: Option<&str>, effort: f32, voice: f32) {
        // After a pause, as while minimized, go on from where it was.
        let passed = ((now - self.time) as f32).clamp(0.0, 0.25);
        self.time = now;
        let near = |value: &mut f32, goal: f32, seconds: f32| {
            *value += (goal - *value) * (1.0 - (-passed / seconds).exp());
        };
        let is = |name| f32::from(u8::from(status == Some(name)));
        near(&mut self.busy, is("busy"), 0.8);
        near(&mut self.effort, effort, 0.8);
        if !theme::moves() {
            self.effort = effort; // one change, so a still picture is drawn once
        }
        near(&mut self.waiting, is("waiting"), 0.4);
        near(&mut self.voice, voice.clamp(0.0, 1.0), 0.08);
        self.work += self.busy * passed;
        self.rush += self.power() * passed;
        self.finished = (self.finished - passed / FINISHED).max(0.0);
    }
    /// All but the size, which comes first.
    fn numbers(&self, theme: &Theme) -> Numbers {
        let mut all = [0.0; NUMBERS];
        // Without motion it is a picture, from a moment when there is
        // something to see.
        let moving = theme::moves();
        let signals = [
            self.work,
            self.busy,
            self.waiting,
            self.finished,
            self.voice,
        ];
        let signals = signals.map(|n| if moving { n } else { 0.0 });
        let time = if moving {
            clock(self.time) as f32
        } else {
            20.0
        };
        all[2] = time;
        all[3..8].copy_from_slice(&signals);
        all[8] = self.effort;
        let colors = [theme.background(), theme.foreground()]
            .into_iter()
            .chain((0..16).map(|i| theme.ansi(i)));
        for (place, color) in all[COLORS..].as_chunks_mut::<4>().0.iter_mut().zip(colors) {
            *place = color.to_array().map(|v| f32::from(v) / 255.0);
        }
        all
    }
}

/// The signals, for what is drawn among the text.
pub fn signals(ui: &Ui) -> Signals {
    ui.data(|d| d.get_temp(Id::unique("signals")))
        .unwrap_or_default()
}

/// Draws the theme's background, if it has one. `frame` is how long the
/// processor took for the last frame.
pub fn draw(ui: &Ui, area: Rect, signals: &Signals, frame: Duration) {
    ui.data_mut(|d| d.insert_temp(Id::unique("signals"), *signals));
    let theme = theme::current();
    if theme.shader.is_empty() || cfg!(test) {
        return;
    }
    // A slow computer gets fewer pictures, not a busy processor.
    let pace = backdrop::pace().max((frame * SHARE).min(SLOW_FRAME));
    let every = match (theme::moves(), ui.input(|i| i.focused)) {
        (false, _) => Duration::ZERO,
        (true, true) => FRAME.max(pace),
        (true, false) => SLOW_FRAME.max(pace),
    };
    let picture = Picture {
        area,
        shader: theme.shader,
        name: theme.name,
        numbers: signals.numbers(theme),
        every,
        ctx: ui.ctx().clone(),
    };
    ui.painter()
        .add(egui_wgpu::Callback::new_paint_callback(area, picture));
    if !every.is_zero() {
        ui.ctx().request_repaint_after(every);
    }
}

/// What goes behind text so that it can be read over any background.
pub fn behind_text(theme: &Theme) -> Option<Color32> {
    (!theme.shader.is_empty()).then(|| theme.background().gamma_multiply(0.88))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_what_is_wrong_with_a_shader() {
        let good = "fn background(pixel: vec2f) -> vec3f {\n  return vec3f(noise(pixel)) * scene.busy + alerts(pixel);\n}";
        assert_eq!(check(good), Ok(()));
        let says = |shader: &str, part: &str| {
            let why = check(shader).unwrap_err();
            assert!(why.contains(part), "{why}");
        };
        says(&good.replace("noise(pixel)", "nois(pixel)"), "Line 2");
        says(&good.replace("vec3f(noise(pixel))", "true"), "Multiply");
        says("const A = 1.0;", "fn background(pixel: vec2f)");
        says(&format!("{good}\nfn random() {{}}"), "scene_helpers.wgsl");
        says(
            &format!("{good}\n@group(0) @binding(1) var<uniform> b: vec4f;"),
            "bindings",
        );
        says(&format!("{good}\n@fragment fn f() {{}}"), "entry points");
        says(&" ".repeat(MAX_SHADER + 1), "64 KB");
    }

    #[test]
    fn signals_move_smoothly() {
        let mut s = Signals::default();
        s.finish();
        let mut last = 0.0;
        for i in 1..=100 {
            s.update(f64::from(i) * 0.033, Some("busy"), effort(Some("max")), 0.0);
            assert!(s.busy >= last && s.busy - last < 0.1);
            last = s.busy;
        }
        assert!(s.busy > 0.9 && s.work > 2.0 && s.finished == 0.0 && s.waiting == 0.0);
        let work = s.work;
        assert!(s.power() > 0.8 && effort(None) == effort(Some("medium")));
        s.update(1000.0, Some("busy"), 1.0, 0.0);
        assert!(s.work - work < 0.3, "it jumps after a pause");
    }
}
