//! Takes over `audio-capture.node` when Claude has already loaded it.
//!
//! JavaScript already holds the module's functions, so redirecting the load
//! is too late. But the module calls Node-API through a table of pointers in
//! its own writable data. `startRecording` calls `napi_get_cb_info` before it
//! does anything else, so replacing that one pointer lets us answer instead.
//! Only the playback functions share it, and they carry on as before.

use std::ffi::{c_void, CStr};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

use windows_sys::Win32::System::Diagnostics::Debug::{
    RtlCaptureContext, RtlLookupFunctionEntry, RtlRestoreContext, RtlVirtualUnwind, CONTEXT,
    IMAGE_DIRECTORY_ENTRY_EXPORT, IMAGE_NT_HEADERS64, IMAGE_SCN_MEM_WRITE, IMAGE_SECTION_HEADER,
};
use windows_sys::Win32::System::SystemServices::{IMAGE_DOS_HEADER, IMAGE_EXPORT_DIRECTORY};

use crate::addon::{self, Env, Info, Status, Value};

const MODULE_NAME: &CStr = c"audio_capture_napi.dll";

static START: AtomicUsize = AtomicUsize::new(0);
static END: AtomicUsize = AtomicUsize::new(0);

/// The real module's pointers to `napi_get_cb_info`, not yet replaced.
pub struct Loaded(Vec<*mut *mut c_void>);

impl Loaded {
    /// Runs in `DllMain`. `None` if the module is not loaded yet: the import
    /// hook will catch it. `Err` if it is, but cannot be taken over.
    pub unsafe fn find() -> Result<Option<Self>, ()> {
        let Some(base) = find_loaded() else {
            return Ok(None);
        };
        let real = addon::host_function(c"napi_get_cb_info").ok_or(())?;
        let nt = headers(base);
        START.store(base as usize, Ordering::SeqCst);
        END.store(
            base as usize + (*nt).OptionalHeader.SizeOfImage as usize,
            Ordering::SeqCst,
        );

        let first = (&raw const (*nt).OptionalHeader)
            .cast::<u8>()
            .add((*nt).FileHeader.SizeOfOptionalHeader as usize)
            .cast::<IMAGE_SECTION_HEADER>();
        let mut slots = Vec::new();
        for i in 0..(*nt).FileHeader.NumberOfSections as usize {
            let section = &*first.add(i);
            if section.Characteristics & IMAGE_SCN_MEM_WRITE == 0 {
                continue;
            }
            let words = base.add(section.VirtualAddress as usize) as *mut *mut c_void;
            let count = section.Misc.VirtualSize as usize / size_of::<usize>();
            slots.extend(
                (0..count)
                    .map(|n| words.add(n))
                    .filter(|word| **word == real),
            );
        }
        if slots.is_empty() {
            return Err(());
        }
        Ok(Some(Self(slots)))
    }

    pub unsafe fn take_over(self) {
        for slot in self.0 {
            AtomicPtr::from_ptr(slot).store(get_cb_info as *mut c_void, Ordering::SeqCst);
        }
    }
}

unsafe fn headers(base: *const u8) -> *const IMAGE_NT_HEADERS64 {
    base.add((*(base as *const IMAGE_DOS_HEADER)).e_lfanew as usize)
        .cast()
}

/// Walks the PEB's list of loaded modules. `DllMain` holds the loader lock,
/// so the list cannot change meanwhile.
unsafe fn find_loaded() -> Option<*const u8> {
    let peb: *const u8;
    std::arch::asm!("mov {}, gs:[0x60]", out(reg) peb, options(nostack, readonly, preserves_flags));
    let loader = *peb.add(0x18).cast::<*const u8>(); // PEB.Ldr
    let head = loader.add(0x20) as *const *const u8; // InMemoryOrderModuleList
    let mut link = *head;
    while link != head.cast() {
        let base = *link.add(0x20).cast::<*const u8>(); // LDR_DATA_TABLE_ENTRY.DllBase
        if !base.is_null() && export_name(base) == Some(MODULE_NAME) {
            return Some(base);
        }
        link = *link.cast::<*const u8>();
    }
    None
}

/// The name a DLL was built with, whatever its file is called.
unsafe fn export_name<'a>(base: *const u8) -> Option<&'a CStr> {
    let dir = (*headers(base)).OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT as usize];
    if dir.VirtualAddress == 0 {
        return None;
    }
    let exports = &*(base.add(dir.VirtualAddress as usize) as *const IMAGE_EXPORT_DIRECTORY);
    (exports.Name != 0).then(|| CStr::from_ptr(base.add(exports.Name as usize).cast()))
}

/// Called by the real module, on the JS thread, to read a call's arguments.
unsafe extern "C" fn get_cb_info(
    env: Env,
    info: Info,
    argc: *mut usize,
    argv: *mut Value,
    this: *mut Value,
    data: *mut *mut c_void,
) -> Status {
    if addon::ready() {
        if let Some(result) = addon::start_if_requested(env, info) {
            // Later calls, such as the stop, go straight to our functions.
            addon::replace_functions(env, info);
            return_from_module(result);
        }
    }
    addon::real_cb_info(env, info, argc, argv, this, data)
}

/// Leaves the real module's function at once, as if it had returned `result`,
/// so that it never opens the microphone. Its frames hold nothing to clean up:
/// reading its arguments is the first thing it does.
unsafe fn return_from_module(result: Value) {
    #[repr(C, align(16))]
    struct Aligned(CONTEXT);
    let mut context = Aligned(std::mem::zeroed());
    let c = &mut context.0;
    RtlCaptureContext(c);
    let module = START.load(Ordering::SeqCst) as u64..END.load(Ordering::SeqCst) as u64;
    let mut inside = false;
    for _ in 0..64 {
        if module.contains(&c.Rip) {
            inside = true;
        } else if inside {
            c.Rax = result as u64;
            RtlRestoreContext(c, std::ptr::null());
        }
        let mut image = 0;
        let entry = RtlLookupFunctionEntry(c.Rip, &mut image, null_mut());
        if entry.is_null() {
            c.Rip = *(c.Rsp as *const u64); // a leaf function has no unwind data
            c.Rsp += 8;
        } else {
            let (mut handler, mut frame) = (null_mut(), 0);
            RtlVirtualUnwind(
                0,
                image,
                c.Rip,
                entry,
                c,
                &mut handler,
                &mut frame,
                null_mut(),
            );
        }
    }
}
