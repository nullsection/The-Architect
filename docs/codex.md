# Codex in The Architect (Windows)

How The Architect lists, shows, types into and talks to Codex sessions. Nothing is injected or hooked: it uses the interfaces Codex ships. Tested with Codex CLI 0.180.0, signed in with ChatGPT. The app-server protocol is marked experimental, so an update can change it.

## The background service

Codex terminals normally share one background app-server (the "daemon"), which owns every live conversation ("thread"). The Architect connects with `codex app-server proxy`, which carries a WebSocket over its stdin and stdout: send a normal HTTP upgrade request, then JSON messages, one per text frame. The same messages work as plain lines of JSON with `codex app-server --listen stdio://`, which is a separate, private server.

Every connection starts with an `initialize` request (`capabilities.experimentalApi: true`), then an `initialized` notification. To see all types:

```
codex app-server generate-ts --experimental --out <folder>
```

The code is in `crates/architect/src/codex.rs`.

### Messages The Architect sends

Requests are `{"id": 1, "method": "...", "params": {...}}`, answered by `{"id": 1, "result": ...}` or `{"id": 1, "error": {"message": "..."}}`. Anything with a `method` in between is a notification. An answer must come within 5 s, or the connection is dropped and opened again.

| Method | Parameters | For |
|---|---|---|
| `initialize`, then the notification `initialized` | `clientInfo`, `capabilities: {experimentalApi: true}` | Every connection |
| `thread/loaded/list` | none | The ids of live conversations, in `data` |
| `thread/read` | `threadId`, `includeTurns: false` | One conversation's name, folder, status and parent |
| `thread/inject_items` | `threadId`, `items` | The briefing for new conversations |
| `config/mcpServer/reload` | none | **Reload** |
| `skills/list` | `cwds`, `forceReload: true` | **Reload** |
| `thread/turns/list` | `threadId`, `limit: 1`, `sortDirection: "desc"`, `itemsView: "summary"`, `deferImages: true` | The last answer, for [agents that work together](api.md#working-with-other-agents), without loading a whole conversation, which can be hundreds of megabytes **[tested]** |
| `account/rateLimits/read` | none | **Usage left**, on a connection of its own **[tested]** |

Only on the private server that transcribes speech:

| Method | Parameters | For |
|---|---|---|
| `config/read` | none | The names of MCP servers, to turn them off |
| `model/list` | none | A model that can hear |
| `thread/start` | `ephemeral`, `model`, `cwd`, `sandbox: "read-only"`, `approvalPolicy: "never"`, `environments: []`, `baseInstructions`, `config` | The transcriber |
| `turn/start` | `threadId`, `effort: "low"`, `environments: []`, `input` with text and audio | One utterance |

The text comes in the notification `item/completed` with an item of type `agentMessage`, and `turn/completed` ends it. Transcription may take 30 s.

If the service cannot be reached, The Architect tries again every 5 s and lists no Codex sessions meanwhile.

## Sessions and subagents

Once a second: `thread/loaded/list`, then `thread/read` for each id.

| Field | Used for |
|---|---|
| `status` | `active` is working, `active` with any `activeFlags` (`waitingOnApproval`, `waitingOnUserInput`) needs the user, `idle` is ready |
| `parentThreadId` | The tree. It is set only for subagents, which are threads themselves |
| `agentNickname`, `source.subAgent.thread_spawn.agent_path` | The subagent's label |
| `name`, else `preview` | The session's name |
| `ephemeral` | Codex's own helpers, such as the one that thinks up titles. Hidden |

`thread/list` did not fill in `parentThreadId`, so it is not used. Threads with an empty `preview` have never been used, and are listed only if they are open in The Architect.

## The terminal

The Architect starts `codex --no-alt-screen -c "tui.terminal_title=['thread-id']" --remote unix://` in a pseudoconsole.

- `--no-alt-screen` keeps earlier output in the terminal's history. Codex's default full-screen mode keeps none. A resumed conversation is printed in full again.
- The title setting makes the terminal announce which thread it shows, also after `/new` or `/resume`. Codex cuts the id short (`01900001-9f8b-7ac1-85f7-dd143...`), so it is matched by prefix.
- `--remote unix://` is needed because a setting on the command line otherwise makes Codex run its own private server, and the session would be missing from the list. It needs the service to be running, so **+ New** runs `codex app-server daemon start` first if it cannot connect.
- A session running elsewhere is opened with `resume <thread id>`. Both terminals then show the same live conversation. No console mirroring is needed, so this also works for Windows Terminal and keeps full colour.
- Closing a terminal does not stop the work: the service carries on.

## Voice

`thread/realtime/start` is Codex's live voice interface. With a ChatGPT login its `websocket` transport answers `realtime conversation requires API key auth`. Its `webrtc` transport was not tried.

Instead, The Architect transcribes the recording and types the text:

1. When a Codex session is selected, and again after each use, start a private `codex app-server --listen stdio://`, pick the first model in `model/list` whose `inputModalities` include `audio`, and start an `ephemeral` thread. It has instructions to transcribe only, a read-only sandbox, no approvals and `environments: []`, so it has no tools on this PC. Plugins, apps and each configured MCP server are turned off; an empty `mcp_servers` does not do that, because settings are merged. If the waiting server is over 10 minutes old, or fails at once, a new one is used.
2. On release, send one turn with `{"type": "audio", "url": "data:audio/wav;base64,…"}` at `low` effort. The recording is never written to disk by The Architect.
3. Remove control characters and line breaks from the answer, so it can only be text, and type it as a bracketed paste. Without that, Codex can take a quick Enter for a new line.
4. Wait for the prompt to change and hold still for 250 ms, check that no question is open, then press Enter.

A two-word phrase takes about 2 s after release. Starting the server only on the key press, with 8 MCP servers loading, took 5 s. Each one uses a little of the Codex allowance.

If Codex is in the middle of a task, it reads a message only at its next step, as with one typed by hand. The message can then scroll away quickly, so the app shows the words it sent beside the voice button.

## Checks

```
.\cargo run --release -p architect --example codex -- <folder> <phrase.wav> <word>
```

It covers typing, silence, dictation, a subagent, a second terminal on the same thread, and an approval question if your Codex settings ever ask. It deletes its conversation afterwards.

If something breaks after an update:

| Symptom | Look at |
|---|---|
| No Codex sessions listed | `codex app-server daemon start`, then `codex app-server proxy` and the `initialize` answer |
| Stuck on "Waiting for Codex's prompt" | The terminal title: is `thread-id` still a valid item? Is the thread in `thread/loaded/list`? |
| "None of your Codex models can hear audio" | `inputModalities` in `model/list` |
| "Codex did not take the text" | The `›` mark in `prompt.rs` |

## Not covered

- `codex exec` runs, and sessions in the Codex desktop app and editors, which use private servers. They are not listed.
- Starting the service from nothing: it was already running on the test PC.

## Ending and reloading a conversation [tested]

- Closing a terminal does not end its conversation. The service unloads it once no client has it open and it has been idle for 60 seconds (`thread_unload_delay_secs`). There is no call to unload it at once, so **Close** hides it until its status changes. The Architect's checks do not hold it back.
- The Architect remembers the conversations that were open in it, and offers unloaded ones under **Reopen**. Clicking one starts the service if needed, then `resume <thread id>`.
- `config/mcpServer/reload` makes loaded conversations use MCP servers added to `config.toml` since they started. `skills/list` with `forceReload` rereads the skills. **Reload** calls both. The first applies to every loaded conversation, not only the chosen one.

## Launch options [tested]

- `--dangerously-bypass-approvals-and-sandbox` works together with `--remote`: the conversation gets `approval_policy: never` and `danger-full-access`.
- `-c developer_instructions=...` does not reach the shared service. The Architect adds its briefing with `thread/inject_items`, as a developer message, as soon as a new conversation is listed. It is saved with the conversation.
