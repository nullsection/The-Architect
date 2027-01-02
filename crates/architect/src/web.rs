//! A web page in the display: Edge's WebView2, as a child of the window.
//!
//! Windows draws it over everything egui draws, so it is hidden while a menu
//! or dialog needs its place. Pages are not trusted. They have a browser
//! profile of their own, get no camera, microphone or location, and cannot
//! download files.

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Button, Label, Layout, Rect, RichText, Sense, Ui};
use webview2_com::CapturePreviewCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::http::Response;
use wry::{
    NewWindowResponse, PageLoadEvent, PermissionResponse, WebContext, WebView, WebViewBuilder,
    WebViewExtWindows,
};

use crate::board::Item;
use crate::look::Look;
use crate::session::lock;
use crate::theme;

/// Where pages written by agents are served, to this view only.
const OWN: &str = "http://architect.localhost/";
/// How long a page is kept after something else is shown.
const KEEP: Duration = Duration::from_secs(60);

pub fn is_web(url: &str) -> bool {
    let start = |s: &str| {
        url.get(..s.len())
            .is_some_and(|u| u.eq_ignore_ascii_case(s))
    };
    start("http://") || start("https://")
}

/// Filled in by the browser's callbacks.
#[derive(Default)]
struct Shared {
    html: String,
    /// A link that wanted a window of its own.
    next: Option<String>,
    capture: Option<Result<Vec<u8>, String>>,
    /// A page has started or finished loading, so it has no look yet.
    fresh: bool,
}

#[derive(Default)]
pub struct Web {
    // Dropped before its context.
    view: Option<WebView>,
    context: Option<WebContext>,
    shared: Arc<Mutex<Shared>>,
    problem: Option<String>,
    /// Where the page goes in this frame.
    wanted: Option<(Rect, Arc<Item>)>,
    unwanted_since: Option<Instant>,
    loaded: Option<(u64, u64)>,
    bounds: Option<wry::Rect>,
    visible: bool,
    capturing: bool,
    /// What pages should look like, and what this one does.
    pub look: Look,
    worn: Look,
}

impl Web {
    /// The address on show, which the user may have moved on from the item's.
    pub fn address(&self) -> Option<String> {
        let url = self.view.as_ref()?.url().ok()?;
        (is_web(&url) && !url.starts_with(OWN)).then_some(url)
    }

    /// Whether the real page is on the screen now.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Draws the bar and keeps a place for the page. Returns a picture of the
    /// page once the user has asked for one.
    pub fn show(&mut self, ui: &mut Ui, item: &Arc<Item>) -> Option<Vec<u8>> {
        let theme = theme::current();
        let current = self.loaded == Some((item.id, item.revision));
        let address = self.address().filter(|_| current);
        ui.horizontal(|ui| {
            let view = self.view.as_ref().filter(|_| current);
            let mut button = |text: &str, enabled: bool| {
                ui.add_enabled(enabled, Button::new(text).small()).clicked()
            };
            if let Some(view) = view {
                if button("◀", view.can_go_back().unwrap_or(false)) {
                    let _ = view.go_back();
                }
                if button("▶", view.can_go_forward().unwrap_or(false)) {
                    let _ = view.go_forward();
                }
                if button("⟳", true) {
                    let _ = view.reload();
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mark = ui.add_enabled(
                    view.is_some() && !self.capturing,
                    Button::new("Mark up").small(),
                );
                if let (true, Some(view)) = (mark.clicked(), view) {
                    self.capturing = true;
                    capture(view, self.shared.clone(), ui.ctx().clone());
                }
                if let Some(url) = &address {
                    if ui.small_button("Open in browser").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                }
                let text = address.as_deref().unwrap_or("Page made by the agent");
                let text = RichText::new(text).small().color(theme.muted());
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(text).truncate());
                });
            });
        });
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        ui.painter().rect_filled(area, 0.0, theme.background());
        let text = self.problem.as_deref().unwrap_or("Loading…");
        ui.put(
            area,
            Label::new(RichText::new(text).color(theme.muted())).wrap(),
        );
        self.wanted = Some((area, item.clone()));

        let done = lock(&self.shared).capture.take()?;
        self.capturing = false;
        done.map_err(|e| self.problem = Some(e)).ok()
    }

    /// Moves the real page to its place. Call it at the end of every frame.
    pub fn place(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some((area, item)) = self.wanted.take() else {
            self.set_visible(false);
            if self.view.is_some() {
                let since = *self.unwanted_since.get_or_insert_with(Instant::now);
                match KEEP.checked_sub(since.elapsed()) {
                    Some(left) => ctx.request_repaint_after(left),
                    // Also ends any sound it was making.
                    None => self.close(),
                }
            }
            return;
        };
        self.unwanted_since = None;
        let scale = ctx.pixels_per_point();
        let (at, size) = (area.min * scale, area.size() * scale);
        let bounds = wry::Rect {
            position: PhysicalPosition::new(at.x.round() as i32, at.y.round() as i32).into(),
            size: PhysicalSize::new(size.x.max(1.0) as u32, size.y.max(1.0) as u32).into(),
        };
        if self.view.is_none() && self.problem.is_none() {
            match self.open(ctx, frame, bounds) {
                Ok(view) => self.view = Some(view),
                Err(e) => self.problem = Some(format!("The page cannot be shown: {e}")),
            }
        }
        let next = lock(&self.shared).next.take();
        let Some(view) = &self.view else { return };
        if self.bounds != Some(bounds) {
            let _ = view.set_bounds(bounds);
            self.bounds = Some(bounds);
        }
        let version = (item.id, item.revision);
        if self.loaded != Some(version) {
            self.loaded = Some(version);
            self.capturing = false;
            lock(&self.shared).capture = None;
            let url = match item.data["html"].as_str() {
                Some(html) => {
                    lock(&self.shared).html = html.into();
                    format!("{OWN}{}-{}", item.id, item.revision)
                }
                None => item.data["url"].as_str().unwrap_or_default().into(),
            };
            let _ = view.load_url(&url);
        } else if let Some(url) = next {
            let _ = view.load_url(&url);
        }
        if std::mem::take(&mut lock(&self.shared).fresh) || self.worn != self.look {
            self.worn = self.look;
            // Made by script, as pages can forbid style elements.
            let css = serde_json::Value::from(self.look.css());
            let _ = view.evaluate_script(&format!(
                "(()=>{{const s=new CSSStyleSheet();s.replaceSync({css});\
                 const k=Symbol.for('architect-look');\
                 document.adoptedStyleSheets=[...document.adoptedStyleSheets.filter(o=>!o[k]),s];s[k]=1}})()"
            ));
        }
        // A click elsewhere in the window does not take the keyboard back.
        if ctx.input(|i| i.pointer.any_pressed()) {
            let _ = view.focus_parent();
        }
        self.set_visible(!covered(ctx, area));
    }

    fn set_visible(&mut self, visible: bool) {
        if let Some(view) = self.view.as_ref().filter(|_| self.visible != visible) {
            if !visible {
                let _ = view.focus_parent();
            }
            let _ = view.set_visible(visible);
            self.visible = visible;
        }
    }

    fn close(&mut self) {
        *self = Self {
            context: self.context.take(),
            look: self.look,
            ..Self::default()
        };
    }

    fn open(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        bounds: wry::Rect,
    ) -> wry::Result<WebView> {
        let context = self.context.get_or_insert_with(|| {
            let folder = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
            WebContext::new(folder.map(|f| f.join("Architect").join("web")))
        });
        let (pages, links, fresh) = (
            self.shared.clone(),
            self.shared.clone(),
            self.shared.clone(),
        );
        let (loads, titles, windows) = (ctx.clone(), ctx.clone(), ctx.clone());
        let view = WebViewBuilder::new_with_web_context(context)
            .with_bounds(bounds)
            .with_visible(false)
            .with_focused(false)
            .with_autoplay(false)
            .with_devtools(false)
            .with_general_autofill_enabled(false)
            .with_permission_handler(|_| PermissionResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_navigation_handler(|url| is_web(&url) || url.starts_with("architect:"))
            .with_new_window_req_handler(move |url, _| {
                if is_web(&url) {
                    lock(&links).next = Some(url);
                    windows.request_repaint();
                }
                NewWindowResponse::Deny
            })
            .with_on_page_load_handler(move |event, _| {
                lock(&fresh).fresh |=
                    matches!(event, PageLoadEvent::Started | PageLoadEvent::Finished);
                loads.request_repaint();
            })
            .with_document_title_changed_handler(move |_| titles.request_repaint())
            .with_custom_protocol("architect".into(), move |_, _| {
                let html = lock(&pages).html.clone().into_bytes();
                Response::builder()
                    .header("Content-Type", "text/html; charset=utf-8")
                    .body(Cow::Owned(html))
                    .unwrap()
            })
            .build_as_child(frame)?;
        (self.visible, self.bounds) = (false, Some(bounds));
        Ok(view)
    }
}

/// Whether a menu or dialog needs the page's place. Tooltips go behind it, as
/// the page would blink with each one.
fn covered(ctx: &egui::Context, area: Rect) -> bool {
    ctx.memory(|m| {
        m.top_modal_layer().is_some()
            || m.areas().visible_layer_ids().iter().any(|layer| {
                layer.order == egui::Order::Foreground
                    && m.area_rect(layer.id).is_some_and(|r| r.intersects(area))
            })
    })
}

/// Takes a picture of what the page shows now, as PNG.
fn capture(view: &WebView, shared: Arc<Mutex<Shared>>, ctx: egui::Context) {
    let finish = {
        let shared = shared.clone();
        Rc::new(move |result: Result<Vec<u8>, String>| {
            lock(&shared).capture = Some(result);
            ctx.request_repaint();
        })
    };
    let start = || -> Result<(), String> {
        let stream = unsafe { SHCreateMemStream(None) }.ok_or("There is not enough memory")?;
        let (source, done) = (stream.clone(), finish.clone());
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
            let bytes = result.and_then(|()| unsafe { read_all(&source) });
            done(bytes.map_err(|e| format!("The page could not be captured: {e}")));
            Ok(())
        }));
        let format = COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
        unsafe { view.webview().CapturePreview(format, &stream, &handler) }
            .map_err(|e| e.to_string())
    };
    if let Err(e) = start() {
        finish(Err(e));
    }
}

unsafe fn read_all(stream: &IStream) -> windows::core::Result<Vec<u8>> {
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None)? };
    let (mut bytes, mut part) = (Vec::new(), vec![0u8; 1 << 16]);
    loop {
        let mut read = 0;
        let size = part.len() as u32;
        unsafe { stream.Read(part.as_mut_ptr().cast(), size, Some(&mut read)) }.ok()?;
        if read == 0 {
            return Ok(bytes);
        }
        bytes.extend_from_slice(&part[..read as usize]);
    }
}
