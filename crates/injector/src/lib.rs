//! Loads the voice hook into a running Claude process.
//!
//! No suspended start is needed: Claude loads its audio addon only when voice
//! is first used, and the hook can take over an addon that is already loaded.

use std::ffi::{c_void, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_BAD_LENGTH, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::{
    CreateRemoteThread, OpenProcess, WaitForSingleObject, PROCESS_CREATE_THREAD,
    PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Injected,
    AlreadyInjected,
}

#[derive(Debug)]
pub enum Error {
    /// The real module is loaded and could not be taken over; restart the session.
    AudioModuleAlreadyLoaded,
    /// The DLL refused to load: this host does not look like a supported Claude.
    HookRejected,
    /// The remote load did not finish in time and may still complete.
    Timeout,
    Io(&'static str, io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AudioModuleAlreadyLoaded => {
                write!(
                    f,
                    "Claude already loaded its own audio module; restart the session"
                )
            }
            Self::HookRejected => write!(f, "the hook could not be loaded into this process"),
            Self::Timeout => write!(f, "timed out while loading the hook"),
            Self::Io(what, e) => write!(f, "{what}: {e}"),
        }
    }
}
impl std::error::Error for Error {}

fn last(what: &'static str) -> Error {
    Error::Io(what, io::Error::last_os_error())
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn inject(pid: u32, dll: &Path) -> Result<Outcome, Error> {
    let dll = std::path::absolute(dll).map_err(|e| Error::Io("hook path", e))?;
    std::fs::metadata(&dll).map_err(|e| Error::Io("hook DLL", e))?;
    let loaded = modules(pid)?;
    if loaded.iter().any(|m| same_name(m, &dll)) {
        return Ok(Outcome::AlreadyInjected);
    }
    load_remote(pid, &dll)?;
    if modules(pid)?.iter().any(|m| same_name(m, &dll)) {
        Ok(Outcome::Injected)
    } else if loaded.iter().any(|m| is_audio_capture(m)) {
        Err(Error::AudioModuleAlreadyLoaded)
    } else {
        Err(Error::HookRejected)
    }
}

/// Whether a process has loaded a file whose name ends like this.
pub fn has_module(pid: u32, ending: &str) -> bool {
    modules(pid).is_ok_and(|all| {
        let names = all.iter().filter_map(|m| m.file_name()?.to_str());
        names
            .into_iter()
            .any(|n| n.to_lowercase().ends_with(ending))
    })
}

fn load_remote(pid: u32, dll: &Path) -> Result<(), Error> {
    let path: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
    let bytes = path.len() * 2;
    unsafe {
        let access = PROCESS_CREATE_THREAD
            | PROCESS_QUERY_INFORMATION
            | PROCESS_VM_OPERATION
            | PROCESS_VM_READ
            | PROCESS_VM_WRITE;
        let process = OpenProcess(access, 0, pid);
        if process.is_null() {
            return Err(last("open process"));
        }
        let process = Handle(process);
        // kernel32 sits at the same address in every x64 process until reboot.
        let kernel32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        let load = GetProcAddress(
            GetModuleHandleW(kernel32.as_ptr()),
            c"LoadLibraryW".as_ptr().cast(),
        )
        .ok_or_else(|| last("find LoadLibraryW"))?;
        let load = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(*mut c_void) -> u32,
        >(load);

        let remote = VirtualAllocEx(
            process.0,
            null(),
            bytes,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            return Err(last("allocate in process"));
        }
        let free = || VirtualFreeEx(process.0, remote, 0, MEM_RELEASE);
        if WriteProcessMemory(process.0, remote, path.as_ptr().cast(), bytes, null_mut()) == 0 {
            let e = last("write to process");
            free();
            return Err(e);
        }
        let thread = CreateRemoteThread(process.0, null(), 0, Some(load), remote, 0, null_mut());
        if thread.is_null() {
            let e = last("start loader thread");
            free();
            return Err(e);
        }
        let thread = Handle(thread);
        if WaitForSingleObject(thread.0, 10_000) != WAIT_OBJECT_0 {
            return Err(Error::Timeout); // the path stays allocated: it may still be read
        }
        free();
    }
    Ok(())
}

fn modules(pid: u32) -> Result<Vec<PathBuf>, Error> {
    unsafe {
        let mut tries = 0;
        let snapshot = loop {
            let h = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid);
            if h != INVALID_HANDLE_VALUE {
                break Handle(h);
            }
            // Documented: retry while the target's module list is changing.
            tries += 1;
            if GetLastError() != ERROR_BAD_LENGTH || tries == 50 {
                return Err(last("list modules"));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let mut entry: MODULEENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<MODULEENTRY32W>() as u32;
        let mut out = Vec::new();
        let mut more = Module32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            let len = entry
                .szExePath
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExePath.len());
            out.push(OsString::from_wide(&entry.szExePath[..len]).into());
            more = Module32NextW(snapshot.0, &mut entry);
        }
        Ok(out)
    }
}

fn same_name(module: &Path, dll: &Path) -> bool {
    matches!((module.file_name(), dll.file_name()), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
}

fn is_audio_capture(module: &Path) -> bool {
    const NAME: &[u8] = b"audio_capture_napi";
    module
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("node"))
        && std::fs::read(module).is_ok_and(|b| b.windows(NAME.len()).any(|w| w == NAME))
}
