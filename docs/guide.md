# Using The Architect

Everything the window does. To install it, see [INSTALL.md](../INSTALL.md).

- **+ New** starts Claude or Codex in a folder you choose. **Claude chat** and **Codex chat** start one without choosing a folder, for anything that is not about a project. Right-click a session to rename or close it.
- Sessions follow your own Claude and Codex permission settings. **+ New** can also start one with **no permission checks** (`--dangerously-skip-permissions` for Claude; `--yolo` for Codex, which also turns off its sandbox). It is marked **No checks** in the list and keeps that mode when reloaded. Settings can make this the usual way to start.
- Chats share one folder, `%LOCALAPPDATA%\Architect\Chat`, because an agent always needs one. Each agent may ask once whether you trust it. Files that a chat makes without being told where are there too. Chats use your usual setting for permission checks.
- Agents started here are told that they run in The Architect and what its display can do. The text is `crates/architect/src/briefing.md`. After an update, **Reload** gives a running session the new tools.
- **When an agent finishes or needs you**, and you are not looking at it, a button at the top of the list counts it. Click it or press **F8** to go to the next one, questions first. If The Architect is not in front, Windows shows a notification too; click that to go there. Settings can turn notifications off. If F8 is your voice key, only the button works.
- **Changes** shows what is not committed in the session's folder: added lines in green, removed ones in red, new files included. Click a line, or Shift+click a second one, write what to fix and send it to the agent. The view is brought up to date when the agent finishes. It shows all changes in the repository, whoever made them.
- **Usage left** is at the bottom of the list: how much of your Claude and Codex limits remains, for each period. Point at one to see when it starts again. Claude's comes from sessions started here, after their first answer. If you have a [status line](https://code.claude.com/docs/en/statusline) of your own, The Architect leaves it alone; to have the numbers as well, let your script pass its input on to `architect.exe --status`.
- **Agents can work with each other** if you turn on **Let agents start and message other agents** in Settings. Then ask, for example, "have Codex review your changes". The new session appears below the one that asked, and you can watch it, type into it and close it. It uses your allowance, and follows your setting for permission checks. You are not notified when such a session finishes, as the agent that asked gets its answer, but you are if it needs you. See [the API](api.md#working-with-other-agents).
- **Hold to talk**, or hold **F9** (the default voice key) while the window is focused. Release, and your words are sent once they are transcribed: in under a second for Claude, and in about 2 seconds for Codex, where each one uses a little of your allowance. The words that were sent are shown beside the button. A busy agent reads them at its next step. Untick **Send on release** to check the text first, then press **Send** or Enter. Anything already typed in the prompt is sent with it.
- **Call** starts a spoken conversation with the selected Claude session, through the chosen microphone and the default speaker. The microphone stays open until you press **Hang up**. What was said appears in the terminal. With **Let other programs carry voice calls** in Settings, a program can take the call instead, for example from a phone. See [voice calls](voice-calls.md).
- **The list is sorted by agent**: Claude, then Codex, each with its number of sessions. The dot shows the state: green is ready, amber is working, red needs you. Point at a session for its state in words and its folder's path. Your open sessions, **Running elsewhere** and **Reopen** each have both.
- **The list is a tree.** Subagents appear below the session or agent that started them, amber while they work. Finished ones fold into a count you can click. A Claude session that another Claude session starts appears below that one. Click an agent to open its session.
- **Renaming** works on every session in the list. The name is shown only in The Architect. It is kept after a restart and when the conversation is resumed; clear it to go back to the agent's own name.
- **⚙ Settings** changes the voice key and the theme (48 of them, 12 of which move). **Moving backgrounds** turns the motion off, and **Your themes** opens the folder for [your own](themes.md), which can have [headings of their own](themes.md#files); you can also ask an agent to make one. The voice key can be a key that types nothing, such as F7, Pause or Right Ctrl, or a combination with Ctrl or Alt.
- Talking and **Send** are blocked while the agent has a question or permission prompt open.
- **Display** shows what agents and programs send: images, drawings, pixel art, code, tables, graphs, progress and live web pages. Agents started here know how to draw on it, so just ask: "draw me how this works", "show the call tree", "make a pixel art dragon", "make a 3D solar system I can turn". **Full screen** gives it the terminal's place until you press Esc or the button again. **Look** makes it like e-ink paper or a DOS screen. Pick a part of it and write a note to ask the agent about it. See [the API](api.md).
- **Scroll back** with the bar on the right, the mouse wheel, or Shift+PageUp and Shift+PageDown. Shift+End, or typing, returns to the latest output.
- Drag to select text. Copy and paste with Ctrl+C and Ctrl+V, Ctrl+Shift+C and Ctrl+Shift+V, or a right-click. With nothing selected, Ctrl+C goes to the agent.
- **Running elsewhere** lists sessions in other windows. Click one to see it, type into it and talk to it. Both windows stay in sync.
- **Sessions run until you close them.** Quitting The Architect stops nothing: Claude works on in the background, Codex in its own service, and both are back when you open The Architect again. After a restart of the PC, the conversations that were open are resumed. Others you had open are listed under **Reopen** (the last 20): click one to continue, right-click to remove it.
- **Right-click a session** to rename it, or to:
  - **Reload** it, so it picks up new skills and MCP servers. Codex does this in place. Claude exits and continues the same conversation in a new process; one from another window moves into The Architect, without the options it was started with.
  - **Disconnect** it: The Architect stops showing it, and the agent keeps running.
  - **Close** it. Claude exits, also in another window. A Codex session leaves the list until it is used again. The conversation is kept by its agent.
- Closing a Codex session here only disconnects it: Codex works on in its background service. Closing a Claude session started here stops it, after asking.
- Talking to Claude in another window needs Claude's voice mode. If it is off, **Turn on voice** types `/voice hold` into the session, which Claude saves for all your sessions.
- Once you have talked to a Claude session through The Architect, holding Space in its own window no longer uses your microphone until you restart that session.

The microphone is open only while you hold the button or key, or are on a call. For a Claude session, Claude's own voice feature sends the audio to Anthropic for transcription. For a Codex session, Codex sends it to OpenAI.

## Starting it

Arguments open sessions at startup: a folder starts Claude there, and a number connects to the running Claude with that process id. `--fresh` opens the window without the sessions from last time.

## Limits

- Tested with Claude Code 2.1.358 and Codex CLI 0.180.0 on Windows 11 x64. An update to either can break things; [voice-injection.md](voice-injection.md), [voice-calls.md](voice-calls.md) and [codex.md](codex.md) say what to check.
- In a Claude session in another window, output from before you connected is rebuilt from Claude's saved conversation, up to 5,000 lines. It is simplified: long tool output is cut to 4 lines. Very fast output can skip lines; disconnect and click the session again to reload it.
- Claude sessions in other windows show 16 colours, at the size of their own window. Tested in a standard console window, not in Windows Terminal or VS Code.
- For Claude, the tree reads the files it writes for each subagent and Windows' record of which process started which; nothing is added to the sessions. A session started through a command that has already exited, such as `timeout` in Git Bash, is listed on its own.
- Moving backgrounds need a graphics card. They slow down by themselves on a weak one, see [Load](themes.md#backgrounds-that-move). Not tested on a slow computer yet.
- `codex exec` runs, and sessions in the Codex desktop app or an editor, are not listed.
