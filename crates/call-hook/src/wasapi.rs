//! Stands between this process and its microphone and speaker.
//!
//! Windows hands out audio devices as COM objects, and all objects of a class
//! share one table of functions. Entries of those tables are replaced, at
//! places that the documented interfaces fix for good. So nothing depends on
//! how Claude's helper is built, or on whether its devices are open already.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use windows_sys::core::{GUID, HRESULT};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows_sys::Win32::System::Memory::{
    VirtualProtect, VirtualQuery, MEMORY_BASIC_INFORMATION, PAGE_READWRITE,
};

use crate::sound::{line, Format, Sample};

type This = *mut c_void;

const ENUMERATOR: GUID = GUID::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
const I_ENUMERATOR: GUID = GUID::from_u128(0xa95664d2_9614_4f35_a746_de8db63617e6);
const I_CLIENT: GUID = GUID::from_u128(0x1cb9ad4c_dbfa_4c32_b178_c2f568a703b2);
const I_CAPTURE: GUID = GUID::from_u128(0xc8adbd64_e71e_48a0_a4de_185c395cd317);
const I_RENDER: GUID = GUID::from_u128(0xf294acfc_3146_4483_a7bf_addca7c260e2);

// Places in the tables. The first three belong to IUnknown.
const RELEASE: usize = 2;
const GET_DEFAULT_ENDPOINT: usize = 4; // IMMDeviceEnumerator
const ACTIVATE: usize = 3; // IMMDevice
const INITIALIZE: usize = 3; // IAudioClient
const GET_MIX_FORMAT: usize = 8;
const GET_SERVICE: usize = 14;
const GET_BUFFER: usize = 3; // IAudioCaptureClient and IAudioRenderClient
const RELEASE_BUFFER: usize = 4;

const SPEAKER: i32 = 0;
const MICROPHONE: i32 = 1;
const SILENT: u32 = 2; // AUDCLNT_BUFFERFLAGS_SILENT
/// 16 channels of 32 bits.
const LARGEST_FRAME: usize = 64;

type Initialize =
    unsafe extern "system" fn(This, i32, u32, i64, i64, *const u8, *const GUID) -> HRESULT;
type GetService = unsafe extern "system" fn(This, *const GUID, *mut This) -> HRESULT;
type CaptureGet = unsafe extern "system" fn(
    This,
    *mut *mut u8,
    *mut u32,
    *mut u32,
    *mut u64,
    *mut u64,
) -> HRESULT;
type RenderGet = unsafe extern "system" fn(This, u32, *mut *mut u8) -> HRESULT;
type RenderRelease = unsafe extern "system" fn(This, u32, u32) -> HRESULT;

/// The functions that were there before.
static INITIALIZE_WAS: AtomicUsize = AtomicUsize::new(0);
static GET_SERVICE_WAS: AtomicUsize = AtomicUsize::new(0);
static CAPTURE_GET_WAS: AtomicUsize = AtomicUsize::new(0);
static RENDER_GET_WAS: AtomicUsize = AtomicUsize::new(0);
static RENDER_RELEASE_WAS: AtomicUsize = AtomicUsize::new(0);

/// What is known about the formats in use.
struct Formats {
    /// Of streams that were open before the hook came.
    usual: [Option<Format>; 2],
    /// By the address of the audio client, then of its capture or render part.
    known: Vec<(usize, Option<Format>)>,
}
static FORMATS: Mutex<Formats> = Mutex::new(Formats {
    usual: [None; 2],
    known: Vec::new(),
});
fn formats() -> MutexGuard<'static, Formats> {
    FORMATS.lock().unwrap_or_else(|e| e.into_inner())
}
impl Formats {
    fn note(&mut self, object: This, format: Option<Format>) {
        self.known.retain(|k| k.0 != object as usize);
        if self.known.len() > 32 {
            self.known.remove(0);
        }
        self.known.push((object as usize, format));
    }
    fn of(&self, object: This, flow: i32) -> Option<Format> {
        let known = self.known.iter().find(|k| k.0 == object as usize);
        known.map_or(self.usual[flow as usize], |k| k.1)
    }
}

/// Reads a WAVEFORMATEX, which need not be aligned.
unsafe fn parse(wave: *const u8) -> Option<Format> {
    let word = |at: usize| unsafe { wave.add(at).cast::<u16>().read_unaligned() };
    let (channels, bits) = (word(2) as usize, word(14));
    let rate = unsafe { wave.add(4).cast::<u32>().read_unaligned() };
    // WAVEFORMATEXTENSIBLE keeps the kind at the start of its last GUID.
    let kind = if word(0) == 0xfffe { word(24) } else { word(0) };
    let sample = match (kind, bits) {
        (3, 32) => Sample::F32,
        (1, 16) => Sample::I16,
        (1, 32) => Sample::I32,
        _ => return None,
    };
    let format = Format {
        rate,
        channels,
        sample,
    };
    (channels > 0
        && rate > 0
        && format.frame() <= LARGEST_FRAME
        && word(12) as usize == format.frame())
    .then_some(format)
}

unsafe fn slot(object: This, at: usize) -> *mut usize {
    unsafe { (*object.cast::<*mut usize>()).add(at) }
}
/// The function at a place in an object's table.
macro_rules! method {
    ($object:expr, $at:expr, $type:ty) => {
        std::mem::transmute::<usize, $type>(*slot($object, $at))
    };
}
macro_rules! was {
    ($from:expr, $type:ty) => {
        std::mem::transmute::<usize, $type>($from.load(Ordering::Acquire))
    };
}

/// Puts `ours` in an object's table and keeps what was there.
unsafe fn replace(object: This, at: usize, ours: usize, was: &AtomicUsize) -> bool {
    unsafe {
        let slot = slot(object, at);
        if *slot == ours {
            return true;
        }
        // Another class with a table of its own would need its own "was".
        if was
            .compare_exchange(0, *slot, Ordering::AcqRel, Ordering::Acquire)
            .is_err_and(|old| old != *slot)
        {
            return false;
        }
        let mut old = 0;
        if VirtualProtect(slot.cast(), 8, PAGE_READWRITE, &mut old) == 0 {
            return false;
        }
        (*slot.cast::<AtomicUsize>()).store(ours, Ordering::Release);
        VirtualProtect(slot.cast(), 8, old, &mut old);
        true
    }
}

/// A COM object that is let go at the end.
struct Object(This);
impl Drop for Object {
    fn drop(&mut self) {
        unsafe { method!(self.0, RELEASE, unsafe extern "system" fn(This) -> u32)(self.0) };
    }
}
unsafe fn made(f: impl FnOnce(*mut This) -> HRESULT) -> Option<Object> {
    let mut out = null_mut();
    (f(&mut out) >= 0 && !out.is_null()).then_some(Object(out))
}

/// Replaces the functions. It needs a microphone and a speaker, as a call does.
pub unsafe fn install() -> bool {
    unsafe {
        let com = CoInitializeEx(null(), COINIT_MULTITHREADED as u32);
        let done = prepare(MICROPHONE).is_some() && prepare(SPEAKER).is_some();
        if com >= 0 {
            CoUninitialize();
        }
        done
    }
}

/// Opens the default device without starting it, to get at the tables.
unsafe fn prepare(flow: i32) -> Option<()> {
    unsafe {
        let devices =
            made(|o| CoCreateInstance(&ENUMERATOR, null_mut(), CLSCTX_ALL, &I_ENUMERATOR, o))?;
        type Default = unsafe extern "system" fn(This, i32, i32, *mut This) -> HRESULT;
        let device =
            made(|o| method!(devices.0, GET_DEFAULT_ENDPOINT, Default)(devices.0, flow, 0, o))?;
        type Activate =
            unsafe extern "system" fn(This, *const GUID, u32, *const c_void, *mut This) -> HRESULT;
        let client = made(|o| {
            method!(device.0, ACTIVATE, Activate)(device.0, &I_CLIENT, CLSCTX_ALL, null(), o)
        })?;
        let mut wave = null_mut::<u8>();
        type Mix = unsafe extern "system" fn(This, *mut *mut u8) -> HRESULT;
        if method!(client.0, GET_MIX_FORMAT, Mix)(client.0, &mut wave) < 0 || wave.is_null() {
            return None;
        }
        let usual = parse(wave);
        formats().usual[flow as usize] = usual;
        let opened =
            method!(client.0, INITIALIZE, Initialize)(client.0, 0, 0, 2_000_000, 0, wave, null());
        CoTaskMemFree(wave.cast());
        // Without a format that is known here, nothing could be carried.
        if opened < 0 || usual.is_none() {
            return None;
        }
        let part = if flow == MICROPHONE {
            &I_CAPTURE
        } else {
            &I_RENDER
        };
        let part = made(|o| method!(client.0, GET_SERVICE, GetService)(client.0, part, o))?;
        let done = if flow == MICROPHONE {
            replace(
                part.0,
                GET_BUFFER,
                capture_get as *const () as usize,
                &CAPTURE_GET_WAS,
            )
        } else {
            replace(
                part.0,
                GET_BUFFER,
                render_get as *const () as usize,
                &RENDER_GET_WAS,
            ) && replace(
                part.0,
                RELEASE_BUFFER,
                render_release as *const () as usize,
                &RENDER_RELEASE_WAS,
            )
        };
        (done
            && replace(
                client.0,
                INITIALIZE,
                initialize as *const () as usize,
                &INITIALIZE_WAS,
            )
            && replace(
                client.0,
                GET_SERVICE,
                get_service as *const () as usize,
                &GET_SERVICE_WAS,
            ))
        .then_some(())
    }
}

/// Nothing of ours may unwind into the helper.
fn guarded(f: impl FnOnce()) {
    let _ = catch_unwind(AssertUnwindSafe(f));
}

unsafe extern "system" fn initialize(
    this: This,
    mode: i32,
    flags: u32,
    duration: i64,
    period: i64,
    wave: *const u8,
    session: *const GUID,
) -> HRESULT {
    unsafe {
        let result =
            was!(INITIALIZE_WAS, Initialize)(this, mode, flags, duration, period, wave, session);
        if result >= 0 {
            guarded(|| formats().note(this, parse(wave)));
        }
        result
    }
}

unsafe extern "system" fn get_service(this: This, id: *const GUID, out: *mut This) -> HRESULT {
    unsafe {
        let result = was!(GET_SERVICE_WAS, GetService)(this, id, out);
        if result >= 0 {
            guarded(|| {
                let mut f = formats();
                if let Some(format) = f.known.iter().find(|k| k.0 == this as usize).map(|k| k.1) {
                    f.note(*out, format);
                }
            });
        }
        result
    }
}

thread_local! {
    /// Handed out instead of the recording. Each stream has a thread of its own.
    static RECORDED: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// Where the sound to play is being written.
    static PLAYING: Cell<*mut u8> = const { Cell::new(null_mut()) };
}

unsafe extern "system" fn capture_get(
    this: This,
    data: *mut *mut u8,
    frames: *mut u32,
    flags: *mut u32,
    position: *mut u64,
    time: *mut u64,
) -> HRESULT {
    unsafe {
        let result = was!(CAPTURE_GET_WAS, CaptureGet)(this, data, frames, flags, position, time);
        if result >= 0 && *frames > 0 {
            guarded(|| {
                let mut line = line();
                if line.taken {
                    let (frames, format) = (*frames as usize, formats().of(this, MICROPHONE));
                    RECORDED.with_borrow_mut(|buffer| {
                        // The format can be a guess, or not known at all. So
                        // the buffer is long enough for any.
                        buffer.clear();
                        buffer.resize(frames * LARGEST_FRAME, 0);
                        if let Some(f) = format {
                            line.microphone(f, &mut buffer[..frames * f.frame()]);
                        }
                        *data = buffer.as_mut_ptr();
                        *flags &= !SILENT;
                    });
                }
            });
        }
        result
    }
}

unsafe extern "system" fn render_get(this: This, frames: u32, data: *mut *mut u8) -> HRESULT {
    unsafe {
        let result = was!(RENDER_GET_WAS, RenderGet)(this, frames, data);
        PLAYING.set(if result >= 0 { *data } else { null_mut() });
        result
    }
}

unsafe extern "system" fn render_release(this: This, frames: u32, flags: u32) -> HRESULT {
    unsafe {
        let data = PLAYING.replace(null_mut());
        let mut passed = flags;
        if frames > 0 && !data.is_null() {
            guarded(|| {
                let mut line = line();
                if !line.taken {
                    return;
                }
                // Windows plays silence then. Nothing is written here, as the
                // size of the buffer can be a guess.
                passed |= SILENT;
                let Some(format) = formats().of(this, SPEAKER) else {
                    return;
                };
                let size = frames as usize * format.frame();
                if flags & SILENT != 0 {
                    line.speaker(format, &vec![0; size]);
                } else if is_readable(data, size) {
                    line.speaker(format, std::slice::from_raw_parts(data, size));
                }
            });
        }
        was!(RENDER_RELEASE_WAS, RenderRelease)(this, frames, passed)
    }
}

fn is_readable(at: *const u8, size: usize) -> bool {
    unsafe {
        let mut region: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        let known = VirtualQuery(at.cast(), &mut region, size_of_val(&region)) != 0;
        known && at as usize + size <= region.BaseAddress as usize + region.RegionSize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_the_functions_it_knows() {
        let mut table = [1usize, 2, 3, 4, 5];
        let mut other = [1usize, 2, 3, 99, 5];
        let (mut object, mut stranger) = (table.as_mut_ptr(), other.as_mut_ptr());
        let (object, stranger) = ((&raw mut object).cast(), (&raw mut stranger).cast());
        let was = AtomicUsize::new(0);
        unsafe {
            assert!(replace(object, GET_BUFFER, 40, &was));
            assert!(replace(object, GET_BUFFER, 40, &was), "a second time");
            // Its calls would end in the first one's function.
            assert!(!replace(stranger, GET_BUFFER, 40, &was));
        }
        assert_eq!(was.into_inner(), 4);
        assert_eq!((table, other), ([1, 2, 3, 40, 5], [1, 2, 3, 99, 5]));
    }

    #[test]
    fn reads_the_formats_of_windows() {
        // WAVEFORMATEX, and the start of what WAVEFORMATEXTENSIBLE adds.
        let wave = |kind: u16, bits: u16, sub: u16| {
            let frame = 2 * bits / 8;
            let mut w = Vec::new();
            w.extend(kind.to_le_bytes());
            w.extend(2u16.to_le_bytes());
            w.extend(44_100u32.to_le_bytes());
            w.extend((44_100 * frame as u32).to_le_bytes());
            w.extend(frame.to_le_bytes());
            w.extend(bits.to_le_bytes());
            w.extend([0; 8]);
            w.extend(sub.to_le_bytes());
            w
        };
        let read =
            |w: Vec<u8>| unsafe { parse(w.as_ptr()) }.map(|f| (f.rate, f.channels, f.sample));
        assert_eq!(read(wave(3, 32, 0)), Some((44_100, 2, Sample::F32)));
        assert_eq!(read(wave(1, 16, 0)), Some((44_100, 2, Sample::I16)));
        assert_eq!(read(wave(0xfffe, 32, 3)), Some((44_100, 2, Sample::F32)));
        assert_eq!(read(wave(0xfffe, 32, 1)), Some((44_100, 2, Sample::I32)));
        assert_eq!(read(wave(1, 24, 0)), None, "left alone");
    }

    #[test]
    fn remembers_which_stream_has_which_format() {
        let [f32_, i16_] = [Sample::F32, Sample::I16].map(|sample| {
            Some(Format {
                rate: 48_000,
                channels: 2,
                sample,
            })
        });
        let mut f = Formats {
            usual: [f32_, i16_],
            known: Vec::new(),
        };
        let at = |n: usize| n as This;
        assert_eq!(f.of(at(1), SPEAKER), f32_, "open before the hook came");
        assert_eq!(f.of(at(1), MICROPHONE), i16_);
        f.note(at(1), i16_);
        f.note(at(2), None);
        assert_eq!((f.of(at(1), SPEAKER), f.of(at(2), SPEAKER)), (i16_, None));
        (10..90).for_each(|n| f.note(at(n), f32_));
        assert!(f.known.len() < 40);
    }
}
