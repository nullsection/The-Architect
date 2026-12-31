//! Speaks into a session. For Claude, holds its voice key and feeds the hook's
//! pipe. For Codex, transcribes the audio and types the text.
//!
//! Audio comes from any `Receiver` of 16 kHz mono samples. Dropping the sender
//! ends the utterance, so other sources need no changes here.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::codex::{Service, Transcriber};
use crate::host;
use crate::registry::{Guard, Info};
use crate::session::{lock, Input, PromptReader, Repaint};

pub const SAMPLE_RATE: usize = 16_000;

/// Shorter presses are treated as accidental and type nothing.
const MIN_HOLD: Duration = Duration::from_millis(200);
/// Longest time for typed text to appear.
const ECHO_TIMEOUT: Duration = Duration::from_secs(3);
/// Claude reads a held key from its auto-repeat.
const KEY_REPEAT: Duration = Duration::from_millis(40);
const OPEN_TIMEOUT: Duration = Duration::from_secs(3);
/// The prompt must hold still this long before it is sent.
const SETTLE: Duration = Duration::from_millis(250);
const FINISH_TIMEOUT: Duration = Duration::from_secs(15);
/// Silence after the last word, so the end is not cut off.
const TAIL: usize = SAMPLE_RATE / 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Talk {
    Opening,
    Talking,
    /// Released; waiting for the final transcript before sending it.
    Finishing,
    /// The transcript is in the prompt, or nothing was said.
    Done,
    Sent {
        text: String,
        /// The agent was in the middle of something, so it reads this later.
        busy: bool,
    },
    Failed(String),
}
impl Talk {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Opening | Self::Talking | Self::Finishing)
    }
}

/// Where an utterance goes. Made by `Session::voice`.
pub struct Target {
    pub agent: &'static str,
    pub engine: Engine,
    pub input: Input,
    pub read: PromptReader,
    pub guard: Guard,
}
/// Who turns the speech into text.
pub enum Engine {
    /// Claude, inside its process `pid`. `prepare` puts the hook in place.
    Hook { pid: u32, prepare: Prepare },
    /// A private Codex conversation; the text is then typed.
    Transcribe(Arc<Service>),
}
pub type Prepare = Box<dyn FnOnce() -> Result<(), String> + Send>;

/// With `send`, presses Enter once the final transcript is in the prompt.
pub fn speak(
    target: Target,
    pcm: Receiver<Vec<i16>>,
    send: bool,
    repaint: Repaint,
) -> Arc<Mutex<Talk>> {
    let state = Arc::new(Mutex::new(Talk::Opening));
    let shared = state.clone();
    std::thread::spawn(move || {
        let enter = |to: Talk| {
            *lock(&shared) = to;
            repaint();
        };
        let Target {
            agent,
            engine,
            input,
            read,
            guard,
        } = target;
        let before = read().text;
        let spoke = match engine {
            Engine::Hook { pid, prepare } => {
                run(pid, &input, &guard, &pcm, prepare, &before, &enter)
            }
            Engine::Transcribe(service) => {
                dictate(&service, &input, &read, &guard, &pcm, &before, &enter)
            }
        };
        enter(match spoke {
            Err(e) => Talk::Failed(e),
            Ok(true) if send => {
                enter(Talk::Finishing);
                finish(agent, &input, &read, &guard, &before).unwrap_or_else(Talk::Failed)
            }
            _ => Talk::Done,
        });
    });
    state
}

/// Waits for the final transcript, then sends it if it added anything.
fn finish(
    agent: &str,
    input: &Input,
    read: &PromptReader,
    guard: &Guard,
    before: &str,
) -> Result<Talk, String> {
    let started = Instant::now();
    let mut settled = Instant::now();
    let mut last = read();
    while last.voice_busy || settled.elapsed() < SETTLE {
        if started.elapsed() > FINISH_TIMEOUT {
            return Err(format!(
                "{agent} is still transcribing. Not sent, so check the text."
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
        let now = read();
        if now != last {
            settled = Instant::now();
            last = now;
        }
    }
    if last.text.is_empty() || last.text == before {
        return Err(format!("{agent} heard no words. Nothing was sent."));
    }
    let state = press_enter(input, guard)?;
    Ok(Talk::Sent {
        text: last.text.split_whitespace().collect::<Vec<_>>().join(" "),
        busy: state.status.as_deref() == Some("busy"),
    })
}

/// Enter would answer a question that opened in the meantime. Returns the
/// session's state just before.
pub fn press_enter(input: &Input, guard: &Guard) -> Result<Info, String> {
    let state = guard().map_err(|e| format!("Not sent. {e}"))?;
    input.send(*b"\r");
    Ok(state)
}

/// Types a message as one paste and sends it. Leaves an unsent draft alone.
pub fn write_message(
    input: &Input,
    read: &PromptReader,
    guard: &Guard,
    text: &str,
) -> Result<(), String> {
    guard().map_err(|e| format!("Not sent. {e}"))?;
    let before = read().text;
    if !before.is_empty() {
        return Err("Not sent. There is unsent text in the prompt.".into());
    }
    let text: String = text
        .chars()
        .map(|c| match c {
            '\n' => '\r', // as terminals paste it
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    input.send(format!("\x1b[200~{text}\x1b[201~"));
    let typed = Instant::now();
    while read().text == before {
        if typed.elapsed() > ECHO_TIMEOUT {
            return Err("The session did not take the text".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(SETTLE);
    press_enter(input, guard).map(|_| ())
}

/// Collects the start of an utterance. `None` for a press too short to count.
fn first_moment(pcm: &Receiver<Vec<i16>>) -> Option<Vec<i16>> {
    let started = Instant::now();
    let mut early = Vec::new();
    while started.elapsed() < MIN_HOLD {
        match pcm.recv_timeout(Duration::from_millis(10)) {
            Ok(samples) => early.extend(samples),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
    Some(early)
}

/// Transcribes, then types the text. Returns false if there was nothing to type.
fn dictate(
    service: &Arc<Service>,
    input: &Input,
    read: &PromptReader,
    guard: &Guard,
    pcm: &Receiver<Vec<i16>>,
    before: &str,
    enter: &impl Fn(Talk),
) -> Result<bool, String> {
    let Some(mut speech) = first_moment(pcm) else {
        return Ok(false);
    };
    // Gets ready while the user is still talking.
    let transcriber = {
        let service = service.clone();
        std::thread::spawn(move || service.transcriber())
    };
    enter(Talk::Talking);
    speech.extend(pcm.iter().flatten());
    enter(Talk::Finishing);
    let mut transcriber = transcriber
        .join()
        .map_err(|_| "Codex's transcription did not start")??;
    speech.extend([0; TAIL]);
    let asked = Instant::now();
    let text = transcriber.transcribe(&speech).or_else(|e| {
        // One that was got ready long ago may have lost its connection.
        if asked.elapsed() > Duration::from_secs(5) {
            return Err(e);
        }
        Transcriber::open()?.transcribe(&speech)
    })?;
    drop(transcriber);
    service.prepare(); // for the next time
    if text.is_empty() {
        return Err("Codex heard no words. Nothing was typed.".into());
    }
    guard().map_err(|e| format!("Not typed: \"{text}\". {e}"))?;
    let space = if read().text.is_empty() { "" } else { " " };
    // As a paste, or Codex would take a quick Enter after it for a new line.
    input.send(format!("\x1b[200~{space}{text}\x1b[201~"));
    let typed = Instant::now();
    while read().text == before {
        if typed.elapsed() > ECHO_TIMEOUT {
            return Err(format!("Codex did not take the text: \"{text}\""));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(true)
}

/// Holds Claude's voice key, which is Space.
struct HeldKey<'a> {
    guard: &'a Guard,
    input: &'a Input,
    next: Instant,
    presses: usize,
}
impl HeldKey<'_> {
    /// Stops at once if Claude opens a question, where Space could pick an answer.
    fn repeat(&mut self) -> Result<(), String> {
        if Instant::now() >= self.next {
            (self.guard)()?;
            self.input.send(*b" ");
            self.presses += 1;
            self.next = Instant::now() + KEY_REPEAT;
        }
        Ok(())
    }
}

/// Returns false for a press too short to count.
fn run(
    pid: u32,
    input: &Input,
    guard: &Guard,
    pcm: &Receiver<Vec<i16>>,
    prepare: impl FnOnce() -> Result<(), String>,
    before: &str,
    enter: &impl Fn(Talk),
) -> Result<bool, String> {
    // Spoken before Claude is ready.
    let Some(mut early) = first_moment(pcm) else {
        return Ok(false);
    };
    let mut released = false;

    prepare()?; // audio waits in the channel meanwhile
    let started = Instant::now();
    let mut key = HeldKey {
        guard,
        input,
        next: Instant::now(),
        presses: 0,
    };
    let path = format!(r"\\.\pipe\architect-voice-{pid}");
    let mut pipe = loop {
        key.repeat()?;
        loop {
            match pcm.try_recv() {
                Ok(samples) => early.extend(samples),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    released = true;
                    break;
                }
            }
        }
        if let Ok(pipe) = OpenOptions::new().write(true).open(&path) {
            if !host::is_served_by(&pipe, pid) {
                return Err("Another program poses as Claude's microphone".into());
            }
            break pipe;
        }
        if started.elapsed() > OPEN_TIMEOUT {
            // Claude took the presses as typing. Clean up, but never risk a draft.
            if before.is_empty() {
                input.send(vec![0x7f; key.presses]);
            }
            return Err(
                "Claude did not start listening. Voice mode may be off in this session: \
                        type /voice hold there."
                    .into(),
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    enter(Talk::Talking);

    write(&mut pipe, &early)?;
    while !released {
        key.repeat()?;
        match pcm.recv_timeout(Duration::from_millis(10)) {
            Ok(samples) => write(&mut pipe, &samples)?,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => released = true,
        }
    }
    write(&mut pipe, &[0; TAIL])?;
    Ok(true)
}

fn write(pipe: &mut File, samples: &[i16]) -> Result<(), String> {
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    pipe.write_all(&bytes)
        .map_err(|_| "Claude stopped listening".into())
}

/// Runs a slash command in the prompt. Checks what was typed before pressing
/// Enter, so a draft is never sent and never lost.
pub fn command(
    guard: &Guard,
    input: &Input,
    read: &PromptReader,
    text: &str,
) -> Result<(), String> {
    guard()?;
    input.send(text);
    let started = Instant::now();
    while read().text != text {
        if started.elapsed() > Duration::from_secs(1) {
            input.send(vec![0x7f; text.chars().count()]);
            return Err("There is text in the prompt. Send or clear it first.".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(200)); // let the command menu settle
    press_enter(input, guard)?;
    Ok(())
}
