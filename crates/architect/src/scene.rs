//! Animated backgrounds: a theme's own shader, drawn behind the terminal.
//!
//! A shader only turns a place and a few numbers into a colour. It cannot
//! read files or the screen. It can keep the graphics card busy, though, so
//! a theme that stops the window is not started a second time.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use eframe::egui::{Color32, Id, Rect, Ui};
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;

use crate::board::now;
use crate::session::lock;
use crate::theme::{self, Theme};

/// About 60 pictures a second.
const FRAME: Duration = Duration::from_millis(15);
/// While the user works in another window.
const SLOW_FRAME: Duration = Duration::from_millis(100);
/// How long the signal that an agent has finished takes to fade.
const FINISHED: f32 = 3.0;
pub const MAX_SHADER: usize = 64 * 1024;
/// What a theme's code can use.
pub const HELPERS: &str = include_str!("scene_helpers.wgsl");
const FRAME_CODE: &str = include_str!("scene.wgsl");
/// Colours start at a multiple of 4.
const COLORS: usize = 12;
const NUMBERS: usize = COLORS + 4 * 18;

/// Drawn this often without trouble, a background counts as safe.
const PROVEN: u32 = 60;
static DRAWN: AtomicU32 = AtomicU32::new(0);
/// Why the graphics card refused the current background.
static PROBLEM: Mutex<Option<String>> = Mutex::new(None);

pub fn problem() -> Option<String> {
    lock(&PROBLEM).clone()
}

/// The theme's code comes first, so that line numbers in errors are its own.
fn source(shader: &str) -> String {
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
        near(&mut self.waiting, is("waiting"), 0.4);
        near(&mut self.voice, voice.clamp(0.0, 1.0), 0.08);
        self.work += self.busy * passed;
        self.rush += self.power() * passed;
        self.finished = (self.finished - passed / FINISHED).max(0.0);
    }
    fn numbers(&self, theme: &Theme, size: [f32; 2]) -> [f32; NUMBERS] {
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
        all[..2].copy_from_slice(&size);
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

/// Draws the theme's background, if it has one.
pub fn draw(ui: &Ui, area: Rect, signals: &Signals) {
    ui.data_mut(|d| d.insert_temp(Id::unique("signals"), *signals));
    let theme = theme::current();
    if theme.shader.is_empty() || cfg!(test) {
        return;
    }
    let size = area.size() * ui.ctx().pixels_per_point();
    let picture = Picture {
        shader: theme.shader,
        name: theme.name,
        numbers: signals.numbers(theme, size.into()),
    };
    ui.painter()
        .add(egui_wgpu::Callback::new_paint_callback(area, picture));
    if theme::moves() {
        let focused = ui.input(|i| i.focused);
        ui.ctx()
            .request_repaint_after(if focused { FRAME } else { SLOW_FRAME });
    }
}

/// What goes behind text so that it can be read over any background.
pub fn behind_text(theme: &Theme) -> Option<Color32> {
    (!theme.shader.is_empty()).then(|| theme.background().gamma_multiply(0.88))
}

struct Picture {
    shader: &'static str,
    name: &'static str,
    numbers: [f32; NUMBERS],
}

/// What the graphics card needs, kept between frames.
struct Ready {
    shader: &'static str,
    pipeline: Option<wgpu::RenderPipeline>,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

struct Format(wgpu::TextureFormat);

/// Called once, with the window's graphics.
pub fn set_up(state: &egui_wgpu::RenderState) {
    let mut renderer = state.renderer.write();
    renderer
        .callback_resources
        .insert(Format(state.target_format));
}

impl CallbackTrait for Picture {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(format) = resources.get::<Format>().map(|f| f.0) else {
            return Vec::new();
        };
        let known = resources
            .get::<Ready>()
            .is_some_and(|r| std::ptr::eq(r.shader, self.shader));
        if !known {
            DRAWN.store(0, Ordering::Relaxed);
            mark(Some(self.name));
            let ready = make(device, format, self.shader);
            resources.insert(ready);
        }
        if let Some(ready) = resources.get::<Ready>() {
            let bytes: Vec<u8> = self.numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
            queue.write_buffer(&ready.buffer, 0, &bytes);
        }
        if DRAWN.fetch_add(1, Ordering::Relaxed) == PROVEN {
            mark(None);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _: eframe::egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(ready) = resources.get::<Ready>() else {
            return;
        };
        if let Some(pipeline) = &ready.pipeline {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &ready.group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn make(device: &wgpu::Device, format: wgpu::TextureFormat, shader: &'static str) -> Ready {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("scene"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene"),
        size: (NUMBERS * 4) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scene"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    // An error outside these scopes would end the program.
    let scopes = [
        wgpu::ErrorFilter::Validation,
        wgpu::ErrorFilter::Internal,
        wgpu::ErrorFilter::OutOfMemory,
    ]
    .map(|filter| device.push_error_scope(filter));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("scene"),
        source: wgpu::ShaderSource::Wgsl(source(shader).into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("scene"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("scene"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("architect_corners"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("architect_pixel"),
            targets: &[Some(format.into())],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    let runtime = tokio::runtime::Builder::new_current_thread().build().ok();
    let errors: Vec<String> = scopes
        .into_iter()
        .rev()
        .filter_map(|scope| runtime.as_ref()?.block_on(scope.pop()))
        .map(|e| e.to_string())
        .collect();
    let failed = !errors.is_empty();
    *lock(&PROBLEM) =
        failed.then(|| format!("The background cannot be shown: {}", errors.join(" ")));
    Ready {
        shader,
        pipeline: (!failed).then_some(pipeline),
        buffer,
        group,
    }
}

/// Names the theme whose background has just started, until it has proven
/// itself. If the program ends before that, the file is still there.
fn marker() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Architect\theme-starting"))
}
pub fn mark(name: Option<&str>) {
    let Some(file) = marker().filter(|_| !cfg!(test)) else {
        return;
    };
    let _ = match name {
        Some(name) => std::fs::write(file, name),
        None => std::fs::remove_file(file),
    };
}
/// The theme that was starting when the program last stopped.
pub fn stopped_by() -> Option<String> {
    let name = std::fs::read_to_string(marker().filter(|_| !cfg!(test))?).ok()?;
    mark(None);
    Some(name)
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
