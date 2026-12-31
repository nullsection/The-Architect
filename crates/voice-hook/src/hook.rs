//! Import-table hook on the host executable's `LoadLibraryExW`.

use std::ffi::{c_void, CStr, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};

use windows_sys::Win32::Foundation::{HANDLE, HMODULE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    IMAGE_DIRECTORY_ENTRY_IMPORT, IMAGE_NT_HEADERS64,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::Memory::{VirtualProtect, PAGE_READWRITE};
use windows_sys::Win32::System::SystemServices::{IMAGE_DOS_HEADER, IMAGE_IMPORT_DESCRIPTOR};

type LoadLibraryExW = unsafe extern "system" fn(*const u16, HANDLE, u32) -> HMODULE;

static SELF: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static ORIGINAL: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

/// The addon is recognised by content, because Bun gives it a random name.
/// Every export must be present: if an update changes the interface we stay
/// out of the way and Claude loads its own module.
const MARKERS: [&[u8]; 9] = [
    b"audio_capture_napi",
    b"startRecording",
    b"stopRecording",
    b"isRecording",
    b"startPlayback",
    b"stopPlayback",
    b"writePlaybackData",
    b"isPlaying",
    b"microphoneAuthorizationStatus",
];
const MAX_ADDON_BYTES: u64 = 2 << 20;

pub unsafe fn install(this: HMODULE) -> bool {
    let Some(slot) = import_slot(c"kernel32.dll", c"LoadLibraryExW") else {
        return false;
    };
    // Publish state before the slot changes; other threads may already be running.
    SELF.store(this, Ordering::SeqCst);
    ORIGINAL.store(*slot, Ordering::SeqCst);

    let size = size_of::<*mut c_void>();
    let mut old = 0;
    if VirtualProtect(slot.cast(), size, PAGE_READWRITE, &mut old) == 0 {
        return false;
    }
    AtomicPtr::from_ptr(slot).store(load_library_ex_w as *mut c_void, Ordering::SeqCst);
    VirtualProtect(slot.cast(), size, old, &mut old);
    true
}

/// Finds the host executable's import address table entry for `dll!function`.
unsafe fn import_slot(dll: &CStr, function: &CStr) -> Option<*mut *mut c_void> {
    let base = GetModuleHandleW(null()) as *const u8; // the PEB's ImageBaseAddress
    let dos = &*(base as *const IMAGE_DOS_HEADER);
    let nt = &*(base.add(dos.e_lfanew as usize) as *const IMAGE_NT_HEADERS64);
    let dir = nt.OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT as usize];
    if dir.VirtualAddress == 0 {
        return None;
    }
    let mut desc = base.add(dir.VirtualAddress as usize) as *const IMAGE_IMPORT_DESCRIPTOR;
    while (*desc).Name != 0 {
        let name = CStr::from_ptr(base.add((*desc).Name as usize).cast());
        let names_rva = (*desc).Anonymous.OriginalFirstThunk;
        if names_rva != 0 && name.to_bytes().eq_ignore_ascii_case(dll.to_bytes()) {
            let mut names = base.add(names_rva as usize) as *const u64;
            let mut slot = base.add((*desc).FirstThunk as usize) as *mut *mut c_void;
            while *names != 0 {
                // High bit set means import by ordinal; otherwise skip the 2-byte hint.
                if *names >> 63 == 0
                    && CStr::from_ptr(base.add(*names as usize + 2).cast()) == function
                {
                    return Some(slot);
                }
                names = names.add(1);
                slot = slot.add(1);
            }
        }
        desc = desc.add(1);
    }
    None
}

unsafe extern "system" fn load_library_ex_w(path: *const u16, file: HANDLE, flags: u32) -> HMODULE {
    let original: LoadLibraryExW = std::mem::transmute(ORIGINAL.load(Ordering::SeqCst));
    if is_audio_capture(path) {
        // Load ourselves by path: returns our handle with its own reference,
        // so a later FreeLibrary by the host stays balanced.
        let mut own = [0u16; 1024];
        let len = GetModuleFileNameW(SELF.load(Ordering::SeqCst), own.as_mut_ptr(), 1024);
        if len > 0 && len < 1024 {
            let module = original(own.as_ptr(), null_mut(), 0);
            if !module.is_null() {
                return module;
            }
        }
    }
    original(path, file, flags)
}

unsafe fn is_audio_capture(path: *const u16) -> bool {
    if path.is_null() {
        return false;
    }
    let len = (0..).take_while(|&i| *path.add(i) != 0).count();
    let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(path, len)));
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("node"))
    {
        return false;
    }
    if !std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_ADDON_BYTES) {
        return false;
    }
    std::fs::read(&path).is_ok_and(|b| MARKERS.iter().all(|m| b.windows(m.len()).any(|w| w == *m)))
}
