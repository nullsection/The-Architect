# How The Architect is built

An overview for people and agents who change the code. The details are in [voice-injection.md](voice-injection.md), [voice-calls.md](voice-calls.md), [codex.md](codex.md), [api.md](api.md) and [display.md](display.md).

## Programs

```
 architect.exe (window)
   |-- architect.exe --host -----------> claude.exe  (+ voice hook DLL)
   |-- pipe architect-voice-<pid> -----> the hook inside claude.exe
   |-- pseudoconsole ------------------> codex.exe --> Codex background service
   |-- codex app-server proxy --------------------------^   sessions, status
   |-- codex app-server (private) -----> speech to text for Codex
   |-- architect.exe --mirror <pid> ---> a Claude in another window
   |
   +-- HTTP on 127.0.0.1 <-------------- scripts, Blender, ...
                         <-------------- architect.exe --mcp <-- Claude, Codex
```

| Program | Started by | For |
|---|---|---|
| `architect.exe [--fresh] [folder or pid ...]` | The user | The window. A folder starts Claude there; a number connects to that running Claude; `--fresh` leaves out the sessions from last time |
| `architect.exe --host` | The window, one per Claude it starts | Owns that Claude's terminal, so that it outlives the window |
| `architect.exe --mcp` | An agent, one per session | Offers the API as MCP tools |
| `architect.exe --status` | Claude, as its status line command | Saves how much of the limits is used, and the effort level. Prints nothing |
| `architect.exe --mirror <pid>` | The window, one per connected session | Shows and types into a console in another window. A process can be attached to only one console, so each needs a helper |
| `architect-inject.exe <pid>` | You, for tests | Puts the hook in by hand |
| `architect_voice_hook.dll` | Loaded into `claude.exe` | Replaces the audio module. Must be beside `architect.exe` |
| `architect_call_hook.dll` | Loaded into Claude's helper for a voice call | Carries its sound. Must be beside `architect.exe` |
| `codex app-server proxy` | The window | The connection to Codex's shared service |
| `codex app-server --listen stdio://` | The window | Turns speech into text for Codex |

## Code

| Crate | Depends on | Note |
|---|---|---|
| `crates/voice-hook` | `windows-sys` only | Small on purpose: it runs in someone else's process |
| `crates/call-hook` | `windows-sys` only | The same, for voice calls |
| `crates/injector` | `windows-sys` only | A library and a small command |
| `crates/architect` | egui, alacritty_terminal, portable-pty, cpal, axum, rmcp, wry and others | The app, as a library with a thin `main.rs` |

Modules of the app:

| Module | Does |
|---|---|
| `registry.rs` | The list of sessions, `Key` (which one) and `Info` (name, folder, status). Reads Claude's session files |
| `agents.rs` | The tree: Claude's subagents, and which session started which process |
| `codex.rs` | All that is said to Codex's app server, and transcription |
| `session.rs` | One terminal: starts an agent or connects to one, `Input` for keys, puts the hook in |
| `host.rs` | Keeps a Claude running without a window, and connects windows to it |
| `console.rs`, `transcript.rs` | Sessions in other windows: the live screen, and earlier output from Claude's saved conversation |
| `prompt.rs` | Reads the prompt box and the voice indicator off the screen |
| `audio.rs`, `voice.rs` | The microphone and speaker; speaking, sending and typing safely |
| `call.rs` | Voice calls: starts and ends them, and connects to their sound |
| `board.rs`, `mcp.rs` | Items and events; MCP |
| `api/` | HTTP. `mod.rs` serves it, `guard.rs` refuses strangers, `access.rs` writes `api.json`, and `items.rs`, `events.rs`, `agents.rs`, `calls.rs` and `themes.rs` each have their own routes |
| `control.rs` | Agents that start and message agents, if the user allows it |
| `alerts.rs` | Notices when a session finishes or needs the user; Windows notifications |
| `changes.rs` | Runs `git diff`, and reads diffs |
| `usage.rs` | How much of the agents' limits is used |
| `panel.rs`, `picture.rs`, `web.rs` | Drawing items; decoding pictures; web pages |
| `pixels.rs`, `ansi.rs` | Pictures made pixel by pixel; text with colours |
| `look.rs` | The display as e-ink paper or DOS: colours, and pictures redrawn |
| `theme_files.rs` | The user's themes as files, read again when they change. `naga` checks their code first |
| `scene.rs`, `backdrop.rs` | What a background is told; drawing it on the graphics card, no more often than it moves |
| `terminal_view.rs`, `theme.rs`, `rain.rs`, `talk_key.rs`, `tree.rs` | Drawing the terminal, colours, Matrix rain, the talk key, the list |
| `app/` | The window, which joins all of these: `sidebar.rs`, `talk.rs` (the bar below), `display.rs`, `settings.rs`, `lifecycle.rs` (opens and closes sessions), `news.rs` (alerts), `direct.rs` (requests from agents) |

## Sessions that outlive the window

A pseudoconsole ends its program when the process that owns it ends. So each Claude gets a process of its own to own it, `architect.exe --host` (`host.rs`). Codex has its background service for this.

1. The window starts the host, sends it the command as JSON on stdin, and reads Claude's process id from its stdout.
2. The host serves `\\.\pipe\architect-terminal-<claude pid>`: one window at a time, only the same user, no other PCs. The window checks that the pipe belongs to the process that started that Claude, as any program can make a pipe of that name.
3. Every message in both directions is `u16` columns, `u16` rows, `u32` length (little-endian), then the bytes.

| Columns, rows | To the window | To the host |
|---|---|---|
| 0, 0 | First message: `{"version": 1, "unchecked": false}` | Keys |
| 0, 1 | What follows is new | End Claude |
| 0, 2 | Claude has exited | |
| A size | Output, made for that size | The terminal's new size |

A new window first gets the earlier output, up to 16 MB, and draws it again. Until the message "what follows is new", the window does not answer the terminal's questions, such as where the cursor is, and ignores copying: that was done the first time.

The host ends when Claude does, or if no window connects in the first 30 s. Tests and examples start it with `keep` off, so that Claude ends with their connection. Raise `VERSION` when the messages change: a host goes on running the version it was started with.

On opening, `The Architect::restore` connects to every host that is free, and resumes the conversations that were open last time and no longer run.

## Alerts

The window compares the list of sessions with the last one whenever it changes (`alerts::Watcher`), also while it is minimized: eframe then calls `App::logic` but not `App::ui`. So what must not wait for the window to be seen belongs in `Architect::work`. An answer too short to be seen at work is found by the time of the last prompt in Claude's session file; Codex has no such time in its list.

Windows shows notifications only for programs it knows, so The Architect writes its name to `HKEY_CURRENT_USER\Software\Classes\AppUserModelId\TheArchitect`.

## Usage

- **Claude** gives its [status line command](https://code.claude.com/docs/en/statusline) the limits as `rate_limits`, for Pro and Max plans, after a session's first answer. Sessions started here get `architect.exe --status` as that command, unless the user's or the project's settings have a status line. It writes to `usage.json`, and keeps the higher number within a period, because an idle session goes on reporting what it last heard. **[tested]** with 2.1.358.
- **Codex** answers `account/rateLimits/read`. It is asked every 2 minutes on a connection of its own. **[tested]** with 0.180.0.

## Agents that work with agents

The API's threads cannot reach the window's sessions, so `control.rs` sends the window a `Request` and waits for the answer. The window starts the session, or hands out what is needed to type into one, and `voice::write_message` does the typing under the usual guard. Before it types, `control.rs` notes the length of Claude's conversation file or the id of Codex's last turn. An answer is the last message after that, once the agent is idle.

## Threads

egui draws on the main thread, which must never wait. Anything that can take time runs on a thread of its own, writes its result into an `Arc<Mutex<…>>` and calls `repaint`. Take locks with `session::lock`, and hold them briefly.

| Thread | How many | Does |
|---|---|---|
| Terminal reader and writer; for Codex also an exit watcher | Per session | Output into the terminal's state; queued keys out |
| Claude watcher | 1 | Reads the session list every second, repaints on change |
| Codex watcher | 1 | The same through the app server; every 5 s if it cannot be reached |
| Usage watcher | 1 | Reads `usage.json` and `effort.json` every 3 s, asks Codex every 2 minutes |
| API server | 1 | Serves HTTP with a small tokio runtime, or looks every few seconds whether it can |
| Voice | Per utterance | `voice::speak` |
| Microphone and converter | While talking | The capture callback only copies |
| Call, and the speaker | While on a call | Carries sound between the pipe and the devices |
| Picture loader | Per picture | Decodes off the main thread |

## Rules the code keeps

- **A question is not answered by accident.** Before it holds the voice key or presses Enter for the user, the app asks the session's `Guard`, which refuses while the status is `waiting` or cannot be read.
- **A draft is not lost or sent by accident.** `write_message` and `command` look at the prompt first. Voice adds to what is there.
- **What agents and pages send is data.** Notes and transcripts typed into a session have their control characters removed.
- **An agent's words are not taken for the user's.** A message from an agent or program says so at its start, which also keeps it from being a command.
- **Agents direct agents only if the user allows it.** `Control::check` comes first in every such request.
- **Nothing depends on one tool**, such as Blender or Ghidra. They use the general item types.

## Files and settings

| Place | What | The Architect |
|---|---|---|
| `%APPDATA%\Architect\data\app.ron` | Settings, session names, conversations to reopen, window position | reads, writes |
| `%LOCALAPPDATA%\Architect\api.json` | The API's address and key | reads, writes |
| `%LOCALAPPDATA%\Architect\usage.json` | How much of Claude's limits is used | reads, writes |
| `%LOCALAPPDATA%\Architect\effort.json` | The effort level of the last 50 Claude sessions, for themes | reads, writes |
| `%LOCALAPPDATA%\Architect\web` | Browser profile for web pages | WebView2 writes |
| `%TEMP%\architect\marked-*.png` | Marked areas. The Architect does not clean them up | writes |
| `~\.claude\sessions\<pid>.json` | Claude's running sessions | reads |
| `~\.claude\projects\…` | Conversations and subagents | reads |
| `~\.claude\settings.json` | Whether voice is in hold mode, and whether there is a status line. For the latter also a project's `.claude` settings | reads |
| `~\.claude\sessions\*.key`, `~\.codex\auth.json` | Credentials | never opens |

The user's agent settings change only through `setup.ps1 -Mcp`, or when Claude saves `/voice hold`, which **Turn on voice** types.

| Variable | Effect |
|---|---|
| `CLAUDE_CONFIG_DIR` | Where Claude's files are, instead of `~\.claude` |
| `ARCHITECT_API_FILE` | Another `api.json`, for tests |
| `ARCHITECT_SETTINGS_FILE` | Another `app.ron`, for tests |
| `ARCHITECT_TEST_FOLDER` | A folder the agents trust, for live tests |

**Finding the agents.** The Architect looks for `claude.exe` and `codex.exe` on `PATH` and in their usual folders, `~\.local\bin` and `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin`. Wrappers such as `claude.cmd` from npm are not used, because the hook and the process id need the real program.

## Extending it

| To add | Do |
|---|---|
| A type of item | [display.md](display.md#add-a-type) |
| A voice source | [voice-injection.md](voice-injection.md#adding-another-voice-source) |
| A way to make calls | A program that uses [the API](voice-calls.md#from-a-program) |
| A theme | For yourself, [a folder](themes.md). To ship it, add colours to `THEMES` in `theme.rs`, or a folder to `themes` and its name in `theme.rs` |
| A look | `Look` in `look.rs`, and its name in `api/mod.rs` and `mcp.rs` |
| An MCP tool | `tools()` and `call()` in `mcp.rs`. State truthfully what it can affect, and say when to use it in `briefing.md` and in the instructions in `get_info` |
| An HTTP request | `routes()` in the file in `api/` that it belongs to. The key and origin checks then apply by themselves |
| Another agent | A `Kind` in `session.rs` with its command line, a `Key` and a watcher that fills the `Snapshot`, its prompt mark in `prompt.rs`, and an `Engine` in `voice.rs` |

## Tests

| Command | Needs | Checks |
|---|---|---|
| `tools\setup.ps1 -Test` | Nothing | Builds; all plain tests, with a simulated window |
| `python tests\docs.py` | Python, a desktop | The examples in api.md and display.md, over HTTP and MCP |
| `display.exe --check` | A desktop, WebView2 | Menus and marking over a web page |
| `python tests\claude_update.py` | Python, Node, Edge or Chrome | Both hooks with the sound modules of the installed Claude. **Run it after every Claude update** |
| `python tests\claude_update.py --live` | Claude, allowance | The same, then a real prompt and a real call |
| `node tests\smoke.js …` | Node, modules from `extract_addons.py` | The hook, inside Node |
| `python tests\e2e.py …` | Claude, allowance | The hook in a real session |
| Examples `dictate`, `mirror`, `codex` | The agents, allowance | Voice in a new session, one in another window, and Codex |

The full commands:

```
.\cargo test --release -p architect
.\cargo test --release -p architect -- --include-ignored     # also starts real Claude and Codex sessions
.\cargo run --release -p architect --example dictate -- <folder> <phrase.wav> <word>
.\cargo run --release -p architect --example codex -- <folder> <phrase.wav> <word>
.\cargo run --release -p architect --example mirror -- <pid> <phrase.wav> <word>   # a session in another window
python tools\extract_addons.py addons                       # copies two modules out of claude.exe
node tests\smoke.js addons\audio-capture.node addons\voice-call.node
python tests\claude_update.py --live                          # after an update of Claude Code
python tests\e2e.py phrase.wav                               # needs pywinpty and pyte
python tests\docs.py                                        # runs the examples in docs/api.md and docs/display.md
```

Build the workspace first: the live tests use the release DLL. They start the agents in this folder, which each must trust; to use another one, set `ARCHITECT_TEST_FOLDER`. They play a recorded phrase instead of using the microphone, though `smoke.js` can open it briefly if the hook fails. Making `phrase.wav` is described in [voice-injection.md](voice-injection.md). Add `late` to `mirror` to test a session whose audio module is already loaded; it runs `/voice hold` there, which Claude saves for all sessions. `dictate` and `mirror` send their phrase to Claude once. `codex` sends Codex two short requests.
