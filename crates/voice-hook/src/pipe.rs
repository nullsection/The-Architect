//! `\\.\pipe\architect-voice-<pid>`: raw s16le, 16 kHz, mono PCM.
//! The pipe exists only while Claude is recording.

use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    ReadFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_INBOUND,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use crate::addon::Sink;

const CHUNK: usize = 3200; // 100 ms

struct Handle(HANDLE);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}
fn event() -> Option<Handle> {
    let h = unsafe { CreateEventW(null(), 1, 0, null()) };
    (!h.is_null()).then_some(Handle(h))
}

pub struct Recording {
    stop: Arc<Handle>,
    active: bool,
    thread: Option<JoinHandle<()>>,
}

impl Recording {
    /// `previous` is stopped and waited for on the new thread, so a quick
    /// restart never collides with the old pipe or blocks Claude's UI.
    pub fn start(sink: Sink, previous: Option<Recording>) -> Option<Self> {
        let stop = Arc::new(event()?);
        let signal = stop.clone();
        let thread = std::thread::Builder::new()
            .name("architect-voice".into())
            .spawn(move || {
                drop(previous);
                serve(&sink, &signal);
            })
            .ok()?;
        Some(Self {
            stop,
            active: true,
            thread: Some(thread),
        })
    }
    pub fn stop(&mut self) {
        self.active = false;
        unsafe { SetEvent(self.stop.0) };
    }
    pub fn is_active(&self) -> bool {
        self.active
    }
}
impl Drop for Recording {
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Pipe<'a> {
    pipe: Handle,
    done: Handle,
    stop: &'a Handle,
}

impl Pipe<'_> {
    /// Runs one overlapped call. `None` means failed, disconnected or stopped.
    fn run(&self, call: impl FnOnce(*mut OVERLAPPED) -> i32) -> Option<u32> {
        unsafe {
            let mut o: OVERLAPPED = std::mem::zeroed();
            o.hEvent = self.done.0;
            let mut n = 0;
            if call(&mut o) == 0 {
                match GetLastError() {
                    ERROR_IO_PENDING => {
                        let wait = [self.stop.0, self.done.0];
                        if WaitForMultipleObjects(2, wait.as_ptr(), 0, INFINITE)
                            != WAIT_OBJECT_0 + 1
                        {
                            // The kernel owns `o` until the cancel completes.
                            CancelIoEx(self.pipe.0, &o);
                            GetOverlappedResult(self.pipe.0, &o, &mut n, 1);
                            return None;
                        }
                    }
                    ERROR_PIPE_CONNECTED => return Some(0),
                    _ => return None,
                }
            }
            (GetOverlappedResult(self.pipe.0, &o, &mut n, 0) != 0).then_some(n)
        }
    }
    fn stopped(&self) -> bool {
        unsafe { WaitForSingleObject(self.stop.0, 0) == WAIT_OBJECT_0 }
    }
}

fn serve(sink: &Sink, stop: &Handle) {
    let name: Vec<u16> = format!(r"\\.\pipe\architect-voice-{}", std::process::id())
        .encode_utf16()
        .chain([0])
        .collect();
    // Default security: only this user, SYSTEM and administrators may write.
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            65536,
            0,
            null(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return;
    }
    let pipe = Handle(h);
    let Some(done) = event() else { return };
    let p = Pipe { pipe, done, stop };
    while !p.stopped() {
        if p.run(|o| unsafe { ConnectNamedPipe(p.pipe.0, o) })
            .is_some()
            && !forward(&p, sink)
        {
            return;
        }
        unsafe { DisconnectNamedPipe(p.pipe.0) };
    }
}

/// Forwards one producer until it disconnects. False: the host is gone.
fn forward(p: &Pipe, sink: &Sink) -> bool {
    loop {
        let mut chunk = vec![0u8; CHUNK];
        let mut have = 0;
        while have < CHUNK {
            let rest = &mut chunk[have..];
            let (ptr, len) = (rest.as_mut_ptr(), rest.len() as u32);
            match p.run(|o| unsafe { ReadFile(p.pipe.0, ptr, len, null_mut(), o) }) {
                Some(n) if n > 0 => have += n as usize,
                _ => break,
            }
        }
        chunk.truncate(have & !1); // whole samples only
        if !chunk.is_empty() && !sink.send(chunk) {
            return false;
        }
        if have < CHUNK {
            return true;
        }
    }
}
