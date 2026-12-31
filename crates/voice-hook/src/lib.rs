//! The Architect voice hook, loaded into claude.exe.
//!
//! The same DLL plays two roles: `hook` redirects Claude's load of
//! `audio-capture.node` to this DLL, and `addon` is the replacement addon,
//! fed by the named pipe in `pipe`. If the real addon is already loaded,
//! `takeover` replaces its functions instead.

mod addon;
mod hook;
mod pipe;
mod takeover;

use std::ffi::c_void;
use windows_sys::Win32::Foundation::{BOOL, HMODULE, TRUE};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;

/// Runs under the loader lock, so it only patches memory: no threads, no
/// library loads. Returning FALSE makes the injection fail visibly.
#[no_mangle]
extern "system" fn DllMain(module: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        // Everything that can fail comes first: after a FALSE this DLL is
        // unmapped, so nothing may point into it.
        let ok = unsafe {
            takeover::Loaded::find().is_ok_and(|loaded| {
                let ok = hook::install(module);
                if let (true, Some(loaded)) = (ok, loaded) {
                    loaded.take_over();
                }
                ok
            })
        };
        return ok as BOOL;
    }
    TRUE
}
