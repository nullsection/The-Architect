# Security

The Architect controls agents that can run commands on your PC, and changes a running program. Know this before you use it.

## What it does to Claude Code

- When you talk to a Claude session, The Architect loads `architect_voice_hook.dll` into that `claude.exe` process. The DLL replaces Claude's small audio module, so that sound comes from The Architect instead of the microphone. Claude itself still signs in, sends the audio and gets the text.
- On a [voice call](docs/voice-calls.md) started with **Call** or by a program, it loads `architect_call_hook.dll` into the helper process that Claude starts for the call. The DLL replaces the microphone and speaker of that process, and nothing else: signing in, the checks when a call is set up and the connection are Claude's own. It is gone when the call ends.
- Sessions started here run `architect.exe --status` as Claude's status line, unless you have your own. It saves only how much of your limits is used, and the effort level of the last 50 sessions with their ids.
- `claude.exe` on disk is not changed, and no credentials are read. The DLL stays until that session exits.
- Anthropic does not document or support this. Check the terms that apply to you, and expect updates to break it.
- Codex needs no DLL. The Architect uses its app server, and Codex sends the audio to OpenAI.

`docs/voice-injection.md` and `docs/voice-calls.md` describe all of it.

## What it does to Windows

For notifications, it writes its name to the registry, at `HKEY_CURRENT_USER\Software\Classes\AppUserModelId\TheArchitect`. **Changes** runs `git` in the session's folder, and only reads.

## What keeps running

Claude sessions started in The Architect go on running after you quit it, until you choose **Close** or sign out of Windows. Each has a background process, `architect.exe --host`, that only your own account can connect to. After a restart of the PC, The Architect resumes the conversations that were open, with **No checks** where you had chosen that. They wait for your next message.

## What it trusts

- **Programs running as you.** They can read the API key in `%LOCALAPPDATA%\Architect\api.json`, write to the voice pipe of a session, and so direct an agent. The Architect does not defend against software you already run.
- **Other people signed in to the same PC**, in one respect: a program of theirs could take the API's port before The Architect does and be sent your key. Do not use The Architect on a PC you share with people you do not trust.
- **Not other PCs.** The API listens on 127.0.0.1 only and needs the key; the voice and terminal pipes refuse remote clients.
- **Not web pages.** Pages in the display get their own browser profile, no camera, microphone, location or downloads, and cannot use the API.
- **Not backgrounds of themes, fully.** They run on the graphics card and cannot reach files or the network, but a bad one can slow down or restart the display driver. One that stops the window is off at the next start.
- **Not what agents show.** Drawings cannot run scripts or read files, and paths must be on a local drive.

**No permission checks** starts an agent that never asks, and Codex without its sandbox. It is off unless you choose it.

**Let agents start and message other agents** is off unless you turn it on. Then every agent and program that has the API key can start agents, give them orders and read their answers. They follow your setting for permission checks, so with **No permission checks** as the usual way to start, a checked agent can start one that is not. It can also message sessions you opened without checks. Each message says that you did not write it, and nothing can answer an agent's question for you.

**Let other programs carry voice calls** is off unless you turn it on. Then every program that has the API key can start a call in a Claude session that is open here, and speak as you. The window shows such a call, and **Hang up** or turning the setting off ends it. During any call The Architect carries, a program that runs as you can also open the call's pipe without the key, if nothing else is connected to it. The Architect's own calls keep the microphone open until you hang up, and if its window goes away, the call ends within 30 seconds.

If you add another source of voice, such as a phone or a chat bot, allow only people you would let type in your terminal.

## Report a problem

Please report a vulnerability privately, through the repository's **Security** tab if it is enabled, and not in a public issue. Leave out API keys, conversation files and debug logs, which can hold private text.
