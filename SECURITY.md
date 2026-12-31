# Security

The Architect controls agents that can run commands on your PC, and changes a running program. Know this before you use it.

## What it does to Claude Code

- When you talk to a Claude session, The Architect loads `architect_voice_hook.dll` into that `claude.exe` process. The DLL replaces Claude's small audio module, so that sound comes from The Architect instead of the microphone. Claude itself still signs in, sends the audio and gets the text.
- `claude.exe` on disk is not changed, and no credentials are read. The DLL stays until that session exits.
- Anthropic does not document or support this. Check the terms that apply to you, and expect updates to break it.
- Codex needs no DLL. The Architect uses its app server, and Codex sends the audio to OpenAI.

`docs/voice-injection.md` describes all of it.

## What keeps running

Claude sessions started in The Architect go on running after you quit it, until you choose **Close** or sign out of Windows. Each has a background process, `architect.exe --host`, that only your own account can connect to. After a restart of the PC, The Architect resumes the conversations that were open, with **No checks** where you had chosen that. They wait for your next message.

## What it trusts

- **Programs running as you.** They can read the API key in `%LOCALAPPDATA%\Architect\api.json`, write to the voice pipe of a session, and so direct an agent. The Architect does not defend against software you already run.
- **Other people signed in to the same PC**, in one respect: a program of theirs could take the API's port before The Architect does and be sent your key. Do not use The Architect on a PC you share with people you do not trust.
- **Not other PCs.** The API listens on 127.0.0.1 only and needs the key; the voice and terminal pipes refuse remote clients.
- **Not web pages.** Pages in the display get their own browser profile, no camera, microphone, location or downloads, and cannot use the API.
- **Not what agents show.** Drawings cannot run scripts or read files, and paths must be on a local drive.

**No permission checks** starts an agent that never asks, and Codex without its sandbox. It is off unless you choose it.

If you add another source of voice, such as a phone or a chat bot, allow only people you would let type in your terminal.

## Report a problem

Please report a vulnerability privately, through the repository's **Security** tab if it is enabled, and not in a public issue. Leave out API keys, conversation files and debug logs, which can hold private text.
