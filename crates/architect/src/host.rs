//! Keeps a Claude running while no window shows it.
//!
//! `architect.exe --host` owns one Claude's terminal. Windows connect to it
//! over `\\.\pipe\architect-terminal-<claude pid>`, one at a time, and can
//! come and go. It ends with its Claude, and holds the latest output to show
//! to the next window.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use tokio::sync::{mpsc, watch};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

use crate::agents;
use crate::registry::hidden;
use crate::session::{lock, Size, PARENT_SESSION_VARS};

pub const ARGUMENT: &str = "--host";
/// Changes with the messages below: a host outlives updates of the app.
const VERSION: u32 = 1;
/// Earlier output kept for the next window.
const MAX_HISTORY: usize = 16 << 20;
/// Without a first window by then, the one that started it is gone.
const FIRST_WINDOW: Duration = Duration::from_secs(30);

/// What to run. Sent to a new host on its stdin.
#[derive(Serialize, Deserialize)]
pub struct Start {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub folder: PathBuf,
    pub cols: u16,
    pub rows: u16,
    pub unchecked: bool,
    /// Without it, Claude ends when its window disconnects.
    pub keep: bool,
}
/// The host's answer on its stdout.
#[derive(Serialize, Deserialize)]
struct Started {
    pid: u32,
    error: Option<String>,
}
/// The first message on each connection.
#[derive(Serialize, Deserialize)]
struct Hello {
    version: u32,
    unchecked: bool,
}

// Every message is `u16` columns, `u16` rows, `u32` length, then the bytes.
// Without a size, the rows say what it is.
const PLAIN: (u16, u16) = (0, 0);
/// To a window: what follows is new. To a host: end Claude.
const MARK: (u16, u16) = (0, 1);
/// Claude has exited.
const OVER: (u16, u16) = (0, 2);

fn message((cols, rows): (u16, u16), body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend(cols.to_le_bytes());
    out.extend(rows.to_le_bytes());
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}
async fn read(from: &mut (impl AsyncReadExt + Unpin)) -> std::io::Result<((u16, u16), Vec<u8>)> {
    let (cols, rows) = (from.read_u16_le().await?, from.read_u16_le().await?);
    let len = from.read_u32_le().await? as usize;
    if len > MAX_HISTORY {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; len];
    from.read_exact(&mut body).await?;
    Ok(((cols, rows), body))
}

/// Whether this process serves the pipe. Any program can make a pipe of any
/// name, also one that belongs to somebody else on this PC.
pub fn is_served_by(pipe: &impl AsRawHandle, pid: u32) -> bool {
    let mut server = 0;
    let known = unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut server) };
    known != 0 && server == pid
}

fn pipe_name(pid: u32) -> String {
    format!(r"\\.\pipe\architect-terminal-{pid}")
}

// --- The host ---

#[derive(Default)]
struct Output {
    messages: VecDeque<Arc<Vec<u8>>>,
    /// The number of the first one kept.
    first: u64,
    bytes: usize,
    /// How many a window has had. Questions in those, such as where the
    /// cursor is, were answered then and must not be answered again.
    delivered: u64,
    size: (u16, u16),
}
impl Output {
    fn push(&mut self, body: &[u8]) {
        let message = Arc::new(message(self.size, body));
        self.bytes += message.len();
        self.messages.push_back(message);
        while self.bytes > MAX_HISTORY {
            let Some(old) = self.messages.pop_front() else {
                break;
            };
            self.bytes -= old.len();
            self.first += 1;
        }
    }
    fn end(&self) -> u64 {
        self.first + self.messages.len() as u64
    }
}

struct Host {
    output: Mutex<Output>,
    /// Changes when there is output; true once Claude has exited.
    news: watch::Sender<bool>,
    keys: std::sync::mpsc::Sender<Vec<u8>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
}

/// The host's whole life.
pub fn run() -> i32 {
    let mut text = String::new();
    let start = std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())
        .and_then(|_| serde_json::from_str::<Start>(&text).map_err(|e| e.to_string()));
    let done = start.and_then(|start| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(host(start))
    });
    match done {
        Ok(()) => 0,
        Err(e) => {
            answer(0, Some(e));
            1
        }
    }
}

fn answer(pid: u32, error: Option<String>) {
    let text = serde_json::to_string(&Started { pid, error }).unwrap_or_default();
    let _ = writeln!(std::io::stdout(), "{text}");
}

async fn host(start: Start) -> Result<(), String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let size = Size {
        cols: start.cols,
        rows: start.rows,
    };
    let pty = native_pty_system()
        .openpty(size.into())
        .map_err(|e| text(&e))?;
    let mut reader = pty.master.try_clone_reader().map_err(|e| text(&e))?;
    let mut writer = pty.master.take_writer().map_err(|e| text(&e))?;
    let mut command = CommandBuilder::new(&start.program);
    command.args(&start.args);
    command.cwd(&start.folder);
    prepare(&mut command);
    let mut child = pty
        .slave
        .spawn_command(command)
        .map_err(|e| e.to_string())?;
    let pid = child.process_id().ok_or("Claude exited while starting")?;
    let mut killer = child.clone_killer();
    let server = match serve_as(pid) {
        Ok(server) => server,
        Err(e) => {
            let _ = killer.kill();
            return Err(format!("The terminal cannot be shared: {e}"));
        }
    };

    let (keys, typed) = std::sync::mpsc::channel::<Vec<u8>>();
    let output = Output {
        size: (size.cols, size.rows),
        ..Default::default()
    };
    let host = Arc::new(Host {
        output: Mutex::new(output),
        news: watch::Sender::new(false),
        keys,
        master: Mutex::new(pty.master),
        killer: Mutex::new(killer),
    });
    std::thread::spawn(move || {
        for bytes in typed {
            if writer.write_all(&bytes).is_err() || writer.flush().is_err() {
                break;
            }
        }
    });
    let shown = host.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 16384];
        while let Ok(n @ 1..) = reader.read(&mut buf) {
            lock(&shown.output).push(&buf[..n]);
            shown.news.send_modify(|_| {});
        }
    });
    let ended = host.clone();
    std::thread::spawn(move || {
        let _ = child.wait();
        // Its last words are still on their way through the terminal.
        std::thread::sleep(Duration::from_millis(200));
        ended.news.send_replace(true);
    });
    answer(pid, None);
    windows(&host, server, &start).await;
    Ok(())
}

/// What Claude needs from its environment.
fn prepare(command: &mut CommandBuilder) {
    for name in PARENT_SESSION_VARS {
        command.env_remove(name);
    }
    command.env("COLORTERM", "truecolor");
}

/// Only this user may connect. The default would let others read along.
fn serve_as(pid: u32) -> std::io::Result<NamedPipeServer> {
    let rule: Vec<u16> = "D:P(A;;GA;;;OW)\0".encode_utf16().collect();
    let mut descriptor = std::ptr::null_mut();
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rule.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        // The descriptor is small and lives as long as this process.
        let mut security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        ServerOptions::new()
            .first_pipe_instance(true)
            .max_instances(1)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(pipe_name(pid), (&raw mut security).cast())
    }
}

/// Serves one window after another until Claude exits.
async fn windows(host: &Host, mut server: NamedPipeServer, start: &Start) {
    let mut first = true;
    loop {
        let mut news = host.news.subscribe();
        let over = async { news.wait_for(|over| *over).await.is_ok() };
        let connected = tokio::select! {
            connected = server.connect() => connected.is_ok(),
            _ = over => return,
            _ = tokio::time::sleep(FIRST_WINDOW), if first => {
                let _ = lock(&host.killer).kill();
                return;
            }
        };
        if connected {
            first = false;
            let (mut from, mut to) = tokio::io::split(server);
            let over = tokio::select! {
                _ = receive(host, &mut from) => false,
                over = send(host, &mut to, start.unchecked) => over,
            };
            if over {
                // Closing at once could lose what the window has not read yet.
                let _ = tokio::time::timeout(Duration::from_secs(2), read(&mut from)).await;
                return;
            }
            server = from.unsplit(to);
            if !start.keep {
                let _ = lock(&host.killer).kill();
                return;
            }
        }
        let _ = server.disconnect();
    }
}

async fn receive(host: &Host, from: &mut (impl AsyncReadExt + Unpin)) {
    while let Ok((kind, body)) = read(from).await {
        match kind {
            PLAIN => {
                let _ = host.keys.send(body);
            }
            MARK => {
                let _ = lock(&host.killer).kill();
            }
            (0, _) | (_, 0) => {}
            (cols, rows) => {
                // Output in the old size may still follow. Claude draws anew.
                lock(&host.output).size = (cols, rows);
                let _ = lock(&host.master).resize(Size { cols, rows }.into());
            }
        }
    }
}

/// Returns true once the window has everything and Claude is over.
async fn send(host: &Host, to: &mut (impl AsyncWriteExt + Unpin), unchecked: bool) -> bool {
    let hello = Hello {
        version: VERSION,
        unchecked,
    };
    let hello = serde_json::to_vec(&hello).unwrap_or_default();
    if to.write_all(&message(PLAIN, &hello)).await.is_err() {
        return false;
    }
    let mut news = host.news.subscribe();
    let (mut next, known) = {
        let output = lock(&host.output);
        (output.first, output.delivered)
    };
    let mut marked = false;
    loop {
        let over = *news.borrow_and_update();
        loop {
            if !marked && next >= known {
                marked = true;
                if to.write_all(&message(MARK, &[])).await.is_err() {
                    return false;
                }
            }
            let piece = {
                let output = lock(&host.output);
                next = next.max(output.first);
                output.messages.get((next - output.first) as usize).cloned()
            };
            let Some(piece) = piece else { break };
            if to.write_all(&piece).await.is_err() {
                return false;
            }
            next += 1;
            let mut output = lock(&host.output);
            output.delivered = output.delivered.max(next.min(output.end()));
        }
        if over {
            return to.write_all(&message(OVER, &[])).await.is_ok();
        }
        if news.changed().await.is_err() {
            return true;
        }
    }
}

// --- The window ---

/// Starts Claude in a host of its own. Returns Claude's process id.
pub fn start(exe: &Path, start: &Start) -> Result<u32, String> {
    let mut host = hidden(exe)
        .arg(ARGUMENT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let text = serde_json::to_vec(start).map_err(|e| e.to_string())?;
    let (Some(mut to), Some(from)) = (host.stdin.take(), host.stdout.take()) else {
        return Err("Claude's terminal did not start".into());
    };
    to.write_all(&text).map_err(|e| e.to_string())?;
    drop(to);
    let mut line = String::new();
    BufReader::new(from)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let started: Started =
        serde_json::from_str(&line).map_err(|_| "Claude's terminal did not start")?;
    match started.error {
        Some(e) => Err(e),
        None => Ok(started.pid),
    }
}

/// What the host sends to a window.
pub enum News {
    /// Draw this, in this size.
    Output(Size, Vec<u8>),
    /// What follows is new, so its questions need answers.
    Live,
}

/// A window's end of the connection. Dropping it leaves Claude running.
pub struct Connection {
    to: mpsc::UnboundedSender<Option<Vec<u8>>>,
    pub unchecked: bool,
}
impl Connection {
    /// Queues keys. It works from any thread, as long as the connection lasts.
    pub fn typist(&self) -> impl Fn(Vec<u8>) -> bool + Send + 'static {
        let to = self.to.clone();
        move |keys| to.send(Some(message(PLAIN, &keys))).is_ok()
    }
    pub fn resize(&self, size: Size) {
        let _ = self.to.send(Some(message((size.cols, size.rows), &[])));
    }
    /// Ends Claude.
    pub fn end(&self) {
        let _ = self.to.send(Some(message(MARK, &[])));
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.to.send(None);
    }
}

/// Connects to the host of the Claude with this process id. `None` if it has
/// none. `news` is called for each piece, and `over` when the connection ends.
pub fn connect(
    pid: u32,
    mut news: impl FnMut(News) + Send + 'static,
    over: impl FnOnce() + Send + 'static,
) -> Option<Result<Connection, String>> {
    let (to, mut queue) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
    let (tx, opened) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        runtime.block_on(async {
            let (mut from, mut to) = match open(pid).await {
                Some(Ok((pipe, hello))) => {
                    let _ = tx.send(Some(Ok(hello.unchecked)));
                    tokio::io::split(pipe)
                }
                Some(Err(e)) => {
                    let _ = tx.send(Some(Err(e)));
                    return;
                }
                None => {
                    let _ = tx.send(None);
                    return;
                }
            };
            let write = async {
                while let Some(Some(message)) = queue.recv().await {
                    if to.write_all(&message).await.is_err() {
                        break;
                    }
                }
            };
            let listen = async {
                while let Ok((kind, body)) = read(&mut from).await {
                    match kind {
                        PLAIN => {}
                        MARK => news(News::Live),
                        OVER => break,
                        (cols, rows) => news(News::Output(Size { cols, rows }, body)),
                    }
                }
            };
            tokio::select! { _ = write => {}, _ = listen => {} }
        });
        over();
    });
    match opened.recv_timeout(Duration::from_secs(5)) {
        Ok(None) => None,
        Ok(Some(Err(e))) => Some(Err(e)),
        Ok(Some(Ok(unchecked))) => Some(Ok(Connection { to, unchecked })),
        Err(_) => Some(Err("Claude's terminal does not answer".into())),
    }
}

async fn open(
    pid: u32,
) -> Option<Result<(tokio::net::windows::named_pipe::NamedPipeClient, Hello), String>> {
    let started = Instant::now();
    let mut pipe = loop {
        match ClientOptions::new().open(pipe_name(pid)) {
            Ok(pipe) => break pipe,
            Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => return None,
            // A window that has just closed needs a moment to let go.
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                if started.elapsed() > Duration::from_secs(1) {
                    let text = "This session is open in another Architect window";
                    return Some(Err(text.into()));
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(e) => return Some(Err(format!("Claude's terminal: {e}"))),
        }
    };
    if !agents::parent(pid).is_some_and(|host| is_served_by(&pipe, host)) {
        return Some(Err(
            "Another program poses as this session's terminal".into()
        ));
    }
    let hello = match read(&mut pipe).await {
        Ok((PLAIN, body)) => serde_json::from_slice::<Hello>(&body).ok(),
        _ => None,
    };
    Some(match hello {
        Some(hello) if hello.version == VERSION => Ok((pipe, hello)),
        _ => Err("This session was started by another version of The Architect".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_latest_output() {
        let mut output = Output {
            size: (80, 25),
            ..Default::default()
        };
        let piece = vec![b'x'; 1 << 20];
        for _ in 0..40 {
            output.push(&piece);
        }
        assert!(output.bytes <= MAX_HISTORY && output.messages.len() == 15);
        assert_eq!((output.first, output.end()), (25, 40));
    }

    #[test]
    fn a_process_without_a_host_has_none() {
        assert!(connect(std::process::id(), |_| {}, || {}).is_none());
    }
}
