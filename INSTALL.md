# Install The Architect from source

There are no ready-made downloads: you build The Architect, including the DLL it loads into Claude, from this source. These steps are written for a coding agent to follow, and work the same by hand. Run everything in PowerShell from the repository root.

## For agents: before you start

Tell the user what this does, and get a yes for each of these before doing it:

1. **Installing build tools**, if step 1 says they are missing. Microsoft's C++ build tools take several GB and need administrator rights. `-Install` accepts their licence terms on the user's behalf.
2. **Changing the user's Claude Code and Codex settings** (step 3).

Also tell them that The Architect's voice feature loads a DLL into running Claude Code processes, which Anthropic does not document or support. `SECURITY.md` says what it does.

Do not turn off antivirus or add exclusions for it, use `--dangerously-skip-permissions` or `--yolo`, or start a conversation with an agent as part of installing. If something is blocked, stop and tell the user.

## 1. Check the PC

```powershell
powershell -ExecutionPolicy Bypass -File tools\setup.ps1 -CheckOnly
```

This changes nothing. `[ok]` is there, `[--]` is optional, and `[!!]` must be fixed before building.

| Needed | For | Missing? |
|---|---|---|
| Windows 10 1809 or later, x64 | Everything. Tested on Windows 11 | Other systems are not supported |
| Visual Studio C++ build tools with a Windows SDK | Building | `-Install`, or the "Desktop development with C++" workload from [Microsoft](https://visualstudio.microsoft.com/visual-cpp-build-tools/) |
| Rust 1.96 or later, MSVC toolchain | Building | `-Install` puts a private copy in `.toolchain\`, or use [rustup](https://rustup.rs) |
| Claude Code, native Windows build, signed in with a claude.ai account | Claude sessions. Voice does not work with an API key | [Claude Code setup](https://code.claude.com/docs/en/setup). It must be `claude.exe`, not the npm version |
| Codex CLI, signed in with ChatGPT | Codex sessions | OpenAI's Codex instructions. It must be `codex.exe`, on `PATH` or in its usual folder |
| WebView2 | Web pages in the display | Part of Windows 11 |

One agent is enough. The user has to sign in themselves.

## 2. Build and test

```powershell
powershell -ExecutionPolicy Bypass -File tools\setup.ps1 -Install -Test
```

Leave out `-Install` if nothing was missing. The first build downloads about 400 Rust packages and takes several minutes, so give the command a long time limit or run it in the background. It must end with `[ok] done` and exit code 0.

The result is in `target\release`:

| File | What it is |
|---|---|
| `architect.exe` | The app. Also the MCP helper, as `architect.exe --mcp` |
| `architect_voice_hook.dll` | Loaded into a Claude process when you talk to it. Must stay beside `architect.exe` |
| `architect_call_hook.dll` | Loaded into Claude's helper process during a voice call. Must stay beside `architect.exe` |
| `architect-inject.exe` | Loads the DLL by hand, for tests |

To keep the app elsewhere, copy the first three together, before step 3.

## 3. Give the agents the display tools

With the user's yes:

```powershell
powershell -ExecutionPolicy Bypass -File tools\setup.ps1 -Mcp
```

This adds an MCP server called `architect` to the user's own Claude Code and Codex settings, with the full path of `target\release\architect.exe`. Sessions started afterwards have it. If you copied the app, use the commands in [docs/api.md](docs/api.md) with that path instead.

## 4. Check that it runs

```powershell
Start-Process target\release\architect.exe
Start-Sleep 3
$api = Get-Content "$env:LOCALAPPDATA\Architect\api.json" -Raw | ConvertFrom-Json
(Invoke-RestMethod "$($api.url)/v1" -Headers @{ Authorization = "Bearer $($api.key)" }).name
```

This must print `The Architect`. Do not print the key. The window is now open; the user can choose **+ New** to start an agent. Voice works once Claude's voice mode is on: The Architect turns it on for sessions it starts.

## Update

```powershell
git pull
powershell -ExecutionPolicy Bypass -File tools\setup.ps1 -Test
```

The Architect and your sessions can stay open: files in use are moved aside, and removed by a later run. Then close The Architect and open it again. Right-click a running session and choose **Reload** to give it new tools; Claude gets the new briefing as well, while a Codex conversation keeps the one it began with. Claude sessions started in it go on running meanwhile. Those keep the old background process until they are closed.

## Remove

```powershell
claude mcp remove --scope user architect
codex mcp remove architect
```

Close every session with right-click > **Close**, since Claude otherwise goes on running in the background. Close The Architect, restart any other Claude session you talked to, then delete this folder, `%LOCALAPPDATA%\Architect` (API key, usage, browser profile, your own themes, and any files made in chats without a project; move out what you want to keep), `%APPDATA%\Architect` (settings and session names) and the registry key `HKEY_CURRENT_USER\Software\Classes\AppUserModelId\TheArchitect` (its name for notifications).

## Problems

| What you see | What to do |
|---|---|
| `link.exe` not found, or `kernel32.lib` missing | The C++ workload or the Windows SDK is missing. Run step 1 |
| `Access is denied` for `architect.exe` or the DLL while building | A running copy locks it. Build with `tools\setup.ps1`, which moves it aside |
| Antivirus removes the DLL, or voice says the hook could not be loaded | Loading a DLL into another process looks suspicious to antivirus. Tell the user, and let them decide |
| `[!!] Rust` with Rust installed | It is older than 1.96: `rustup update stable`, or `-Install` |
| Voice does nothing after an agent was updated | See the checklist in [docs/voice-injection.md](docs/voice-injection.md) for Claude, or [docs/codex.md](docs/codex.md) |
| An agent has no display tools | Start a new session, or right-click it and choose **Reload** |
| Items do not appear | Another Architect window may be receiving them. Keep one open |
| Another program uses port 47800 | Nothing to do. The Architect takes a free one, and `api.json` says which |
