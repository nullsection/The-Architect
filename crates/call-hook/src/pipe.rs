//! `\\.\pipe\architect-call-<pid>`: raw s16le, 48 kHz, mono PCM both ways.
//! What is written is what Claude hears, and what is read is what Claude says.
//! It exists as long as the helper does, and takes one program at a time. If
//! none comes, or one has left and none follows, the call ends.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE,
};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use crate::sound::line;

/// How often replies are passed on.
const TICK: Duration = Duration::from_millis(10);
/// A program that does not read for this long is cut off.
const STUCK: u32 = 2000;
/// How long a call waits for a program, in milliseconds. The hook is only
/// loaded for one, so without it something went wrong.
const ALONE: u32 = 30_000;

struct Handle(HANDLE);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Only this user may connect: a call is a live voice.
fn open() -> Option<Handle> {
    let name = wide(&format!(r"\\.\pipe\architect-call-{}", std::process::id()));
    unsafe {
        let mut rule = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide("D:P(A;;GA;;;OW)").as_ptr(),
            SDDL_REVISION_1,
            &mut rule,
            null_mut(),
        ) == 0
        {
            return None;
        }
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: rule,
            bInheritHandle: 0,
        };
        let h = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            0,
            &security,
        );
        LocalFree(rule);
        (h != INVALID_HANDLE_VALUE).then_some(Handle(h))
    }
}

/// Runs one call to the end. `None` means failed, disconnected or too slow.
fn run(pipe: &Handle, wait: u32, call: impl FnOnce(*mut OVERLAPPED) -> i32) -> Option<u32> {
    unsafe {
        let done = CreateEventW(null(), 1, 0, null());
        if done.is_null() {
            return None;
        }
        let done = Handle(done);
        let mut o: OVERLAPPED = std::mem::zeroed();
        o.hEvent = done.0;
        let mut n = 0;
        if call(&mut o) == 0 {
            match GetLastError() {
                ERROR_IO_PENDING => {
                    if WaitForSingleObject(done.0, wait) != WAIT_OBJECT_0 {
                        // The kernel owns `o` until the cancel completes.
                        CancelIoEx(pipe.0, &o);
                        GetOverlappedResult(pipe.0, &o, &mut n, 1);
                        return None;
                    }
                }
                ERROR_PIPE_CONNECTED => return Some(0),
                _ => return None,
            }
        }
        (GetOverlappedResult(pipe.0, &o, &mut n, 0) != 0).then_some(n)
    }
}

pub fn serve() {
    let Some(pipe) = open() else { return };
    let mut alone = Instant::now();
    loop {
        if run(&pipe, ALONE, |o| unsafe { ConnectNamedPipe(pipe.0, o) }).is_some() {
            line().connect(true);
            carry(&pipe);
            line().connect(false);
            alone = Instant::now();
        } else if alone.elapsed().as_millis() >= ALONE as u128 {
            // This process exists only for the call, which would go on in
            // silence and use up the user's allowance.
            std::process::exit(0);
        } else {
            std::thread::sleep(TICK);
        }
        unsafe { DisconnectNamedPipe(pipe.0) };
    }
}

/// Carries both directions until the other program leaves.
fn carry(pipe: &Handle) {
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            let (mut buffer, mut odd) = ([0u8; 3840], 0);
            while !over.load(Ordering::Acquire) {
                let (at, room) = (buffer[odd..].as_mut_ptr(), (buffer.len() - odd) as u32);
                let read = |o| unsafe { ReadFile(pipe.0, at, room, null_mut(), o) };
                match run(pipe, INFINITE, read) {
                    Some(n @ 1..) => {
                        let have = odd + n as usize;
                        line().hear(&buffer[..have & !1]);
                        // Half a sample waits for its other half.
                        odd = have & 1;
                        buffer[0] = buffer[have - 1];
                    }
                    _ => break,
                }
            }
            over.store(true, Ordering::Release);
        });
        let mut pcm = Vec::new();
        while !over.load(Ordering::Acquire) {
            std::thread::sleep(TICK);
            line().take_reply(&mut pcm);
            let (at, len) = (pcm.as_ptr(), pcm.len() as u32);
            let write = |o| unsafe { WriteFile(pipe.0, at, len, null_mut(), o) };
            if len > 0 && run(pipe, STUCK, write) != Some(len) {
                over.store(true, Ordering::Release);
                // Ends the reader, also if it only now begins to wait.
                unsafe { DisconnectNamedPipe(pipe.0) };
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::{Format, Sample, RATE};
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Write};

    fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(t) = f() {
                return t;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The whole of what other programs rely on. One test, as a process has
    /// one call.
    #[test]
    fn carries_sound_for_one_program_at_a_time() {
        const ONE: Format = Format {
            rate: RATE,
            channels: 1,
            sample: Sample::I16,
        };
        std::thread::spawn(serve);
        let name = format!(r"\\.\pipe\architect-call-{}", std::process::id());
        let connect = || OpenOptions::new().read(true).write(true).open(&name);
        let talk = |mut pipe: &File| {
            until("connected", || line().is_connected().then_some(()));
            let said: Vec<u8> = (1..=4800i16).flat_map(i16::to_le_bytes).collect();
            // In two parts that cut a sample in half.
            pipe.write_all(&said[..4801]).unwrap();
            pipe.write_all(&said[4801..]).unwrap();
            let heard = until("the microphone gives it", || {
                let mut b = vec![0; 960];
                line().microphone(ONE, &mut b);
                b.iter().any(|b| *b != 0).then_some(b)
            });
            let heard: Vec<i16> = (heard.as_chunks().0.iter())
                .map(|b| i16::from_le_bytes(*b))
                .collect();
            let first = heard.iter().position(|v| *v != 0).unwrap();
            let steady = &heard[first + 1..];
            assert!(steady.len() > 400 && steady.windows(2).all(|w| (w[1] - w[0] - 1).abs() <= 1));

            let reply: Vec<u8> = [1000i16; 480]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            line().speaker(ONE, &reply);
            let mut got = [0; 900];
            pipe.read_exact(&mut got).unwrap();
            let last = i16::from_le_bytes([got[898], got[899]]);
            assert!((last - 1000).abs() <= 1, "{last}");
        };

        let first = until("the pipe appears", || connect().ok());
        talk(&first);
        assert!(connect().is_err(), "a second program must wait");
        drop(first);
        until("it lets go", || (!line().is_connected()).then_some(()));
        assert!(line().taken, "the microphone must not come back");
        let second = until("another one can connect", || connect().ok());
        talk(&second);
    }
}
