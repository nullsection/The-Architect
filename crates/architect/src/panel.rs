//! The display beside the terminal: a list of items, a view of one of them,
//! and a note to its sender about what is picked in it.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui::epaint::CubicBezierShape;
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Button, Color32, ColorImage, FontId, Key, Layout,
    PointerButton, Pos2, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit,
    TextureHandle, Ui, Vec2,
};
use egui_extras::{Column, TableBuilder};
use serde_json::{json, Value};

use crate::ansi;
use crate::board::{self, Code, Graph, Item, Node, Pane, Progress, Table};
use crate::changes::{self, Diff};
use crate::look::{self, Look};
use crate::picture;
use crate::session::lock;
use crate::theme::{self, Theme};
use crate::web::Web;

const MONO: f32 = 13.0;
/// A longer text is shown line by line like code, as laying out all of it for
/// each frame would be slow.
const LONG: usize = 100_000;

/// What the user wrote about an item.
pub struct Reply {
    pub item: Arc<Item>,
    pub target: Value,
    /// The target in words.
    pub about: String,
    pub note: String,
    /// The marked part of an image: x, y, width, height in its pixels.
    pub area: Option<[u32; 4]>,
}

/// What is picked in the item on show.
#[derive(Clone, Default)]
struct Target {
    value: Value,
    about: String,
    area: Option<[u32; 4]>,
}

#[derive(Default)]
pub struct Panel {
    /// Items of every session, and of none.
    pub all: bool,
    /// Takes the terminal's place instead of being beside it.
    pub full: bool,
    pub status: Arc<Mutex<Option<Result<String, String>>>>,
    /// Follows the newest item if none is chosen.
    chosen: Option<u64>,
    view: Option<View>,
    note: String,
    pub web: Web,
    /// The look the user chose, and the one on show.
    pub chosen_look: Look,
    look: Look,
    /// A picture of a web page, to mark a part of, and the revision it shows.
    frozen: Option<(u64, Arc<Item>)>,
}

/// An item made ready to draw, and how the user is looking at it.
struct View {
    id: u64,
    revision: u64,
    look: Look,
    body: Body,
    camera: Camera,
    target: Option<Target>,
}
enum Body {
    Picture(Picture),
    Code(Vec<Listing>),
    Diff(Diff),
    Table(Rows),
    Graph(Graph, Places),
    Progress(Progress),
    File(String, u64),
    /// And whether it is a drawing.
    Text(String, bool),
    Colored(Colored),
}
/// Text with codes for its colours, and laid out for a theme.
struct Colored {
    text: String,
    is_art: bool,
    laid: Option<(&'static Theme, Arc<LayoutJob>)>,
}

impl Body {
    fn new(item: &Arc<Item>, look: Look, ctx: &egui::Context) -> Self {
        let made = match item.kind.as_str() {
            _ if picture::is_picture(item) => Ok(Self::Picture(Picture::load(item, look, ctx))),
            "code" => board::parse(&item.data).map(Self::code),
            "diff" => Ok(Self::Diff(Diff::parse(
                item.data["diff"].as_str().unwrap_or_default(),
            ))),
            "table" => board::parse(&item.data).map(|t| Self::Table(Rows::new(t))),
            "graph" => board::parse(&item.data).map(|g| {
                let places = Places::new(&g);
                Self::Graph(g, places)
            }),
            "progress" => board::parse(&item.data).map(Self::Progress),
            "file" => {
                let path = item.data["path"].as_str().unwrap_or_default().into();
                Ok(Self::File(path, item.data["size"].as_u64().unwrap_or(0)))
            }
            "text" => {
                let text = item.data["text"].as_str().unwrap_or_default();
                // Codes for colours can be most of it.
                let plain = ansi::plain(text);
                match (plain.len() > LONG, ansi::is_colored(text)) {
                    (true, _) => Ok(Self::code(Code::plain(&plain))),
                    (_, true) => Ok(Self::Colored(Colored {
                        text: text.into(),
                        is_art: look::is_character_art(&plain),
                        laid: None,
                    })),
                    _ => Ok(Self::text(text.into())),
                }
            }
            _ => Err(String::new()),
        };
        made.unwrap_or_else(|_| {
            let data = || serde_json::to_string_pretty(&item.data).unwrap_or_default();
            Self::text(item.text.clone().unwrap_or_else(data))
        })
    }
    fn code(code: Code) -> Self {
        Self::Code(code.panes.into_iter().map(Listing::new).collect())
    }
    fn text(text: String) -> Self {
        let is_art = look::is_character_art(&text);
        Self::Text(text, is_art)
    }
}

impl Panel {
    /// Shows this session's newest item, and follows it from now on.
    pub fn follow(&mut self) {
        (self.all, self.chosen) = (false, None);
    }

    /// What is behind all of it.
    pub fn ground(&self) -> Color32 {
        look::wear(self.look, || theme::current().panel())
    }

    fn shown<'a>(&self, items: &'a [Arc<Item>]) -> Option<&'a Arc<Item>> {
        let chosen = items.iter().find(|i| Some(i.id) == self.chosen);
        chosen.or(items.first())
    }

    /// `items` are the newest first. Returns a note the user sent.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        items: &[Arc<Item>],
        problem: Option<&str>,
    ) -> Option<Reply> {
        let sent = self.shown(items).and_then(|i| i.look.as_deref());
        let look = self.chosen_look.or(sent);
        if self.look != look {
            self.look = look;
            ui.ctx().request_repaint(); // the ground is drawn already
        }
        self.web.look = look;
        look.dress(ui);
        look::wear(look, || self.show_inside(ui, items, problem))
    }

    fn show_inside(
        &mut self,
        ui: &mut Ui,
        items: &[Arc<Item>],
        problem: Option<&str>,
    ) -> Option<Reply> {
        let theme = theme::current();
        ui.horizontal(|ui| {
            ui.heading("Display");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if self.full {
                    "Exit full screen"
                } else {
                    "Full screen"
                };
                if ui.button(label).clicked() {
                    self.full = !self.full;
                }
                ui.menu_button("Look", |ui| {
                    for (look, name, about) in Look::ALL {
                        let choice = ui.selectable_value(&mut self.chosen_look, look, name);
                        if choice.on_hover_text(about).clicked() {
                            ui.close();
                        }
                    }
                });
                ui.selectable_value(&mut self.all, true, "All");
                ui.selectable_value(&mut self.all, false, "This session");
            });
        });
        if let Some(problem) = problem {
            ui.label(RichText::new(problem).color(theme.amber()));
        }
        ui.add_space(4.0);
        let Some(item) = self.shown(items) else {
            self.view = None;
            ui.label(RichText::new("Nothing to show yet").color(theme.muted()));
            return None;
        };
        self.list(ui, items, item.id);
        ui.separator();
        let page = item;
        let is_page = page.kind == "web";
        let current = |f: &(u64, Arc<Item>)| is_page && (f.0, f.1.id) == (page.revision, page.id);
        self.frozen = self.frozen.take().filter(current);
        let frozen = self.frozen.as_ref().map(|(_, picture)| picture.clone());
        let item = frozen.as_ref().unwrap_or(page);

        if self
            .view
            .as_ref()
            .is_none_or(|v| (v.id, v.revision, v.look) != (item.id, item.revision, self.look))
        {
            let mut view = View {
                id: item.id,
                revision: item.revision,
                look: self.look,
                body: Body::new(item, self.look, ui.ctx()),
                camera: Camera::default(),
                target: None,
            };
            // A live preview keeps the user's zoom, and its last frame until
            // the next one is ready.
            match self.view.take().filter(|v| v.id == item.id) {
                Some(old) => {
                    view.camera = old.camera;
                    if let (Body::Picture(new), Body::Picture(old)) = (&mut view.body, old.body) {
                        new.texture = old.texture;
                    }
                }
                None => *lock(&self.status) = None,
            }
            self.view = Some(view);
        }
        let mut sent = self.note_bar(ui, item);
        if is_page {
            // The user may have followed links since the agent showed it.
            if let (Some(reply), Some(url)) = (&mut sent, self.web.address()) {
                let short: String = url.chars().take(300).collect();
                let comma = if reply.about.is_empty() { "" } else { " of " };
                reply.about += &format!("{comma}the page {short}");
                if reply.target.is_null() {
                    reply.target = json!({});
                }
                reply.target["url"] = url.into();
            }
            if frozen.is_none() {
                if let Some(png) = self.web.show(ui, page) {
                    self.frozen = freeze(page, png).map(|p| (page.revision, p));
                    ui.ctx().request_repaint();
                }
                return sent;
            }
            if ui.small_button("Back to the page").clicked() || sent.is_some() {
                self.frozen = None;
                ui.ctx().request_repaint();
            }
        }
        let view = self.view.as_mut()?;
        ui.push_id(item.id, |ui| view.show(ui, item));
        sent
    }

    fn list(&mut self, ui: &mut Ui, items: &[Arc<Item>], shown: u64) {
        let height = (items.len() as f32 * 24.0).min(120.0);
        ScrollArea::vertical()
            .id_salt("items")
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for item in items {
                    let name = if item.title.is_empty() {
                        &item.kind
                    } else {
                        &item.title
                    };
                    let source = item.source.as_ref().unwrap_or(&item.kind);
                    let row = Button::selectable(item.id == shown, RichText::new(name))
                        .right_text(RichText::new(source).small().weak())
                        .truncate();
                    if ui.add_sized([ui.available_width(), 21.0], row).clicked() {
                        // Choosing the newest one goes back to following.
                        self.chosen = (items[0].id != item.id).then_some(item.id);
                    }
                }
            });
    }

    fn note_bar(&mut self, ui: &mut Ui, item: &Arc<Item>) -> Option<Reply> {
        let theme = theme::current();
        let mut sent = None;
        egui::Panel::bottom("note")
            .show_separator_line(false)
            .show(ui, |ui| {
                let view = self.view.as_mut().filter(|v| v.target.is_some());
                if let Some(view) = view {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("✕")
                            .on_hover_text("Ask about all of it")
                            .clicked()
                        {
                            view.target = None;
                            return;
                        }
                        let about = view.target.as_ref().map_or("", |t| &t.about);
                        ui.add(
                            egui::Label::new(RichText::new(about).color(theme.accent())).truncate(),
                        );
                    });
                }
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let send =
                            ui.add_enabled(!self.note.trim().is_empty(), Button::new("Send"));
                        let field = TextEdit::singleline(&mut self.note)
                            .hint_text("Ask or tell the agent about this")
                            .desired_width(f32::INFINITY);
                        let field = ui.add(field);
                        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if (enter || send.clicked()) && !self.note.trim().is_empty() {
                            let target = self
                                .view
                                .as_ref()
                                .and_then(|v| v.target.clone())
                                .unwrap_or_default();
                            sent = Some(Reply {
                                item: item.clone(),
                                target: target.value,
                                about: target.about,
                                note: std::mem::take(&mut self.note).trim().into(),
                                area: target.area,
                            });
                        }
                    });
                });
                if let Some(status) = &*lock(&self.status) {
                    let (text, color) = match status {
                        Ok(text) => (text, theme.muted()),
                        Err(text) => (text, theme.red()),
                    };
                    ui.label(RichText::new(text).small().color(color));
                }
            });
        sent
    }
}

/// The page as an image item, with everything else the same.
fn freeze(page: &Item, png: Vec<u8>) -> Option<Arc<Item>> {
    let (width, height) = picture::size(&png).ok()?;
    let mut item = page.clone();
    item.kind = "image".into();
    item.data = json!({"width": width, "height": height});
    item.picture = Some(Arc::new(png));
    // Unlike any other, so that it is drawn anew.
    item.revision = u64::MAX - board::now();
    Some(Arc::new(item))
}

impl View {
    fn show(&mut self, ui: &mut Ui, item: &Item) {
        let theme = theme::current();
        match &mut self.body {
            Body::Picture(p) => p.show(ui, item, &mut self.camera, &mut self.target),
            Body::Code(panes) => show_code(ui, panes, &mut self.target),
            Body::Diff(diff) => show_diff(ui, diff, &mut self.target),
            Body::Table(rows) => rows.show(ui, &mut self.target),
            Body::Graph(graph, places) => {
                places.show(ui, graph, self.look, &mut self.camera, &mut self.target)
            }
            Body::Progress(p) => {
                ui.add_space(8.0);
                ui.add(egui::ProgressBar::new(p.value.clamp(0.0, 1.0)).show_percentage());
                ui.label(&p.status);
            }
            Body::File(path, size) => {
                ui.label(RichText::new(path.as_str()).monospace());
                ui.label(
                    RichText::new(format!("{:.1} MB", *size as f64 / 1e6)).color(theme.muted()),
                );
                // It is not opened, as it could be a program.
                if ui.button("Show in folder").clicked() {
                    let path = path.replace('/', "\\");
                    let _ = std::os::windows::process::CommandExt::raw_arg(
                        &mut std::process::Command::new("explorer.exe"),
                        format!("/select,\"{path}\""),
                    )
                    .spawn();
                }
            }
            Body::Colored(Colored { text, is_art, laid }) => {
                let fits = |l: &&mut (&'static Theme, _)| std::ptr::eq(l.0, theme);
                let job = match laid.as_mut().filter(fits) {
                    Some((_, job)) => job.clone(),
                    None => {
                        let job = ansi::layout(text, &FontId::monospace(MONO), theme, self.look);
                        laid.insert((theme, Arc::new(job))).1.clone()
                    }
                };
                ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                    let label = egui::Label::new(job).selectable(true);
                    ui.add(if *is_art {
                        label.extend()
                    } else {
                        label.wrap()
                    });
                });
            }
            Body::Text(text, is_art) => {
                ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                    let label = if *is_art {
                        egui::Label::new(RichText::new(text.as_str()).monospace()).extend()
                    } else {
                        egui::Label::new(text.as_str()).wrap()
                    };
                    ui.add(label.selectable(true));
                });
            }
        }
    }
}

/// Where a view that can be moved and zoomed looks.
#[derive(Clone, Copy, Default)]
struct Camera {
    /// `None` shows everything, or where the content says to start.
    at: Option<(Pos2, f32)>,
}
impl Camera {
    /// Handles the mouse, and returns how to turn content into screen places.
    fn update(
        &mut self,
        ui: &Ui,
        response: &Response,
        content: Rect,
        start: Option<(Pos2, f32)>,
        buttons: &[PointerButton],
    ) -> Lens {
        let area = response.rect;
        let fit = (area.width() / content.width()).min(area.height() / content.height());
        // A tiny picture, such as an icon, is made large.
        let most = (512.0 / content.width().max(content.height()).max(1.0)).max(2.0);
        let fit = fit.clamp(0.01, most);
        let whole = (content.center(), fit);
        // Content that would be too small to read starts larger.
        let start = start.filter(|s| fit < s.1 * 0.6);
        let (mut center, mut zoom) = self.at.or(start).unwrap_or(whole);
        if buttons.iter().any(|b| response.dragged_by(*b)) {
            center -= response.drag_delta() / zoom;
            self.at = Some((center, zoom));
        }
        if let Some(pointer) = response.hover_pos() {
            let (wheel, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let factor = (wheel * 0.004).exp() * pinch;
            if factor != 1.0 {
                let under = center + (pointer - area.center()) / zoom;
                zoom = (zoom * factor).clamp(fit.min(1.0) * 0.5, most.max(40.0) * 2.0);
                center = under - (pointer - area.center()) / zoom;
                self.at = Some((center, zoom));
            }
        }
        if response.double_clicked() {
            // All of it, and back.
            self.at = match self.at == Some(whole) {
                true => None,
                false => start.map(|_| whole),
            };
            (center, zoom) = self.at.or(start).unwrap_or(whole);
        }
        Lens { area, center, zoom }
    }
}
struct Lens {
    area: Rect,
    center: Pos2,
    zoom: f32,
}
impl Lens {
    fn to_screen(&self, p: Pos2) -> Pos2 {
        self.area.center() + (p - self.center) * self.zoom
    }
    fn rect(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.to_screen(r.min), self.to_screen(r.max))
    }
    fn to_content(&self, p: Pos2) -> Pos2 {
        self.center + (p - self.area.center()) / self.zoom
    }
}

struct Picture {
    loading: Option<Receiver<Result<ColorImage, String>>>,
    texture: Option<TextureHandle>,
    problem: Option<String>,
    size: Vec2,
    /// Where the box being drawn began.
    from: Option<Pos2>,
    /// Shows its pixels as squares when it is enlarged.
    sharp: bool,
}
impl Picture {
    fn load(item: &Arc<Item>, look: Look, ctx: &egui::Context) -> Self {
        let side = ctx.input(|i| i.max_texture_side).min(8192) as u32;
        let (tx, rx) = channel();
        let (item, ctx) = (item.clone(), ctx.clone());
        let part = |name: &str| item.data[name].as_f64().unwrap_or(1.0).max(1.0) as f32;
        let size = vec2(part("width"), part("height"));
        let is_icon = item.kind == "image" && size.max_elem() <= 128.0;
        let sharp = item.kind == "pixels" || is_icon || look == Look::Dos;
        std::thread::spawn(move || {
            let _ = tx.send(picture::shown(&item, look, side));
            ctx.request_repaint();
        });
        Self {
            loading: Some(rx),
            texture: None,
            problem: None,
            size,
            from: None,
            sharp,
        }
    }

    fn show(&mut self, ui: &mut Ui, item: &Item, camera: &mut Camera, target: &mut Option<Target>) {
        if let Some(done) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.loading = None;
            match done {
                Ok(image) => {
                    let mut options = egui::TextureOptions::LINEAR;
                    if self.sharp {
                        options.magnification = egui::TextureFilter::Nearest;
                    }
                    self.texture = Some(ui.ctx().load_texture("display", image, options));
                }
                Err(e) => self.problem = Some(e),
            }
        }
        let theme = theme::current();
        if let Some(problem) = &self.problem {
            ui.label(RichText::new(problem).color(theme.red()));
            return;
        }
        let hint = format!(
            "{} × {} · drag to mark · right-drag to move · wheel to zoom",
            self.size.x, self.size.y
        );
        ui.label(RichText::new(hint).small().color(theme.muted()));
        let response = ui.allocate_response(ui.available_size(), Sense::click_and_drag());
        let whole = Rect::from_min_size(Pos2::ZERO, self.size);
        let lens = camera.update(
            ui,
            &response,
            whole,
            None,
            &[PointerButton::Secondary, PointerButton::Middle],
        );
        let painter = ui.painter_at(lens.area);
        painter.rect_filled(lens.area, 0.0, theme.background());
        match &self.texture {
            Some(t) => {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(t.id(), lens.rect(whole), uv, Color32::WHITE);
            }
            None => {
                painter.text(
                    lens.area.center(),
                    Align2::CENTER_CENTER,
                    "Loading…",
                    FontId::default(),
                    theme.muted(),
                );
            }
        }

        let pointer = response.interact_pointer_pos().map(|p| lens.to_content(p));
        if response.drag_started_by(PointerButton::Primary) {
            let pressed = ui.input(|i| i.pointer.press_origin());
            self.from = pressed.map(|p| lens.to_content(p)).or(pointer);
        }
        if let (Some(from), Some(to)) = (self.from, pointer) {
            let marked = Rect::from_two_pos(from, to).intersect(whole);
            if marked.is_positive() {
                let area = [
                    marked.left(),
                    marked.top(),
                    marked.width().max(1.0),
                    marked.height().max(1.0),
                ];
                let area = area.map(|v| v as u32);
                let [x, y, w, h] = area;
                *target = Some(Target {
                    value: json!({"x": x, "y": y, "width": w, "height": h}),
                    about: format!("area {w}×{h} at {x},{y}"),
                    area: item.picture.is_some().then_some(area),
                });
            }
        } else if response.clicked() {
            *target = None;
        }
        if !response.dragged_by(PointerButton::Primary) {
            self.from = None;
        }
        if let Some(t) = target {
            let part = |name: &str| t.value[name].as_f64().unwrap_or(0.0) as f32;
            let marked = Rect::from_min_size(
                pos2(part("x"), part("y")),
                vec2(part("width"), part("height")),
            );
            painter.rect_stroke(
                lens.rect(marked),
                0.0,
                Stroke::new(2.0, theme.accent()),
                StrokeKind::Outside,
            );
        }
    }
}

/// A pane of code, split up once so that each frame only reads what it shows.
struct Listing {
    title: String,
    first_line: usize,
    lines: Vec<String>,
    highlight: HashSet<usize>,
    notes: HashMap<usize, String>,
    /// Characters in the widest line, with its note.
    widest: usize,
}
impl Listing {
    fn new(pane: Pane) -> Self {
        let lines: Vec<String> = pane.text.lines().map(String::from).collect();
        let notes: HashMap<usize, String> = pane
            .notes
            .into_iter()
            .filter_map(|(n, note)| Some((n.parse().ok()?, note)))
            .collect();
        let width = |(i, line): (usize, &String)| {
            let note = notes.get(&(pane.first_line + i));
            // A tab takes the room of four.
            let tabs = line.matches('\t').count();
            line.chars().count() + 3 * tabs + note.map_or(0, |n| n.chars().count() + 5)
        };
        Self {
            widest: lines.iter().enumerate().map(width).max().unwrap_or(0),
            title: pane.title,
            first_line: pane.first_line,
            highlight: pane.highlight.into_iter().collect(),
            lines,
            notes,
        }
    }
}

fn show_code(ui: &mut Ui, panes: &[Listing], target: &mut Option<Target>) {
    if panes.is_empty() {
        return;
    }
    ui.columns(panes.len(), |columns| {
        for (i, (ui, pane)) in columns.iter_mut().zip(panes).enumerate() {
            show_pane(ui, i, pane, target);
        }
    });
}

fn show_pane(ui: &mut Ui, index: usize, pane: &Listing, target: &mut Option<Target>) {
    let theme = theme::current();
    if !pane.title.is_empty() {
        ui.add(egui::Label::new(RichText::new(&pane.title).strong()).truncate());
    }
    let font = FontId::monospace(MONO);
    let (cell, height) = ui.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font) + 1.0));
    let lines = &pane.lines;
    let last = pane.first_line + lines.len();
    let gutter = (last.to_string().len() + 2) as f32 * cell;
    let picked = target
        .as_ref()
        .filter(|t| t.value["pane"] == index)
        .and_then(|t| {
            Some((
                t.value["lines"][0].as_u64()? as usize,
                t.value["lines"][1].as_u64()? as usize,
            ))
        });
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::both().id_salt(index).auto_shrink(false).show_rows(ui, height, lines.len(), |ui, range| {
        let width = (gutter + (pane.widest + 2) as f32 * cell).max(ui.available_width());
        for i in range {
            let number = pane.first_line + i;
            let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
            let painter = ui.painter();
            let is_picked = picked.is_some_and(|(a, b)| (a..=b).contains(&number));
            if is_picked {
                painter.rect_filled(rect, 0.0, theme.selection());
            } else if pane.highlight.contains(&number) {
                painter.rect_filled(rect, 0.0, theme.panel().lerp_to_gamma(theme.accent(), 0.22));
            } else if response.hovered() {
                painter.rect_filled(rect, 0.0, theme.raised(0.06));
            }
            let write = |x: f32, align, text: String, color| {
                painter.text(pos2(x, rect.center().y), align, text, font.clone(), color)
            };
            write(rect.left() + gutter - cell, Align2::RIGHT_CENTER, number.to_string(), theme.muted());
            let text = lines[i].replace('\t', "    ");
            let end = write(rect.left() + gutter, Align2::LEFT_CENTER, text, theme.foreground());
            if let Some(note) = pane.notes.get(&number) {
                write(end.right() + 2.0 * cell, Align2::LEFT_CENTER, format!("◂ {note}"), theme.accent());
            }
            if response.clicked() {
                let extend = ui.input(|i| i.modifiers.shift);
                let (from, to) = match picked.filter(|_| extend) {
                    Some((a, b)) => (a.min(number), b.max(number)),
                    None => (number, number),
                };
                let text = lines[from - pane.first_line..=to - pane.first_line].join("\n");
                let short: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
                let place = if from == to { format!("line {from}") } else { format!("lines {from}-{to}") };
                let of = if pane.title.is_empty() { String::new() } else { format!(" of {}", pane.title) };
                *target = Some(Target {
                    about: format!("{place}{of} `{short}`"),
                    value: json!({"pane": index, "title": pane.title, "lines": [from, to], "text": text}),
                    area: None,
                });
            }
        }
    });
}

fn show_diff(ui: &mut Ui, diff: &Diff, target: &mut Option<Target>) {
    let theme = theme::current();
    if diff.rows.is_empty() {
        ui.label(RichText::new("No changes").color(theme.muted()));
        return;
    }
    let mut jump = None;
    let counts = |added: usize, removed: usize| {
        let font = FontId::monospace(MONO);
        let mut text = egui::text::LayoutJob::default();
        for (sign, n, color) in [("+", added, theme.green()), (" −", removed, theme.red())] {
            let format = egui::TextFormat::simple(font.clone(), color);
            text.append(&format!("{sign}{n}"), 0.0, format);
        }
        text
    };
    ui.horizontal(|ui| {
        let files = match diff.files.len() {
            1 => "1 file".to_owned(),
            n => format!("{n} files"),
        };
        ui.menu_button(files, |ui| {
            ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                for file in &diff.files {
                    if ui.button(&file.name).clicked() {
                        jump = Some(file.row);
                        ui.close();
                    }
                }
            });
        });
        let sum = |count: fn(&changes::File) -> usize| diff.files.iter().map(count).sum();
        ui.label(counts(sum(|f| f.added), sum(|f| f.removed)));
    });
    let font = FontId::monospace(MONO);
    let (cell, height) = ui.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font) + 2.0));
    let number = (diff.highest.to_string().len() + 1) as f32 * cell;
    let gutter = 2.0 * number + 2.0 * cell;
    let picked = target.as_ref().and_then(|t| {
        let at = |i: usize| Some(t.value["rows"][i].as_u64()? as usize);
        Some((at(0)?, at(1)?))
    });
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut area = ScrollArea::both().id_salt("diff").auto_shrink(false);
    if let Some(row) = jump {
        area = area.vertical_scroll_offset(row as f32 * height);
    }
    area.show_rows(ui, height, diff.rows.len(), |ui, range| {
        let width = (gutter + (diff.widest + 2) as f32 * cell).max(ui.available_width());
        for i in range {
            let row = &diff.rows[i];
            let is_line = !matches!(row.kind, changes::Kind::File | changes::Kind::Part);
            let sense = if is_line {
                Sense::click()
            } else {
                Sense::hover()
            };
            let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
            let painter = ui.painter();
            let tint = |color| theme.panel().lerp_to_gamma(color, 0.2);
            let (fill, sign) = match row.kind {
                changes::Kind::Added => (tint(theme.green()), "+"),
                changes::Kind::Removed => (tint(theme.red()), "−"),
                changes::Kind::File => (theme.raised(0.14), ""),
                changes::Kind::Part => (theme.raised(0.05), ""),
                changes::Kind::Same => (Color32::TRANSPARENT, ""),
            };
            painter.rect_filled(rect, 0.0, fill);
            if picked.is_some_and(|(a, b)| (a..=b).contains(&i)) {
                painter.rect_filled(rect, 0.0, theme.selection());
            } else if is_line && response.hovered() {
                painter.rect_filled(rect, 0.0, theme.foreground().gamma_multiply(0.08));
            }
            let write = |x: f32, align, text: String, color| {
                painter.text(
                    pos2(rect.left() + x, rect.center().y),
                    align,
                    text,
                    font.clone(),
                    color,
                )
            };
            let file = &diff.files[row.file];
            match row.kind {
                changes::Kind::File => {
                    let end = write(cell, Align2::LEFT_CENTER, file.name.clone(), theme.accent());
                    let x = end.right() - rect.left() + cell;
                    let count = counts(file.added, file.removed);
                    let count = painter.layout_job(count);
                    let after = x + count.size().x + cell;
                    let top = rect.center().y - count.size().y / 2.0;
                    painter.galley(pos2(rect.left() + x, top), count, theme.muted());
                    write(after, Align2::LEFT_CENTER, row.text.clone(), theme.muted());
                }
                changes::Kind::Part => {
                    write(cell, Align2::LEFT_CENTER, row.text.clone(), theme.muted());
                }
                _ => {
                    for (at, n) in [(number, row.old), (2.0 * number, row.new)] {
                        let n = n.map_or(String::new(), |n| n.to_string());
                        write(at, Align2::RIGHT_CENTER, n, theme.muted());
                    }
                    let color = match row.kind {
                        changes::Kind::Added => theme.green(),
                        _ => theme.red(),
                    };
                    write(gutter - 1.5 * cell, Align2::LEFT_CENTER, sign.into(), color);
                    let text = row.text.replace('\t', "    ");
                    write(gutter, Align2::LEFT_CENTER, text, theme.foreground());
                }
            }
            if response.clicked() {
                let extend = ui.input(|i| i.modifiers.shift);
                let whole = |a: usize| {
                    diff.rows[a.min(i)..=a.max(i)]
                        .iter()
                        .all(|r| r.file == row.file)
                };
                let (from, to) = match picked.filter(|p| extend && whole(p.0) && whole(p.1)) {
                    Some((a, b)) => (a.min(i), b.max(i)),
                    None => (i, i),
                };
                *target = Some(pick(diff, from, to));
            }
        }
    });
}

/// These rows of a diff, as the agent is told about them.
fn pick(diff: &Diff, from: usize, to: usize) -> Target {
    let rows = || {
        let lines = diff.rows[from..=to].iter();
        lines.filter(|r| r.old.is_some() || r.new.is_some())
    };
    let file = &diff.files[diff.rows[from].file].name;
    // Removed lines only have a number from before the change.
    let removed = rows().all(|r| r.new.is_none());
    let numbers = || rows().filter_map(|r| if removed { r.old } else { r.new });
    let (first, last) = (numbers().min().unwrap_or(0), numbers().max().unwrap_or(0));
    let text: Vec<String> = rows()
        .map(|r| {
            let sign = match r.kind {
                changes::Kind::Added => '+',
                changes::Kind::Removed => '-',
                _ => ' ',
            };
            format!("{sign}{}", r.text)
        })
        .collect();
    let short: Vec<&str> = text.iter().flat_map(|t| t.split_whitespace()).collect();
    let short: String = short.join(" ").chars().take(120).collect();
    let was = if removed { "removed " } else { "" };
    let place = match first == last {
        true => format!("{was}line {first}"),
        false => format!("{was}lines {first}-{last}"),
    };
    Target {
        about: format!("{place} of {file} `{short}`"),
        value: json!({"file": file, "lines": [first, last], "removed": removed, "rows": [from, to],
            "text": text.join("\n")}),
        area: None,
    }
}

/// A table with the user's order and filter.
struct Rows {
    table: Table,
    cells: Vec<Vec<String>>,
    sort: Option<(usize, bool)>,
    filter: String,
    shown: Vec<usize>,
}
impl Rows {
    fn new(table: Table) -> Self {
        let text = |v: &Value| match v {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let cells: Vec<Vec<String>> = table
            .rows
            .iter()
            .map(|r| r.iter().map(text).collect())
            .collect();
        Self {
            shown: (0..cells.len()).collect(),
            table,
            cells,
            sort: None,
            filter: String::new(),
        }
    }

    fn arrange(&mut self) {
        let wanted = self.filter.to_lowercase();
        let has = |row: &Vec<String>| row.iter().any(|c| c.to_lowercase().contains(&wanted));
        self.shown = (0..self.cells.len())
            .filter(|i| has(&self.cells[*i]))
            .collect();
        let Some((column, down)) = self.sort else {
            return;
        };
        let number = |i: usize| self.table.rows[i].get(column).and_then(Value::as_f64);
        let text = |i: usize| self.cells[i].get(column);
        self.shown.sort_by(|a, b| {
            let order = match (number(*a), number(*b)) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                _ => text(*a).cmp(&text(*b)),
            };
            if down {
                order.reverse()
            } else {
                order
            }
        });
    }

    fn show(&mut self, ui: &mut Ui, target: &mut Option<Target>) {
        let theme = theme::current();
        let mut changed = false;
        ui.horizontal(|ui| {
            let field = TextEdit::singleline(&mut self.filter)
                .hint_text("Filter")
                .desired_width(180.0);
            changed = ui.add(field).changed();
            let count = format!("{} of {} rows", self.shown.len(), self.cells.len());
            ui.label(RichText::new(count).small().color(theme.muted()));
        });
        ui.add_space(4.0);
        let columns = &self.table.columns;
        let picked = target.as_ref().and_then(|t| t.value["row"].as_u64());
        let (mut sort, mut click) = (self.sort, None);
        ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .sense(Sense::click())
                .auto_shrink(false)
                .columns(
                    Column::auto().resizable(true).clip(true).at_least(50.0),
                    columns.len() - 1,
                )
                .column(Column::remainder().at_least(80.0).clip(true))
                .header(22.0, |mut row| {
                    for (i, name) in columns.iter().enumerate() {
                        row.col(|ui| {
                            let arrow = match self.sort {
                                Some((c, down)) if c == i => {
                                    if down {
                                        " ⏷"
                                    } else {
                                        " ⏶"
                                    }
                                }
                                _ => "",
                            };
                            let title = RichText::new(format!("{name}{arrow}")).strong();
                            let label = egui::Label::new(title)
                                .selectable(false)
                                .sense(Sense::click());
                            if ui.add(label).clicked() {
                                sort = Some((i, self.sort == Some((i, false))));
                            }
                        });
                    }
                })
                .body(|body| {
                    body.rows(20.0, self.shown.len(), |mut row| {
                        let at = self.shown[row.index()];
                        row.set_selected(picked == Some(at as u64));
                        for i in 0..columns.len() {
                            row.col(|ui| {
                                let text = self.cells[at].get(i).map_or("", |c| c);
                                ui.add(egui::Label::new(text).selectable(false).truncate());
                            });
                        }
                        if row.response().clicked() {
                            click = Some(at);
                        }
                    });
                });
        });
        if changed || sort != self.sort {
            self.sort = sort;
            self.arrange();
        }
        if let Some(at) = click {
            let pairs = self.table.columns.iter().zip(&self.table.rows[at]);
            let values: serde_json::Map<String, Value> =
                pairs.map(|(c, v)| (c.clone(), v.clone())).collect();
            let about: String = self.cells[at].join(" | ").chars().take(160).collect();
            *target = Some(Target {
                value: json!({"row": at, "values": values}),
                about: format!("row `{about}`"),
                area: None,
            });
        }
    }
}

/// Where a graph's boxes go: in layers, along the arrows.
struct Places {
    boxes: Vec<Rect>,
    edges: Vec<(usize, usize)>,
    down: bool,
    whole: Rect,
}
impl Places {
    fn new(graph: &Graph) -> Self {
        let count = graph.nodes.len();
        let index: HashMap<&str, usize> = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.as_str(), i))
            .collect();
        let place = |id: &str| index.get(id).copied();
        let edges: Vec<(usize, usize)> = graph
            .edges
            .iter()
            .filter_map(|e| Some((place(&e.from)?, place(&e.to)?)))
            .collect();
        let layers = layers(count, &edges);
        let down = graph.direction == "down";

        let size = |n: &Node| {
            let longest = name(n)
                .chars()
                .count()
                .max(n.detail.chars().count())
                .min(60);
            vec2(
                longest as f32 * 7.8 + 24.0,
                if n.detail.is_empty() { 28.0 } else { 44.0 },
            )
        };
        let sizes: Vec<Vec2> = graph.nodes.iter().map(size).collect();
        // Along the arrows, and across them.
        let split = |v: Vec2| if down { (v.y, v.x) } else { (v.x, v.y) };
        let (gap, space) = if down { (56.0, 24.0) } else { (72.0, 14.0) };
        let mut boxes = vec![Rect::ZERO; count];
        let mut start = 0.0;
        for layer in &layers {
            let depth = layer.iter().map(|i| split(sizes[*i]).0).fold(0.0, f32::max);
            let breadth: f32 = layer.iter().map(|i| split(sizes[*i]).1 + space).sum();
            let mut across = -breadth / 2.0;
            for i in layer {
                let at = if down {
                    pos2(across, start)
                } else {
                    pos2(start, across)
                };
                boxes[*i] = Rect::from_min_size(at, sizes[*i]);
                across += split(sizes[*i]).1 + space;
            }
            start += depth + gap;
        }
        let whole = boxes.iter().fold(Rect::NOTHING, |all, b| all.union(*b));
        let whole = if count == 0 {
            Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0))
        } else {
            whole.expand(20.0)
        };
        Self {
            boxes,
            edges,
            down,
            whole,
        }
    }

    /// Where a large graph starts: at its first box, where the text can be read.
    fn start(&self, area: &Rect) -> Option<(Pos2, f32)> {
        const ZOOM: f32 = 0.8;
        let first = self.boxes.first()?;
        let half = (area.size() / 2.0 - Vec2::splat(30.0)) / ZOOM;
        // Most of the room is for where the arrows lead.
        let middle = match self.down {
            true => pos2(first.center().x, first.top() + half.y),
            false => pos2(first.left() + half.x, first.center().y),
        };
        Some((middle, ZOOM))
    }

    fn show(
        &self,
        ui: &mut Ui,
        graph: &Graph,
        look: Look,
        camera: &mut Camera,
        target: &mut Option<Target>,
    ) {
        let theme = theme::current();
        ui.label(
            RichText::new(
                "Click a box to ask about it · drag to move · wheel to zoom · double-click for all",
            )
            .small()
            .color(theme.muted()),
        );
        let response = ui.allocate_response(ui.available_size(), Sense::click_and_drag());
        let every = [
            PointerButton::Primary,
            PointerButton::Secondary,
            PointerButton::Middle,
        ];
        let lens = camera.update(
            ui,
            &response,
            self.whole,
            self.start(&response.rect),
            &every,
        );
        let painter = ui.painter_at(lens.area);
        painter.rect_filled(lens.area, 0.0, theme.background());
        let picked = target
            .as_ref()
            .and_then(|t| t.value["node"].as_str())
            .map(String::from);
        let readable = lens.zoom > 0.35;
        let small = FontId::monospace(10.5 * lens.zoom);
        let pointer = response.hover_pos().map(|p| lens.to_content(p));
        let over = pointer.and_then(|p| self.boxes.iter().position(|b| b.contains(p)));
        // The arrows of this box stand out from the others.
        let marked = over.or_else(|| {
            let id = picked.as_ref()?;
            graph.nodes.iter().position(|n| n.id == *id)
        });

        for (edge, (a, b)) in graph.edges.iter().zip(&self.edges) {
            let (from, to) = (lens.rect(self.boxes[*a]), lens.rect(self.boxes[*b]));
            if !from
                .union(to)
                .expand(50.0 * lens.zoom)
                .intersects(lens.area)
            {
                continue;
            }
            let (start, end, bend) = if self.down {
                (
                    from.center_bottom(),
                    to.center_top(),
                    vec2(0.0, 36.0 * lens.zoom),
                )
            } else {
                (
                    from.right_center(),
                    to.left_center(),
                    vec2(44.0 * lens.zoom, 0.0),
                )
            };
            let near = marked.is_some_and(|m| m == *a || m == *b);
            let color = match (near, marked) {
                (true, _) => theme.accent(),
                (_, Some(_)) => theme.muted().gamma_multiply(0.35),
                _ => theme.muted(),
            };
            let stroke = Stroke::new(if near { 2.0 } else { 1.0 }, color);
            let points = [start, start + bend, end - bend, end];
            if look == Look::Dos {
                let middle = start.lerp(end, 0.5);
                let (one, two) = if self.down {
                    (pos2(start.x, middle.y), pos2(end.x, middle.y))
                } else {
                    (pos2(middle.x, start.y), pos2(middle.x, end.y))
                };
                painter.line(vec![start, one, two, end], stroke);
            } else {
                painter.add(CubicBezierShape::from_points_stroke(
                    points,
                    false,
                    Color32::TRANSPARENT,
                    stroke,
                ));
            }
            let (back, side) = (
                bend.normalized() * 7.0 * lens.zoom,
                bend.normalized().rot90() * 3.5 * lens.zoom,
            );
            let tip = vec![end, end - back + side, end - back - side];
            painter.add(egui::Shape::convex_polygon(tip, color, Stroke::NONE));
            if readable && !edge.label.is_empty() {
                let label =
                    painter.layout_no_wrap(edge.label.clone(), small.clone(), theme.muted());
                let place = Align2::CENTER_CENTER.anchor_size(start.lerp(end, 0.5), label.size());
                painter.rect_filled(place.expand(2.0), 2.0, theme.background());
                painter.galley(place.min, label, theme.muted());
            }
        }
        for (i, node) in graph.nodes.iter().enumerate() {
            let rect = lens.rect(self.boxes[i]);
            if !rect.intersects(lens.area) {
                continue;
            }
            let color = named_color(&node.color, theme);
            let fill = theme
                .panel()
                .lerp_to_gamma(color, if over == Some(i) { 0.35 } else { 0.18 });
            let width = if picked.as_deref() == Some(&node.id) {
                3.0
            } else {
                1.2
            };
            let dos = look == Look::Dos;
            painter.rect(
                rect,
                if dos { 0.0 } else { 5.0 * lens.zoom },
                fill,
                Stroke::new(width, color),
                StrokeKind::Inside,
            );
            if dos {
                // The double line that boxes had.
                let inside = rect.shrink(3.0 * lens.zoom);
                painter.rect_stroke(inside, 0.0, Stroke::new(1.0, color), StrokeKind::Inside);
            }
            if !readable {
                continue;
            }
            let cut = |s: &str| s.chars().take(60).collect::<String>();
            let line = |y: f32, text: &str, font: FontId, color| {
                painter.text(
                    pos2(rect.center().x, rect.top() + y * lens.zoom),
                    Align2::CENTER_CENTER,
                    cut(text),
                    font,
                    color,
                );
            };
            line(
                14.0,
                name(node),
                FontId::monospace(12.5 * lens.zoom),
                theme.foreground(),
            );
            if !node.detail.is_empty() {
                line(31.0, &node.detail, small.clone(), theme.muted());
            }
        }
        if response.clicked() {
            *target = over.map(|i| {
                let node = &graph.nodes[i];
                let detail = if node.detail.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", node.detail)
                };
                Target {
                    value: json!({"node": node.id, "label": node.label, "detail": node.detail}),
                    about: format!("box `{}`{detail}", name(node)),
                    area: None,
                }
            });
        }
    }
}

fn name(node: &Node) -> &str {
    if node.label.is_empty() {
        &node.id
    } else {
        &node.label
    }
}

fn named_color(name: &str, theme: &Theme) -> Color32 {
    match name {
        "green" => theme.green(),
        "amber" => theme.amber(),
        "red" => theme.red(),
        "accent" => theme.accent(),
        _ => Color32::from_hex(name).unwrap_or(theme.muted()),
    }
}

/// Puts each node after the ones that point to it, ignoring arrows that close
/// a loop, then orders each layer to follow the one before.
fn layers(count: usize, edges: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let (mut next, mut before) = (vec![vec![]; count], vec![vec![]; count]);
    for (a, b) in edges {
        next[*a].push(*b);
    }
    // Depth first. A node is finished after all it leads to.
    let (mut state, mut finished) = (vec![0u8; count], Vec::new());
    for start in 0..count {
        if state[start] != 0 {
            continue;
        }
        let mut stack = vec![(start, 0)];
        state[start] = 1;
        while let Some((at, step)) = stack.last_mut() {
            let node = *at;
            let Some(&to) = next[node].get(*step) else {
                state[node] = 2;
                finished.push(node);
                stack.pop();
                continue;
            };
            *step += 1;
            if state[to] != 1 {
                before[to].push(node); // not a loop
            }
            if state[to] == 0 {
                state[to] = 1;
                stack.push((to, 0));
            }
        }
    }
    let mut depth = vec![0; count];
    for node in finished.into_iter().rev() {
        depth[node] = before[node]
            .iter()
            .map(|b| depth[*b] + 1)
            .max()
            .unwrap_or(0);
    }
    let mut layers = vec![vec![]; depth.iter().max().map_or(0, |d| d + 1)];
    (0..count).for_each(|i| layers[depth[i]].push(i));
    let mut rank = vec![0.0f32; count];
    for layer in &mut layers {
        let middle = |i: &usize| {
            let ranks = before[*i].iter().map(|b| rank[*b]);
            ranks.sum::<f32>() / before[*i].len().max(1) as f32
        };
        layer.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
        let size = layer.len() as f32;
        for (i, node) in layer.iter().enumerate() {
            rank[*node] = (i as f32 + 0.5) / size;
        }
    }
    layers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_lines_can_be_scrolled_to_their_end() {
        let pane =
            json!({"text": "ab\n\tcd", "first_line": 7, "notes": {"7": "why"}, "highlight": [8]});
        let listing = Listing::new(board::parse(&pane).unwrap());
        // "ab", two spaces, a mark, a space and the note, and one to spare.
        assert_eq!((listing.lines.len(), listing.widest), (2, 10));
        assert_eq!((&*listing.notes[&7], listing.highlight.len()), ("why", 1));
        let tabs = json!({"text": "\t\tcd"});
        assert_eq!(Listing::new(board::parse(&tabs).unwrap()).widest, 10);
        assert_eq!(Diff::parse("@@ -0,0 +1 @@\n+\t\t\t\tabcd\n").widest, 20);
    }

    #[test]
    fn names_the_lines_picked_in_a_diff() {
        let diff =
            Diff::parse("--- a/x.rs\n+++ b/x.rs\n@@ -4,2 +4,3 @@\n-old\n+new\n+  more\n same\n");
        let both = pick(&diff, 2, 4);
        assert_eq!(both.about, "lines 4-5 of x.rs `-old +new + more`");
        assert_eq!(both.value["text"], "-old\n+new\n+  more");
        assert_eq!(pick(&diff, 2, 2).about, "removed line 4 of x.rs `-old`");
    }

    #[test]
    fn layers_follow_the_arrows() {
        // A loop back to the start, a call to itself, and a shortcut.
        let edges = [(0, 1), (1, 2), (2, 0), (1, 1), (0, 2), (3, 2)];
        assert_eq!(layers(5, &edges), [vec![0, 3, 4], vec![1], vec![2]]);
        assert!(layers(0, &[]).is_empty());
    }

    #[test]
    fn boxes_do_not_overlap() {
        let nodes: Vec<Value> = (0..30)
            .map(|i| json!({"id": i.to_string(), "detail": "0x1"}))
            .collect();
        let edges: Vec<Value> = (1..30)
            .map(|i| json!({"from": (i / 3).to_string(), "to": i.to_string()}))
            .collect();
        for direction in ["right", "down"] {
            let graph = json!({"nodes": nodes, "edges": edges, "direction": direction});
            let places = Places::new(&board::parse(&graph).unwrap());
            for (i, a) in places.boxes.iter().enumerate() {
                assert!(places.boxes[..i].iter().all(|b| !a.intersects(*b)));
            }
        }
    }

    #[test]
    fn large_graphs_start_at_the_first_box() {
        let nodes: Vec<Value> = (0..200).map(|i| json!({"id": i.to_string()})).collect();
        let edges: Vec<Value> = (1..200)
            .map(|i| json!({"from": (i / 4).to_string(), "to": i.to_string()}))
            .collect();
        let graph: Graph = board::parse(&json!({"nodes": nodes, "edges": edges})).unwrap();
        let places = Places::new(&graph);
        let ctx = egui::Context::default();
        let (mut camera, mut target) = (Camera::default(), None);
        // Returns how many arrows stand out.
        let mut frame = |camera: &mut Camera, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0))),
                events,
                ..Default::default()
            };
            let drawn = ctx.run_ui(input, |ui| {
                places.show(ui, &graph, Look::Window, camera, &mut target);
            });
            let accent = egui::epaint::ColorMode::Solid(theme::current().accent());
            let marked = |s: &&egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::CubicBezier(c) if c.stroke.color == accent);
            drawn.shapes.iter().filter(marked).count()
        };
        let whole = Some(places.whole.center());
        let at = pos2(45.0, 310.0); // the first box
        frame(&mut camera, vec![]);
        assert_eq!(frame(&mut camera, vec![]), 0);
        frame(&mut camera, vec![egui::Event::PointerMoved(at)]);
        assert_eq!(frame(&mut camera, vec![]), 3, "its arrows");
        for center in [whole, None] {
            for pressed in [true, false, true, false] {
                let event = egui::Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                frame(&mut camera, vec![event]);
            }
            assert_eq!(camera.at.map(|a| a.0), center);
            for _ in 0..60 {
                frame(&mut camera, vec![]);
            }
        }
    }

    #[test]
    fn tables_sort_numbers_and_filter() {
        let table =
            json!({"columns": ["n", "size"], "rows": [["a", 10], ["b", 9], ["ab", 100], ["c"]]});
        let mut rows = Rows::new(board::parse(&table).unwrap());
        rows.filter = "A".into();
        rows.sort = Some((1, true));
        rows.arrange();
        assert_eq!(rows.shown, [2, 0]);
    }
}
