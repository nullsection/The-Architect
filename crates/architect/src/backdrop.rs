//! Draws a theme's background on the graphics card.
//!
//! It is drawn into a picture of its own, which the window then shows. The
//! window is repainted for each word an agent writes and each move of the
//! mouse, but the background only needs work when it is time for it to move.
//! How often that is depends on how long the graphics card takes, so that a
//! small one has time left for other programs.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{Context, Rect};
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::ViewportInPixels;
use eframe::wgpu;

use crate::scene::{source, Numbers};
use crate::session::lock;
use crate::theme;

/// Shown this often without trouble, a background counts as safe.
const PROVEN: u32 = 60;
/// A repaint can come a little before its time.
const EARLY: Duration = Duration::from_millis(3);

/// The background may keep the graphics card busy for a third of the time.
const SHARE: u32 = 3;
const SLOWEST: Duration = Duration::from_millis(500);
/// How often to time it.
const TIMED: Duration = Duration::from_secs(1);
/// How long the graphics card last took to draw it, in microseconds.
static COST: AtomicU32 = AtomicU32::new(0);

/// How long one drawing should be shown at least, given what it costs.
pub fn pace() -> Duration {
    let cost = Duration::from_micros(COST.load(Ordering::Relaxed).into());
    (cost * SHARE).min(SLOWEST)
}

/// The shader the graphics card refused last, and why.
static PROBLEM: Mutex<Option<(&'static str, String)>> = Mutex::new(None);

/// What is wrong with the current background.
pub fn problem() -> Option<String> {
    let shader = theme::current().shader;
    let problem = lock(&PROBLEM);
    problem
        .as_ref()
        .filter(|(s, _)| *s == shader)
        .map(|(_, why)| why.clone())
}

/// What the window asks for in each frame.
pub struct Picture {
    pub area: Rect,
    pub shader: &'static str,
    /// The theme's name.
    pub name: &'static str,
    /// Without the size, which is only known later.
    pub numbers: Numbers,
    /// How long one drawing is good for.
    pub every: Duration,
    pub ctx: Context,
}

/// A shader that the graphics card knows. There is no pipeline if it refused.
struct Scene {
    shader: &'static str,
    pipeline: Option<wgpu::RenderPipeline>,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

/// A shader that is being prepared, and where the result will be.
struct Coming {
    shader: &'static str,
    done: Arc<Mutex<Option<Scene>>>,
}

/// Where the background is drawn.
struct Canvas {
    size: [u32; 2],
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
}

/// Kept between frames.
struct Stage {
    format: wgpu::TextureFormat,
    /// Puts the canvas in the window.
    copy: wgpu::RenderPipeline,
    scene: Option<Scene>,
    coming: Option<Coming>,
    canvas: Option<Canvas>,
    /// What the canvas shows now, and since when.
    drawn: Option<(Instant, Numbers)>,
    shown: u32,
    timer: Option<Timer>,
}

/// How the window uses the graphics card. `WGPU_ADAPTER_NAME` picks one by a
/// part of its name, such as Windows' own renderer "Basic Render" for tests.
pub fn options() -> egui_wgpu::WgpuConfiguration {
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    let usual = setup.device_descriptor.clone();
    setup.device_descriptor = Arc::new(move |adapter| {
        let mut device = usual(adapter);
        device.required_features |= adapter.features() & wgpu::Features::TIMESTAMP_QUERY;
        device
    });
    if let Ok(name) = std::env::var("WGPU_ADAPTER_NAME") {
        let name = name.to_lowercase();
        setup.native_adapter_selector = Some(Arc::new(move |all, _| {
            let same = |a: &&wgpu::Adapter| a.get_info().name.to_lowercase().contains(&name);
            let found = all.iter().find(same).cloned();
            found.ok_or_else(|| format!("There is no graphics card called {name}"))
        }));
    }
    egui_wgpu::WgpuConfiguration {
        wgpu_setup: setup.into(),
        ..Default::default()
    }
}

/// Called once, with the window's graphics.
pub fn set_up(state: &egui_wgpu::RenderState) {
    let card = state.adapter.get_info().device_type;
    theme::set_can_move(card != wgpu::DeviceType::Cpu);
    let stage = Stage {
        format: state.target_format,
        copy: copier(&state.device, state.target_format),
        scene: None,
        coming: None,
        canvas: None,
        drawn: None,
        shown: 0,
        timer: Timer::new(&state.device, state.queue.get_timestamp_period()),
    };
    state.renderer.write().callback_resources.insert(stage);
}

impl CallbackTrait for Picture {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(stage) = resources.get_mut::<Stage>() {
            stage.follow(self, device);
            let (scale, size) = (screen.pixels_per_point, screen.size_in_pixels);
            let place = ViewportInPixels::from_points(&self.area, scale, size);
            let size = [place.width_px, place.height_px].map(|n| n.max(0) as u32);
            stage.draw(self, size, device, queue, encoder);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _: eframe::egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let stage = resources.get::<Stage>();
        let Some(stage) = stage.filter(|s| s.drawn.is_some()) else {
            return;
        };
        if let Some(canvas) = &stage.canvas {
            pass.set_pipeline(&stage.copy);
            pass.set_bind_group(0, &canvas.group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

impl Stage {
    /// Gets the wanted shader ready. That can take a good part of a second, so
    /// it is done aside, and the last background stays until then.
    fn follow(&mut self, wanted: &Picture, device: &wgpu::Device) {
        if self
            .scene
            .as_ref()
            .is_some_and(|s| s.shader == wanted.shader)
        {
            self.coming = None;
            self.shown += 1;
            if self.shown == PROVEN {
                mark(None);
            }
            return;
        }
        if let Some(coming) = self.coming.as_ref().filter(|c| c.shader == wanted.shader) {
            let scene = lock(&coming.done).take();
            if scene.is_some() {
                self.scene = scene;
                (self.coming, self.drawn, self.shown) = (None, None, 0);
                COST.store(0, Ordering::Relaxed);
            }
            return;
        }
        mark(Some(wanted.name));
        let done = Arc::default();
        self.coming = Some(Coming {
            shader: wanted.shader,
            done: Arc::clone(&done),
        });
        let (device, format) = (device.clone(), self.format);
        let (shader, ctx) = (wanted.shader, wanted.ctx.clone());
        std::thread::spawn(move || {
            let scene = make(&device, format, shader);
            *lock(&done) = Some(scene);
            ctx.request_repaint();
        });
    }

    fn draw(
        &mut self,
        wanted: &Picture,
        size: [u32; 2],
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let scene = self.scene.as_ref();
        let Some((scene, pipeline)) = scene.and_then(|s| Some((s, s.pipeline.as_ref()?))) else {
            self.drawn = None;
            return;
        };
        if size.contains(&0) {
            return;
        }
        if self.canvas.as_ref().is_none_or(|c| c.size != size) {
            self.canvas = Some(canvas(device, self.format, &self.copy, size));
            self.drawn = None;
        }
        let Some(canvas) = &self.canvas else { return };
        let mut numbers = wanted.numbers;
        numbers[..2].copy_from_slice(&size.map(|n| n as f32));
        let last = self.drawn.as_ref().map(|(at, n)| (at.elapsed(), n));
        if !is_due(last, &numbers, wanted.every) {
            return;
        }
        let bytes: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
        queue.write_buffer(&scene.buffer, 0, &bytes);
        let mut timer = self.timer.as_mut().and_then(|t| t.is_due().then_some(t));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &canvas.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: timer.as_ref().map(|t| wgpu::RenderPassTimestampWrites {
                query_set: &t.set,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: Some(1),
            }),
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &scene.group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        if let Some(timer) = &mut timer {
            timer.read(encoder);
        }
        self.drawn = Some((Instant::now(), numbers));
    }
}

/// Times a drawing on the graphics card, where that is possible.
struct Timer {
    set: wgpu::QuerySet,
    written: wgpu::Buffer,
    result: wgpu::Buffer,
    /// Nanoseconds in one step of its clock.
    step: f32,
    /// The last time, until which nothing else can be timed.
    last: Option<Instant>,
    done: Arc<AtomicU32>,
}
const IDLE: u32 = 0;
const WAITING: u32 = 1;
const ARRIVED: u32 = 2;

impl Timer {
    fn new(device: &wgpu::Device, step: f32) -> Option<Self> {
        let can = device.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timer"),
                size: 16,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        can.then(|| Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("timer"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            written: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            result: buffer(wgpu::BufferUsages::MAP_READ),
            step,
            last: None,
            done: Arc::default(),
        })
    }

    /// Takes in a result that has arrived, and says if it is time for another.
    fn is_due(&mut self) -> bool {
        if self.done.load(Ordering::Acquire) == ARRIVED {
            if let Ok(bytes) = self.result.slice(..).get_mapped_range() {
                let times = bytes.as_chunks::<8>().0;
                let [from, to] = [0, 1].map(|i| u64::from_le_bytes(times[i]));
                let micros = to.saturating_sub(from) as f32 * self.step / 1000.0;
                COST.store(micros as u32, Ordering::Relaxed);
            }
            self.result.unmap();
            self.done.store(IDLE, Ordering::Release);
        }
        self.done.load(Ordering::Acquire) == IDLE && self.last.is_none_or(|t| t.elapsed() > TIMED)
    }

    fn read(&mut self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.set, 0..2, &self.written, 0);
        encoder.copy_buffer_to_buffer(&self.written, 0, &self.result, 0, 16);
        self.last = Some(Instant::now());
        self.done.store(WAITING, Ordering::Release);
        let done = self.done.clone();
        encoder.map_buffer_on_submit(&self.result, wgpu::MapMode::Read, .., move |mapped| {
            let now = if mapped.is_ok() { ARRIVED } else { IDLE };
            done.store(now, Ordering::Release);
        });
    }
}

/// Whether to draw again, given the age of the last drawing and what it shows.
fn is_due(last: Option<(Duration, &Numbers)>, now: &Numbers, every: Duration) -> bool {
    last.is_none_or(|(age, shown)| shown != now && age + EARLY >= every)
}

fn canvas(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    copy: &wgpu::RenderPipeline,
    [width, height]: [u32; 2],
) -> Canvas {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scene"),
        layout: &copy.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    });
    Canvas {
        size: [width, height],
        view,
        group,
    }
}

fn copier(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("copy"),
        source: wgpu::ShaderSource::Wgsl(include_str!("backdrop.wgsl").into()),
    });
    pipeline(device, format, None, &module, ["corners", "copy"])
}

/// Draws one triangle that covers everything.
fn pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    layout: Option<&wgpu::PipelineLayout>,
    module: &wgpu::ShaderModule,
    [corners, pixel]: [&str; 2],
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("scene"),
        layout,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(corners),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(pixel),
            targets: &[Some(format.into())],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn make(device: &wgpu::Device, format: wgpu::TextureFormat, shader: &'static str) -> Scene {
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
        size: size_of::<Numbers>() as u64,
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
    // An error outside these scopes would end the program. They only count on
    // this thread.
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
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("scene"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let names = ["architect_corners", "architect_pixel"];
    let pipeline = pipeline(device, format, Some(&layout), &module, names);
    let runtime = tokio::runtime::Builder::new_current_thread().build().ok();
    let errors: Vec<String> = scopes
        .into_iter()
        .rev()
        .filter_map(|scope| runtime.as_ref()?.block_on(scope.pop()))
        .map(|e| e.to_string())
        .collect();
    let failed = !errors.is_empty();
    if failed {
        let why = format!("The background cannot be shown: {}", errors.join(" "));
        *lock(&PROBLEM) = Some((shader, why));
    }
    Scene {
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
    use crate::scene::NUMBERS;

    #[test]
    fn draws_only_when_something_moved_and_it_is_time() {
        let (still, moved) = ([0.0; NUMBERS], [1.0; NUMBERS]);
        let ms = Duration::from_millis;
        assert!(is_due(None, &still, ms(100)));
        assert!(!is_due(Some((ms(500), &still)), &still, ms(100)));
        assert!(!is_due(Some((ms(50), &still)), &moved, ms(100)));
        assert!(is_due(Some((ms(98), &still)), &moved, ms(100)));
        // A still picture follows a change of colours at once.
        assert!(is_due(Some((ms(0), &still)), &moved, ms(0)));
    }
}
