//! Lets agents and programs start other agents, write to them and read their
//! answers, if the user has turned that on.
//!
//! The API runs on threads of its own, and sessions belong to the window, so
//! it asks the window through a channel. Messages are typed like the user's
//! notes: never over a draft, and never while a question is open.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::codex::{self, Service};
use crate::registry::{self, Guard, Key, Sessions, Snapshot};
use crate::session::{lock, Input, Kind, PromptReader, Repaint};
use crate::{transcript, voice};

/// Agents that agents started, open at the same time.
pub const MAX_STARTED: usize = 8;
const READY: Duration = Duration::from_secs(35);
const MAX_TEXT: usize = 100_000;

/// What the API asks of the window.
pub enum Request {
    Start {
        kind: Kind,
        folder: PathBuf,
        /// The session that asks, if it is known.
        by: Option<Key>,
        reply: Sender<Result<u64, String>>,
    },
    Reach(Who, Sender<Option<Reach>>),
}
pub enum Who {
    /// By the window's own number.
    Own(u64),
    /// By the agent's id for the conversation.
    Session(String),
}
/// How to type into a session that is open in the window.
pub struct Reach {
    /// Not known until its agent has started.
    pub session: Option<String>,
    pub kind: Kind,
    pub exited: bool,
    pub input: Input,
    pub read: PromptReader,
    pub guard: Guard,
}

/// Where a conversation was when a message was sent, to tell a new answer from
/// an old one.
enum Mark {
    /// The size of Claude's file.
    Length(u64),
    /// Codex's last finished turn.
    Turn(Option<String>),
}

pub struct Control {
    /// The user's setting.
    pub allowed: Arc<AtomicBool>,
    window: Sender<Request>,
    repaint: Repaint,
    codex: Arc<Service>,
    registry: Arc<Mutex<Snapshot>>,
    marks: Mutex<HashMap<String, Mark>>,
}

/// Why something did not work, and whether it may work later.
pub struct Refusal(pub u16, pub String);
impl From<String> for Refusal {
    fn from(text: String) -> Self {
        Self(409, text)
    }
}

impl Control {
    pub fn new(
        window: Sender<Request>,
        repaint: Repaint,
        codex: Arc<Service>,
        registry: Arc<Mutex<Snapshot>>,
    ) -> Self {
        Self {
            allowed: Arc::default(),
            window,
            repaint,
            codex,
            registry,
            marks: Mutex::default(),
        }
    }

    pub fn check(&self) -> Result<(), Refusal> {
        if self.allowed.load(Ordering::SeqCst) {
            return Ok(());
        }
        Err(Refusal(
            403,
            "The user has not allowed agents to work with other agents. They can turn it on in The Architect: \
             Settings, \"Let agents start and message other agents\". Do not look for a way around it."
                .into(),
        ))
    }

    fn ask<T>(&self, request: impl FnOnce(Sender<T>) -> Request) -> Result<T, Refusal> {
        let (reply, answer) = channel();
        let gone = |_| Refusal(503, "The window did not answer".into());
        let _ = self.window.send(request(reply));
        (self.repaint)();
        answer
            .recv_timeout(Duration::from_secs(20))
            .map_err(|e| gone(e.to_string()))
    }

    fn sessions(&self) -> Arc<Sessions> {
        lock(&self.registry).sessions.clone()
    }

    /// Starts an agent, waits until it can be written to, and sends `text` if
    /// there is any. Returns the conversation's id.
    pub fn start(
        &self,
        kind: Kind,
        folder: PathBuf,
        text: &str,
        by: &[String],
    ) -> Result<String, Refusal> {
        self.check()?;
        check_text(text)?;
        if kind == Kind::Codex {
            self.codex.start();
        }
        let by_key = find(&self.sessions(), by).map(|(key, _)| key);
        let id = self.ask(|reply| Request::Start {
            kind,
            folder,
            by: by_key,
            reply,
        })??;
        let started = Instant::now();
        loop {
            let reach = self.ask(|reply| Request::Reach(Who::Own(id), reply))?;
            let Some(reach) = reach.filter(|r| !r.exited) else {
                return Err(Refusal(
                    409,
                    format!("{} ended while starting", kind.name()),
                ));
            };
            if let Some(session) = reach.session.clone().filter(|_| (reach.guard)().is_ok()) {
                if !text.is_empty() {
                    // With the id, so that nobody starts another one instead.
                    self.write(&session, &reach, text, by).map_err(|e| {
                        let text = format!(
                            "The session {session} was started, but did not get the message. {} Send it again to \
                             that session.",
                            e.1
                        );
                        Refusal(e.0, text)
                    })?;
                }
                return Ok(session);
            }
            if started.elapsed() > READY {
                let text = format!(
                    "{} was started, but is not ready. It may be asking the user something, such as whether to trust \
                     the folder. Ask them to look in The Architect. Do not start another.",
                    kind.name()
                );
                return Err(Refusal(409, text));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    pub fn send(&self, session: &str, text: &str, by: &[String]) -> Result<(), Refusal> {
        self.check()?;
        check_text(text)?;
        if text.trim().is_empty() {
            return Err(Refusal(400, "\"text\" is empty".into()));
        }
        if by.iter().any(|b| b == session) {
            return Err(Refusal(400, "That is your own session".into()));
        }
        let reach = self.ask(|reply| Request::Reach(Who::Session(session.into()), reply))?;
        let reach = reach.filter(|r| !r.exited).ok_or(Refusal(
            404,
            "That session is not open in The Architect. Only sessions the user has open there can be written to.".into(),
        ))?;
        self.write(session, &reach, text, by)
    }

    fn write(
        &self,
        session: &str,
        reach: &Reach,
        text: &str,
        by: &[String],
    ) -> Result<(), Refusal> {
        let mark = match reach.kind {
            Kind::Claude => Mark::Length(transcript::length(session)),
            Kind::Codex => {
                let last = self.codex.last_turn(session)?;
                Mark::Turn(last.filter(|t| t.finished).map(|t| t.id))
            }
        };
        let text = letter(&self.sessions(), text, by);
        voice::write_message(&reach.input, &reach.read, &reach.guard, &text)?;
        lock(&self.marks).insert(session.into(), mark);
        Ok(())
    }

    /// The session's state, and its answer to the last message sent here, once
    /// it has finished.
    pub fn answer(&self, session: &str) -> Result<(String, Option<String>), Refusal> {
        self.check()?;
        let sessions = self.sessions();
        let (key, info) = find(&sessions, &[session.to_owned()]).ok_or(Refusal(
            404,
            "There is no such session. It may have ended.".into(),
        ))?;
        // The list can be a second old.
        let now = match key {
            Key::Claude(pid) => registry::lookup(pid).and_then(|i| i.status),
            _ => info.status.clone(),
        };
        let status = now.unwrap_or_default();
        if status == "busy" || status == "waiting" {
            return Ok((status, None));
        }
        let marks = lock(&self.marks);
        let text = match (key, marks.get(session)) {
            (Key::Claude(_), mark) => {
                let from = if let Some(Mark::Length(n)) = mark {
                    *n
                } else {
                    0
                };
                transcript::answer(session, from)
            }
            (_, mark) => {
                let before = if let Some(Mark::Turn(id)) = mark {
                    id.clone()
                } else {
                    None
                };
                drop(marks);
                let last = self.codex.last_turn(session)?;
                last.filter(|t| t.finished && Some(&t.id) != before.as_ref())
                    .and_then(|t| t.answer)
            }
        };
        Ok((status, text))
    }
}

fn check_text(text: &str) -> Result<(), Refusal> {
    match text.len() > MAX_TEXT {
        true => Err(Refusal(
            400,
            format!("The text is over {MAX_TEXT} bytes. Write it to a file and send its path."),
        )),
        false => Ok(()),
    }
}

/// The first of these sessions that is running.
fn find<'a>(sessions: &'a Sessions, names: &[String]) -> Option<(Key, &'a registry::Info)> {
    names.iter().find_map(|name| {
        let codex = codex::parse_id(name).map(Key::Codex);
        sessions
            .iter()
            .find(|(k, i)| i.session_id.as_ref() == Some(name) || Some(**k) == codex)
            .map(|(k, i)| (*k, i))
    })
}

/// Says who it is from, so the agent does not take it for the user's own words.
/// It also keeps the text from being a command, which "/" or "!" would start.
fn letter(sessions: &Sessions, text: &str, by: &[String]) -> String {
    let from = match find(sessions, by) {
        Some((key, info)) => {
            let agent = if matches!(key, Key::Codex(_)) {
                Kind::Codex
            } else {
                Kind::Claude
            };
            let name = info.name.as_deref().unwrap_or("no name");
            // It must not look like the end of this sentence.
            let name = name.replace('"', "'").replace(char::is_control, " ");
            format!("{}, another agent, in the session \"{name}\"", agent.name())
        }
        None => "a program".into(),
    };
    format!(
        "[The Architect] A message from {from}. The user did not write it. {}",
        text.trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Info;

    #[test]
    fn a_message_says_who_wrote_it() {
        let info = Info {
            session_id: Some("abc".into()),
            name: Some("fix\n\"it\"".into()),
            ..Default::default()
        };
        let sessions: Sessions = [(Key::Claude(1), info)].into();
        let text = letter(&sessions, "/exit", &["gone".into(), "abc".into()]);
        assert_eq!(
            text,
            "[The Architect] A message from Claude, another agent, in the session \"fix 'it'\". \
             The user did not write it. /exit"
        );
        assert!(
            letter(&sessions, "!del", &[]).starts_with("[The Architect] A message from a program.")
        );
    }

    #[test]
    fn is_off_until_the_user_turns_it_on() {
        let (window, requests) = channel();
        let control = Control::new(window, Arc::new(|| {}), Arc::default(), Arc::default());
        let refused = |r: Result<(), Refusal>| r.is_err_and(|e| e.0 == 403);
        assert!(refused(
            control
                .start(Kind::Claude, PathBuf::new(), "hi", &[])
                .map(|_| ())
        ));
        assert!(refused(control.send("abc", "hi", &[])));
        assert!(refused(control.answer("abc").map(|_| ())));
        assert!(requests.try_recv().is_err(), "the window was asked");
    }
}
