//! Live check for Codex: `codex <folder> <phrase.wav> <word>`.
//! Starts a conversation in a folder Codex trusts, types and dictates into it,
//! opens it a second time, and checks its subagents and an approval question.
//! Uses a little of the Codex allowance, and deletes the conversation after.

use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use architect::registry::{Info, Key};
use architect::session::{lock, Kind, Launch, Session, Size};
use architect::voice::{self, Talk};
use architect::{codex, registry};

fn screen(s: &Session) -> String {
    let t = s.term();
    t.bounds_to_string(
        Point::new(Line(0), Column(0)),
        Point::new(t.bottommost_line(), t.last_column()),
    )
}
fn wait(what: &str, seconds: u64, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(seconds), "{what}");
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("ok   {what} ({:.1}s)", start.elapsed().as_secs_f32());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, wav, word] = args.as_slice() else {
        panic!("usage: codex <folder> <wav> <word>")
    };
    let wav = std::fs::read(wav).unwrap();
    let data = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    let pcm: Vec<i16> = wav[data..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();

    let service = Arc::new(codex::Service::default());
    service.start();
    let start = |id, resume: Option<&str>| {
        let size = Size {
            cols: 110,
            rows: 34,
        };
        let folder = Path::new(folder);
        let launch = Launch {
            keep: false,
            resume,
            unchecked: false,
        };
        Session::start(Kind::Codex, id, folder, launch, size, Arc::new(|| {})).unwrap()
    };
    let s = start(1, None);
    let mut key = Key::default();
    let started = Instant::now();
    while !matches!(key, Key::Codex(_)) {
        let sessions = service.sessions();
        if started.elapsed() > Duration::from_secs(15) {
            println!(
                "FAIL: not recognised. Service: {:?}",
                sessions.map(|s| s.len())
            );
            println!("title {:?}\n{}", s.title(), screen(&s));
            std::process::exit(1);
        }
        key = s.key(&sessions.unwrap_or_default());
        std::thread::sleep(Duration::from_millis(100));
    }
    let Key::Codex(id) = key else { unreachable!() };
    let tested = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        check(&s, &service, key, &pcm, word, &|| {
            start(2, Some(&codex::format_id(id)))
        });
    }));
    drop(s);
    std::thread::sleep(Duration::from_secs(1));
    let deleted = registry::hidden(&codex::find().unwrap())
        .args(["delete", "--force", &codex::format_id(id)])
        .output()
        .unwrap();
    println!(
        "     deleted the conversation: {}",
        deleted.status.success()
    );
    if tested.is_err() {
        std::process::exit(1);
    }
    println!("PASS");
}

fn check(
    s: &Session,
    service: &Arc<codex::Service>,
    key: Key,
    pcm: &[i16],
    word: &str,
    again: &dyn Fn() -> Session,
) {
    let info = || -> Info {
        let mut all = service.sessions().unwrap();
        all.remove(&key).unwrap()
    };
    let status = || info().status.unwrap();
    let read = s.prompt_reader();
    let guard = s.guard(service);
    wait("prompt", 20, || screen(s).contains('›'));
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(read().text, "", "the hint must not count as text");
    assert!(info().blank && guard().is_ok());

    s.input.send("typed wörds");
    wait("typing", 5, || read().text == "typed wörds");
    s.input.send(*b"\x1b[D\x7f");
    wait("arrow and backspace", 5, || read().text == "typed wörs");
    s.input.send(*b"\x05\x15");
    wait("cleared", 5, || read().text.is_empty());

    service.prepare();
    let say = |sound: &[i16], send| {
        let (tx, rx) = channel();
        let talk = voice::speak(s.voice(service), rx, send, Arc::new(|| {}));
        for block in sound.chunks(320) {
            tx.send(block.to_vec()).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(tx);
        wait("speech handled", 35, || !lock(&talk).is_active());
        let result = lock(&talk).clone();
        println!("     {result:?}, prompt {:?}", read().text);
        result
    };
    assert_eq!(say(&[0; 320], true), Talk::Done, "a tap must do nothing");
    assert!(matches!(say(&vec![0; 24_000], true), Talk::Failed(_)));
    assert!(read().text.is_empty());
    assert_eq!(say(pcm, false), Talk::Done);
    assert!(read().text.to_lowercase().contains(word));
    s.input.send(*b"\x15");
    wait("cleared again", 5, || read().text.is_empty());

    let ask = |text: &str| {
        s.input.send(format!("\x1b[200~{text}\x1b[201~"));
        wait("question typed", 5, || !read().text.is_empty());
        std::thread::sleep(Duration::from_millis(300));
        voice::press_enter(&s.input, &guard).unwrap();
    };
    ask("Test only: spawn one subagent that replies with the word done, wait for it, then reply done.");
    // Spoken while it works, the words must be sent and reported.
    let talk = say(pcm, true);
    let heard = |t: &str| t.to_lowercase().contains(word);
    assert!(matches!(&talk, Talk::Sent { text, busy: true } if heard(text)));
    wait("subagent in the tree", 40, || !info().agents.is_empty());
    println!("     {:?}", info().agents);
    assert!(info().agents[0].running && !info().blank);
    let second = again();
    wait("second window shows it", 20, || {
        screen(&second).contains("Test only")
    });
    assert!(second.key(&service.sessions().unwrap()) == key);
    wait("subagent finished", 60, || {
        info().agents.iter().all(|a| !a.running)
    });
    wait("idle", 60, || status() == "idle");
    second.input.send("from the second window");
    wait("second window types", 5, || {
        second.prompt_reader()().text == "from the second window"
    });
    drop(second);
    assert_eq!(
        status(),
        "idle",
        "closing one window ended the conversation"
    );

    ask("Test only: use your question tool, or else request approval to run the command `echo hi` outside the sandbox. Do nothing else.");
    let asked = Instant::now();
    while !info().is_waiting() {
        if status() == "idle" && asked.elapsed() > Duration::from_secs(3) {
            println!("skip approval: your Codex settings never ask");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("     {}", guard().unwrap_err());
    assert!(guard().is_err() && voice::press_enter(&s.input, &guard).is_err());
    s.input.send(*b"\x1b");
    wait("declined", 30, || !info().is_waiting());
}
