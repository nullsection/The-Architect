//! Voice calls with Claude.
//!
//! `/voice call` makes Claude start a helper process, which talks to Claude's
//! voice service and uses the microphone and the speaker. Our hook in that
//! process puts a pipe in their place. `Call` connects the pipe to the
//! microphone and speaker of The Architect, and the API to any other program.
//! See docs/voice-calls.md.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};

use crate::audio::{Mic, Speaker};
use crate::host::is_served_by;
use crate::registry::Guard;
use crate::session::{lock, Input, PromptReader, Repaint};
use crate::{agents, session, voice};

/// Of the sound in both directions: mono, signed 16 bits, little-endian.
pub const RATE: u32 = 48_000;

const HOOK: &str = "architect_call_hook.dll";
const BUSY: i32 = 231; // ERROR_PIPE_BUSY

/// The helper of a call, from the process id of its Claude.
pub fn helper(claude: u32) -> Option<u32> {
    let all = agents::children(claude, "claude.exe");
    all.into_iter()
        .find(|pid| architect_injector::has_module(*pid, "voice-call.node"))
}

/// Waits until a call has begun, or has ended.
fn wait(claude: u32, on: bool, limit: Duration) -> bool {
    let started = Instant::now();
    while helper(claude).is_some() != on {
        if started.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    true
}

/// A session to call, with what it takes to type into it.
pub struct Caller {
    pub claude: u32,
    pub guard: Guard,
    pub input: Input,
    pub read: PromptReader,
}
impl Caller {
    /// Starts a call if there is none. True if it did.
    pub fn start(&self) -> Result<bool, String> {
        self.in_turn(|| self.start_now())
    }

    pub fn hang_up(&self) -> Result<(), String> {
        self.in_turn(|| self.hang_up_now())
    }

    /// Typing a command and seeing what comes of it is one step for each
    /// Claude, or two programs would type into each other's.
    fn in_turn<T>(&self, work: impl FnOnce() -> T) -> T {
        static TURNS: Mutex<BTreeMap<u32, Arc<Mutex<()>>>> = Mutex::new(BTreeMap::new());
        let turn = lock(&TURNS).entry(self.claude).or_default().clone();
        let _now = lock(&turn);
        work()
    }

    fn start_now(&self) -> Result<bool, String> {
        if helper(self.claude).is_some() {
            return Ok(false);
        }
        voice::command(&self.guard, &self.input, &self.read, "/voice call")?;
        match wait(self.claude, true, Duration::from_secs(15)) {
            true => Ok(true),
            false => Err("Claude did not start a call. Its terminal says why.".into()),
        }
    }

    fn hang_up_now(&self) -> Result<(), String> {
        if helper(self.claude).is_none() {
            return Err("That session is not on a voice call".into());
        }
        voice::command(&self.guard, &self.input, &self.read, "/voice hangup")?;
        match wait(self.claude, false, Duration::from_secs(8)) {
            true => Ok(()),
            false => Err("The call did not end".into()),
        }
    }

    /// Puts the hook into the call, and starts one first if there is none.
    /// Gives the helper, and whether the call is new.
    fn hook(&self) -> Result<(u32, bool), String> {
        self.in_turn(|| {
            let started = self.start_now()?;
            let hooked = hook(self.claude);
            if hooked.is_err() && started {
                let _ = self.hang_up_now();
            }
            Ok((hooked?, started))
        })
    }
}

/// Connects to the sound of a session's call, and starts one if there is none.
pub async fn join(caller: &Arc<Caller>) -> Result<NamedPipeClient, String> {
    let aside = caller.clone();
    let hooked = tokio::task::spawn_blocking(move || aside.hook()).await;
    let (helper, started) = hooked.map_err(|e| e.to_string())??;
    let opened = open(helper).await;
    if started && opened.is_err() {
        // Or it would go on with this computer's microphone, unnoticed.
        let aside = caller.clone();
        let _ = tokio::task::spawn_blocking(move || aside.hang_up()).await;
    }
    opened
}

/// Puts the hook into the helper of a call, and gives that.
fn hook(claude: u32) -> Result<u32, String> {
    let helper = helper(claude).ok_or("That session is not on a voice call")?;
    let dll = session::companion(HOOK).ok_or(format!("{HOOK} is missing next to architect.exe"))?;
    architect_injector::inject(helper, &dll)
        .map_err(|e| format!("The call cannot be used: {e}"))?;
    Ok(helper)
}

/// Opens the pipe of the hook in this process.
pub async fn open(helper: u32) -> Result<NamedPipeClient, String> {
    let started = Instant::now();
    loop {
        match ClientOptions::new().open(format!(r"\\.\pipe\architect-call-{helper}")) {
            // Any program can make a pipe of that name.
            Ok(line) if !is_served_by(&line, helper) => {
                return Err("Another program poses as Claude's call".into())
            }
            Ok(line) => return Ok(line),
            Err(e) if started.elapsed() > Duration::from_secs(4) => {
                return Err(match e.raw_os_error() {
                    Some(BUSY) => "Another program carries this call already".into(),
                    _ => format!("The call's sound cannot be reached: {e}"),
                })
            }
            // The hook needs a moment, and so does a program that just left.
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    On,
    /// With the reason, if it was not the user.
    Over(Option<String>),
}

/// A call through the microphone and speaker of this computer. Dropping it
/// closes both, and the hook then ends the call.
pub struct Call {
    state: Arc<Mutex<State>>,
    left: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
}
impl Drop for Call {
    fn drop(&mut self) {
        self.left.store(true, Ordering::SeqCst);
    }
}
impl Call {
    /// Starts a call, or takes over the one the session is on.
    pub fn open(caller: Caller, microphone: Option<String>, repaint: Repaint) -> Self {
        let call = Self {
            state: Arc::new(Mutex::new(State::Starting)),
            left: Arc::default(),
            level: Arc::default(),
        };
        let (state, left, level) = (call.state.clone(), call.left.clone(), call.level.clone());
        std::thread::spawn(move || {
            let on = || {
                *lock(&state) = State::On;
                repaint();
            };
            let over = carry(
                &Arc::new(caller),
                microphone,
                (&left, &level),
                on,
                repaint.clone(),
            );
            *lock(&state) = State::Over(over.err());
            repaint();
        });
        call
    }
    /// Peak of what the microphone heard last, 0 to 1.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
    pub fn state(&self) -> State {
        lock(&self.state).clone()
    }
}

/// Carries the sound until the call ends or `left` is set.
fn carry(
    caller: &Arc<Caller>,
    microphone: Option<String>,
    (left, level): (&AtomicBool, &AtomicU32),
    on: impl FnOnce(),
    repaint: Repaint,
) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let sound = async {
        // Connected first, so that the helper lets go of its own sound.
        let (mut reply, mut voice) = tokio::io::split(join(caller).await?);
        let mut speaker = Speaker::open(RATE)?;
        let (mic, said) = Mic::open(microphone, RATE, repaint);
        on();
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        // Half a sample at the end of a piece waits for its other half.
        let (mut piece, mut odd) = ([0; 3840], 0);
        while !left.load(Ordering::SeqCst) {
            tokio::select! {
                _ = tick.tick() => {
                    if let Some(e) = mic.error().or(speaker.error()) {
                        return Err(e);
                    }
                    level.store(mic.level().to_bits(), Ordering::Relaxed);
                    let pcm: Vec<u8> = said.try_iter().flatten().flat_map(i16::to_le_bytes).collect();
                    if voice.write_all(&pcm).await.is_err() {
                        break;
                    }
                }
                heard = reply.read(&mut piece[odd..]) => match heard {
                    Ok(n @ 1..) => {
                        let have = odd + n;
                        let samples = piece[..have].as_chunks().0.iter();
                        speaker.push(&samples.map(|b| i16::from_le_bytes(*b)).collect::<Vec<_>>());
                        odd = have & 1;
                        piece[0] = piece[have - 1];
                    }
                    _ => break,
                },
            }
        }
        Ok(())
    };
    runtime.block_on(sound)
}
