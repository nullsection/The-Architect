# Injecting voice into Claude Code (Windows)

Researched 2026-12-31 against Claude Code **2.1.358**, native Windows build. Labels: **[tested]** seen running on the test PC, **[binary]** read from strings or constants in the installed executable, **[docs]** official documentation, **[inferred]** not confirmed.

How The Architect speaks into Claude Code: what was found, how the hook works, how to rebuild it from nothing, and how to feed it from another source. Codex needs no hook; see [codex.md](codex.md).

| You want to | Read |
|---|---|
| Understand it | [How dictation works](#how-dictation-works), [Implementation](#implementation), [Life of the hook](#life-of-the-hook) |
| Add a phone, a chat bot or a file as a voice | [Adding another voice source](#adding-another-voice-source) |
| Rebuild or check it | [Reproduce it](#reproduce-it) |
| Repair it after a Claude update | [Checklist](#checklist-for-a-new-claude-version), [Troubleshooting](#troubleshooting) |
| See every detail | [Technical reference](#technical-reference) |

## Result

Audio from any source can be fed into Claude Code's own `/voice` dictation by replacing one small native module, either as it loads or after it has loaded. **[tested]** Synthetic speech written to a named pipe appeared as `Purple elephant.` in the prompt of a real Claude session, twice in a row, with microphone access blocked. The first test used Frida; the current Rust implementation passes the same test without it.

- No virtual audio device or driver.
- `claude.exe` on disk is not modified.
- Claude still does its own login, connection and transcription.

## How dictation works

```
Space key -> voice controller (JS) -> audio-capture.node -> cpal/WASAPI -> default mic
                    |                        ^
                    |                        +-- hook goes here
                    +-> WebSocket to Anthropic -> transcript -> prompt box
```

### Native module

`claude.exe` is a signed Bun executable with two embedded audio addons.

| Addon | Size | Used by | Exports |
|---|---|---|---|
| `audio-capture.node` (`audio_capture_napi.dll`, Rust, cpal 0.15.3) | 509,440 B | `/voice` dictation | `startRecording`, `stopRecording`, `isRecording`, `startPlayback`, `writePlaybackData`, `stopPlayback`, `isPlaying`, `microphoneAuthorizationStatus` |
| `voice-call.node` (`voice_call_napi.dll`; WebRTC audio processing, Opus) | about 4.2 MB | `/voice call` | `voiceCallServe`, `voiceCallLibraryVersion` |

The exports were listed by loading both modules in Node. **[tested]**

Loading behaviour **[tested]**:

- `audio-capture.node` loads on the first recording, or when `/voice hold` or `/voice tap` is run, not at startup. A session is hookable before that through `LoadLibraryExW`, and afterwards by takeover (see "Taking over a loaded module") **[tested]**.
- Bun extracts it to `%TEMP%\.bun-<hash>-<hash>.node`, then calls `LoadLibraryExW` with flags `0x8`. The filename does not identify it, so the hook looks for `audio_capture_napi` in the contents.
- The process does not enforce signed-only DLLs.

### Contract the replacement must meet [tested]

- `startRecording(onData, onEnd)` returns `true`. Claude passes two arguments.
- `onData` receives a Node `Buffer` of raw PCM: **signed 16-bit little-endian, 16 kHz, mono**. 3,200-byte (100 ms) chunks work.
- The callback must run on the JS thread, so the replacement uses an N-API threadsafe function.
- `microphoneAuthorizationStatus()` returned `3` from the real module here; the replacement returns the same.
- `onEnd` is not called by the replacement. Its exact role is **[inferred]** from its position.

### Speech connection [tested, from the debug log]

`wss://api.anthropic.com/api/ws/speech_to_text/voice_stream` with
`encoding=linear16&sample_rate=16000&channels=1&endpointing_ms=300&utterance_end_ms=1000&language=en&use_conversation_engine=true`

1. Recording starts at once; audio is buffered while the socket connects (about 0.9 s), then flushed as one frame.
2. `TranscriptText` messages carry interim text; `TranscriptEndpoint` finalises it.
3. On stop, Claude sends `CloseStream`. The transcript was inserted about 0.25 s later.

### Behaviour that affects a architect [docs]

- Needs a claude.ai login. API keys, Bedrock and similar are not supported.
- Tap mode starts only with an empty prompt. On stop it **auto-submits transcripts of three or more words**. Hold mode waits for Enter unless `voice.autoSubmit` is true.
- Recording stops after 60 s without words, or 10 min in total.
- Three failures within 10 s pause dictation briefly.
- Editing the prompt or losing focus stops the recording.

## Implementation

The hook and injector are Rust crates whose only dependency is `windows-sys`. The app in `crates/architect` uses them (see [architecture.md](architecture.md)). No Frida, no inline patching, no changes to files on disk.

| Path | Purpose |
|---|---|
| `crates/voice-hook` | `architect_voice_hook.dll`: the hook **and** the replacement addon in one DLL |
| `crates/injector` | `architect_injector::inject(pid, dll)` for the GUI, plus the `architect-inject.exe` command |
| `tools/extract_addons.py` | Copies the two addons out of `claude.exe` for analysis and tests |
| `tests/smoke.js` | Hook behaviour inside Node, using Claude's real addon files |
| `tests/e2e.py` | Injects into a real throwaway Claude session and dictates twice |

How it works:

1. The injector loads the DLL with `CreateRemoteThread` + `LoadLibraryW`. This works at any point in a session's life.
2. `DllMain` looks for an audio addon that is already loaded, to take it over (see "Taking over a loaded module"). It starts from the executable's image base (the PEB's `ImageBaseAddress`, via `GetModuleHandleW(NULL)`), walks the PE import table, and swaps the pointer for `kernel32!LoadLibraryExW`.
3. When Claude loads a `.node` file, the hook checks its contents for the module name and all eight exports. On a match it returns **its own module handle**; anything else goes to the original function.
4. Bun looks up `napi_register_module_v1` in that handle and gets our addon.
5. While Claude records, our addon serves `\\.\pipe\architect-voice-<pid>`.

If an update removes the import, injection fails with an error. If it changes the audio exports, the hook steps aside and Claude uses its own microphone module.

```
.\cargo build --release --workspace
target\release\architect-inject.exe <claude pid>
```

### Test results [tested]

- `smoke.js`: bytes in equal bytes out, producer reconnect, 200 rapid restarts, other addons unaffected, repeat injection is a no-op, and takeover of a real module that is already loaded.
- `e2e.py`: two Claude sessions at the same time, two recordings each, all transcribed correctly.
- `mirror` example: a Claude in its own console window is shown, typed into and dictated to, and keeps running after disconnecting. With `late`, its real audio module is loaded first and taken over.
- `dictate` example and the app's own tests: the same for sessions The Architect starts.

### Limits

- Tested only with Claude Code 2.1.358 on x64.
- A hooked session no longer uses the local microphone. The architect must send local mic audio through the pipe too.
- The hook can go in at any time. If the real module is already loaded, it is taken over on the next `startRecording`.
- The hook stays until the session exits; there is no unload.
- Playback functions are stubs that return `false`, except after a takeover, when the real ones stay in place.
- Antivirus tools may flag remote-thread injection, especially from an unsigned program. Not tested on other PCs.
- The pipe uses default Windows permissions and refuses remote clients. Other programs running as you can write to it.

## Reproduce it

For an agent or person starting from nothing. Run everything from the repository root in PowerShell. Only use this on your own machine and account.

### 0. Reference build

| Item | Value for 2.1.358 (x64) |
|---|---|
| `claude.exe` | 328,540,832 bytes, SHA-256 `3aa9da6362ba934b2fd096415918aab8281aa8c9d0fd03341477de9fbfaf5454` |
| `audio-capture.node` | file offset 323,796,274, 509,440 bytes, SHA-256 `c1bfc7eae9edfaa39e92cbc9cedb233e3582e563f9a975ed0eda69407320c07e` |
| `LoadLibraryExW` import slot | RVA `0xa197150`, in the `kernel32.dll` descriptor |

These change with every release. The hook hard-codes none of them; use them only to tell whether you have the same build.

Needed: Rust with the MSVC toolchain (`.\cargo` uses the copy in `.toolchain\` if `tools\setup.ps1` made one), the Visual Studio C++ build tools, Node, Python 3.8+, and native Claude Code (`~\.local\bin\claude.exe`) signed in with a claude.ai account. The npm shim (`claude.cmd`) is not a target; inject into the `claude.exe` process.

### 1. Extract the addons

```powershell
python tools\extract_addons.py addons
```

The tool scans for `MZ` headers with a valid `PE\0\0`, works out each image's length from its section table, and keeps the two whose contents name `audio_capture_napi.dll` or `voice_call_napi.dll`. If this fails on a newer build, search the executable for `startRecording` and work outwards.

The JavaScript is compiled to bytecode, so its source is not readable. The useful evidence is string tables (`[voice]`, `[voice_stream]`), the addons, and the debug log from `claude --debug-file <path>`.

### 2. Build and test the hook without Claude

```powershell
.\cargo build --release --workspace
node tests\smoke.js addons\audio-capture.node addons\voice-call.node
```

This injects into Node, which also imports `LoadLibraryExW`, and must end with `PASS`. The first part stops before recording if the real module was loaded. The last two checks load the real module on purpose, so the microphone could open briefly if the takeover fails.

### 3. Test against real Claude

```powershell
Add-Type -AssemblyName System.Speech
$f = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(16000, 'Sixteen', 'Mono')
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
$s.SetOutputToWaveFile("$PWD\phrase.wav", $f); $s.Speak('purple elephant'); $s.Dispose()

pip install pywinpty pyte
python tests\e2e.py phrase.wav
```

Expected: `inject: Injected`, two takes with `TRANSCRIPT IN PROMPT: True`, then `PASS`. The folder must already be trusted by Claude, or the trust dialog blocks the prompt. Keep the phrase to two words, because tap mode submits three or more. `e2e.py` prints its debug log path; a good run contains, in order:

```
[voice] toggle: starting recording
[voice] audio-capture-napi loaded in 3ms
[voice] startRecording called, platform=win32
[voice_stream] WebSocket connected
[voice] onReady: flushing 6 buffered chunks (19200 bytes) as 1 coalesced frame(s)
[voice_stream] TranscriptEndpoint received (16 chars pending)
[voice] Injecting transcript (16 chars)
```

`audio-capture-napi loaded` appears for our DLL too: Claude cannot tell the difference.

### 4. Feed it by hand

With voice mode on in the target session:

1. `target\release\architect-inject.exe <pid>` prints `Injected` or `AlreadyInjected` (exit 0), or `error: …` (exit 1).
2. Start a recording in that session. The pipe exists only from `startRecording` to `stopRecording`, so retry opening it.
3. Write raw PCM, then close the pipe. Replace `<pid>` in:

```python
import time, wave
w = wave.open("phrase.wav")                          # WAV headers vary in length, so parse them
assert (w.getframerate(), w.getnchannels(), w.getsampwidth()) == (16000, 1, 2)
pcm = w.readframes(w.getnframes())
while True:
    try: pipe = open(r"\\.\pipe\architect-voice-<pid>", "wb", buffering=0); break
    except OSError: time.sleep(0.05)
for i in range(0, len(pcm), 3200):                   # 100 ms at a time
    pipe.write(pcm[i:i + 3200]); time.sleep(0.1)
pipe.close()
```

4. Stop the recording in the session. The transcript appears in its prompt.

## Technical reference

### Life of the hook

```
architect.exe                         claude.exe
  inject(pid) ----------------------> DllMain
                                        find a loaded audio module         takeover.rs
                                        swap the LoadLibraryExW pointer    hook.rs
                                        swap napi_get_cb_info, if loaded   takeover.rs
                                      ... nothing more until voice is used ...
  spaces -> terminal ---------------> voice controller (JS)
                                        LoadLibraryExW(audio-capture)  ->  our DLL
                                        startRecording(onData, onEnd)      addon.rs
                                          thread "architect-voice"         pipe.rs
  open pipe, write PCM -------------->    read up to 3,200 bytes
                                          napi_call_threadsafe_function
                                        JS thread: onData(Buffer)
                                        Claude sends it on, as from a microphone
  close pipe, stop spaces ----------> stopRecording: pipe closed, thread ends
```

| Thread | Does |
|---|---|
| The injected one | `DllMain`, under the loader lock. Ends at once |
| Claude's JS thread | Calls the eight functions, and receives each block |
| `architect-voice`, one per recording | Serves the pipe. Waits first for the one before it to end |

The hook keeps this in the process: its own handle and the original `LoadLibraryExW` (`hook.rs`), the resolved Node-API and the present recording (`addon.rs`), and the real module's address range (`takeover.rs`). It writes no files, opens no network connections and starts no programs.

### Functions of the replacement

| Function | Arguments | Returns | Does |
|---|---|---|---|
| `startRecording` | `onData(Buffer)`, `onEnd()` | boolean | Starts the thread that opens the pipe. False if there is no usable `onData` or the thread cannot start |
| `stopRecording` | | undefined | Tells the thread to close the pipe. Does not wait for it |
| `isRecording` | | boolean | True from start to stop, also with nobody writing |
| `microphoneAuthorizationStatus` | | `3` | What the real one returned on the test PC |
| `startPlayback`, `stopPlayback`, `writePlaybackData`, `isPlaying` | any | `false` | Nothing |

### Injector (`crates/injector/src/lib.rs`)

1. List modules with `CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid)`, retrying while it returns `ERROR_BAD_LENGTH`.
2. Our DLL is listed: return `AlreadyInjected`.
3. `OpenProcess` with `CREATE_THREAD | QUERY_INFORMATION | VM_OPERATION | VM_READ | VM_WRITE`. No administrator rights are needed for a process of the same user at the same integrity level.
4. `VirtualAllocEx` (read/write), then `WriteProcessMemory` with the DLL's absolute path as null-terminated UTF-16.
5. `CreateRemoteThread` at `LoadLibraryW`, resolved in the injector: `kernel32` has the same base in every x64 process until reboot. Both sides must be x64.
6. Wait up to 10 s, then free the path. On a timeout the path is left allocated, because the thread may still read it.
7. List modules again to confirm. The thread's exit code is not used: it holds only the low 32 bits of the module handle.

A process created milliseconds earlier can refuse with an I/O error, so the app retries every 50 ms for up to 5 s.

### Import table walk (`crates/voice-hook/src/hook.rs`)

```
base    = GetModuleHandleW(NULL)                      = PEB.ImageBaseAddress
nt      = base + IMAGE_DOS_HEADER.e_lfanew
imports = nt.OptionalHeader.DataDirectory[1]          IMAGE_DIRECTORY_ENTRY_IMPORT
for each IMAGE_IMPORT_DESCRIPTOR until Name == 0:
    skip unless name(base + Name) is "kernel32.dll", ignoring case
    names = base + OriginalFirstThunk                 u64 entries, ends with 0
    slots = base + FirstThunk                         the live pointers
    for each i: skip if names[i] has bit 63 set       import by ordinal
        if string(base + names[i] + 2) == "LoadLibraryExW": return &slots[i]
```

Then: save the DLL's own handle and the original pointer, `VirtualProtect` the slot to `PAGE_READWRITE`, store the new pointer atomically, and restore the protection.

- This runs in `DllMain`, under the loader lock, so it only touches memory: no threads and no library loads. It returns `FALSE` if the import is missing, which makes the injection fail visibly. Windows then unmaps the DLL, so everything that can fail runs before the first pointer to it is written.
- State must be saved **before** the slot changes, because other threads are already running.
- An import table hook only sees calls made through `claude.exe`'s own table. That covers Bun's addon loader. Calls from other DLLs, or through `GetProcAddress`, are not seen.
- To get the PEB without an API call on x64, read `gs:[0x60]`; `ImageBaseAddress` is at offset `0x10`. It gives the same value.

### The load redirect

`LoadLibraryExW(path, file, flags)` is redirected only if **all** of these hold:

- the extension is `.node`;
- the file is at most 2 MiB (`voice-call.node` is larger);
- it contains `audio_capture_napi` and all eight export names.

The hook then calls the original `LoadLibraryExW` on **its own path** and returns that handle. This adds a reference, so a later `FreeLibrary` by Bun cannot unload the hook. Bun next asks for `napi_register_module_v1`, which our DLL exports.

### Taking over a loaded module (`crates/voice-hook/src/takeover.rs`) [tested]

Once Claude has loaded `audio-capture.node`, JavaScript holds its functions, so redirecting the load does nothing. `DllMain` then does this:

1. Walk the PEB's module list (`gs:[0x60]`, `Ldr` at `0x18`, `InMemoryOrderModuleList` at `0x20`) for a DLL whose export directory is named `audio_capture_napi.dll`. The file name is no help, because Bun extracts it under a random one.
2. Find `napi_get_cb_info` in the host with `GetProcAddress`.
3. Scan the module's writable sections for that address. Once the import hook is in place too, replace it with our function. napi-rs keeps its Node-API pointers in `.data`, so no page protection changes and no code is patched. In the 2.1.358 module there is exactly one, at RVA `0x78428`. If none is found, `DllMain` returns false and the injector reports `AudioModuleAlreadyLoaded`.

Only three functions read that pointer: `startRecording`, `startPlayback` and `writePlaybackData`. `stopRecording`, `isRecording` and `microphoneAuthorizationStatus` do not, so they cannot trigger the takeover.

When our function is called and the first argument is a JS function, the call is `startRecording`. Then:

1. Run our own `startRecording`.
2. Put our four recording functions on the module object (`this`), so the stop and later calls come straight to us. Playback stays real.
3. Return from the real `startRecording` without running the rest of it: capture the context, unwind with `RtlVirtualUnwind` until the frame outside the module, put the result in `RAX`, and call `RtlRestoreContext`. Reading its arguments is the first thing the real function does, so it has nothing to clean up and the microphone is never opened.

Any other call is passed to the real `napi_get_cb_info`.

To recheck this for a new Claude version, disassemble the module and confirm that `startRecording` still calls `napi_get_cb_info` first. `smoke.js` tests it too, but if the takeover fails there, the real microphone opens briefly.

### The replacement addon (`crates/voice-hook/src/addon.rs`)

- It exports `napi_register_module_v1(env, exports)` and attaches the eight functions to `exports`.
- It does not link against Node. Every `napi_*` function is resolved with `GetProcAddress(GetModuleHandleW(NULL), …)`, because the host executable exports them. The same DLL therefore works in Claude and in Node.
- `startRecording` wraps `onData` with `napi_create_threadsafe_function`. The pipe thread queues blocks with `napi_call_threadsafe_function`, and on the JS thread each becomes a `Buffer` through `napi_create_buffer_copy`.
- The threadsafe function is released when recording stops. Otherwise it would keep the event loop alive. After it has answered `napi_closing` (16) it is already released and must not be touched.
- `startRecording` while another recording is active replaces it: the new thread waits for the old one to finish first, so the pipe name is free.

### Pipe protocol

| Property | Value |
|---|---|
| Name | `\\.\pipe\architect-voice-<claude pid>` |
| Direction | producer writes, Claude's process reads (`PIPE_ACCESS_INBOUND`) |
| Lifetime | only while Claude is recording |
| Data | headerless PCM: signed 16-bit little-endian, 16,000 Hz, mono (32,000 bytes per second) |
| Framing | none; delivered to Claude in blocks of up to 3,200 bytes (100 ms) |
| Clients | one at a time; another may connect after the first closes |
| End of audio | close the pipe. This does **not** stop the recording; the voice key does |
| Flags | `FILE_FLAG_FIRST_PIPE_INSTANCE`, `PIPE_REJECT_REMOTE_CLIENTS`, overlapped I/O |

- Before sending, The Architect checks with `GetNamedPipeServerProcessId` that the pipe is served by that Claude. Any program could make a pipe of that name and be sent your voice. Do the same in your own source.
- Bursts are fine: audio buffered before the pipe opened is written at once. Sending a whole long recording faster than real time is untested.
- If the pipe breaks while writing, Claude stopped recording.
- Overlapped reads need care when stopping: call `CancelIoEx`, then **wait** for `GetOverlappedResult` before freeing the `OVERLAPPED`, because the kernel still owns it.

### Sequence of one utterance in the app

| Time | The Architect | Claude |
|---|---|---|
| 0 ms | opens the mic and buffers audio | |
| 200 ms | sends the first space, then one every 40 ms | shows `keep holding…` |
| about 0.4 s | the pipe appears; writes the buffered audio, then live audio | shows `listening…`; the socket connects within about 1 s |
| release | writes the remaining audio and 250 ms of silence, closes the pipe, stops sending spaces | |
| + about 0.2 s | | sees the key is up, calls `stopRecording`, shows `Transcribing…` |
| + about 0.4 s | the prompt settles for 250 ms, then `\r` is sent | inserts the final text |

The warm-up spaces do not stay in the prompt; Claude removes them. The app gives up if the pipe has not appeared after 3 s. If the prompt was empty before, it also deletes the spaces it typed.

### Hosting Claude in a ConPTY

- With `portable-pty`, the pseudoconsole is created with `PSEUDOCONSOLE_INHERIT_CURSOR`, so the terminal must answer cursor queries (`ESC[6n`). `alacritty_terminal` does this through `Event::PtyWrite`; write those replies back to the pty.
- Voice is enabled per session with `--settings '{"voice":{"enabled":true,"mode":"hold","autoSubmit":false}}'`, leaving the user's settings file alone.
- If the launcher itself runs inside Claude Code, remove the inherited session variables (`CLAUDECODE`, `CLAUDE_CODE_SESSION_ID`, `CLAUDE_CODE_MESSAGING_SOCKET` and the others listed in `session.rs`).
- `status` in `~/.claude/sessions/<pid>.json` was seen as `idle`, `busy` and `waiting`. With `waiting`, `waitingFor` was `input needed` for a question and `permission prompt` for a permission request.

### Troubleshooting

| Symptom | Cause |
|---|---|
| `AudioModuleAlreadyLoaded` | The real module is loaded but could not be taken over, probably because a Claude update changed it. Restart the session, then see "Taking over a loaded module". |
| `HookRejected` | The DLL would not load: the import is missing, the DLL is damaged, or antivirus blocked it. |
| Injected, but no pipe appears | Voice mode is off, the prompt is not focused, or the module changed and Claude is using its **real microphone**. Compare the exports with step 1 and recheck the takeover. |
| `Voice input is failing repeatedly` | Three failures within 10 s. Wait 10 s. |
| `No speech detected`, or garbled text | Wrong format. Check for 16 kHz mono 16-bit, and that no WAV header or stereo data is being sent. |
| `cargo build` cannot replace the DLL or exe | A hooked session or The Architect is still running. Close it. |
| Claude crashes when recording starts | Seen when a test blocked the audio device enumerator while the real module loaded. The hook itself does not do this. |

### What the app says when it does not work

| Message | Cause |
|---|---|
| `Claude did not start listening. Voice mode may be off…` | No pipe within 3 s. Type `/voice hold` in the session |
| `Claude stopped listening` | The pipe broke while talking: Claude ended the recording, or exited |
| `Claude heard no words. Nothing was sent.` | The prompt is as it was. Silence, the wrong microphone, or the wrong audio format |
| `Claude is still transcribing. Not sent, so check the text.` | No final text within 15 s |
| `Not sent. …` | A question opened, or the session's status could not be read. The text stays in the prompt |
| `Not sent. There is unsent text in the prompt.` | For notes from the display, which never touch a draft |
| `Microphone: …` | From Windows. Check that desktop apps may use the microphone |

### Times and sizes

In `voice.rs`, unless another file is named.

| Constant | Value | Why |
|---|---|---|
| `MIN_HOLD` | 200 ms | Shorter presses are accidents |
| `KEY_REPEAT` | 40 ms | Claude knows a held key by its repeats |
| `OPEN_TIMEOUT` | 3 s | How long the pipe may take to appear |
| `TAIL` | 250 ms of silence | Keeps the last word from being cut off |
| `SETTLE` | 250 ms | The prompt must hold still this long before Enter |
| `FINISH_TIMEOUT` | 15 s | How long the final text may take |
| `CHUNK` in `pipe.rs` | 3,200 bytes | 100 ms, a size that Claude accepts |
| Pipe buffer in `pipe.rs` | 64 KiB | About 2 s of audio |
| `MAX_ADDON_BYTES` in `hook.rs` | 2 MiB | Larger `.node` files are not read |

### Checklist for a new Claude version

1. Run steps 1 to 3. If all pass, nothing needs changing.
2. If step 1 fails, the addon was renamed or is packed differently.
3. If `smoke.js` stops with `REAL MODULE LOADED`, compare the addon's exports with `MARKERS` in `hook.rs` and `EXPORTS` in `addon.rs`.
4. If a `late` check fails, `startRecording` may no longer read its arguments first, or the module keeps its Node-API pointers elsewhere. See "Taking over a loaded module".
5. If injection is rejected, check whether `claude.exe` still imports `LoadLibraryExW` from `kernel32.dll`.
6. If the transcript is empty, check the `encoding`, `sample_rate` and `channels` in the debug log's connection line.
7. If only send on release fails, compare the footer wording with `prompt.rs`.

## Adding another voice source

A phone, a Discord bot or a sound file needs no change to the hook. There are two places to come in.

| Come in at | Works for | You get |
|---|---|---|
| **`voice::speak`**, in the app. Recommended | Claude and Codex | The hook, the held key, the safety checks and send on release |
| **The pipe**, from any program | Claude only | Only the audio. You must hook the session, hold its voice key and press Enter yourself |

There is no HTTP request for voice yet. A new source is a module in `crates/architect`, beside `audio.rs`.

### Through `voice::speak`

```rust
let (audio, pcm) = std::sync::mpsc::channel::<Vec<i16>>();
let talk = voice::speak(session.voice(&codex), pcm, true, repaint);   // returns at once
for block in source {
    audio.send(block)?;          // 16 kHz, mono, i16, blocks of any size
}
drop(audio);                     // the end of what was said, like letting go of the key
```

| Argument | Meaning |
|---|---|
| `target` | From `Session::voice(&codex)`: how to hear, type into, read and guard that session |
| `pcm` | The receiving end of the channel. **Dropping the sender ends the utterance** |
| `send` | Press Enter once the text is final. With `false` it waits in the prompt |
| `repaint` | Called at each change of state. A function that does nothing will do |

It returns an `Arc<Mutex<Talk>>`:

| `Talk` | Meaning |
|---|---|
| `Opening` | Getting ready. Audio that arrives now is kept |
| `Talking` | The session is hearing it |
| `Finishing` | Waiting for the final text |
| `Done` | The text is in the prompt, or nothing was said |
| `Sent { text, busy }` | Sent. With `busy`, the agent reads it at its next step |
| `Failed(reason)` | Not sent, with a reason to show to the user |

Rules for a source:

- Convert to 16 kHz mono first. `audio::To16k::new(rate, channels)` does it from interleaved `f32`.
- Send at the speed of speech, and send silence in a pause. Claude ends a recording after a minute without words.
- Run one utterance at a time in a session.
- Less than 200 ms counts as an accidental press, and does nothing.
- Without a real key, decide when someone has stopped talking: a button in the phone app, or a second or so of silence.
- **Whoever can speak can direct an agent that runs commands on this PC.** Allow only named people or paired devices, and show who is speaking.

`examples/dictate.rs` is a whole program that does this with a WAV file, without the window.

### Through the pipe

For a program of its own, in any language. The order matters:

1. Put the hook in: run `architect-inject.exe <pid>`, or call `architect_injector::inject(pid, dll)`.
2. Make the session record: its voice key must be held, and only its terminal can do that. In your own pseudoconsole, write a space every 40 ms.
3. Try to open `\\.\pipe\architect-voice-<pid>` for writing every few milliseconds. It appears when recording starts, about 0.2 s later.
4. Write PCM in the [pipe's format](#pipe-protocol), starting with what was said in the meantime.
5. Write 250 ms of silence, close the pipe, and stop sending spaces.
6. The text appears in the prompt after about 0.4 s. Read the screen before pressing Enter.

[Step 4 of the reproduction](#4-feed-it-by-hand) has a client in Python. Check the session's status before every key you send, as `voice.rs` does: with a question open, a space can choose an answer.

## Starting and stopping a recording

The hook supplies audio only. Something must still press the voice key in the right session.

- **The Architect owns the terminal (recommended).** Start Claude in a ConPTY and write a space to it. **[tested]**
- **Sessions in other windows.** Mirror their console and type into it, as described below. **[tested]**

`~/.claude/sessions/<pid>.json` lists live sessions with pid, session id, folder, name and `status`. The pid also gives the pipe name. `claude agents --json` is the supported way to list sessions **[from `--help`]**. The `.key` files beside them are credentials; the architect should not touch them.

## Sessions in other windows [tested]

`crates/architect/src/console.rs`. No injection is needed to see a session or type into it; this uses the documented Windows console API.

A process can be attached to only one console at a time, so each connected session has its own helper: `architect.exe --mirror <claude pid>`.

1. Copy the standard handles, because attaching can replace them.
2. `FreeConsole`, then `AttachConsole(pid)`.
3. `SetConsoleCtrlHandler(NULL, TRUE)`, so Ctrl+C in that window does not end the helper.
4. Open `CONOUT$` and `CONIN$` with `CreateFileW`, read/write and shared.

**Output.** Every 33 ms the helper reads the size and cursor with `GetConsoleScreenBufferInfo`, and the visible cells with `ReadConsoleOutputW`, at most 50 rows per call. If anything changed, it redraws those rows as terminal escape codes. When the window's top row moves down, the rows that passed are read again and scrolled into The Architect's own history, however many there were. Up to 1,000 earlier rows are read on connecting.

Many consoles, such as those of Windows Terminal, have a buffer no larger than the window, so nothing earlier can be read and the top row never moves. Then `transcript.rs` rebuilds the earlier output from `~/.claude/projects/<project>/<session id>.jsonl`, up to the line where the screen starts. Later, rows that left the top are found by comparing each screen with the last: at least three rows must reappear higher up.

Frames on the helper's stdout: `u16` columns, `u16` rows, `u32` length (little-endian), then that many bytes of terminal output.

**Input.** Bytes on the helper's stdin are the same ones a terminal would send. Each UTF-16 unit becomes a `KEY_EVENT` with `bKeyDown = 1`, `wVirtualKeyCode = 0` and the character set, written with `WriteConsoleInputW`. Text, arrows, Shift+Tab, bracketed paste, Ctrl keys and Enter work.

**Voice.** The hook is injected on the first attempt to talk, or when **Turn on voice** is clicked, not on connecting, so viewing a session leaves its own microphone working. After that, the session takes audio only from The Architect until it restarts.

Limits:

- The console API reports 16 colours, so colours are approximate and dimmed text looks normal.
- The size is set by the other window. The Architect shrinks the text to fit. If there is room to spare, the prompt stays at the bottom and earlier output fills the space above.
- Voice mode must be on in Claude's settings, in hold mode. **Turn on voice** types `/voice hold`, and presses Enter only if the prompt then contains exactly that, so a draft is never sent. Grey suggestions cannot be told from typed text by colour; `prompt.rs` uses the cursor position instead.
- A session running as administrator can be reached only if The Architect is too. **[inferred]**
- Tested with Claude in a standalone console window. Windows Terminal and VS Code were not tested.

## How the app uses it [tested]

The first two points apply to sessions The Architect starts. The rest apply to all.

- Each session runs in its own ConPTY, owned by a background process (see [architecture.md](architecture.md#sessions-that-outlive-the-window)), and is injected right after it starts.
- Sessions start with `voice.mode` set to `hold` and `autoSubmit` off, passed through `--settings`. With **Send on release** off, the transcript waits in the prompt.
- Holding the key means sending a space every 40 ms. Presses under 200 ms send nothing.
- Audio is buffered from the first moment and flushed once Claude opens the pipe, so early words are kept.
- Before every key repeat, the app checks the session's status and stops if it is `waiting`, because Space could act on an open question. It also stops if the status file cannot be read after a few tries.

### Send on release

On by default. After release, Claude's footer shows `listening…`, then `Transcribing…`, then clears (about 0.4 s in total for a short phrase). `prompt.rs` reads the prompt box and footer from the terminal screen, and the app presses Enter once the indicator is gone and the prompt has held still for 250 ms.

Nothing is sent if no words were added, a question or permission prompt is open, or transcription takes over 15 s. Claude's own `autoSubmit` is not used, because it skips transcripts under three words. This relies on Claude's on-screen wording, so an update could break it.

### Microphone capture

- Tested with a USB microphone.
- The capture callback only copies samples; resampling runs on another thread. The app asks for a 100 ms buffer and falls back to the driver's default.
- WASAPI reports short dropouts as an "underrun or overrun" (`ErrorKind::Xrun`). Recording continues, so the app ignores that notice instead of showing an error.

For other sources, see [Adding another voice source](#adding-another-voice-source).

## Alternatives

| Route | Verdict |
|---|---|
| Import-table hook that replaces `audio-capture.node` at load | **Chosen.** One pointer, small interface, per session. |
| Inline (trampoline) hook | Not needed: the function is a normal import. |
| Hook WASAPI in the process | Works in principle, but must emulate COM objects, device formats and timing. |
| Patch `claude.exe` | Breaks the signature and is lost on every update. |
| Call the speech endpoint directly with Claude's saved login | Avoid. Undocumented API, and it moves account credentials into another app. |
| [Channels](https://code.claude.com/docs/en/channels) | Official way to push **text** into a session, with Discord support. Good fallback if a Claude update breaks the hook; needs separate speech-to-text. |
| Virtual audio device | Ruled out by project decision. |

The hook changes a running Anthropic program in a way Anthropic does not document or support. Check the current terms before distributing it.

**After an update of Claude Code**, run `python tests\claude_update.py`: see [voice calls](voice-calls.md#after-a-claude-update).

## Open questions

- **Built-in audio forwarding.** The binary contains `activeForwardedSocket`, `forwardedStartGeneration` and `CLAUDE_CODE_VOICE_FORWARD_INTERIMS_TYPED` **[binary]**. This may be how `claude attach` sends microphone audio to background sessions **[inferred]**. If usable, it could replace the hook.
- `VOICE_STREAM_BASE_URL` also exists **[binary]**; its effect was not tested.
- `/voice call` uses the other addon and a hook of its own: see [voice-calls.md](voice-calls.md).
- Not tested: background sessions, long dictation.
- Codex works differently and needs no hook: see `codex.md`.

## Sources

- [Voice dictation](https://code.claude.com/docs/en/voice-dictation)
- [Channels](https://code.claude.com/docs/en/channels) and [Channels reference](https://code.claude.com/docs/en/channels-reference)
- [Remote Control](https://code.claude.com/docs/en/remote-control) (does not mention voice)
- Installed `claude.exe` 2.1.358 and its debug log
