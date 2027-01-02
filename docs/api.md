# The Architect API

Agents and programs use this API to show and draw things in the Architect window, to get back what the user picks or asks, to follow what sessions do, and, if the user allows it, to start and message agents. This page covers connecting, every request, every MCP tool, and errors and limits. [display.md](display.md) covers what you can show, with an example of each type.

There are two ways in, with the same abilities:

| Way in | For | How |
|---|---|---|
| **HTTP** | Any program: Blender, Unity, scripts, build tools | JSON on `127.0.0.1`, with a key |
| **MCP** | Agents: Claude Code, Codex | `architect.exe --mcp`, a small helper that calls the HTTP API and adds which session the call came from |

The Architect knows nothing about particular programs. An item is a type, a title and any JSON.

Contents: [Quick start](#quick-start) · [Connect](#connect) · [Sessions](#sessions) · [HTTP reference](#http-reference) · [Events](#events) · [Working with other agents](#working-with-other-agents) · [Errors](#errors) · [MCP reference](#mcp-reference) · [Recipes](#recipes) · [Security](#security) · [Limits](#limits) · [Change the API](#change-the-api)

## Quick start

With The Architect open, in Python (nothing to install):

```python
import json, os, urllib.request

api = json.load(open(os.path.expandvars(r"%LOCALAPPDATA%\Architect\api.json")))

def call(method, path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(api["url"] + path, data, method=method,
                                     headers={"Authorization": "Bearer " + api["key"]})
    return json.load(urllib.request.urlopen(request))

job = call("POST", "/v1/items", {"type": "progress", "title": "Render", "data": {"value": 0, "status": "Starting"}})
call("PATCH", f"/v1/items/{job['id']}", {"data": {"value": 0.5, "status": "Frame 15 of 30"}})
call("POST", "/v1/items", {"type": "image", "title": "Kitchen", "key": "kitchen", "source": "Blender",
                           "data": {"path": "D:/renders/kitchen.png"}})
```

In PowerShell:

```powershell
$api = Get-Content "$env:LOCALAPPDATA\Architect\api.json" -Raw | ConvertFrom-Json
$headers = @{ Authorization = "Bearer $($api.key)" }
$item = @{ type = 'text'; title = 'Hello'; data = @{ text = 'From PowerShell' } } | ConvertTo-Json -Depth 20
$bytes = [Text.Encoding]::UTF8.GetBytes($item)   # Windows PowerShell would otherwise damage accents
Invoke-RestMethod "$($api.url)/v1/items" -Method Post -Headers $headers -Body $bytes -ContentType 'application/json'
```

## Connect

### A program

While a window is open, `%LOCALAPPDATA%\Architect\api.json` says how to reach it:

```json
{"url": "http://127.0.0.1:47800", "key": "<64 hexadecimal digits>"}
```

- Send `Authorization: Bearer <key>` with every request, including `GET /v1`.
- **Read `url` from the file; do not hard-code the port.** It is 47800 unless another program has that one, and then any free port.
- The key is made on first use and kept, so programs can go on using it. To get a new one, close The Architect and delete the file.
- The file stays when The Architect closes. A refused connection means that no window is open.
- Treat the key like a password: do not print it, log it or commit it.
- Do not send an `Origin` header. Requests that have one are taken for a web page and refused.

`ARCHITECT_API_FILE` names another file to use instead. Set it for The Architect and for the MCP helper alike. It is meant for tests.

### An agent

`tools\setup.ps1 -Mcp` runs these for you:

```
claude mcp add --scope user architect -- C:\path\to\architect.exe --mcp
codex mcp add architect -- C:\path\to\architect.exe --mcp
```

Sessions started afterwards have the tools. For running ones, right-click the session and choose **Reload**. Both settings hold the full path of `architect.exe`, so remove the entry and run these again if it moves.

Agents started from The Architect are also told what the display can do, when to use what, and to look at what they drew. That text is [`briefing.md`](../crates/architect/src/briefing.md).

### Several windows

One Architect window serves the API at a time. The others say "Another Architect window is receiving items". When the serving window closes, another takes over within a few seconds, without the earlier items.

## Sessions

An item can belong to an agent's session. Then it appears beside that session's terminal, and the user's notes about it are typed into that session. Items without one appear under **All**.

Name the session by the agent's own id. A script started by an agent finds it in its environment:

| Agent | Variable |
|---|---|
| Claude Code | `CLAUDE_CODE_SESSION_ID` |
| Codex | `CODEX_THREAD_ID` |

`GET /v1/sessions` lists the ids of all running sessions. The MCP helper finds the session by itself.

`session` can also be a list of ids. The first one that is running is used. If none is, the item keeps the first id and is listed under **All** until such a session appears.

An item stays with its session when `/clear` gives Claude a new id.

## HTTP reference

Requests and answers are JSON in UTF-8. `Content-Type` is only looked at to recognise pictures. Times are in milliseconds since 1970.

| Request | Does |
|---|---|
| [`GET /v1`](#get-v1) | Version and item types |
| [`GET /v1/sessions`](#get-v1sessions) | Running agents |
| [`POST /v1/items`](#post-v1items) | Shows an item |
| [`GET /v1/items`](#get-v1items) | Lists items |
| [`GET /v1/items/{id}`](#get-v1itemsid) | Reads one item |
| [`GET /v1/items/{id}/picture`](#get-v1itemsidpicture) | How a picture looks on the display |
| [`PATCH /v1/items/{id}`](#patch-v1itemsid) | Changes an item |
| [`DELETE /v1/items/{id}`](#delete-v1itemsid) | Removes an item |
| [`GET /v1/events`](#events) | What the user did, and what sessions did |
| [`GET /v1/usage`](#get-v1usage) | How much of the agents' limits is used |
| [`/v1/themes`](#themes) | Lists, reads, makes, chooses and removes themes |
| [`POST /v1/sessions`](#post-v1sessions) | Starts an agent, if allowed |
| [`POST /v1/sessions/{id}/messages`](#post-v1sessionsidmessages) | Writes to an agent, if allowed |
| [`GET /v1/sessions/{id}/answer`](#get-v1sessionsidanswer) | Reads its answer, if allowed |
| [`/v1/sessions/{id}/call`](#voice-calls) | A voice call with Claude: bytes of sound in and out, if allowed |

### `GET /v1`

```json
{"name": "The Architect", "version": "0.1.0",
 "looks": ["window", "paper", "dos"],
 "types": [{"type": "image", "about": "A render, screenshot or photo. ...", "data": "{\"path\": \"C:/full/path.png\"} or ..."}],
 "other_types": "Any other type is accepted and shown as its \"text\", or its data."}
```

`about` and `data` are written for people and agents to read. `data` shows the fields by example; it is not a JSON schema.

### `GET /v1/sessions`

```json
{"sessions": [{"agent": "Claude", "session": "01900000-aaaa-7000-8000-000000000001", "name": "Fix the login page",
               "folder": "C:\\work\\shop", "status": "busy"}]}
```

| Field | Meaning |
|---|---|
| `agent` | `Claude` or `Codex` |
| `session` | The id to use in an item's `session` |
| `name` | The agent's own name for the session, or null. Names given in The Architect are not included |
| `folder` | Where it runs |
| `status` | `idle`, `busy` (working) or `waiting` (has a question or permission prompt open). Codex can also give `error`. It comes from the agent, so allow for other values and null |

It lists every session The Architect can see, also those not open in it. It is refreshed once a second.

### `GET /v1/usage`

```json
{"claude": [{"name": "5 h", "used": 9.0, "resets_at": 1798733400, "seen": 1798718369236},
            {"name": "week", "used": 22.0, "resets_at": 1799211600, "seen": 1798718369236}],
 "codex": [{"name": "week", "used": 87.0, "resets_at": 1799203532, "seen": 1798718362964}]}
```

`used` is in percent. `resets_at` is in **seconds** since 1970, or 0 if unknown; `seen` is when The Architect learned it, in milliseconds. A period that is over is left out until there is news, so a list can be empty. [Where the numbers come from](architecture.md#usage).

### Themes

| Request | Does |
|---|---|
| `GET /v1/themes` | Lists all themes |
| `GET /v1/themes?name=Nebula` | One theme, in the form that `POST` takes |
| `POST /v1/themes` | Makes a theme, changes one of the user's, or chooses one |
| `DELETE /v1/themes?name=Embers` | Removes one of the user's. Those that come with The Architect cannot be changed or removed |

The list also has the theme in use, the folder of the user's own, and what is wrong with any that cannot be used:

```json
{"current": "Nebula", "folder": "C:\\...\\Architect\\themes", "problems": [],
 "themes": [{"name": "Nebula", "group": "Environmental", "light": false, "moves": true}]}
```

| Field of a theme | Meaning |
|---|---|
| `group` | Its heading in Settings. For the user's own, what [`category.txt`](themes.md#files) says, or `Yours`. That file is the only way to set it |
| `light` | Has a light background |
| `moves` | Draws its own background |

One theme has `name`, `background`, `foreground`, `selection`, all 16 `colors`, and `shader`, which is null if it has none. Send that back under another name to start a theme from it.

| Field of `POST` | Meaning |
|---|---|
| `name` | **Required.** With nothing else but `select`, any theme. Otherwise a new one or one of the user's |
| `background`, `foreground` | Colours such as `"#05060f"`. Required for a new theme |
| `selection`, `colors` | Optional. See [the fields](themes.md#files) |
| `shader` | WGSL that [draws the background](themes.md#backgrounds-that-move). `null` removes it |
| `select` | `true` also switches the window to it |

The answer is `{"name": "Embers", "selected": true}`, where `selected` says whether the window now uses it. `DELETE` answers `{"removed": "Embers"}`. An unknown name is a 404.

Parts you leave out of an existing theme stay as they are. Everything is checked first, so a mistake changes nothing. [An example](themes.md#over-the-api).

### `POST /v1/items`

| Field | Type | Meaning |
|---|---|---|
| `type` | text, 1 to 60 characters | **Required.** [One that The Architect draws](display.md#types), or any name of your own |
| `data` | any JSON, up to 8 MB | The type's fields. Required by the types that The Architect draws |
| `title` | text | Shown in the list, and quoted to the agent with a note |
| `text` | text | What to show for a type that The Architect does not know. Without it, `data` is shown |
| `key` | text | Your own name for the item. Showing the same key again replaces it, as below |
| `source` | text | The program it came from. Shown in the list |
| `session` | text, or a list of texts | See [Sessions](#sessions) |
| `look` | `window`, `paper` or `dos` | How the display looks with this item, unless the user chose a look. See [Looks](display.md#looks) |

Any other field is an error, so that a misspelled one is noticed. The same goes for what follows the `?` in an address. Fields inside `data` are not checked this way: unknown ones are kept and ignored.

The answer has the item's number, its revision, and the session it was given to, if any:

```json
{"id": 1798699104700, "revision": 1, "session": null}
```

**Keys.** If an item has the same `key`, `session` and `source`, also after `/clear`, the new one takes its place: same `id`, `revision` one higher, everything else new. It moves to the top of the list. The user keeps their zoom and position. This suits live previews, because the sender need not remember an id.

**A picture as the body.** With a `Content-Type` that starts with `image/`, the body is the picture itself, and `title`, `key`, `source`, `look` and `session` (one id) go in the query. This avoids base64 and files:

```python
picture = open("D:/renders/kitchen.png", "rb").read()
request = urllib.request.Request(api["url"] + "/v1/items?title=Kitchen&key=kitchen&source=Blender", picture,
                                 headers={"Authorization": "Bearer " + api["key"], "Content-Type": "image/png"})
print(json.load(urllib.request.urlopen(request)))
```

**Files are read once**, when the item arrives. An item goes on showing that version. Send it again to show a newer one.

### `GET /v1/items`

Lists items, newest first, without `data`, `text` or pictures. `?session=<id>` keeps only those of one session, including ones from before its last `/clear`.

```json
{"items": [{"id": 1798699104700, "type": "image", "title": "Kitchen", "key": "kitchen", "source": "Blender",
            "session": null, "revision": 3, "updated": 1798699105900}]}
```

### `GET /v1/items/{id}`

The whole item: the fields above, plus `data`, `text` and `look`. Pictures are not in it, see below. `data` includes what The Architect added, such as an image's `width` and `height`; see [display.md](display.md#types).

### `GET /v1/items/{id}/picture`

An `image`, `drawing` or `pixels` item as the display shows it: a PNG, on the ground of the user's theme, so that an agent can check its own work. Other types answer 400.

| Query | Default | Meaning |
|---|---|---|
| `size` | 1024 | The longest side, 64 to 4096 pixels. Small pictures are enlarged to at most 512, with sharp pixels |
| `look` | as the user sees it | `window`, `paper` or `dos`. Without it, the look that the user chose, or else the item's |

```python
made = call("POST", "/v1/items", {"type": "pixels", "title": "Spark", "data": {"width": 8, "height": 8, "background": "navy"}})
call("PATCH", f"/v1/items/{made['id']}", {"data": {"set": [[3, 3, 2, 2, "gold"]]}})
request = urllib.request.Request(f"{api['url']}/v1/items/{made['id']}/picture", headers={"Authorization": "Bearer " + api["key"]})
png = urllib.request.urlopen(request).read()
```

### `PATCH /v1/items/{id}`

Changes `title`, `text`, `look` or `data`. Other fields cannot be changed. The answer is the same as for `POST`.

`data` is merged into the present data as [RFC 7396](https://www.rfc-editor.org/rfc/rfc7396) describes:

| Present | Sent | Result |
|---|---|---|
| `{"value": 0.1, "status": "go"}` | `{"value": 0.5}` | `{"value": 0.5, "status": "go"}` |
| `{"value": 0.5, "status": "go"}` | `{"status": null}` | `{"value": 0.5}` |
| `{"rows": [[1], [2]]}` | `{"rows": [[3]]}` | `{"rows": [[3]]}`: lists are replaced, not joined |

- The result must still be valid for the type, or nothing changes. An image's `width` and `height` are measured and cannot be set.
- An image's file is read again only if `data` names a `path` or `base64`. Code panes with a `path` are read again on any change of `data`.
- Pixels are painted on top of the present picture by `set`. See [`pixels`](display.md#pixels).
- The item keeps its place in the list. If the user has not chosen an item, they see the newest one, so use a `key` if a change should bring it to the front.
- To turn a web page's `url` into `html`, send the other one as null.

### `DELETE /v1/items/{id}`

Answers `{"removed": <id>}`. The item's earlier events stay.

## Events

When the user picks a part of an item and writes a note, that is an event. So is what happens to a session. `GET /v1/events` returns them, oldest first.

| Query | Default | Meaning |
|---|---|---|
| `after` | 0 | Only events with a higher `seq` |
| `wait` | 0 | If there are none, wait up to this many seconds for one, at most 60 |
| `session` | all | One session id, or several with commas between them. Events from before its last `/clear` are included |
| `types` | `note` | The types of event, with commas between them |

| Type | When |
|---|---|
| `note` | The user wrote about an item |
| `started` | A session began. Resumed Codex conversations do not count |
| `finished` | An agent stopped working, or was stopped |
| `needs_you` | An agent opened a question or a permission prompt |

```json
{"events": [{"seq": 1798699104737, "type": "note", "item": 1798699104700, "title": "Call tree", "key": null,
             "session": "01900000-aaaa-7000-8000-000000000001",
             "target": {"node": "FUN_1400", "label": "", "detail": ""},
             "note": "What calls this?", "picture": null, "delivered": true}],
 "last": 1798699104737}
```

| Field | Meaning |
|---|---|
| `seq` | The event's number. Numbers only go up, also after a restart |
| `type` | See above |
| `item`, `title`, `key`, `session` | The item the note is about. For a session's events, `title` is its name and `item` is null |
| `target` | The part that was picked, or null for the whole item. [Its fields depend on the type](display.md#what-the-user-picks). For a session's events, its `agent` and `folder` |
| `note` | What the user wrote |
| `picture` | The path of a PNG of the marked area, for images, drawings and marked-up web pages |
| `delivered` | The note was also typed into the agent's session |

To follow events, pass `last` back as `after`. The connection is held open, so there is no delay and no need to poll quickly:

```python
last = 0
while True:
    news = call("GET", f"/v1/events?after={last}&wait=30")
    last = news["last"]
    for event in news["events"]:
        print(event["title"], event["target"], event["note"])
```

`after=0` starts with every event still kept, up to 1,000. A program that shows items should use the client's own timeout above `wait`, and ignore events whose `item` or `key` it does not know.

### How a note reaches the agent

If the item's session is open in The Architect, the note is typed into it as one message:

```
[The Architect] About "Kitchen" (item 1798699104700), area 120×80 at 300,200: too dark here (marked area: C:\...\marked-1798699104730.png)
```

It is not typed if the agent has a question open, or if the prompt already holds text. Then `delivered` is false, the user is told, and the agent can fetch the note with `get_feedback`.

### Follow the sessions

This prints a line whenever an agent finishes or needs the user, for every session The Architect can see:

```python
news = call("GET", "/v1/events?types=finished,needs_you&wait=1")
for event in news["events"]:
    print(event["type"], event["target"]["agent"], event["title"], event["target"]["folder"])
```

Statuses are read once a second, so an event can be that late. A Codex answer that takes less than that can be missed.

## Working with other agents

An agent or a program can start another agent, give it work and read its answer. For example, Claude can have Codex review its changes. **This is off until the user turns it on**: ⚙ Settings, **Let agents start and message other agents**. Until then these requests answer 403.

### `POST /v1/sessions`

```
POST /v1/sessions
{"agent": "codex", "folder": "D:/work/shop", "message": "Review the uncommitted changes. List real bugs only."}

{"session": "01900000-aaaa-7000-8000-000000000002"}
```

| Field | Meaning |
|---|---|
| `agent` | **Required.** `claude` or `codex` |
| `folder` | **Required.** Where it works: a full path on this PC |
| `message` | Its first message. Without one it only starts |
| `from` | The session that asks: an id, or a list to try in order. The new session is then listed below that one, and is told who wrote to it |

- It answers once the agent has started and has the message, or after 35 seconds with an error, for example because the agent asks whether to trust the folder.
- The new session is a normal one that the user can watch, type into and close. It does not take the place of the one they are looking at.
- It starts with or without permission checks, **as the user set for new sessions**. A request cannot choose this.
- At most 8 sessions that were started this way can be open at once.

### `POST /v1/sessions/{id}/messages`

`{"text": "...", "from": "..."}` types a message into a session that is open in The Architect and sends it. The answer is `{"sent": "<id>"}`. `text` can have several lines, up to 100,000 bytes.

- The agent sees `[The Architect] A message from Claude, another agent, in the session "Fix the login page". The user did not write it.` before the text, so that it does not take it for the user's own words. This also keeps `/` and `!` at the start from being commands. The sender's name is only as reliable as `from`.
- Nothing is typed if the agent has a question open or if there is unsent text in the prompt. That is a 409.
- A busy agent reads the message at its next step.

### `GET /v1/sessions/{id}/answer`

`{"session": "...", "status": "idle", "answer": "..."}`. `answer` is the agent's last message, once it has finished with the last message sent through this API. If none was sent, it is the last thing the agent said.

`?wait=<seconds>`, up to 60, waits for it. If `answer` is still null, look at `status`:

| `status` | Meaning |
|---|---|
| `busy` | Still working. Ask again |
| `waiting` | It asks the user something. Only they can answer |
| `idle` | It ended without an answer, for example because the user stopped it |

A program that has Codex review a folder, once this is allowed:

```
job = call("POST", "/v1/sessions", {"agent": "codex", "folder": "D:/work/shop", "message": "Review the uncommitted changes."})
answer = None
while answer is None:
    news = call("GET", f"/v1/sessions/{job['session']}/answer?wait=50")
    answer = news["answer"]
    if answer is None and news["status"] == "idle":
        break
```

## Voice calls

`/v1/sessions/{id}/call` connects a program to a spoken call with Claude. The program is then its microphone and speaker. **This is off until the user turns it on**: ⚙ Settings, **Let other programs carry voice calls**. Until then these requests answer 403.

| Request | Does |
|---|---|
| `GET`, as a WebSocket | Starts a call if there is none, and carries its sound |
| `POST` | Only starts a call, with the PC's microphone and speaker until a program connects. `{"started": false}` if there was one |
| `DELETE` | Hangs up. `{"ended": true}` |

- Binary messages in both directions are raw PCM: **48 kHz, mono, signed 16 bits, little-endian**. Send up to 19,200 bytes in one, at the speed of speech.
- The key goes in the `Authorization` header here too. Browsers cannot connect.
- If the WebSocket closes without `DELETE`, the call waits 30 s for another connection and ends. If the user turns the setting off, it ends at once.
- Only for Claude sessions that are open in The Architect. Nothing is typed while a question is open or text is in the prompt: 409.
- There is no MCP tool for this.

[voice-calls.md](voice-calls.md) has an example, and how it works.

## Errors

An error answer is `{"error": "<what is wrong>"}`, written so that it can be shown to the user or an agent.

| Status | Why | What to do |
|---|---|---|
| 400 | The JSON, a field, the address or the data is not valid, or a file cannot be read | Fix it; `error` names the field or file |
| 401 | The key is missing or wrong | Read `api.json` again |
| 403 | The user has not allowed [working with other agents](#working-with-other-agents) | Ask them. Do not look for a way around it |
| 403 | The user has not allowed [programs to carry calls](#voice-calls) | The same |
| 403 | There is an `Origin` header, or the host is not `127.0.0.1` or `localhost` with the right port | Call the address in `api.json` directly |
| 404 | The session is not running, or to write to it, not open in this window | See `GET /v1/sessions` |
| 404 | No such theme | See `GET /v1/themes` |
| 404 | No such item, or no such address | The item was removed, dropped as the oldest, or belonged to an earlier window. Show it again |
| 409 | The item changed while this change was being prepared | Send it again |
| 409 | An agent did not start, or cannot be written to now | `error` says why |
| 409 | No call, it did not start or end, or another program carries it | `error` says why |
| 503 | The window did not answer within 20 seconds | Try again |
| 405 | The address does not take this method | The `Allow` header says which it takes |
| 413 | The body is over about 85 MB | Send a smaller file |

Every refusal has this form. Only a large body that is refused can end in a closed connection instead of an answer.

## MCP reference

`architect.exe --mcp` speaks MCP over its standard input and output. The agent starts one per session. It keeps nothing itself except the number of the last event it has seen.

| Tool | Arguments (**required**) | Returns |
|---|---|---|
| `show` | **`type`**, **`title`**, **`data`**, `text`, `key`, `source`, `look` | `id`, `revision`, `session` |
| `show_page` | **`title`**, then `url` or `html`; `key`, `source`, `look` | The same |
| `update` | **`id`**, `title`, `data`, `text`, `look` | The same |
| `see` | **`id`**, `size` | [The picture](#get-v1itemsidpicture), which the agent can look at |
| `remove` | **`id`** | `removed` |
| `get_feedback` | `wait_seconds`, 0 to 45 | `feedback`: a list of [events](#events) |
| `list_agents` | | `sessions`, as [`GET /v1/sessions`](#get-v1sessions) |
| `start_agent` | **`agent`**, **`folder`**, **`message`** | `session` |
| `message_agent` | **`session`**, **`text`** | `sent` |
| `get_answer` | **`session`**, `wait_seconds`, 0 to 45, which is the default | [`status`, `answer`](#get-v1sessionsidanswer) |
| `get_themes` | `name` | [The list, or one theme](#themes), and as `shaders_can_use` the code that is added to every shader |
| `set_theme` | **`name`**, `background`, `foreground`, `selection`, `colors`, `shader` | `name`, `selected`. It always switches to the theme |

- Results are JSON as text, apart from `see`. A failure is a tool error with the same words as over HTTP.
- `data` can also be given as the text of a JSON object, as some agents do.
- `show` does not take the type `web`, and `update` does not change a page's `url` or `html`. Only `show_page` can make The Architect open an address, so that agents can ask before that tool alone.
- `get_feedback` returns only events from after the helper started that it has not returned before, and leaves out notes that were already typed into the session. If the helper cannot tell which session it is in, it returns only notes about items without one.
- If no window is open, tools answer "The Architect is not open, so this did nothing. Carry on without it."
- `start_agent`, `message_agent` and `get_answer` fail until the user [allows them](#working-with-other-agents). The helper fills in `from`.

The tools state what they can affect:

| Tool | Read-only | Destructive | Reaches the internet |
|---|---|---|---|
| `show`, `update` | no | no | no |
| `show_page` | no | no | yes |
| `remove`, `set_theme` | no | yes | no |
| `see`, `get_feedback`, `list_agents`, `get_answer`, `get_themes` | yes | no | no |
| `start_agent`, `message_agent` | no | yes | yes |

Codex uses these to decide when to ask, so with its usual settings it may ask before `show_page`, `remove`, `set_theme`, `start_agent` and `message_agent`. `set_theme` is marked because it can replace a theme the user made. The last two are marked for the most they could do, because another agent can do whatever the user lets it.

**How the helper finds its session [tested]**, with Claude Code 2.1.358 and Codex 0.180.0 (`codex exec` and the shared service). Neither is documented.

- Codex sends `threadId` in each call's `_meta`. Its `x-codex-turn-metadata` is tried as well, so a subagent's items go to its parent session.
- For Claude, the helper goes up through its parent processes to the first that is a known session, and looks up that session's present id. If there is none, it uses `CLAUDE_CODE_SESSION_ID`.

### Try the helper by hand

One JSON message per line on standard input:

```
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"show","arguments":{"type":"text","title":"Hi","data":{"text":"Hello"}}}}
```

## Recipes

These use `call` from the [quick start](#quick-start).

**A live preview.** Show the same key again for each frame:

```python
for frame in range(3):
    call("POST", "/v1/items", {"type": "image", "title": f"Frame {frame}", "key": "preview", "source": "Blender",
                               "data": {"path": "D:/renders/kitchen.png"}})
```

**An item beside the session that runs the script:**

```python
session = os.environ.get("CLAUDE_CODE_SESSION_ID") or os.environ.get("CODEX_THREAD_ID")
call("POST", "/v1/items", {"type": "table", "title": "Slowest tests", "session": session,
                           "data": {"columns": ["Test", "Seconds"], "rows": [["login", 4.2], ["search", 1.7]]}})
```

**Ask the user something and wait.** Start from the item's id: numbers of items and events come from one series, so every event about the item is higher.

```python
ask = call("POST", "/v1/items", {"type": "text", "title": "Which one?", "data": {"text": "Write A or B below."}})
answer = call("GET", f"/v1/events?after={ask['id']}&wait=1")   # up to 60 seconds; repeat to wait longer
mine = [event["note"] for event in answer["events"] if event["item"] == ask["id"]]
```

**Use it only if The Architect is open,** so that a script also works without it:

```python
def show(**item):
    try:
        return call("POST", "/v1/items", item)
    except (OSError, ValueError):   # no api.json, no window, or refused
        return None

show(type="text", title="Done", data={"text": "The build finished."})
```

## Security

- **This PC only.** It listens on `127.0.0.1`, and every request needs the key.
- **No web pages.** Requests with an `Origin` header or another host name are refused, which also stops DNS rebinding.
- **Local files only.** Paths must be full and on a drive letter. Opening `\\server\share` would send the user's Windows sign-in to that server.
- **Nothing is run,** apart from a theme's background, which the graphics card runs and which cannot reach files or the network. Drawings cannot run scripts or read files. Files are never opened, only shown in their folder.
- **Web addresses** must be `http` or `https` and may not have a user name before the site, as `https://bank.example@evil.example` does. [More about pages](display.md#web).

What it does not protect against: any program running as you can read the key and use the API. Once you let agents start and message agents, such a program can give your agents orders as well. The same goes for programs that carry voice calls, and during a call any program running as you can open its pipe without the key. It could already do as much to your files itself, but an agent may be signed in to more. On a PC that several people are signed in to, a program of another user could take the port before The Architect does, and a request sent there would show it the key.

## Limits

| What | Limit |
|---|---|
| Items | 500, and 512 MB with their data and pictures; the oldest are dropped |
| Events | 1,000 |
| `data` | 8 MB as JSON, without pictures |
| A file named by `path` | 64 MB. A `file` item can be any size, as it is not read |
| A request's body | About 85 MB |
| A picture | 16,384 pixels each way |
| Pixels | 4,096 each way, 4 million in all |
| A graph | 2,000 boxes and 10,000 arrows |
| `wait` | 60 seconds over HTTP, 45 in the MCP tools |
| A message to an agent | 100,000 bytes |
| Themes of the user | 200, each with a shader of up to 64 KB |

Items and events are kept in memory only. They are gone when the window closes.

Not possible through the API yet: dictating into a session's prompt, closing a session, and answering an agent's question. For dictation from other sources, see [voice-injection.md](voice-injection.md#adding-another-voice-source).

## Change the API

| Part | File in `crates/architect/src` |
|---|---|
| The server, the key, who is refused | `api/mod.rs`, `api/access.rs`, `api/guard.rs` |
| The requests | `api/items.rs`, `api/events.rs`, `api/agents.rs`, `api/themes.rs` |
| Items, events, types and their checks | `board.rs` |
| Starting and messaging agents | `control.rs`, `app/direct.rs` |
| MCP tools | `mcp.rs` |
| Themes | `theme_files.rs`, `scene.rs`, `backdrop.rs` |
| Drawing, and what the user picks | `panel.rs`, `picture.rs`, `web.rs` |

[Adding a type](display.md#add-a-type) needs no change to the API. `python tests\docs.py` runs the examples on this page and in display.md against a real window, so run it after changing either.
