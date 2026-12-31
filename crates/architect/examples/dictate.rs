//! Live check without the window: `dictate <folder> <phrase.wav> <expected word>`.
//! Dictates a 16 kHz mono 16-bit WAV twice; then checks
//! send on release: silence must not be sent, and the phrase is sent once.

use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use architect::session::{lock, Hook, Kind, Session, Size};
use architect::{codex, registry, voice};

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
        if start.elapsed() > Duration::from_secs(seconds) {
            eprintln!("FAIL: {what}");
            std::process::exit(1);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("ok   {what} ({:.1}s)", start.elapsed().as_secs_f32());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, wav, expected] = args.as_slice() else {
        panic!("usage: dictate <folder> <wav> <word>")
    };
    let wav = std::fs::read(wav).unwrap();
    let data = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    let pcm: Vec<i16> = wav[data..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();

    let s = Session::start(
        Kind::Claude,
        1,
        Path::new(folder),
        Default::default(),
        Size {
            cols: 110,
            rows: 34,
        },
        Arc::new(|| {}),
    )
    .unwrap();
    wait("hook ready", 10, || s.hook() == Hook::Ready);
    wait("session listed", 20, || {
        registry::read().contains_key(&s.pid)
    });
    wait("prompt shown", 20, || screen(&s).contains('❯'));
    std::thread::sleep(Duration::from_secs(1));

    let codex = Arc::new(codex::Service::default());
    // A tap must type nothing.
    let (tx, rx) = channel();
    let talk = voice::speak(s.voice(&codex), rx, false, Arc::new(|| {}));
    drop(tx);
    wait("tap ignored", 2, || *lock(&talk) == voice::Talk::Done);

    for take in 1..=2 {
        let (tx, rx) = channel();
        let talk = voice::speak(s.voice(&codex), rx, false, Arc::new(|| {}));
        let start = Instant::now();
        for (i, block) in pcm.chunks(320).enumerate() {
            tx.send(block.to_vec()).unwrap(); // 20 ms blocks in real time, no lead-in
            let due = Duration::from_millis(20 * (i as u64 + 1));
            std::thread::sleep(due.saturating_sub(start.elapsed()));
        }
        drop(tx);
        wait("audio delivered", 6, || !lock(&talk).is_active());
        println!("     {:?}", *lock(&talk));
        wait(&format!("take {take}: transcript in prompt"), 10, || {
            let text = screen(&s).to_lowercase();
            text.contains(&expected.to_lowercase()) && !text.contains("transcribing")
        });
        std::thread::sleep(Duration::from_millis(500));
        println!(
            "     {:?}",
            screen(&s)
                .lines()
                .filter(|l| l.contains('❯'))
                .collect::<Vec<_>>()
        );
        s.input.send(*b"\x15");
        wait("prompt cleared", 3, || {
            !screen(&s).to_lowercase().contains(&expected.to_lowercase())
        });
    }
    for (what, sound, sent) in [("silence", vec![0; 24_000], false), ("speech", pcm, true)] {
        let (tx, rx) = channel();
        let talk = voice::speak(s.voice(&codex), rx, true, Arc::new(|| {}));
        for block in sound.chunks(320) {
            tx.send(block.to_vec()).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(tx);
        wait(&format!("{what}: finished"), 16, || {
            !lock(&talk).is_active()
        });
        println!("     {:?}", *lock(&talk));
        assert_eq!(matches!(*lock(&talk), voice::Talk::Sent { .. }), sent);
        if sent {
            wait("Claude started working", 5, || {
                registry::lookup(s.pid).is_some_and(|i| i.status.as_deref() == Some("busy"))
            });
        }
    }
    println!("PASS");
}
