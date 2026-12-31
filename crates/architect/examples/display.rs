//! Shows items in the display without any session, to try them out:
//! `display.exe items.json`, with a list of what `POST /v1/items` takes.
//! Notes are printed. `display.exe --check` uses a web page as a user would:
//! a menu over it, marking a part of it and sending a note.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use architect::board::{load, Board, Item, New};
use architect::panel::{Panel, Reply};
use eframe::egui::{self, pos2, Event, Modifiers, PointerButton, Pos2};

const PAGE: &str = r#"[{"type": "web", "title": "Page", "data": {"html":
    "<!doctype html><body style='margin:0;background:#00ff00'>"}}]"#;

struct Display {
    items: Vec<Arc<Item>>,
    panel: Panel,
    check: Option<Check>,
}
struct Check {
    step: usize,
    since: Instant,
    input: VecDeque<Event>,
    reply: Option<Reply>,
}

fn button(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}
fn click(at: Pos2) -> [Event; 3] {
    [Event::PointerMoved(at), button(at, true), button(at, false)]
}

impl Check {
    /// Each step waits for what the one before it should have done.
    fn next(&mut self, ctx: &egui::Context, visible: bool) {
        ctx.request_repaint();
        assert!(
            self.since.elapsed() < Duration::from_secs(15),
            "FAIL: stuck at step {}",
            self.step
        );
        // Time for the page to paint and for a frame to settle.
        if !self.input.is_empty() || self.since.elapsed() < Duration::from_millis(1200) {
            return;
        }
        let area = ctx.content_rect();
        let menu = click(pos2(25.0, 12.0));
        let (done, input) = match self.step {
            0 => (visible, menu.to_vec()),
            1 => (!visible, menu.to_vec()),
            2 => (visible, click(pos2(area.right() - 35.0, 107.0)).to_vec()),
            3 => {
                let (from, to) = (pos2(300.0, 300.0), pos2(420.0, 380.0));
                let mut input = vec![Event::PointerMoved(from), button(from, true)];
                input.extend([Event::PointerMoved(to), button(to, false)]);
                input.extend(click(pos2(300.0, area.bottom() - 18.0)));
                input.push(Event::Text("why this?".into()));
                input.extend(click(pos2(area.right() - 35.0, area.bottom() - 18.0)));
                (!visible, input)
            }
            _ => {
                let Some(r) = self.reply.take().filter(|_| visible) else {
                    return;
                };
                let png = r.item.picture.as_ref().expect("a picture");
                let image = architect::picture::decode(png, 8192).expect("a PNG");
                let [x, y, w, h] = r.area.expect("a marked area");
                let middle = image[((x + w / 2) as usize, (y + h / 2) as usize)];
                assert_eq!(middle, egui::Color32::from_rgb(0, 255, 0));
                println!(
                    "PASS: {:?} about {} {:?}",
                    r.note,
                    r.about,
                    image.resolution()
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
        };
        if done {
            println!("step {} done", self.step);
            (self.step, self.since) = (self.step + 1, Instant::now());
            self.input.extend(input);
        }
    }
}

impl eframe::App for Display {
    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        if let Some(check) = &mut self.check {
            // The real mouse is somewhere else.
            input.events.clear();
            input.events.extend(check.input.pop_front());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("top").show(ui, |ui| {
            ui.menu_button("Menu", |ui| ui.add_space(200.0));
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(r) = self.panel.show(ui, &self.items, None) {
                match &mut self.check {
                    Some(check) => check.reply = Some(r),
                    None => println!("{} | {} | {}", r.note, r.about, r.target),
                }
            }
        });
        self.panel.web.place(&ctx, frame);
        if let Some(check) = &mut self.check {
            check.next(&ctx, self.panel.web.is_visible());
        }
    }
}

fn main() -> eframe::Result {
    let argument = std::env::args().nth(1).expect("a JSON file or --check");
    let check = argument == "--check";
    let list = if check {
        PAGE.into()
    } else {
        std::fs::read_to_string(argument).expect("a readable file")
    };
    let list: Vec<New> = serde_json::from_str(&list).expect("a list of items");
    let mut board = Board::default();
    for new in list {
        let content = load(&new.kind, new.data.clone(), None, None).expect("valid data");
        board.add(new, content, &Default::default());
    }
    let app = Display {
        items: board.items().cloned().collect(),
        panel: Panel::default(),
        check: check.then(|| Check {
            step: 0,
            since: Instant::now(),
            input: VecDeque::new(),
            reply: None,
        }),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("The Architect")
            .with_inner_size([900.0, 700.0]),
        persist_window: false,
        ..Default::default()
    };
    // Not the name of the app itself, whose saved settings it would share.
    eframe::run_native(
        "architect-display",
        options,
        Box::new(|_| Ok(Box::new(app))),
    )
}
