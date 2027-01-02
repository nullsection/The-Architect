//! The Architect call hook, loaded into the helper process that Claude Code
//! starts for `/voice call`.
//!
//! The helper uses the default microphone and speaker through WASAPI. `wasapi`
//! stands between it and those two, and `pipe` carries the sound to and from
//! another program. Until one connects, the call works as it always does.

mod pipe;
pub mod sound;
mod wasapi;

use std::ffi::c_void;
use windows_sys::Win32::Foundation::{BOOL, HMODULE, TRUE};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;

/// Runs under the loader lock, so it only starts a thread. The pipe appears
/// once everything is in place.
#[no_mangle]
extern "system" fn DllMain(_: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        return start() as BOOL;
    }
    TRUE
}

/// Puts the hook into this process.
pub fn start() -> bool {
    let run = || {
        if unsafe { wasapi::install() } {
            pipe::serve();
        }
    };
    let thread = std::thread::Builder::new().name("architect-call".into());
    thread.spawn(run).is_ok()
}
