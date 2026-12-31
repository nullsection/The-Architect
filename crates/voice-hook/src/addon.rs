//! Replacement for `audio-capture.node`: same exports, audio from the pipe.

use std::ffi::{c_char, c_void, CStr};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

use crate::pipe::Recording;

pub type Env = *mut c_void;
pub type Value = *mut c_void;
pub type Info = *mut c_void;
type Tsfn = *mut c_void;
type Callback = unsafe extern "C" fn(Env, Info) -> Value;
type CallJs = unsafe extern "C" fn(Env, Value, *mut c_void, *mut c_void);
pub type Status = i32;

const OK: Status = 0;
const CLOSING: Status = 16;
const TYPE_OBJECT: i32 = 6;
const TYPE_FUNCTION: i32 = 7;
const AUTO_LENGTH: usize = usize::MAX;
/// What the real module returns once Windows allows microphone access.
const AUTHORIZED: i32 = 3;

macro_rules! napi {
    ($($name:ident($($arg:ty),*);)*) => {
        /// Node-API functions exported by the host executable.
        struct Napi { $($name: unsafe extern "C" fn($($arg),*) -> Status,)* }
        impl Napi {
            unsafe fn resolve() -> Option<Self> {
                let host = GetModuleHandleW(null());
                Some(Self { $($name: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    unsafe extern "C" fn($($arg),*) -> Status,
                >(GetProcAddress(host, concat!(stringify!($name), "\0").as_ptr())?),)* })
            }
        }
    };
}
napi! {
    napi_typeof(Env, Value, *mut i32);
    napi_has_named_property(Env, Value, *const c_char, *mut bool);
    napi_create_function(Env, *const c_char, usize, Callback, *mut c_void, *mut Value);
    napi_set_named_property(Env, Value, *const c_char, Value);
    napi_get_cb_info(Env, Info, *mut usize, *mut Value, *mut Value, *mut *mut c_void);
    napi_get_boolean(Env, bool, *mut Value);
    napi_get_undefined(Env, *mut Value);
    napi_create_int32(Env, i32, *mut Value);
    napi_create_string_utf8(Env, *const c_char, usize, *mut Value);
    napi_create_buffer_copy(Env, usize, *const c_void, *mut *mut c_void, *mut Value);
    napi_call_function(Env, Value, Value, usize, *const Value, *mut Value);
    napi_create_threadsafe_function(Env, Value, Value, Value, usize, usize, *mut c_void, *mut c_void, *mut c_void, CallJs, *mut Tsfn);
    napi_call_threadsafe_function(Tsfn, *mut c_void, i32);
    napi_release_threadsafe_function(Tsfn, i32);
}

static NAPI: OnceLock<Napi> = OnceLock::new();
static CURRENT: Mutex<Option<Recording>> = Mutex::new(None);

fn napi() -> &'static Napi {
    NAPI.get().expect("set in napi_register_module_v1")
}
fn current() -> std::sync::MutexGuard<'static, Option<Recording>> {
    CURRENT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Delivers PCM to Claude's `onData` callback from any thread.
pub struct Sink {
    function: Tsfn,
    /// Node-API has already released it, so it must not be touched again.
    closed: AtomicBool,
}
unsafe impl Send for Sink {}
impl Sink {
    fn new(function: Tsfn) -> Self {
        Self {
            function,
            closed: AtomicBool::new(false),
        }
    }
    /// Returns false once the host is shutting the callback down.
    pub fn send(&self, pcm: Vec<u8>) -> bool {
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        let data = Box::into_raw(Box::new(pcm));
        let status =
            unsafe { (napi().napi_call_threadsafe_function)(self.function, data.cast(), 0) };
        if status != OK {
            drop(unsafe { Box::from_raw(data) });
        }
        if status == CLOSING {
            self.closed.store(true, Ordering::SeqCst);
        }
        status == OK
    }
}
impl Drop for Sink {
    fn drop(&mut self) {
        if !self.closed.load(Ordering::SeqCst) {
            unsafe { (napi().napi_release_threadsafe_function)(self.function, 0) };
        }
    }
}

unsafe extern "C" fn deliver(env: Env, on_data: Value, _: *mut c_void, data: *mut c_void) {
    let pcm = Box::from_raw(data as *mut Vec<u8>);
    if env.is_null() || on_data.is_null() {
        return; // the environment is being torn down
    }
    let (mut buffer, mut undefined) = (null_mut(), null_mut());
    let n = napi();
    if (n.napi_create_buffer_copy)(env, pcm.len(), pcm.as_ptr().cast(), null_mut(), &mut buffer)
        == OK
    {
        (n.napi_get_undefined)(env, &mut undefined);
        (n.napi_call_function)(env, undefined, on_data, 1, &buffer, null_mut());
    }
}

unsafe fn boolean(env: Env, value: bool) -> Value {
    let mut v = null_mut();
    (napi().napi_get_boolean)(env, value, &mut v);
    v
}

unsafe extern "C" fn start_recording(env: Env, info: Info) -> Value {
    let n = napi();
    let (mut argc, mut args) = (2, [null_mut(); 2]); // onData, onEnd
    (n.napi_get_cb_info)(
        env,
        info,
        &mut argc,
        args.as_mut_ptr(),
        null_mut(),
        null_mut(),
    );
    let (mut name, mut tsfn) = (null_mut(), null_mut());
    (n.napi_create_string_utf8)(env, c"architect-voice".as_ptr(), AUTO_LENGTH, &mut name);
    if argc == 0
        || (n.napi_create_threadsafe_function)(
            env,
            args[0],
            null_mut(),
            name,
            0,
            1,
            null_mut(),
            null_mut(),
            null_mut(),
            deliver,
            &mut tsfn,
        ) != OK
    {
        return boolean(env, false);
    }
    let mut slot = current();
    let previous = slot.take();
    *slot = Recording::start(Sink::new(tsfn), previous);
    boolean(env, slot.is_some())
}

unsafe extern "C" fn stop_recording(env: Env, _: Info) -> Value {
    if let Some(r) = current().as_mut() {
        r.stop();
    }
    let mut v = null_mut();
    (napi().napi_get_undefined)(env, &mut v);
    v
}

unsafe extern "C" fn is_recording(env: Env, _: Info) -> Value {
    boolean(env, current().as_ref().is_some_and(Recording::is_active))
}

unsafe extern "C" fn authorization_status(env: Env, _: Info) -> Value {
    let mut v = null_mut();
    (napi().napi_create_int32)(env, AUTHORIZED, &mut v);
    v
}

/// Playback is not routed yet; report it as unavailable.
unsafe extern "C" fn no_playback(env: Env, _: Info) -> Value {
    boolean(env, false)
}

/// The first `RECORDING` of these are what `takeover` replaces.
const RECORDING: usize = 4;
const EXPORTS: [(&CStr, Callback); 8] = [
    (c"startRecording", start_recording),
    (c"stopRecording", stop_recording),
    (c"isRecording", is_recording),
    (c"microphoneAuthorizationStatus", authorization_status),
    (c"startPlayback", no_playback),
    (c"stopPlayback", no_playback),
    (c"writePlaybackData", no_playback),
    (c"isPlaying", no_playback),
];

pub unsafe fn host_function(name: &CStr) -> Option<*mut c_void> {
    GetProcAddress(GetModuleHandleW(null()), name.as_ptr().cast()).map(|f| f as *mut c_void)
}

/// Resolves the host's Node-API on first use.
pub fn ready() -> bool {
    if NAPI.get().is_none() {
        if let Some(api) = unsafe { Napi::resolve() } {
            let _ = NAPI.set(api);
        }
    }
    NAPI.get().is_some()
}

unsafe fn define(env: Env, target: Value, exports: &[(&CStr, Callback)]) {
    let n = napi();
    for &(name, callback) in exports {
        let mut f = null_mut();
        (n.napi_create_function)(
            env,
            name.as_ptr(),
            AUTO_LENGTH,
            callback,
            null_mut(),
            &mut f,
        );
        (n.napi_set_named_property)(env, target, name.as_ptr(), f);
    }
}

unsafe fn type_of(env: Env, value: Value) -> i32 {
    let mut t = 0;
    if !value.is_null() {
        (napi().napi_typeof)(env, value, &mut t);
    }
    t
}

/// For `takeover`: puts our recording functions on the module object being called.
pub unsafe fn replace_functions(env: Env, info: Info) {
    let (n, mut this, mut found) = (napi(), null_mut(), false);
    (n.napi_get_cb_info)(env, info, null_mut(), null_mut(), &mut this, null_mut());
    if type_of(env, this) == TYPE_OBJECT {
        (n.napi_has_named_property)(env, this, c"startRecording".as_ptr(), &mut found);
        if found {
            define(env, this, &EXPORTS[..RECORDING]);
        }
    }
}

/// For `takeover`: runs our `startRecording` if that is the call being made.
/// It is the only function whose first argument is a callback.
pub unsafe fn start_if_requested(env: Env, info: Info) -> Option<Value> {
    let (mut argc, mut args) = (2, [null_mut(); 2]);
    (napi().napi_get_cb_info)(
        env,
        info,
        &mut argc,
        args.as_mut_ptr(),
        null_mut(),
        null_mut(),
    );
    (argc > 0 && type_of(env, args[0]) == TYPE_FUNCTION).then(|| start_recording(env, info))
}

pub unsafe fn real_cb_info(
    env: Env,
    info: Info,
    argc: *mut usize,
    argv: *mut Value,
    this: *mut Value,
    data: *mut *mut c_void,
) -> Status {
    const GENERIC_FAILURE: Status = 9;
    match NAPI.get() {
        Some(n) => (n.napi_get_cb_info)(env, info, argc, argv, this, data),
        None => GENERIC_FAILURE,
    }
}

#[no_mangle]
unsafe extern "C" fn napi_register_module_v1(env: Env, exports: Value) -> Value {
    if ready() {
        define(env, exports, &EXPORTS);
    }
    exports
}
