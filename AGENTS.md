# The Architect: notes for coding agents

A Windows x64 app in Rust that runs Claude Code and Codex sessions side by side, with voice and a display. To install it for a user, follow [INSTALL.md](INSTALL.md). The rest of this file is for changing the code.

## Commands

Use `.\cargo` (`cargo.cmd`), which picks the private toolchain in `.toolchain\` if there is one.

```powershell
powershell -ExecutionPolicy Bypass -File tools\setup.ps1 -Test    # build and test, even while The Architect is open
.\cargo fmt --all
.\cargo clippy --release --workspace --all-targets                # must be free of warnings
.\cargo test --release -p architect --lib <name>                  # one test
.\cargo run --release -p architect --example display -- --check   # menus and marking over a web page, in a real window
```

`python tests\docs.py` checks the examples in the API, display and theme docs against a real window. Run it after changing either.

After an update of Claude Code, or a change to a hook, `python tests\claude_update.py` checks both hooks against the installed version in 15 seconds, without an account.

Plain tests need no agent, microphone or network. Those marked `#[ignore]`, and the `dictate`, `codex` and `mirror` examples, start **real** agents and use the user's allowance (`calls_claude` also opens the microphone): ask first, and set `ARCHITECT_TEST_FOLDER` to a folder that the agents trust. Build before the live tests, because they load the release DLL.

## Where things are

| Part | Files in `crates/architect/src` |
|---|---|
| Window, session list, menus, settings | `app/` (`mod.rs` joins it, and each other file is a part), `tree.rs`, `talk_key.rs`, `theme.rs`, `rain.rs` |
| Themes as files, moving backgrounds | `theme_files.rs`, `scene.rs` (what a shader gets), `backdrop.rs` (the graphics card), `*.wgsl`, and `themes` beside `src` |
| Terminals: start an agent, keep it running, draw it, read its prompt | `session.rs`, `host.rs`, `terminal_view.rs`, `prompt.rs` |
| Sessions in other windows | `console.rs`, `transcript.rs` |
| Finding sessions and subagents | `registry.rs`, `agents.rs`, `codex.rs` |
| Voice | `audio.rs`, `voice.rs`, and the crates `voice-hook` (the DLL) and `injector` |
| Voice calls | `call.rs`, `api/calls.rs`, and the crate `call-hook` (the DLL) |
| Alerts, changes, usage, agents that direct agents | `alerts.rs`, `changes.rs`, `usage.rs`, `control.rs` |
| Display and its API | `board.rs` (items), `api/` (HTTP, a file for each kind of request), `mcp.rs`, `panel.rs`, `picture.rs`, `pixels.rs`, `ansi.rs`, `look.rs` (paper and DOS), `web.rs` |
| What new agents are told | `briefing.md` |
| Pages for the display | `examples` in the root of the repository, with `show.py` |

What the user sees is in [docs/guide.md](docs/guide.md). Read before changing: [docs/voice-injection.md](docs/voice-injection.md) and [docs/voice-calls.md](docs/voice-calls.md) for the two hooks, [docs/codex.md](docs/codex.md) for Codex, [docs/api.md](docs/api.md) and [docs/display.md](docs/display.md) for the API and the display, [docs/display-engine.md](docs/display-engine.md) for how items are drawn, [docs/themes.md](docs/themes.md) for themes, [docs/architecture.md](docs/architecture.md) for how the parts fit. Labels such as **[tested]** say how each fact is known; keep them honest, with the version you tested.

## Rules

- **Never publish or commit** `claude.exe`, the `.node` modules that `tools\extract_addons.py` copies out of it, recordings, debug logs or conversation files. `.gitignore` covers the usual names. No compiled files either.
- **No personal details** in code, tests or docs: names, paths under a user folder, real session ids.
- **Keep the hooks small.** They run inside someone else's process: no panics across the boundary, no hard-coded offsets, and no other functions hooked than those in their docs. They touch only sound, never signing in or a call's checks.
- **Never type into an agent that has a question open.** Go through `voice::write_message` or `voice::command`, which check for that and for a draft in the prompt.
- **Do not weaken the API**: loopback only, key on every request, refuse `Origin`, local paths only.
- **Only the user lets programs speak as them.** Every request about a call starts with `Control::check_calls`.
- **Only the user lets agents direct agents.** Every such request starts with `Control::check`, and says in its text who wrote it.
- **State MCP tool effects truthfully** in `mcp.rs`. Codex decides from them when to ask the user.
- Do not read agents' credential files, or print the API key.
- The app must not depend on one tool such as Blender or Ghidra. They use the generic item types.
- **Tell agents what they can do.** They know a feature only from the descriptions in `TYPES` and `tools()`, the instructions in `mcp.rs` (all that agents outside The Architect get) and `briefing.md` (agents started in it). Every session pays for that text, so say when to use something and how, and no more.
- Comments and docs are short and plain, and say why. Update the docs with the code.
