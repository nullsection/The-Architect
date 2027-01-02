//! Draws a session's terminal and turns egui input into terminal input.

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use eframe::egui::{
    self, pos2, vec2, Color32, Event, EventFilter, FontId, IMEPurpose, Id, ImeEvent, Key,
    KeyboardShortcut, Modifiers, PointerButton, Rect, Response, Sense, Stroke, StrokeKind, Ui,
};

use crate::rain;
use crate::scene;
use crate::session::{Kind, Session, Size};
use crate::talk_key;
use crate::theme::{self, Theme};

const FONT_SIZE: f32 = 14.0;
const BAR_WIDTH: f32 = 12.0;

/// What the terminal may do with the keyboard this frame.
pub struct Keyboard {
    /// False while a dialog is open.
    pub enabled: bool,
    pub talk_key: KeyboardShortcut,
    pub talk_key_down: bool,
}

/// Where the terminal's rows go in the window.
#[derive(Clone, Copy)]
struct Layout {
    text: Rect,
    cell: egui::Vec2,
    cols: usize,
    rows: usize,
    /// Rows of earlier output above the terminal's own screen.
    above: usize,
}

impl Layout {
    /// The other window decides a mirrored session's size. If there is more
    /// room here, its prompt stays at the bottom, with earlier output above.
    fn new(area: Rect, cell: egui::Vec2, size: Size, mirrored: bool) -> Self {
        let (cols, screen) = (size.cols as usize, size.rows as usize);
        if !mirrored {
            return Self {
                text: area,
                cell,
                cols,
                rows: screen,
                above: 0,
            };
        }
        let rows = ((area.height() / cell.y) as usize).max(screen);
        let top = (area.bottom() - rows as f32 * cell.y).max(area.top());
        Self {
            text: area.with_min_y(top),
            cell,
            cols,
            rows,
            above: rows - screen,
        }
    }
    /// The terminal's line on a row, when scrolled back by `offset`.
    fn line(&self, row: usize, offset: usize) -> Line {
        Line(row as i32 - (self.above + offset) as i32)
    }
}

pub fn show(ui: &mut Ui, session: &mut Session, keys: Keyboard) -> Response {
    let measure =
        |font: &FontId| ui.fonts_mut(|f| vec2(f.glyph_width(font, 'M'), f.row_height(font)));
    let mut font = FontId::monospace(FONT_SIZE);
    let mut cell = measure(&font);
    let full = ui.available_rect_before_wrap();
    let area = full.with_max_x(full.right() - BAR_WIDTH);
    let size = Size {
        cols: ((area.width() / cell.x) as u16).max(20),
        rows: ((area.height() / cell.y) as u16).max(5),
    };
    session.resize(size);
    let size = session.term_size();
    if session.is_mirrored() {
        // The other window decides the size, so shrink the text to fit.
        let fit = (area.width() / (cell.x * size.cols as f32))
            .min(area.height() / (cell.y * size.rows as f32));
        if fit < 1.0 {
            font.size = (FONT_SIZE * fit * 4.0).floor().max(24.0) / 4.0;
            cell = measure(&font);
        }
    }

    let response = ui.interact(
        area,
        ui.scope_id().with(session.id),
        Sense::click_and_drag(),
    );
    ui.advance_cursor_after_rect(full);
    response.context_menu(|ui| {
        let can_copy = selected(session).is_some();
        let button = |text, keys| egui::Button::new(text).shortcut_text(keys);
        if ui
            .add_enabled(can_copy, button("Copy", "Ctrl+C"))
            .on_disabled_hover_text("Drag over some text first")
            .clicked()
        {
            copy(ui, session);
            ui.close();
        }
        if ui.add(button("Paste", "Ctrl+V")).clicked() {
            request_paste(ui);
            ui.close();
        }
    });
    let layout = Layout::new(area, cell, size, session.is_mirrored());
    let bar = full.with_min_x(area.right() + 3.0);
    let dragging = scroll_bar(ui, session, bar, layout.above);
    if dragging {
        ui.memory_mut(|m| m.request_focus(response.id)); // keep typing
    }
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    let focused = response.has_focus() && keys.enabled;
    if focused {
        // Claude needs Tab, arrows and Escape, so egui must not take them.
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
        let events = ui.input(|i| i.events.clone());
        for event in talk_key::without(keys.talk_key, keys.talk_key_down, events) {
            keyboard(ui, session, event, composing(&response));
        }
    }
    mouse(ui, session, &response, layout);
    {
        // The rows above already show the start of the history.
        let mut term = session.term();
        let furthest = term.history_size().saturating_sub(layout.above);
        let past = term.grid().display_offset().saturating_sub(furthest);
        if past > 0 {
            term.scroll_display(Scroll::Delta(-(past as i32)));
        }
    }
    if !focused {
        ui.data_mut(|d| d.remove::<String>(composing(&response)));
    }
    if theme::current().shader.is_empty() {
        ui.painter()
            .rect_filled(area, 0.0, theme::current().background());
    }
    let composed = ui.data(|d| d.get_temp::<String>(composing(&response)));
    let cursor = paint(
        ui,
        session,
        layout,
        &font,
        focused,
        &composed.unwrap_or_default(),
    );
    if focused {
        // Lets Windows' input methods work, and puts their list by the cursor.
        ui.output_mut(|o| {
            o.ime = Some(egui::output::IMEOutput {
                purpose: IMEPurpose::Terminal,
                rect: area,
                cursor_rect: cursor,
                should_interrupt_composition: false,
            })
        });
    }
    response
}

/// Where the text still being composed by an input method is kept.
fn composing(response: &Response) -> Id {
    response.id.with("composing")
}

/// Shows how far back the view is, and drags or jumps to another place.
/// Returns whether it is being used.
fn scroll_bar(ui: &mut Ui, session: &Session, bar: Rect, above: usize) -> bool {
    let mut term = session.term();
    let history = term.history_size().saturating_sub(above);
    let rows = term.screen_lines() + above;
    // A full-screen program scrolls its own content.
    if history == 0 || term.mode().contains(TermMode::ALT_SCREEN) {
        return false;
    }
    let response = ui.interact(
        bar,
        ui.scope_id().with((session.id, "bar")),
        Sense::click_and_drag(),
    );
    let height = (bar.height() * rows as f32 / (history + rows) as f32).max(28.0);
    let travel = (bar.height() - height).max(1.0);
    let handle = |offset: usize| {
        let top = bar.top() + travel * (1.0 - offset as f32 / history as f32);
        Rect::from_min_size(pos2(bar.left(), top), vec2(bar.width(), height))
    };
    let used = response.is_pointer_button_down_on();
    if let Some(pos) = response.interact_pointer_pos().filter(|_| used) {
        // Where on the handle it was taken. Elsewhere, its middle jumps there.
        let id = response.id.with("grip");
        let pressed = ui.input(|i| i.pointer.any_pressed());
        if pressed {
            let now = handle(term.grid().display_offset());
            let grip = if now.contains(pos) {
                pos.y - now.top()
            } else {
                height / 2.0
            };
            ui.data_mut(|d| d.insert_temp(id, grip));
        }
        let grip = ui.data(|d| d.get_temp(id)).unwrap_or(height / 2.0);
        let part = ((pos.y - grip - bar.top()) / travel).clamp(0.0, 1.0);
        let wanted = ((1.0 - part) * history as f32).round() as i32;
        let offset = term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(wanted - offset));
    }
    let theme = theme::current();
    let shade = if used || response.hovered() {
        0.5
    } else {
        0.28
    };
    let painter = ui.painter();
    painter.rect_filled(bar, 4.0, theme.raised(0.06));
    let handle = handle(term.grid().display_offset());
    painter.rect_filled(handle, 4.0, theme.raised(shade));
    used
}

fn type_in(session: &Session, bytes: impl Into<Vec<u8>>) {
    {
        let mut term = session.term();
        term.selection = None;
        term.scroll_display(Scroll::Bottom);
    }
    session.input.send(bytes);
}

fn keyboard(ui: &Ui, session: &Session, event: Event, composing: Id) {
    let alt = ui.input(|i| i.modifiers.alt && !i.modifiers.ctrl);
    match event {
        Event::Text(text) => type_in(session, if alt { format!("\x1b{text}") } else { text }),
        Event::Copy => {
            if !copy(ui, session) {
                type_in(session, *b"\x03");
            }
        }
        Event::Cut => type_in(session, *b"\x18"),
        Event::Paste(text) => {
            let bracketed =
                session.is_mirrored() || session.term().mode().contains(TermMode::BRACKETED_PASTE);
            type_in(session, paste(&text, bracketed));
        }
        // The agent reads the image itself: Claude on Alt+V, Codex on Ctrl+V.
        Event::PasteImage(_) => match session.kind {
            Kind::Claude => type_in(session, *b"\x1bv"),
            Kind::Codex => type_in(session, *b"\x16"),
        },
        Event::Ime(ImeEvent::Preedit { text, .. }) => {
            ui.data_mut(|d| d.insert_temp(composing, text));
        }
        Event::Ime(ImeEvent::Commit(text)) => {
            ui.data_mut(|d| d.remove::<String>(composing));
            type_in(session, text);
        }
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            // As in other Windows terminals.
            if modifiers.ctrl && modifiers.shift && matches!(key, Key::C | Key::V) {
                match key {
                    Key::C => _ = copy(ui, session),
                    _ => request_paste(ui),
                }
                return;
            }
            let page = match key {
                Key::PageUp => Some(Scroll::PageUp),
                Key::PageDown => Some(Scroll::PageDown),
                Key::Home => Some(Scroll::Top),
                Key::End => Some(Scroll::Bottom),
                _ => None,
            };
            if let Some(page) = page.filter(|_| modifiers.shift_only()) {
                session.term().scroll_display(page);
                return;
            }
            let app_cursor = session.term().mode().contains(TermMode::APP_CURSOR);
            if let Some(bytes) = key_bytes(key, modifiers, app_cursor) {
                type_in(session, bytes);
            }
        }
        _ => {}
    }
}

/// Copies the selected text, if there is any.
fn copy(ui: &Ui, session: &Session) -> bool {
    let selected = selected(session);
    if let Some(text) = &selected {
        ui.copy_text(text.clone());
        session.term().selection = None;
    }
    selected.is_some()
}
fn selected(session: &Session) -> Option<String> {
    let text = session.term().selection_to_string();
    text.filter(|t| !t.is_empty())
}

/// The clipboard arrives as a paste event in the next frame.
fn request_paste(ui: &Ui) {
    ui.ctx()
        .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
}

fn paste(text: &str, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        // Without escapes, pasted text cannot end the paste early and act as keys.
        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
    } else {
        text
    }
}

/// Keys that do not arrive as text.
fn key_bytes(key: Key, m: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let code = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let letter = |c: char| match (code, app_cursor) {
        (1, true) => format!("\x1bO{c}"),
        (1, false) => format!("\x1b[{c}"),
        _ => format!("\x1b[1;{code}{c}"),
    };
    let tilde = |n: u8| {
        if code == 1 {
            format!("\x1b[{n}~")
        } else {
            format!("\x1b[{n};{code}~")
        }
    };
    let text = match key {
        Key::Enter if m.shift || m.alt => "\x1b\r".into(), // new line in Claude's prompt
        Key::Enter => "\r".into(),
        Key::Backspace if m.ctrl => "\x17".into(),
        Key::Backspace if m.alt => "\x1b\x7f".into(),
        Key::Backspace => "\x7f".into(),
        Key::Tab if m.shift => "\x1b[Z".into(),
        Key::Tab if !m.ctrl => "\t".into(),
        Key::Escape => "\x1b".into(),
        Key::ArrowUp => letter('A'),
        Key::ArrowDown => letter('B'),
        Key::ArrowRight => letter('C'),
        Key::ArrowLeft => letter('D'),
        Key::Home => letter('H'),
        Key::End => letter('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        _ if m.ctrl && !m.alt => {
            // C, X and V arrive as Copy, Cut and Paste.
            let c = match key.name().as_bytes() {
                [c @ b'A'..=b'Z'] if !matches!(c, b'C' | b'X' | b'V') => c - b'A' + 1,
                _ if key == Key::OpenBracket => 0x1b,
                _ if key == Key::CloseBracket => 0x1d,
                _ if key == Key::Backslash => 0x1c,
                _ => return None,
            };
            return Some(vec![c]);
        }
        _ => return None,
    };
    Some(text.into_bytes())
}

fn mouse(ui: &Ui, session: &Session, response: &Response, layout: Layout) {
    let Layout { text, cell, .. } = layout;
    let Some(pos) = response.interact_pointer_pos().or(response.hover_pos()) else {
        return;
    };
    let x = ((pos.x - text.left()) / cell.x).max(0.0);
    let column = (x as usize).min(layout.cols - 1);
    let row = (((pos.y - text.top()) / cell.y).max(0.0) as usize).min(layout.rows - 1);
    let side = if x.fract() < 0.5 {
        Side::Left
    } else {
        Side::Right
    };

    let mut term = session.term();
    let line = layout.line(row, term.grid().display_offset());
    let point = Point::new(line.max(term.topmost_line()), Column(column));
    if response.drag_started_by(PointerButton::Primary) {
        term.selection = Some(Selection::new(SelectionType::Simple, point, side));
    } else if response.dragged_by(PointerButton::Primary) {
        if let Some(s) = &mut term.selection {
            s.update(point, side);
        }
    } else if response.double_clicked() {
        term.selection = Some(Selection::new(SelectionType::Semantic, point, side));
    } else if response.clicked() {
        term.selection = None;
    }

    if response.hovered() {
        let id = response.id.with("scroll");
        let pending = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0)
            + ui.input(|i| i.smooth_scroll_delta().y) / cell.y;
        let lines = pending as i32;
        ui.data_mut(|d| d.insert_temp(id, pending - lines as f32));
        if lines != 0 {
            let mode = *term.mode();
            if mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE) {
                let button = if lines > 0 { 64 } else { 65 };
                let report = format!("\x1b[<{button};{};{}M", column + 1, row + 1);
                session
                    .input
                    .send(report.repeat(lines.unsigned_abs() as usize));
            } else if mode.contains(TermMode::ALT_SCREEN) {
                let arrow = if lines > 0 { "\x1b[A" } else { "\x1b[B" };
                session
                    .input
                    .send(arrow.repeat(lines.unsigned_abs() as usize));
            } else {
                term.scroll_display(Scroll::Delta(lines));
            }
        }
    }
}

struct Glyph {
    c: char,
    /// Accents and vowel signs that belong on `c`.
    marks: String,
    fg: Color32,
    bg: Color32,
    flags: Flags,
}

impl Glyph {
    fn is_plain(&self) -> bool {
        self.c.is_ascii() && self.marks.is_empty()
    }
}

/// The parts of a row with text in them, as start and length. Small gaps
/// belong to the text.
fn words(row: &[Glyph]) -> Vec<(usize, usize)> {
    let mut parts: Vec<(usize, usize)> = Vec::new();
    for x in (0..row.len()).filter(|x| row[*x].c != ' ') {
        match parts.last_mut() {
            Some((start, len)) if x - (*start + *len) < 4 => *len = x + 1 - *start,
            _ => parts.push((x, 1)),
        }
    }
    parts
}

/// Returns where the cursor is.
fn paint(
    ui: &Ui,
    session: &Session,
    layout: Layout,
    font: &FontId,
    focused: bool,
    composed: &str,
) -> Rect {
    let theme = theme::current();
    let Layout {
        text: area, cell, ..
    } = layout;
    // Copy the screen out first, so layout does not hold up the reader thread.
    let (rows, cursor) = {
        let term = session.term();
        let content = term.renderable_content();
        let (offset, selection) = (content.display_offset, content.selection);
        let mut rows: Vec<Vec<Glyph>> = Vec::with_capacity(layout.rows);
        rows.resize_with(layout.rows, Vec::new);
        let cells = (0..layout.rows)
            .map(|row| (row, layout.line(row, offset)))
            .filter(|(_, line)| (term.topmost_line()..=term.bottommost_line()).contains(line))
            .flat_map(|(row, line)| (0..term.columns()).map(move |c| (row, line, Column(c))));
        // Neighbours mostly share their colours, so the last answer is kept.
        let mut legible = None;
        for (row, line, column) in cells {
            let item = &term.grid()[line][column];
            let flags = item.flags;
            let (mut fg, mut bg) = (
                color(item.fg, content.colors, theme, false),
                color(item.bg, content.colors, theme, true),
            );
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::DIM) {
                fg = fg.lerp_to_gamma(bg, 0.4);
            }
            if selection.is_some_and(|s| s.contains(Point::new(line, column))) {
                bg = theme.selection();
            }
            let hidden = flags.intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER);
            let c = if hidden { ' ' } else { item.c };
            // Block characters are drawings, so they stay as they are.
            if c != ' ' && !('\u{2580}'..='\u{259f}').contains(&c) {
                let ratio = if flags.contains(Flags::DIM) { 2.5 } else { 3.0 };
                let asked = (fg, bg, ratio);
                fg = match legible {
                    Some((last, given)) if last == asked => given,
                    _ => theme.legible(fg, bg, ratio),
                };
                legible = Some((asked, fg));
            }
            let marks = item.zerowidth().filter(|_| !hidden).unwrap_or_default();
            rows[row].push(Glyph {
                c,
                marks: marks.iter().collect(),
                fg,
                bg,
                flags,
            });
        }
        let c = content.cursor;
        let shape = if offset == 0 {
            c.shape
        } else {
            CursorShape::Hidden
        };
        (rows, (c.point.line, c.point.column, shape))
    };

    let painter = ui.painter_at(area);
    let default_bg = theme.background();
    let at = |row: usize, col: usize| {
        pos2(
            area.left() + col as f32 * cell.x,
            area.top() + row as f32 * cell.y,
        )
    };
    let typing = cursor.0 .0.max(0) as usize + layout.above;
    rain::draw(ui, area, cell, font, |x, y| {
        let near = x.saturating_sub(2)..=x + 2;
        let empty = |g: &Glyph| g.c == ' ' && g.bg == default_bg;
        y != typing
            && rows
                .get(y)
                .is_none_or(|row| near.into_iter().all(|x| row.get(x).is_none_or(empty)))
    });
    let behind = scene::behind_text(theme);
    for (y, row) in rows.iter().enumerate() {
        for (x, len) in behind.map(|_| words(row)).unwrap_or_default() {
            let size = vec2((len as f32 + 0.8) * cell.x, cell.y);
            let place = Rect::from_min_size(at(y, x) - vec2(0.4 * cell.x, 0.0), size);
            painter.rect_filled(place, 0.0, behind.unwrap_or_default());
        }
        for (x, len) in runs(row, |a, b| a.bg == b.bg) {
            if row[x].bg != default_bg {
                painter.rect_filled(
                    Rect::from_min_size(at(y, x), vec2(len as f32 * cell.x, cell.y)),
                    0.0,
                    row[x].bg,
                );
            }
        }
        // ASCII is drawn in runs. Other characters may come from a fallback
        // font with a different width, so each is placed on its own cell.
        let same = |a: &Glyph, b: &Glyph| {
            a.fg == b.fg && a.flags == b.flags && a.is_plain() && b.is_plain()
        };
        for (x, len) in runs(row, same) {
            let (glyphs, g) = (&row[x..x + len], &row[x]);
            let origin = at(y, x);
            if glyphs.iter().any(|g| g.c != ' ' || !g.marks.is_empty()) {
                let mut text = String::with_capacity(len);
                for g in glyphs {
                    text.push(g.c);
                    text.push_str(&g.marks);
                }
                let galley = painter.layout_no_wrap(text, font.clone(), g.fg);
                painter.galley(origin, galley.clone(), g.fg);
                if g.flags.contains(Flags::BOLD) {
                    painter.galley(origin + vec2(0.4, 0.0), galley, g.fg);
                }
            }
            let line = |dy: f32| {
                let y = origin.y + dy;
                painter.hline(
                    origin.x..=origin.x + len as f32 * cell.x,
                    y,
                    Stroke::new(1.0, g.fg),
                );
            };
            if g.flags.intersects(Flags::ALL_UNDERLINES) {
                line(cell.y - 1.5);
            }
            if g.flags.contains(Flags::STRIKEOUT) {
                line(cell.y * 0.55);
            }
        }
    }
    let (Line(line), Column(column), shape) = cursor;
    let rect = Rect::from_min_size(at(line.max(0) as usize + layout.above, column), cell);
    let color = theme.foreground();
    if !composed.is_empty() {
        let galley = painter.layout_no_wrap(composed.into(), font.clone(), color);
        let size = vec2(galley.size().x, cell.y);
        let shown = Rect::from_min_size(rect.min, size);
        painter.rect_filled(shown, 0.0, theme.selection());
        painter.galley(rect.min, galley, color);
        painter.hline(
            shown.x_range(),
            shown.bottom() - 1.0,
            Stroke::new(1.0, color),
        );
        return shown;
    }
    match shape {
        CursorShape::Hidden => {}
        _ if !focused => {
            painter.rect_stroke(rect, 0.0, Stroke::new(1.0, color), StrokeKind::Inside);
        }
        CursorShape::Beam => {
            painter.rect_filled(rect.with_max_x(rect.left() + 2.0), 0.0, color);
        }
        CursorShape::Underline => {
            painter.rect_filled(rect.with_min_y(rect.bottom() - 2.0), 0.0, color);
        }
        _ => {
            painter.rect_filled(rect, 0.0, color.gamma_multiply(0.6));
        }
    }
    rect
}

/// Splits a row into (start, length) runs of matching neighbours.
fn runs(row: &[Glyph], same: impl Fn(&Glyph, &Glyph) -> bool) -> Vec<(usize, usize)> {
    let mut start = 0;
    row.chunk_by(same)
        .map(|run| {
            start += run.len();
            (start - run.len(), run.len())
        })
        .collect()
}

fn rgb(c: Rgb) -> Color32 {
    Color32::from_rgb(c.r, c.g, c.b)
}

fn color(
    color: Color,
    overrides: &alacritty_terminal::term::color::Colors,
    theme: &Theme,
    behind: bool,
) -> Color32 {
    match color {
        Color::Spec(c) => theme.adapt(rgb(c), behind),
        Color::Indexed(i) => overrides[i as usize]
            .map(rgb)
            .unwrap_or_else(|| indexed(i, theme, behind)),
        Color::Named(n) => overrides[n].map(rgb).unwrap_or_else(|| match n {
            NamedColor::Background => theme.background(),
            n if (n as usize) < 16 => theme.terminal(n as usize, behind),
            n if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize)
                .contains(&(n as usize)) =>
            {
                theme
                    .terminal(n as usize - NamedColor::DimBlack as usize, behind)
                    .lerp_to_gamma(theme.background(), 0.34)
            }
            _ => theme.foreground(),
        }),
    }
}

/// The xterm 256-colour palette, in the theme's colours.
fn indexed(i: u8, theme: &Theme, behind: bool) -> Color32 {
    match i {
        0..=15 => theme.terminal(i as usize, behind),
        _ => theme.adapt(xterm(i), behind),
    }
}
pub fn xterm(i: u8) -> Color32 {
    if i >= 232 {
        return Color32::from_gray(8 + (i - 232) * 10);
    }
    let i = i - 16;
    let level = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
    Color32::from_rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let k =
            |key, m, app| String::from_utf8(key_bytes(key, m, app).unwrap_or_default()).unwrap();
        assert_eq!(k(Key::Enter, Modifiers::NONE, false), "\r");
        assert_eq!(k(Key::Enter, Modifiers::SHIFT, false), "\x1b\r");
        assert_eq!(k(Key::ArrowUp, Modifiers::NONE, false), "\x1b[A");
        assert_eq!(k(Key::ArrowUp, Modifiers::NONE, true), "\x1bOA");
        assert_eq!(k(Key::ArrowLeft, Modifiers::CTRL, true), "\x1b[1;5D");
        assert_eq!(k(Key::R, Modifiers::CTRL, false), "\x12");
        assert_eq!(k(Key::V, Modifiers::CTRL, false), "");
        assert_eq!(k(Key::R, Modifiers::NONE, false), ""); // arrives as text
    }
    #[test]
    fn mirrored_prompt_stays_at_the_bottom() {
        let area = Rect::from_min_size(pos2(0.0, 10.0), vec2(800.0, 1005.0));
        let size = |rows| Size { cols: 80, rows };
        let l = Layout::new(area, vec2(10.0, 20.0), size(30), true);
        assert_eq!((l.rows, l.above, l.text.bottom()), (50, 20, 1015.0));
        assert_eq!(l.text.height(), 1000.0, "the last row touches the bottom");
        assert_eq!((l.line(20, 0), l.line(49, 0)), (Line(0), Line(29)));
        assert_eq!(l.line(0, 5), Line(-25));
        // No spare room, and The Architect's own sessions.
        assert_eq!(Layout::new(area, vec2(10.0, 20.0), size(60), true).above, 0);
        let own = Layout::new(area, vec2(10.0, 20.0), size(50), false);
        assert_eq!((own.above, own.text), (0, area));
    }
    #[test]
    fn paste_cannot_escape() {
        assert_eq!(
            paste("a\r\nb\x1b[201~\n", true),
            "\x1b[200~a\rb[201~\r\x1b[201~"
        );
        assert_eq!(paste("a\nb", false), "a\rb");
    }
    #[test]
    fn palette() {
        assert_eq!(xterm(196), Color32::from_rgb(255, 0, 0));
        assert_eq!(xterm(255), Color32::from_gray(238));
    }
}
