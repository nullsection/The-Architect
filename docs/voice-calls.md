# Voice calls

A call is a spoken conversation with Claude in a session: you talk, it answers out loud, and you can interrupt it. It is Claude Code's own `/voice call`. The Architect carries the sound, so it can come from and go to anywhere: this PC's microphone and speaker, or any program that can send and receive bytes, such as one that connects a phone or a chat bot.

This is unofficial, as [dictation](voice-injection.md) is. Labels say how each fact is known: **[tested]** with Claude Code 2.1.358 on Windows 11, or **[inferred]**.

## From the window

**Call** in the bar at the bottom calls the selected Claude session through the microphone chosen there and the default speaker of Windows. The level beside it shows what the microphone hears. **Hang up** closes the microphone at once and ends the call. Both are also in the session's right-click menu. **[tested]**

- One call at a time in a window. Only Claude takes calls, in a session that is open in The Architect and has no question open.
- **The microphone stays open until you hang up**, unlike with **Hold to talk**, which is off during a call.
- What was said appears in the terminal, as `User (voice)` and `Claude (voice)`.
- A call uses your Claude allowance.

## From a program

```
   your program                     The Architect                  claude.exe --voice-call-helper
 phone, bot, script  <--WebSocket-->  /v1/…/call  <--named pipe-->  our hook  -->  Claude's voice service
                        bytes                          bytes
```

The user first has to turn on ⚙ Settings, **Let other programs carry voice calls**. It is off by default, and separate from letting agents direct agents, because whoever is on the line speaks as the user.

Then open a WebSocket to `/v1/sessions/{id}/call`, with the key in the `Authorization` header as for every [request](api.md#a-program). That is all: it starts the call if there is none, and sound flows at once in both directions.

| | |
|---|---|
| Format, both ways | Raw PCM: 48,000 samples a second, mono, signed 16 bits, little-endian. 96,000 bytes are one second. No header |
| You send | Binary messages of up to 19,200 bytes (200 ms). 20 ms, 1,920 bytes, is a good size. Claude hears this as its microphone |
| You get | Binary messages of any size up to 3,840 bytes, about every 10 ms, also with the silence between answers |
| Speed | Send as fast as it is spoken. More than 400 ms in advance is dropped, oldest first, so that delay cannot build up |
| Nothing to say | Send silence or nothing. Both are silence to Claude |
| End | `DELETE` the same address. Closing the WebSocket leaves the call open for 30 s, so that you can connect again; then it ends **[tested]** |
| One at a time | A second program gets a 409 |
| The setting is turned off | The WebSocket closes and the call ends at once |

While a program carries the call, the PC's microphone is not used and its speaker stays silent. That remains so after the program has gone. While it is on the call, the window says so for that session, and its **Hang up** ends the call.

This asks a question from a recording and saves the answer. It needs `pip install websockets`, and `question.wav` in the format above.

```python
import asyncio, json, os, sys, wave
import websockets

api = json.load(open(os.path.expandvars(r"%LOCALAPPDATA%\Architect\api.json")))
session = sys.argv[1]   # from GET /v1/sessions
address = api["url"].replace("http", "ws", 1) + f"/v1/sessions/{session}/call"

async def main():
    with wave.open("question.wav") as question, wave.open("answer.wav", "wb") as answer:
        answer.setparams((1, 2, 48000, 0, "NONE", ""))
        key = {"Authorization": "Bearer " + api["key"]}
        async with websockets.connect(address, additional_headers=key, open_timeout=40, proxy=None) as call:

            async def speak():
                while pcm := question.readframes(960):   # 20 ms
                    await call.send(pcm)
                    await asyncio.sleep(0.02)

            async def listen():
                async for pcm in call:
                    answer.writeframes(pcm)

            listening = asyncio.create_task(listen())
            await speak()
            await asyncio.sleep(12)   # for the answer
            listening.cancel()

asyncio.run(main())
```

### Connect a phone, Discord or something else

Write a small program that stands between the two: it takes part in the other service as usual, and passes the sound on. WebRTC and Discord both use Opus at 48 kHz, so decode to PCM and mix to mono on the way in, and encode on the way out. There is no example of this yet.

- **Keep the API on this PC.** The program runs here, next to The Architect, and has its own encrypted connection to the outside. Do not forward the API's port: the key opens all of it.
- **Let in only people you would let type in your terminal.** Claude can act on what it hears, and takes every voice for yours.

## How it works

`/voice call` makes Claude Code start a child process, `claude.exe --voice-call-helper`. It loads `voice-call.node`, a native module that opens the microphone and speaker through WASAPI, removes echo, encodes with Opus and talks WebRTC to Claude's voice service. **[tested]**

1. `voice::command` types `/voice call` into the session, under the usual guard. `call.rs` waits for the helper: a child of that Claude that has loaded the module, about a second later.
2. `architect_injector` loads `architect_call_hook.dll` into the helper.
3. The hook opens the default devices itself to get at WASAPI's objects, and replaces five entries in their tables of methods, at places the documented interfaces fix for good: `IAudioClient::Initialize` and `GetService`, `IAudioCaptureClient::GetBuffer`, `IAudioRenderClient::GetBuffer` and `ReleaseBuffer`. There are no offsets into Claude's module to keep up to date. Objects share their table, so it also works if the devices are already open. **[tested]** both ways
4. It serves `\\.\pipe\architect-call-<helper pid>`, in the format above. Only the same user can open it, from this PC, one at a time. The Architect checks that the helper itself serves it, as any program can make a pipe of any name. If nobody connects for 30 s, the hook ends the helper, and with it the call.
5. Once something has connected, the module gets a buffer of ours in place of the microphone's, and what it plays goes into the pipe, while Windows is told to play silence. The hook never writes into the module's or Windows' buffers. Until then nothing is changed.

Everything else stays as Claude made it: signing in, the checks when a call is set up, echo removal and the connection. The hook touches only the sound.

| Part | File |
|---|---|
| The hook: method tables, sound, pipe | `crates/call-hook/src`: `wasapi.rs`, `sound.rs`, `pipe.rs` |
| Starting and ending calls; the window's microphone and speaker | `crates/architect/src/call.rs`, `audio.rs` |
| The WebSocket | `crates/architect/src/api/calls.rs` |
| The button | `crates/architect/src/app/talk.rs` |

The window's own **Call** uses the same pipe as the API.

## Measured

Claude Code 2.1.358, Windows 11. The local calls ran the real module against a browser on the same PC.

| | |
|---|---|
| Local call, hooked before it began, 25 s | A 440 Hz tone arrived as 439 Hz and the 660 Hz one sent back as 660 Hz, 24.8 s of sound, no gaps |
| Local call, hooked 3 s after it began, 15 s | The same, 15.0 s of sound |
| Real call through the API | Connected after 1.1 s. Claude understood the question, and its answer came back |
| Program gone without hanging up | The call ended after 30 s |
| Real call from the window with microphone and headset, 37 s | Understood and answered every time |

## Limits

- **The PC needs a microphone and a speaker,** even if they are not used, because Claude's module opens both. **[inferred]**
- Sound is carried in samples of 16 or 32 bits or floats, which Windows uses in shared mode. In any other format both sides hear silence, and never the microphone.
- If the module's devices were open before the hook came, it takes them to have the format of the default device, as they have now. If an update changes that, the sound is garbled; the check below shows it.
- Not tested: loudspeakers in place of a headset. The module removes echo, but The Architect adds a little delay to what it has to recognise.
- Not tested: long calls, and several sessions in calls at once.

## After a Claude update

```
python tests\claude_update.py          # 15 seconds, no account, nothing played
python tests\claude_update.py --live   # also a real prompt and a real call, which use your allowance
```

The first takes the sound modules out of the installed `claude.exe` and runs them with both hooks. It makes two whole calls on this PC, hooked before and during the call, with a browser as the far end, and checks by their pitch that the right sounds arrive on both sides. With `--live`, a recorded phrase goes into a real call and the answer has to come back, which also checks Claude's commands and its screen. If all pass with a new version, change the version in the labels of these docs.

| What you see | Look at |
|---|---|
| "Claude did not start a call" | The session's terminal. Is there still a `/voice call`, and does the helper still have a module named `…voice-call.node`? See `call::helper` |
| `claude_update.py` fails | The line under it says where to read on |
| "The call's sound cannot be reached" | The hook did not find WASAPI's methods, or the helper ended. Load the DLL by hand: `architect-inject.exe <helper pid> target\release\architect_call_hook.dll`. The call ends after 30 s if nothing connects |
| Connected, but silent both ways | Does the module still use WASAPI, and a format that `wasapi.rs` knows? |
| It does not hang up | The command, `/voice hangup`, in `call::hang_up` |

To test the **Call** button as well, with a real call through your microphone for 5 seconds: `.\cargo test --release -p architect --lib calls_claude -- --ignored`.
