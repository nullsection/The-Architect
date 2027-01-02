use super::lifecycle::chat_folder;
use super::*;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use eframe::egui::{pos2, Event, Modifiers, PointerButton, Pos2, RawInput, Rect};

struct Window {
    ctx: egui::Context,
    app: Architect,
}
impl Window {
    fn frame(&mut self, events: Vec<Event>) {
        // Windows reports modifiers just before the key they apply to.
        let modifiers = events.iter().find_map(|e| match e {
            Event::Key { modifiers, .. } => Some(Event::ModifiersChanged(*modifiers)),
            _ => None,
        });
        let events = modifiers.into_iter().chain(events).collect();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1180.0, 760.0))),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        app.work(&self.ctx, false);
        let _ = self.ctx.run_ui(input, |ui| app.show(ui));
        std::thread::sleep(Duration::from_millis(20));
    }
    fn until(&mut self, what: &str, done: impl Fn(&Architect) -> bool) {
        let start = Instant::now();
        while !done(&self.app) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "timed out: {what}\n{}",
                self.app
                    .current()
                    .map_or(String::new(), |_| screen(&self.app))
            );
            self.frame(vec![]);
        }
    }
}
fn screen(app: &Architect) -> String {
    let t = app.current().unwrap().term();
    t.bounds_to_string(
        Point::new(Line(0), Column(0)),
        Point::new(t.bottommost_line(), t.last_column()),
    )
}
fn click(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// Where the live tests start Claude. It must be a folder Claude trusts,
/// so another one can be given in ARCHITECT_TEST_FOLDER.
fn live_folder() -> PathBuf {
    if let Some(folder) = std::env::var_os("ARCHITECT_TEST_FOLDER") {
        return folder.into();
    }
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .canonicalize()
        .unwrap();
    PathBuf::from(root.to_string_lossy().trim_start_matches(r"\\?\"))
}

#[derive(Default)]
struct Memory(HashMap<String, String>);
impl eframe::Storage for Memory {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}

/// A window that sees one made-up session instead of the real ones.
fn window_with(pid: u32, storage: Option<&dyn eframe::Storage>) -> Window {
    let ctx = egui::Context::default();
    let mut cc = eframe::CreationContext::_new_kittest(ctx.clone());
    cc.storage = storage;
    let mut app = Architect::new(&cc, vec![]);
    let info = Info {
        pid,
        cwd: r"C:\work".into(),
        name: Some("automatic".into()),
        session_id: Some("conversation".into()),
        ..Default::default()
    };
    app.registry = Arc::new(Mutex::new(Snapshot {
        sessions: Arc::new([(SessionKey::Claude(pid), info)].into()),
        voice_hold: true,
    }));
    let mut w = Window { ctx, app };
    w.frame(vec![]);
    w.frame(vec![]);
    w
}

fn start_renaming(w: &mut Window) {
    let row = pos2(120.0, 112.0);
    let right = |pressed| Event::PointerButton {
        pos: row,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    w.frame(vec![Event::PointerMoved(row)]);
    w.frame(vec![right(true)]);
    w.frame(vec![right(false)]);
    w.frame(vec![]);
    let item = row + vec2(20.0, 16.0);
    w.frame(vec![Event::PointerMoved(item)]);
    w.frame(vec![click(item, true)]);
    w.frame(vec![click(item, false)]);
    w.frame(vec![]);
    w.frame(vec![]);
    assert!(w.app.rename.is_some(), "the menu did not start renaming");
}

#[test]
fn calls_the_user_to_sessions() {
    let mut w = window_with(1, None);
    for id in [1, 2] {
        w.app.sessions.push(Session::for_tests(id, id as u32));
    }
    let say = |w: &mut Window, pid: u32, status: &str| {
        let info = Info {
            pid,
            session_id: Some(format!("conversation {pid}")),
            status: Some(status.into()),
            ..Default::default()
        };
        let key = SessionKey::Claude(pid);
        Arc::make_mut(&mut lock(&w.app.registry).sessions).insert(key, info);
        w.frame(vec![]);
    };
    for pid in [1, 2] {
        say(&mut w, pid, "idle");
        say(&mut w, pid, "busy");
    }
    assert!(w.app.unseen.is_empty());
    say(&mut w, 1, "idle");
    say(&mut w, 2, "waiting");
    assert_eq!(w.app.unseen.len(), 2);
    // The question comes first.
    w.frame(vec![key(NEXT, true, Modifiers::NONE)]);
    assert_eq!((w.app.selected, w.app.unseen.len()), (Some(2), 1));
    w.frame(vec![key(NEXT, true, Modifiers::NONE)]);
    assert_eq!((w.app.selected, w.app.unseen.len()), (Some(1), 0));
    // Nothing waits any more, so the place stays.
    w.frame(vec![key(NEXT, true, Modifiers::NONE)]);
    assert_eq!(w.app.selected, Some(1));

    let kinds = ["finished", "needs_you", "started"].map(String::from);
    let events = lock(&w.app.board).events(0, &kinds, &Default::default());
    let names: Vec<_> = events.iter().map(|e| e.kind).collect();
    assert_eq!(names, ["finished", "needs_you"]);
    // Working again takes it off the list.
    say(&mut w, 2, "busy");
    say(&mut w, 2, "idle");
    assert_eq!(w.app.unseen.len(), 1);
    say(&mut w, 2, "busy");
    assert!(w.app.unseen.is_empty());
}

/// Starts a real agent, as another agent would, and talks with it. Uses a
/// little of the user's allowance.
fn works_for_another_agent(kind: Kind) {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let app = Architect::new(&cc, vec![]);
    let mut w = Window { ctx, app };
    w.app.saved.control = true;
    w.frame(vec![]);
    let control = w.app.control.clone();
    let done = std::thread::spawn(move || {
        let text = |r: crate::control::Refusal| r.1;
        let answer = |id: &str| {
            let started = Instant::now();
            loop {
                if let (_, Some(text)) = control.answer(id).map_err(text)? {
                    return Ok::<_, String>(text);
                }
                if started.elapsed() > Duration::from_secs(90) {
                    return Err("no answer".into());
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        };
        let ask = "Reply with one word and use no tools: the animal in this list.\nstone\nelephant\nspoon";
        let id = control.start(kind, live_folder(), ask, &[]).map_err(text)?;
        let first = answer(&id)?;
        let ask = "/exit is not a command here. Reply with one word: the first thing in my list.";
        control.send(&id, ask, &[]).map_err(text)?;
        Ok::<_, String>((first, answer(&id)?))
    });
    while !done.is_finished() {
        w.frame(vec![]);
    }
    let selected = w.app.selected;
    let screen = {
        w.app.selected = w.app.sessions.first().map(|s| s.id);
        w.app.current().map(|_| screen(&w.app))
    };
    let (first, second) = done
        .join()
        .unwrap()
        .unwrap_or_else(|e| panic!("{e}\n{screen:?}"));
    assert!(first.to_lowercase().contains("elephant"), "{first}");
    assert!(second.to_lowercase().contains("stone"), "{second}");
    assert_eq!(selected, None, "the user's place changed");
}
#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn chats_without_a_folder() {
    let mut w = window_with(1, None);
    w.app.saved.folder = Some(r"C:\work".into());
    w.app.start_chat(Kind::Claude, false);
    w.until("a prompt or the trust question", |a| {
        a.current()
            .is_some_and(|_| screen(a).contains("Chat") || screen(a).contains("trust"))
    });
    let chat = chat_folder().unwrap();
    assert_eq!(w.app.current().unwrap().cwd, chat);
    assert!(chat.is_dir());
    // The next dialog still starts at the project.
    assert_eq!(w.app.saved.folder.as_deref(), Some(Path::new(r"C:\work")));
}

#[test]
#[ignore = "starts Claude; run with --ignored"]
fn claude_works_for_another_agent() {
    works_for_another_agent(Kind::Claude);
}
#[test]
#[ignore = "starts Codex; run with --ignored"]
fn codex_works_for_another_agent() {
    works_for_another_agent(Kind::Codex);
}

#[test]
fn renames_from_the_menu_and_remembers() {
    let mut w = window_with(1, None);
    start_renaming(&mut w);
    assert_eq!(w.app.rename.as_ref().unwrap().text, "automatic");
    // The old name is selected, so typing replaces it.
    w.frame(vec![Event::Text("Billing bot".into())]);
    w.frame(vec![key(Key::Enter, true, Modifiers::NONE)]);
    w.frame(vec![]);
    w.frame(vec![]);
    assert!(w.app.rename.is_none());
    assert_eq!(w.app.names[&SessionKey::Claude(1)], "Billing bot");

    start_renaming(&mut w);
    w.frame(vec![Event::Text("oops".into())]);
    w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
    w.frame(vec![]);
    assert!(w.app.rename.is_none());
    assert_eq!(
        w.app.names[&SessionKey::Claude(1)],
        "Billing bot",
        "Esc must not rename"
    );

    // The Architect restarts, and the conversation resumes in a new process.
    let mut store = Memory::default();
    eframe::App::save(&mut w.app, &mut store);
    let mut w = window_with(2, Some(&store));
    assert_eq!(w.app.names[&SessionKey::Claude(2)], "Billing bot");

    // An empty name goes back to Claude's own.
    start_renaming(&mut w);
    w.frame(vec![key(Key::Backspace, true, Modifiers::NONE)]);
    w.frame(vec![key(Key::Enter, true, Modifiers::NONE)]);
    w.frame(vec![]);
    w.frame(vec![]);
    assert!(w.app.names.is_empty() && w.app.saved.names.is_empty());
}

#[test]
fn resuming_a_named_conversation_keeps_its_name() {
    let mut w = window_with(1, None);
    w.app.set_name(SessionKey::Claude(1), "Billing bot");
    w.app.saved.names.insert("other".into(), "Docs".into());
    let switch = |w: &mut Window, id: &str| {
        let mut registry = lock(&w.app.registry);
        Arc::make_mut(&mut registry.sessions)
            .values_mut()
            .next()
            .unwrap()
            .session_id = Some(id.into());
        drop(registry);
        w.frame(vec![]);
    };
    switch(&mut w, "other");
    assert_eq!(w.app.names[&SessionKey::Claude(1)], "Docs");
    assert_eq!(w.app.saved.names["conversation"], "Billing bot");
    switch(&mut w, "after /clear");
    assert_eq!(w.app.saved.names["after /clear"], "Docs");
    assert_eq!(w.app.saved.names["other"], "Docs");
}

#[test]
fn settings_change_and_persist() {
    let mut w = window_with(1, None);
    w.app.settings = Some(Settings {
        capturing: true,
        refused: None,
    });
    w.frame(vec![key(Key::G, true, Modifiers::NONE)]);
    let state = w.app.settings.as_ref().unwrap();
    assert!(state.capturing && state.refused.is_some());
    w.frame(vec![key(Key::F8, true, Modifiers::NONE)]);
    assert!(!w.app.settings.as_ref().unwrap().capturing);
    w.frame(vec![key(Key::F8, false, Modifiers::NONE)]);
    w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
    w.frame(vec![]);
    assert!(w.app.settings.is_none(), "Esc should close settings");

    w.app.saved.theme = "Nord".into();
    let mut store = Memory::default();
    eframe::App::save(&mut w.app, &mut store);
    let w = window_with(1, Some(&store));
    assert_eq!(w.app.saved.talk_key.logical_key, Key::F8);
    assert_eq!(w.app.saved.theme, "Nord");
}

#[test]
fn clicking_a_theme_applies_it() {
    let mut w = window_with(1, None);
    let press = |w: &mut Window, at: Pos2| {
        w.frame(vec![Event::PointerMoved(at)]);
        w.frame(vec![click(at, true)]);
        w.frame(vec![click(at, false)]);
        w.frame(vec![]);
    };
    press(&mut w, pos2(176.0, 25.0));
    assert!(w.app.settings.is_some(), "the gear did not open settings");
    w.frame(vec![]);
    // The dialog is centred, with three themes to a row.
    for (at, name) in [
        (pos2(590.0, 412.0), "Amber Terminal"),
        (pos2(760.0, 412.0), "Night City"),
    ] {
        press(&mut w, at);
        assert!(w.app.settings.is_some(), "{name} closed settings");
        assert_eq!(w.app.saved.theme, name);
        let fill = w.ctx.global_style().visuals.extreme_bg_color;
        let theme = THEMES.iter().find(|t| t.name == name).unwrap();
        assert_eq!(fill, theme.background());
    }
    press(&mut w, pos2(5.0, 5.0));
    assert!(w.app.settings.is_none(), "clicking outside should close it");
}

#[test]
fn older_saved_settings_still_load() {
    let mut store = Memory::default();
    let old = r#"(folder:Some("C:\\work"),microphone:Some("Mic"),send_on_release:false)"#;
    eframe::Storage::set_string(&mut store, eframe::APP_KEY, old.into());
    let saved: Saved = eframe::get_value(&store, eframe::APP_KEY).unwrap();
    assert_eq!(saved.microphone.as_deref(), Some("Mic"));
    assert!(!saved.send_on_release);
    assert_eq!(saved.talk_key, talk_key::DEFAULT);
}

/// Clicks a "Running elsewhere" row for a Claude in its own console.
#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn connects_to_another_window() {
    let pid = claude_in_a_window();

    let result = std::panic::catch_unwind(|| {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut w = Window {
            ctx,
            app: Architect::new(&cc, vec![]),
        };
        w.until("listed", |a| {
            lock(&a.registry)
                .sessions
                .contains_key(&SessionKey::Claude(pid))
        });
        // Only this one, so it is the first row whatever else is running.
        let mut only = lock(&w.app.registry).clone();
        Arc::make_mut(&mut only.sessions).retain(|k, _| *k == SessionKey::Claude(pid));
        w.app.registry = Arc::new(Mutex::new(only));
        w.frame(vec![]);
        let row = pos2(120.0, 134.0);
        w.frame(vec![Event::PointerMoved(row)]);
        w.frame(vec![click(row, true)]);
        w.frame(vec![click(row, false)]);
        w.frame(vec![]);
        assert_eq!(
            w.app.current().map(|s| s.pid),
            Some(pid),
            "click did not connect"
        );
        w.until("its screen", |a| {
            screen(a).contains("mode on") || screen(a).contains("shortcuts")
        });
        w.frame(vec![Event::Text("from architect".into())]);
        w.until("typing", |a| {
            a.current().unwrap().prompt_reader()().text == "from architect"
        });

        // A draft must survive "Turn on voice", which must not press Enter.
        w.app.turn_on_voice();
        w.until("refusal", |a| lock(&a.command_problem).is_some());
        w.until("draft kept", |a| {
            a.current().unwrap().prompt_reader()().text == "from architect"
        });
        // On an empty prompt the command reads back exactly.
        w.app.current().unwrap().input.send(*b"\x15");
        w.until("cleared", |a| {
            a.current().unwrap().prompt_reader()().text.is_empty()
        });
        w.app.current().unwrap().input.send(*b"/voice hold");
        w.until("command", |a| {
            a.current().unwrap().prompt_reader()().text == "/voice hold"
        });
        let (guard, input, read) = {
            let s = w.app.current().unwrap();
            s.input.send(*b"\x15");
            (s.guard(&w.app.codex), s.input.clone(), s.prompt_reader())
        };
        w.until("cleared again", |a| {
            a.current().unwrap().prompt_reader()().text.is_empty()
        });
        // Several lines arrive as one message.
        let ask = "Reply with one word and use no tools: the last thing in this list.\nstone\nelephant\nspoon";
        voice::write_message(&input, &read, &guard, ask).unwrap();
        let said = || {
            let id = registry::lookup(pid)?.session_id?;
            transcript::answer(&id, 0)
        };
        w.until("answer", |_| said().is_some());
        let answer = said().unwrap();
        assert!(answer.to_lowercase().contains("spoon"), "{answer}");
        w.until("idle", |_| {
            guard().is_ok_and(|i| i.status.as_deref() == Some("idle"))
        });
        // The same path end to end, with a command that changes nothing.
        voice::command(&guard, &input, &read, "/help").unwrap();
        w.until("help opened", |a| {
            !screen(a).contains("❯\u{a0}/help") && screen(a).contains("help")
        });

        let id = w.app.selected.unwrap();
        w.app.close(id);
        assert!(w.app.sessions.is_empty());
    });
    let alive = registry::read().contains_key(&pid);
    let _ = std::process::Command::new("taskkill")
        .args(["/f", "/pid", &pid.to_string()])
        .output();
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
    assert!(alive, "disconnecting ended the other Claude");
}

#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn scrolls_back() {
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let app = Architect::new(&cc, vec![live_folder()]);
    let mut w = Window { ctx, app };
    w.until("prompt", |a| screen(a).contains('❯'));
    for _ in 0..40 {
        w.frame(vec![]);
    }
    let text: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    let session = w.app.current().unwrap();
    Processor::<StdSyncHandler>::new().advance(&mut *session.term(), text.as_bytes());
    w.frame(vec![]);
    let offset = |w: &Window| w.app.current().unwrap().term().grid().display_offset();
    let history = w.app.current().unwrap().term().history_size();
    let bar = |y| pos2(1167.0, y);
    w.frame(vec![Event::PointerMoved(bar(9.0))]);
    w.frame(vec![click(bar(9.0), true)]);
    assert_eq!(offset(&w), history, "a click at the top shows the start");
    w.frame(vec![Event::PointerMoved(bar(350.0))]);
    assert!(
        (1..history).contains(&offset(&w)),
        "dragging moves the view"
    );
    w.frame(vec![click(bar(350.0), false)]);
    w.frame(vec![key(Key::End, true, Modifiers::SHIFT)]);
    assert_eq!(offset(&w), 0);
    w.frame(vec![key(Key::PageUp, true, Modifiers::SHIFT)]);
    assert!(offset(&w) > 0);
    w.frame(vec![Event::Text("x".into())]);
    assert_eq!(offset(&w), 0, "typing returns to the prompt");
}

fn put(w: &Window, kind: &str, data: serde_json::Value, session: &str) {
    use crate::board::{load, Names, New};
    let content = load(kind, data, None, None).unwrap();
    let new = New {
        kind: kind.into(),
        title: format!("A {kind}"),
        session: Names::One(session.into()),
        ..Default::default()
    };
    let sessions = lock(&w.app.registry).sessions.clone();
    lock(&w.app.board).add(new, content, &sessions);
}
fn press(w: &mut Window, at: Pos2) {
    w.frame(vec![Event::PointerMoved(at)]);
    w.frame(vec![click(at, true)]);
    w.frame(vec![click(at, false)]);
    w.frame(vec![]);
}
fn send_note(w: &mut Window, note: &str) {
    press(w, pos2(850.0, 685.0));
    w.frame(vec![Event::Text(note.into())]);
    w.frame(vec![key(Key::Enter, true, Modifiers::NONE)]);
    w.frame(vec![]);
}
#[test]
fn full_screen_ends_with_escape_or_the_display() {
    let mut w = window_with(1, None);
    let id = 1;
    w.app.selected = Some(id);
    for by_escape in [true, false] {
        w.app.display.insert(id, true);
        w.app.panel.full = true;
        w.frame(vec![]);
        w.frame(vec![]);
        assert!(w.app.panel.full);
        if by_escape {
            w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
            w.frame(vec![key(Key::Escape, false, Modifiers::NONE)]);
        } else {
            w.app.display.insert(id, false);
            w.frame(vec![]);
        }
        assert!(!w.app.panel.full);
    }
}

fn events(app: &Architect) -> Vec<crate::board::Event> {
    lock(&app.board).events(0, &[crate::board::NOTE.into()], &Default::default())
}

#[test]
fn displays_and_asks_about_everything() {
    use serde_json::json;
    let mut w = window_with(4242, None);
    w.app.selected = Some(1);
    w.app.display.insert(1, true);
    w.app.panel.all = true;
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(400, 300)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 90 60"><text y="20">hi</text></svg>"#;
    let lines = "mov eax, 1\n".repeat(200);
    let rows: Vec<_> = (0..100).map(|i| json!([format!("f{i}"), i])).collect();
    // Each with a part of what clicking its middle picks.
    let kinds = [
        ("image", json!({ "base64": png }), "null"),
        ("drawing", json!({ "svg": svg }), "null"),
        (
            "code",
            json!({"panes": [{"title": "asm", "text": lines, "notes": {"3": "x"}}]}),
            "lines",
        ),
        (
            "table",
            json!({"columns": ["name", "size"], "rows": rows}),
            "values",
        ),
        (
            "graph",
            json!({"nodes": [{"id": "main", "color": "green"}]}),
            "main",
        ),
        ("progress", json!({"value": 0.5, "status": "half"}), "null"),
        ("text", json!({"text": "hello"}), "null"),
        ("file", json!({"path": r"C:\Windows\win.ini"}), "null"),
        ("hologram", json!({"any": 1}), "null"),
    ];
    for (n, (kind, data, picks)) in kinds.into_iter().enumerate() {
        put(&w, kind, data, "conversation");
        for _ in 0..12 {
            w.frame(vec![]);
        }
        press(&mut w, pos2(940.0, 425.0));
        send_note(&mut w, "why?");
        w.until(kind, |a| events(a).len() == n + 1);
        let event = events(&w.app).pop().unwrap();
        assert_eq!((&*event.note, event.delivered), ("why?", false), "{kind}");
        let target = event.target.to_string();
        assert!(target.contains(picks), "{kind}: {target}");
    }
}

#[test]
fn marks_part_of_a_picture() {
    let mut w = window_with(4242, None);
    w.app.selected = Some(1);
    w.app.display.insert(1, true);
    w.app.panel.all = true;
    let path = std::env::temp_dir().join("architect-test-mark.png");
    image::RgbaImage::new(400, 300).save(&path).unwrap();
    put(
        &w,
        "image",
        serde_json::json!({ "path": path }),
        "conversation",
    );
    for _ in 0..12 {
        w.frame(vec![]);
    }
    let (from, to) = (pos2(920.0, 380.0), pos2(960.0, 410.0));
    w.frame(vec![Event::PointerMoved(from)]);
    w.frame(vec![click(from, true)]);
    w.frame(vec![Event::PointerMoved(pos2(940.0, 395.0))]);
    w.frame(vec![Event::PointerMoved(to)]);
    w.frame(vec![click(to, false)]);
    w.frame(vec![]);
    send_note(&mut w, "too dark");
    w.until("sent", |a| events(a).len() == 1);
    let event = events(&w.app).pop().unwrap();
    let marked = image::open(event.picture.unwrap()).unwrap();
    assert_eq!(event.target["width"], marked.width());
    assert!((20..200).contains(&marked.width()), "{}", event.target);
    std::fs::remove_file(path).unwrap();
}

/// A question about a box in a graph reaches the agent that drew it.
fn ask_about_a_box(w: &mut Window, session: &str) {
    assert!(!w.app.shows_display());
    let graph = serde_json::json!({"nodes": [{"id": "FUN_1400"}]});
    put(w, "graph", graph, session);
    assert!(w.app.shows_display(), "opens by itself");
    for _ in 0..40 {
        w.frame(vec![]);
    }
    press(w, pos2(940.0, 400.0));
    send_note(w, "This is a test. Reply with only: ok");
    w.until("delivered", |a| events(a).len() == 1);
    let status = lock(&w.app.panel.status).clone();
    assert!(events(&w.app)[0].delivered, "{status:?}");
    w.until("the agent has it", |a| {
        let text = screen(a);
        text.contains("FUN_1400") && text.contains("only: ok")
    });
}

#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn sends_a_note_to_claude() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let app = Architect::new(&cc, vec![live_folder()]);
    let mut w = Window { ctx, app };
    w.until("ready to talk", |a| a.blocked().is_none());
    w.until("prompt", |a| screen(a).contains('❯'));
    let pid = w.app.current().unwrap().pid;
    let id = registry::lookup(pid).unwrap().session_id.unwrap();
    ask_about_a_box(&mut w, &id);
}

fn claude_in_a_window() -> u32 {
    // Start-Process gives Claude a console of its own, unlike a plain child.
    let script = r#"Start-Process "$HOME\.local\bin\claude.exe" -WindowStyle Hidden -PassThru |
        ForEach-Object { $_.Id }"#;
    let mut cmd = std::process::Command::new("powershell");
    cmd.args(["-NoProfile", "-Command", script]);
    for (name, _) in std::env::vars().filter(|(n, _)| n.starts_with("CLAUDE")) {
        cmd.env_remove(name);
    }
    cmd.current_dir(live_folder());
    let out = cmd.output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

/// A conversation continues in a new process, with the same id.
fn reload_claude(w: &mut Window, pid: u32, text: &str, answer: &str) {
    let status = |pid| {
        registry::lookup(pid)
            .and_then(|i| i.status)
            .unwrap_or_default()
    };
    let (input, read, guard) = {
        let s = w.app.current().unwrap();
        (s.input.clone(), s.prompt_reader(), s.guard(&w.app.codex))
    };
    w.until("idle", |_| status(pid) == "idle");
    voice::write_message(&input, &read, &guard, text).unwrap();
    w.until("answering", |_| status(pid) == "busy");
    w.until("answered", |_| status(pid) == "idle");
    let id = registry::lookup(pid).unwrap().session_id;
    w.until("listed as idle", |a| {
        let registry = lock(&a.registry);
        let info = registry.sessions.get(&SessionKey::Claude(pid));
        info.is_some_and(|i| i.status.as_deref() == Some("idle"))
    });
    w.app.leave(SessionKey::Claude(pid), true);
    w.until("reloaded", |a| {
        a.current().is_some_and(|s| s.pid != pid) || a.message.is_some()
    });
    assert_eq!(w.app.message, None);
    let now = w.app.current().unwrap().pid;
    w.until("the same conversation", |a| {
        registry::lookup(now).is_some_and(|i| i.session_id == id) && screen(a).contains(answer)
    });
    assert!(registry::lookup(pid).is_none() && w.app.sessions.len() == 1);
    assert!(!w.app.current().unwrap().is_mirrored());
}

#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn reloads_its_own_session() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let app = Architect::new(&cc, vec![]);
    let mut w = Window { ctx, app };
    let launch = Launch {
        unchecked: true,
        resume: None,
        keep: false,
    };
    w.app.open(Kind::Claude, &live_folder(), launch);
    w.until("ready to talk", |a| a.blocked().is_none());
    let pid = w.app.current().unwrap().pid;
    // It can only know this from the briefing.
    let text = "This is a test, use no tools. Which file holds the display's address? Name only.";
    reload_claude(&mut w, pid, text, "api.json");
    assert!(w.app.current().unwrap().unchecked, "keeps its mode");
    w.until("no checks", |a| screen(a).contains("bypass permissions on"));
}

#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn reloads_a_session_from_another_window() {
    let pid = claude_in_a_window();
    let result = std::panic::catch_unwind(|| {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = Architect::new(&cc, vec![]);
        let mut w = Window { ctx, app };
        w.until("listed", |a| {
            lock(&a.registry)
                .sessions
                .contains_key(&SessionKey::Claude(pid))
        });
        w.app.mirror(pid, &live_folder(), None);
        w.until("its screen", |a| {
            a.current().is_some() && screen(a).contains('❯')
        });
        reload_claude(
            &mut w,
            pid,
            "This is a test. Reply with only: ok",
            "only: ok",
        );
        assert!(!w.app.current().unwrap().unchecked);
    });
    if let Err(e) = result {
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .output();
        std::panic::resume_unwind(e);
    }
}

#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn pastes_after_using_a_menu() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let app = Architect::new(&cc, vec![live_folder()]);
    let mut w = Window { ctx, app };
    w.until("ready to talk", |a| a.blocked().is_none());
    w.until("prompt", |a| screen(a).contains('❯'));
    let menu = |w: &mut Window, at: Pos2| {
        w.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            w.frame(vec![Event::PointerButton {
                pos: at,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        w.frame(vec![]);
        assert!(egui::Popup::is_any_open(&w.ctx), "no menu at {at}");
    };
    for at in [pos2(120.0, 70.0), pos2(700.0, 300.0)] {
        menu(&mut w, at);
        // Closes the menu, and does not reach Claude.
        w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
        w.frame(vec![key(Key::Escape, false, Modifiers::NONE)]);
        w.frame(vec![]);
        w.frame(vec![]);
        assert!(!egui::Popup::is_any_open(&w.ctx));
        w.frame(vec![Event::Paste("pasted words".into())]);
        w.until("paste", |a| {
            a.current().unwrap().prompt_reader()().text == "pasted words"
        });
        w.app.current().unwrap().input.send(vec![0x7f; 12]);
        w.until("cleared", |a| {
            a.current().unwrap().prompt_reader()().text.is_empty()
        });
    }
}

#[test]
fn offers_earlier_conversations_after_a_restart() {
    let mut w = window_with(1, None);
    let info = |id: &str, status: &str| Info {
        cwd: r"C:\no such folder".into(),
        name: Some("Handover".into()),
        session_id: Some(id.into()),
        status: Some(status.into()),
        ..Default::default()
    };
    w.app.note(8, false, &info("empty", "idle"), false);
    w.app.note(7, true, &info("used", "idle"), true);
    w.app.note(9, false, &info("other", "busy"), false);
    for i in 0..MAX_RECENT {
        w.app
            .note(10, true, &info(&format!("later {i}"), "idle"), false);
        w.app.saved.recent[0].open = false;
    }
    assert_eq!(w.app.saved.recent.len(), MAX_RECENT);
    w.app.conversations.remove(&10);
    w.app.saved.recent.retain(|r| r.open);
    let none = Sessions::new();
    assert!(w.app.reopenable(&none).is_empty(), "still open");
    let mut storage = Memory::default();
    eframe::App::save(&mut w.app, &mut storage);

    let mut w = window_with(1, Some(&storage));
    let ids = |a: &Architect, r: &Sessions| -> Vec<String> {
        a.reopenable(r).into_iter().map(|r| r.id).collect()
    };
    assert_eq!(ids(&w.app, &none), ["other", "used"]);
    assert!(w.app.reopenable(&none)[1].unchecked);
    let elsewhere = [(SessionKey::Claude(3), info("other", "idle"))].into();
    assert_eq!(ids(&w.app, &elsewhere), ["used"]);

    // Its folder is gone, so opening it fails with a reason.
    let row = pos2(120.0, 212.0);
    w.frame(vec![Event::PointerMoved(row)]);
    w.frame(vec![click(row, true)]);
    w.frame(vec![click(row, false)]);
    let clicked = w.app.reopening.first().map(|(r, _)| r.id.clone());
    assert_eq!(clicked.as_deref(), Some("other"));
    w.until("tried", |a| a.reopening.is_empty());
    assert!(w.app.message.is_some() && w.app.sessions.is_empty());
    w.app.conversations.insert(5, "other".into());
    w.app.close_and_forget(5);
    assert_eq!(ids(&w.app, &none), ["used"]);
}

/// The whole way round: say something, close the window, open it again.
fn restart_and_reopen(kind: Kind, keep: bool) {
    let mut w = window_with(4242, None);
    (w.app.registry, w.app.codex) = registry::watch_all(Arc::new(|| {}));
    w.app.codex.start();
    w.app.keep = keep;
    let launch = Launch {
        keep,
        ..Default::default()
    };
    w.app.open(kind, &live_folder(), launch);
    let pid = w.app.current().unwrap().pid;
    // Its file alone proves nothing: it can stay behind.
    let runs = || registry::read().contains_key(&pid);
    w.until("ready", |a| {
        a.blocked().is_none() && screen(a).contains(['❯', '›'])
    });
    for _ in 0..60 {
        w.frame(vec![]);
    }
    let s = w.app.current().unwrap();
    let (input, read, guard) = (s.input.clone(), s.prompt_reader(), s.guard(&w.app.codex));
    voice::write_message(&input, &read, &guard, "Reply with only the word pineapple.").unwrap();
    w.until("remembered", |a| !a.saved.recent.is_empty());
    w.until("answered", |a| {
        let sessions = lock(&a.registry).sessions.clone();
        let info = sessions.get(&a.current().unwrap().key(&sessions));
        info.is_some_and(|i| i.status.as_deref() == Some("idle"))
            && screen(a).to_lowercase().matches("pineapple").count() > 1
    });
    let mut storage = Memory::default();
    eframe::App::save(&mut w.app, &mut storage);
    drop(w);

    // Codex puts it away a minute after its last window closes.
    std::thread::sleep(Duration::from_secs(if kind == Kind::Codex {
        75
    } else {
        4
    }));
    let mut w = window_with(4242, Some(&storage));
    (w.app.registry, w.app.codex) = registry::watch_all(Arc::new(|| {}));
    std::thread::sleep(Duration::from_secs(3));
    w.frame(vec![]);
    let id = w.app.saved.recent[0].id.clone();
    if keep {
        assert!(runs(), "Claude did not outlive the window");
        w.app.mirror(pid, &live_folder(), None);
        w.until("connected", |a| a.connecting.is_empty());
        assert_eq!(w.app.message, None);
    } else {
        assert!(kind == Kind::Codex || !runs());
        let sessions = lock(&w.app.registry).sessions.clone();
        let recent = w.app.reopenable(&sessions).remove(0);
        w.app.reopen(recent);
    }
    w.until("reopened", |a| {
        a.current().is_some() && screen(a).to_lowercase().contains("pineapple")
    });
    w.until("listed", |a| a.blocked().is_none());
    assert_eq!(w.app.conversations.values().next(), Some(&id));
    if keep {
        let now = w.app.current().unwrap();
        assert!(now.pid == pid && !now.is_mirrored());
        now.input.send("typed again");
        w.until("typing", |a| {
            a.current().unwrap().prompt_reader()().text == "typed again"
        });
        assert_eq!(w.app.items(false).len(), 0);
    }
    w.app.close_and_forget(w.app.sessions[0].id);
    assert!(w.app.saved.recent.is_empty());
    if keep {
        let started = Instant::now();
        while runs() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "Close did not end it"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if kind == Kind::Codex {
        let _ = registry::hidden(&codex::find().unwrap())
            .args(["delete", "--force", &id])
            .output();
    }
}
#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn reopens_claude() {
    restart_and_reopen(Kind::Claude, false);
}
#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn claude_outlives_the_window() {
    restart_and_reopen(Kind::Claude, true);
}
#[test]
#[ignore = "starts Codex; run with --ignored"]
fn reopens_codex() {
    restart_and_reopen(Kind::Codex, false);
}

#[test]
fn a_closed_codex_session_leaves_the_list() {
    let mut w = window_with(4242, None);
    let key = SessionKey::Codex(7);
    let set = |w: &Window, status: &str| {
        let info = Info {
            cwd: r"C:\work".into(),
            status: Some(status.into()),
            ..Default::default()
        };
        Arc::make_mut(&mut lock(&w.app.registry).sessions).insert(key, info);
    };
    set(&w, "idle");
    let registry = lock(&w.app.registry).sessions.clone();
    w.app.choose(key, Choice::Close, &registry);
    w.frame(vec![]);
    assert!(w.app.closed.contains(&key));
    set(&w, "busy");
    w.frame(vec![]);
    assert!(!w.app.closed.contains(&key), "used again");
}

/// Codex in the real window code: listed, typed into, named and closed.
#[test]
#[ignore = "starts Codex; run with --ignored"]
fn runs_codex() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let app = Architect::new(&cc, vec![]);
    let mut w = Window { ctx, app };
    w.app.codex.start();
    w.app.open(Kind::Codex, &live_folder(), Launch::default());
    w.until("ready to talk", |a| a.blocked().is_none());
    w.until("prompt", |a| screen(a).contains('›'));
    for _ in 0..40 {
        w.frame(vec![]);
    }
    let registry = lock(&w.app.registry).sessions.clone();
    let key = *keys(&w.app.sessions, &registry).keys().next().unwrap();
    let SessionKey::Codex(id) = key else {
        panic!("not recognised: {key:?}")
    };
    w.frame(vec![Event::Text("typed words".into())]);
    w.until("typing", |a| {
        a.current().unwrap().prompt_reader()().text == "typed words"
    });
    w.app.set_name(key, "My Codex");
    w.frame(vec![]);
    assert_eq!(w.app.saved.names[&codex::format_id(id)], "My Codex");
    assert!(!w.app.sessions[0].ends_on_close() && !w.app.voice_is_off());
    w.app.current().unwrap().input.send(vec![0x7f; 11]);
    w.until("cleared", |a| {
        a.current().unwrap().prompt_reader()().text.is_empty()
    });
    ask_about_a_box(&mut w, &codex::format_id(id));
    w.app.close(w.app.sessions[0].id);
    let _ = registry::hidden(&codex::find().unwrap())
        .args(["delete", "--force", &codex::format_id(id)])
        .output();
}

fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

#[test]
fn only_claude_without_a_question_can_be_called() {
    let mut w = window_with(1, None);
    let why = |w: &Window| w.app.cannot_call(w.app.current()).unwrap_or_default();
    assert!(why(&w).contains("Open a Claude session"));
    w.app.sessions.push(Session::for_tests(1, 1));
    w.app.selected = Some(1);
    assert_eq!(why(&w), "");
    // Calls do not need dictation to be on.
    lock(&w.app.registry).voice_hold = false;
    assert_eq!(why(&w), "");
    let info = Info {
        pid: 1,
        status: Some("waiting".into()),
        ..Default::default()
    };
    lock(&w.app.registry).sessions = Arc::new([(SessionKey::Claude(1), info)].into());
    assert!(why(&w).contains("question"), "{}", why(&w));
    w.app.sessions[0].kind = Kind::Codex;
    assert!(why(&w).contains("Only Claude"));
    w.app.sessions[0].kind = Kind::Claude;
    lock(&w.app.registry).sessions = Arc::default();
    assert!(why(&w).contains("prompt"), "{}", why(&w));
}

#[test]
fn the_window_shows_when_a_program_is_on_a_call() {
    let mut w = window_with(1, None);
    w.app.sessions.push(Session::for_tests(1, 1));
    w.app.selected = Some(1);
    let key = SessionKey::Claude(1);
    let on_call = w.app.control.carry(1);
    w.frame(vec![]);
    assert!(w.app.is_called(key) && !w.app.is_called(SessionKey::Claude(2)));
    drop(on_call);
    assert!(!w.app.is_called(key));
}

/// A whole call with Claude as another program makes it, without the
/// microphone: a phrase goes in as bytes, and the spoken answer comes out.
#[test]
#[ignore = "starts a voice call with Claude Code; run with tests/claude_update.py --live"]
fn claude_hears_a_program() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let phrase = std::env::var_os("ARCHITECT_TEST_PHRASE").expect("a WAV file, 48 kHz, mono");
    let phrase = std::fs::read(phrase).unwrap()[44..].to_vec();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut w = Window {
        ctx,
        app: Architect::new(&cc, vec![live_folder()]),
    };
    w.app.saved.calls = true;
    w.until("prompt", |a| {
        a.blocked().is_none() && screen(a).contains('❯')
    });
    for _ in 0..40 {
        w.frame(vec![]);
    }
    let registry = lock(&w.app.registry).sessions.clone();
    let key = w.app.current().unwrap().key(&registry);
    let session = registry[&key].session_id.clone().unwrap();
    let SessionKey::Claude(claude) = key else {
        unreachable!()
    };
    let control = w.app.control.clone();
    w.frame(vec![]);
    let program = std::thread::spawn(move || {
        let caller = control.caller(&session).map_err(|e| e.1)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let loudest = runtime.block_on(async {
            let (mut reply, mut voice) = tokio::io::split(call::join(&caller).await?);
            let speak = async {
                let mut tick = tokio::time::interval(Duration::from_millis(20));
                let quiet = vec![0; call::RATE as usize * 2 * 2];
                for pcm in quiet.chunks(1920).chain(phrase.chunks(1920)) {
                    tick.tick().await;
                    voice.write_all(pcm).await.unwrap();
                }
                tokio::time::sleep(Duration::from_secs(10)).await;
            };
            let listen = async {
                let (mut pcm, mut loudest) = ([0; 3840], 0);
                while let Ok(n @ 1..) = reply.read(&mut pcm).await {
                    let samples = pcm[..n & !1].as_chunks().0.iter();
                    let peak = samples.map(|b| i16::from_le_bytes(*b).unsigned_abs()).max();
                    loudest = loudest.max(peak.unwrap_or(0));
                    LOUDEST.store(loudest as u32, Ordering::Relaxed);
                }
            };
            tokio::select! { _ = speak => {}, _ = listen => {} }
            Ok::<_, String>(LOUDEST.load(Ordering::Relaxed))
        })?;
        caller.hang_up()?;
        Ok::<_, String>(loudest)
    });
    static LOUDEST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    while !program.is_finished() {
        w.frame(vec![]);
    }
    let loudest = program.join().unwrap().unwrap();
    let text = screen(&w.app);
    println!("loudest {loudest}\n{text}");
    assert!(text.contains("User (voice)") && text.contains("Claude (voice)"));
    assert!(loudest > 1000, "nothing came back: {loudest}");
    assert!(call::helper(claude).is_none());
}

/// A real call through the real microphone and speaker: whatever is said in the
/// room goes to Claude, and it answers out loud.
#[test]
#[ignore = "starts a voice call with Claude Code; run with --ignored"]
fn calls_claude() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut w = Window {
        ctx,
        app: Architect::new(&cc, vec![live_folder()]),
    };
    w.until("prompt", |a| {
        a.blocked().is_none() && screen(a).contains('❯')
    });
    for _ in 0..40 {
        w.frame(vec![]);
    }
    let registry = lock(&w.app.registry).sessions.clone();
    let key = w.app.current().unwrap().key(&registry);
    let state = |a: &Architect| a.call.as_ref().map(|(_, c)| c.state());
    let press = |w: &mut Window| {
        let button = pos2(522.0, 734.0);
        w.frame(vec![Event::PointerMoved(button)]);
        w.frame(vec![click(button, true)]);
        w.frame(vec![click(button, false)]);
    };
    press(&mut w);
    assert!(w.app.call.is_some(), "the button did not call");
    w.until("call", |a| state(a) != Some(call::State::Starting));
    assert_eq!(state(&w.app), Some(call::State::On), "{:?}", w.app.message);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        w.frame(vec![]);
        assert_eq!(state(&w.app), Some(call::State::On), "{:?}", w.app.message);
    }
    println!("{}", screen(&w.app));
    press(&mut w);
    assert!(w.app.call.is_none(), "the button did not hang up");
    let SessionKey::Claude(claude) = key else {
        unreachable!()
    };
    w.until("hang up", |_| call::helper(claude).is_none());
    for _ in 0..30 {
        w.frame(vec![]);
    }
    assert_eq!(w.app.message, None);
    assert_eq!(*lock(&w.app.command_problem), None);
}

/// Drives the real window code and a real Claude session. It names a
/// microphone that does not exist, so nothing is ever recorded.
#[test]
#[ignore = "starts Claude Code; run with --ignored"]
fn types_and_talks() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut w = Window {
        ctx,
        app: Architect::new(&cc, vec![live_folder()]),
    };
    w.app.saved.microphone = Some("no such microphone".into());
    w.until("prompt", |a| {
        a.blocked().is_none() && screen(a).contains('❯')
    });
    for _ in 0..40 {
        w.frame(vec![]);
    }

    w.frame(vec![Event::Text("typed words".into())]);
    w.until("typing", |a| screen(a).contains("typed words"));
    w.frame(vec![key(Key::Backspace, true, Modifiers::NONE)]);
    w.until("backspace", |a| {
        !screen(a).contains("typed words") && screen(a).contains("typed word")
    });
    w.frame(vec![Event::Paste("one\ntwo".into())]);
    w.until("paste", |a| screen(a).contains("two"));
    w.frame(vec![key(Key::U, true, Modifiers::CTRL)]);
    w.frame(vec![key(Key::U, true, Modifiers::CTRL)]);
    w.frame(vec![key(Key::U, true, Modifiers::CTRL)]);
    w.until("ctrl+u", |a| !screen(a).contains("typed"));

    let button = pos2(335.0, 734.0);
    let presses = [
        (
            "F9",
            key(talk_key::DEFAULT.logical_key, true, Modifiers::NONE),
            key(talk_key::DEFAULT.logical_key, false, Modifiers::NONE),
        ),
        ("button", click(button, true), click(button, false)),
        (
            "Ctrl+Space",
            key(Key::Space, true, Modifiers::CTRL),
            key(Key::Space, false, Modifiers::NONE),
        ),
    ];
    w.frame(vec![Event::PointerMoved(button)]);
    for (what, down, up) in presses {
        if what == "Ctrl+Space" {
            w.app.saved.talk_key = KeyboardShortcut::new(Modifiers::CTRL, Key::Space);
            w.frame(vec![key(Key::F9, true, Modifiers::NONE)]);
            w.frame(vec![key(Key::F9, false, Modifiers::NONE)]);
            assert!(w.app.mic.is_none(), "the old key still talks");
        }
        w.app.message = None;
        w.frame(vec![down]);
        w.frame(vec![]);
        assert!(w.app.mic.is_some(), "{what} did not start talking");
        w.until("microphone error", |a| {
            a.mic.as_ref().unwrap().error().is_some()
        });
        w.frame(vec![up]);
        w.frame(vec![]);
        assert!(w.app.mic.is_none(), "{what} did not stop talking");
        assert!(w.app.message.as_ref().unwrap().contains("not connected"));
        w.until("voice idle", |a| !a.talk_state().unwrap().is_active());
    }

    // Closing a live session asks first.
    w.app.confirm = Some(Confirm::Close(w.app.selected.unwrap()));
    w.frame(vec![]);
    w.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
    w.until("cancelled", |a| a.confirm.is_none());
    assert_eq!(w.app.sessions.len(), 1);
}
