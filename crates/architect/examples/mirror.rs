//! Live check for sessions in other windows: `mirror <pid> <phrase.wav> <word>`.
//! The target must be idle, have voice in hold mode, and never have recorded.
//! With `late`, runs `/voice hold` there first, which Claude saves for all
//! sessions, to check that a loaded audio module is taken over.
//! Types into it, then dictates the phrase and sends it once.

use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Point};
use architect::session::{lock, Session};
use architect::{codex, registry, voice};

fn text(s: &Session) -> String {
    let t = s.term();
    let (top, bottom) = (t.topmost_line(), t.bottommost_line());
    t.bounds_to_string(
        Point::new(top, Column(0)),
        Point::new(bottom, t.last_column()),
    )
}
fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        if start.elapsed() > Duration::from_secs(12) {
            eprintln!("FAIL: {what}");
            std::process::exit(1);
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    println!("ok   {what} ({:.1}s)", start.elapsed().as_secs_f32());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let late = args.get(3).is_some_and(|a| a == "late");
    let [pid, wav, word, ..] = args.as_slice() else {
        panic!("usage: mirror <pid> <wav> <word> [late]")
    };
    let pid: u32 = pid.parse().unwrap();
    let wav = std::fs::read(wav).unwrap();
    let data = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    let pcm: Vec<i16> = wav[data..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();

    let s = Session::mirror(1, pid, Path::new("."), Arc::new(|| {})).unwrap();
    wait("screen shown", || text(&s).contains("mode on"));
    let codex = Arc::new(codex::Service::default());
    let read = s.prompt_reader();
    assert_eq!(read().text, "", "the hint must not count as text");
    s.input.send("typed ✓ wörds");
    wait("typing", || read().text == "typed ✓ wörds");
    s.input.send(*b"\x1b[D\x7f");
    wait("arrow and backspace", || read().text == "typed ✓ wörs");
    s.input.send(*b"\x05\x15"); // to the end, then clear
    wait("cleared", || read().text.is_empty());

    if late {
        // Makes Claude load its own audio module before the hook is there.
        voice::command(
            &s.guard(&codex),
            &s.input,
            &s.prompt_reader(),
            "/voice hold",
        )
        .unwrap();
        wait("voice command ran", || text(&s).contains("voice mode"));
        std::thread::sleep(Duration::from_secs(1));
    }
    for (what, sound, sent) in [("silence", vec![0; 24_000], false), ("speech", pcm, true)] {
        let (tx, rx) = channel();
        let talk = voice::speak(s.voice(&codex), rx, true, Arc::new(|| {}));
        for block in sound.chunks(320) {
            tx.send(block.to_vec()).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(tx);
        wait(&format!("{what} finished"), || !lock(&talk).is_active());
        println!("     {:?}", *lock(&talk));
        assert_eq!(matches!(*lock(&talk), voice::Talk::Sent { .. }), sent);
    }
    wait("Claude got the phrase", || {
        text(&s).to_lowercase().contains(&word.to_lowercase())
    });
    wait("Claude answered", || {
        registry::lookup(pid).is_some_and(|i| i.status.as_deref() == Some("idle"))
            && text(&s).contains('●')
    });
    println!(
        "{}",
        text(&s)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    );
    drop(s);
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        registry::read().contains_key(&pid),
        "disconnecting must not end Claude"
    );
    println!("PASS");
}
