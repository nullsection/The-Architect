# The display

The display is the part of the Architect window beside the terminal. Agents and programs put items on it through [the API](api.md); the user looks, picks a part and writes back. How it works inside, and ideas for what to make with it, are in [display-engine.md](display-engine.md). This page describes what the user sees, each type of item with its fields and an example, and what comes back.

Contents: [For the user](#for-the-user) · [Looks](#looks) · [Types](#types) · [What the user picks](#what-the-user-picks) · [Choosing a type](#choosing-a-type) · [For agents: draw, look, fix](#for-agents-draw-look-fix) · [Add a type](#add-a-type)

## For the user

- **Display** shows or hides it. It shares the window with the terminal; **Full screen** gives it the terminal's place until you press Esc or the button again.
- **This session** lists what belongs to the selected session. **All** lists everything, including items from scripts that named no session.
- The newest item is shown until you choose another one. Choose the newest again to go back to following.
- Pick a part, write a note at the bottom and press Enter or **Send**. With nothing picked, the note is about the whole item. **✕** drops the choice.
- The note is typed into the agent's session. If that cannot be done now, because the agent has a question open or you have text in the prompt, the display says so and keeps the note for the agent to fetch.

## Looks

![A drawing, pixel art and a ray-traced picture: like the window, as e-ink paper, and in DOS](images/looks.jpg)

**Look** at the top of the display changes how everything on it is drawn:

| Look | `look` | Is |
|---|---|---|
| Automatic | | What the sender asked for, otherwise like the window |
| Like the window | `window` | The colours of your theme |
| E-ink paper | `paper` | Shades of grey on a pale ground, with a book's letters. Pictures get the fine grain of an e-reader |
| DOS | `dos` | Text mode in 16 colours. Lines become box characters, photos are made of letters |

Coloured text and graphs follow too. This is e-ink paper, then DOS, with pixels, a drawing, a graph and coloured text:

![E-ink paper: a flying saucer, a moon rocket, a call graph and coloured characters in shades of grey](images/look-paper.jpg)

![DOS: the same four in 16 colours](images/look-dos.jpg)

A sender can suggest one with the field `look`; your own choice comes first and is kept. Items themselves do not change: a marked area is still cut from the original picture, and programs need not know about looks.

```json
{"type": "text", "title": "README.TXT", "look": "dos", "data": {"text": "┌────────┐     ┌────────┐\n│  mic   ├────►│ agent  │\n└────────┘     └────────┘"}}
```

Web pages get a style sheet on top of their own, so some parts of a page may keep their colours. In DOS, drawings lose what is smaller than a letter: keep words short, leave room between lines, and prefer large shapes in strong colours.

## Types

Each example is what you send to `POST /v1/items`. An agent gives the same fields to the `show` tool, except for [web pages](#web).

| Type | Shows |
|---|---|
| [`image`](#image) | A render, screenshot or photo |
| [`drawing`](#drawing) | SVG |
| [`pixels`](#pixels) | A picture made pixel by pixel |
| [`code`](#code) | Source, disassembly or a hex dump, in one or more panes |
| [`diff`](#diff) | Changes to files, in red and green |
| [`table`](#table) | Rows to sort, filter and click |
| [`graph`](#graph) | Boxes and arrows |
| [`progress`](#progress) | How far a job is |
| [`web`](#web) | A live web page |
| [`text`](#text) | Plain or coloured text, and drawings made of characters |
| [`file`](#file) | A pointer to a file |
| [any other name](#your-own-types) | Its `text`, or its data |

### `image`

```json
{"type": "image", "title": "Kitchen, evening", "source": "Blender", "data": {"path": "D:/renders/kitchen.png"}}
```

| Field of `data` | Meaning |
|---|---|
| `path` | A full path on a local drive |
| `base64` | The file's bytes instead. A `data:image/png;base64,` start is allowed |
| `width`, `height` | Added by The Architect |

One of the first two is needed, unless [the picture is the request's body](api.md#post-v1items). PNG, JPEG, WebP, GIF (first frame) and BMP, recognised by content and not by name. Up to 16,384 pixels each way; it is shown at up to 8,192, but a marked area is cut from the original.

Drag to mark an area, right-drag or middle-drag to move, wheel to zoom, double-click to see all of it.

### `drawing`

```json
{"type": "drawing", "title": "Signal path", "data": {"svg": "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 220 80\"><rect x=\"10\" y=\"20\" width=\"80\" height=\"40\" rx=\"6\" fill=\"#4a90d9\"/><text x=\"50\" y=\"45\" fill=\"white\" text-anchor=\"middle\">mic</text><path d=\"M90 40h50\" stroke=\"#888\" stroke-width=\"3\"/><circle cx=\"165\" cy=\"40\" r=\"20\" fill=\"#5cb85c\"/></svg>"}}
```

| Field of `data` | Meaning |
|---|---|
| `svg` | A whole SVG document. Needs `xmlns`, and a `viewBox` or a size |
| `width`, `height` | Added by The Architect |

It is drawn by [resvg](https://github.com/linebender/resvg), not by a browser: no scripts, no animation, no links to files or addresses. Fonts are the PC's own, Segoe UI if none is named. There is no background, so choose colours that can be read on dark and light themes, or draw a background. It is used in the same way as an image.

### `pixels`

Any pixel in any colour. Small pictures are enlarged, and their pixels stay sharp squares.

```json
{"type": "pixels", "title": "A heart", "data": {"colors": {"o": "red", "*": "#ff9090"}, "rows": [" oo oo ", "o*ooooo", "ooooooo", " ooooo ", "  ooo  ", "   o   "]}}
```

```json
{"type": "pixels", "title": "Night sky", "data": {"width": 160, "height": 90, "background": "#050818", "set": [[20, 15, "white"], [71, 32, "#ffe9a0"], [120, 12, "rgb(160, 200, 255)"], [0, 70, 160, 20, "#101a10"]]}}
```

| Field of `data` | Meaning |
|---|---|
| `rows` | Lines of characters, one character to a pixel. A space is see-through |
| `colors` | The colour of each character |
| `width`, `height` | The size, if there are no `rows` |
| `background` | The colour to start with. See-through if left out |
| `set` | Paints on top, in order: `[x, y, color]` for a pixel, `[x, y, width, height, color]` for a box. 0, 0 is the top left. What lies outside is left out |

A colour is anything CSS has: a name, `#rgb`, `#rrggbb`, `#rrggbbaa` with transparency, `rgb()` or `hsl()`. In `set` it can also be a character of `colors`.

**To change it**, `update` or `PATCH` with only `set` paints on top of what is there, for a picture that grows or moves. New `rows` replace all of it. A new `width` or `height` cuts it off or adds room at the right and bottom. `colors` are kept for later changes; `rows` and `set` are not, as they are in the picture by then.

Each side can have up to 4,096 pixels, with 4 million in all. For a large picture that a script computes, an `image` is smaller to send. It is used in the same way as an image.

### `code`

```json
{"type": "code", "title": "Counting loop", "source": "Ghidra", "data": {"panes": [
  {"title": "Disassembly", "first_line": 40, "text": "xor ecx, ecx\ninc ecx\ncmp ecx, 10\njl 41", "highlight": [41, 42], "notes": {"41": "loop counter"}},
  {"title": "C", "text": "for (int i = 0; i < 10; i++) {}"}
]}}
```

| Field of a pane | Default | Meaning |
|---|---|---|
| `text` | empty | The lines |
| `path` | | A file to read them from instead |
| `first_line` | 1 | The number of the first line. With `path`, also where to start reading |
| `last_line` | the end | With `path`, where to stop, counting this line |
| `title` | the file's name | Shown above the pane |
| `highlight` | none | Numbers of lines to mark |
| `notes` | none | Remarks beside lines, by line number as text |

`highlight` and `notes` use the numbers shown, so with `first_line` 40 the first line is 40. Panes are side by side. There is no colouring by language. Click a line, and Shift+click another to pick all lines between them.

### `diff`

Changes to files: added lines in green, removed ones in red, with their numbers before and after. A list of the files jumps to one. The user can pick lines (Shift+click for several) and say what to fix.

| Field | Meaning |
|---|---|
| `diff` | **Required.** A unified diff: the text that `git diff`, `diff -u` and most other tools print. It can be about many files |

```json
{"type": "diff", "title": "Fix the total",
 "data": {"diff": "--- a/cart.py\n+++ b/cart.py\n@@ -1,3 +1,3 @@\n def total(items):\n-    return items[0].price\n+    return sum(i.price for i in items)\n \n"}}
```

The **Changes** button shows the same view of everything that is not committed in the session's folder, new files included. It is brought up to date when the agent finishes.

### `table`

```json
{"type": "table", "title": "Largest functions", "data": {"columns": ["Name", "Address", "Bytes"], "rows": [["main", "0x1400", 512], ["parse", "0x1650", 2048], ["free", "0x1e50", null]]}}
```

| Field of `data` | Meaning |
|---|---|
| `columns` | Names, at least one |
| `rows` | Lists of values in the order of the columns. Text, numbers, true or false, or null for empty |

Send numbers as numbers: they are then sorted by size, while text is sorted as text. Only the rows in view are drawn, so thousands are fine. Click a column to sort, click again to reverse, filter by any text, and click a row to pick it.

### `graph`

```json
{"type": "graph", "title": "Who calls free", "source": "Ghidra", "data": {"direction": "right",
  "nodes": [{"id": "main", "detail": "0x1400", "color": "accent"}, {"id": "parse"}, {"id": "free", "label": "free()", "color": "red"}],
  "edges": [{"from": "main", "to": "parse", "label": "2 calls"}, {"from": "parse", "to": "free"}]}}
```

| Field | Meaning |
|---|---|
| `nodes[].id` | **Required.** Used by the edges |
| `nodes[].label` | The box's text. The `id` if left out |
| `nodes[].detail` | A second, smaller line |
| `nodes[].color` | `green`, `amber`, `red`, `accent`, `muted` or `#rrggbb`. The names follow the user's theme |
| `edges[].from`, `edges[].to` | **Required.** Ids of nodes. An unknown one is an error |
| `edges[].label` | Text beside the arrow |
| `direction` | `right`, the default, or `down` |

The Architect places the boxes in layers along the arrows; you cannot give positions. Loops are allowed. At most 2,000 boxes and 10,000 arrows, though under about 100 boxes is easier to read. Labels are cut at 60 characters. Two nodes cannot have the same id. A graph that is too large to read as a whole starts at its first node, so put the most important one first. Point at a box or click it to mark its arrows, drag to move, wheel to zoom, double-click to see all of it and again to go back.

### `progress`

```json
{"type": "progress", "title": "Render", "key": "render", "data": {"value": 0.4, "status": "Frame 12 of 30"}}
```

`value` runs from 0 to 1, and `status` is optional text. Change the item as the job goes on, with `PATCH`, the `update` tool or the same `key`. A few times a second is enough. Say in `status` when it is finished or has failed: The Architect does not notice that a sender has stopped.

### `web`

```json
{"type": "web", "title": "WebView2 documentation", "data": {"url": "https://learn.microsoft.com/microsoft-edge/webview2/#:~:text=WebView2"}}
```

```json
{"type": "web", "title": "Sine wave", "data": {"html": "<!doctype html><canvas id=c width=600 height=200></canvas><script>const g=c.getContext('2d');for(let x=0;x<600;x++)g.fillRect(x,100+80*Math.sin(x/40),2,2)</script>"}}
```

| Field of `data` | Meaning |
|---|---|
| `url` | A full `http` or `https` address, which can be a server on this PC |
| `html` | A whole document of your own instead |

Give one of the two. Agents use the tool `show_page`, not `show`.

**Point at the proof.** End an address with `#:~:text=` and some percent-encoded words of the page, such as `#:~:text=%2449.95`, and the page scrolls to them and highlights them. This works if the words are on the page exactly like that when it loads.

**The sender cannot see the page.** There is no way to read it, click in it or run code in it through the API. Agents should read a page with their own tools first.

**For the user.** ◀ ▶ ⟳ work as in a browser, links that would open a new window open in place, and **Open in browser** hands the address to your own one. **Mark up** freezes the page as a picture, where you mark an area as in an image. **Back to the page** or sending the note ends that. A note always includes the address on show, which may not be the one the agent sent. While the page has the keyboard, the talk key goes to the page: click elsewhere in The Architect first.

**What pages can do.** Pages are not trusted:

| | |
|---|---|
| Camera, microphone, location, notifications and other permissions | Always refused |
| Downloads | Refused |
| Addresses that are not `http` or `https` | Refused, so no local files |
| The Architect's API | Refused, as for any web page |
| Sound and video by themselves | Only after a click |
| Browser profile | Its own, in `%LOCALAPPDATA%\Architect\web`. It is not your Edge profile and has none of its sign-ins, but it keeps cookies |

A page you write with `html` runs its scripts under the same rules, at `http://architect.localhost/`. All such pages share that address, and so its storage. They can load libraries from the internet.

**How it is drawn.** It is Edge's WebView2, a child window that Windows draws on top of what The Architect draws. It is therefore hidden while a menu or dialog overlaps it. A page is closed a minute after something else is shown, which also ends its sound. If WebView2 is missing, the display says that the page cannot be shown, and everything else still works.

### `text`

```json
{"type": "text", "title": "Summary", "data": {"text": "Three tests fail.\nAll of them need the network."}}
```

Shown as it is, wrapped, and can be selected and copied. Markdown is not formatted; for that, send a `web` item with `html`. Drawings made of characters are recognised: they get letters of equal width and are not wrapped. A text over 100,000 bytes is shown like [`code`](#code), line by line with numbers.

**Colours** work as in a terminal, with ANSI codes: `\u001b[31m` is the theme's red, `\u001b[38;2;R;G;Bm` any colour, `\u001b[48;2;R;G;Bm` any background, and `\u001b[0m` ends them. E-ink paper and DOS show the nearest colour they have. Such a text gets letters of equal width:

```json
{"type": "text", "title": "Sunset in characters", "data": {"text": "\u001b[38;2;255;94;77m▄▄▄████▄▄▄\u001b[0m\n\u001b[38;2;255;154;0m▀▀▀████▀▀▀\u001b[0m\n\u001b[38;2;70;130;255m≈≈≈≈≈≈≈≈≈≈\u001b[0m"}}
```

### `file`

```json
{"type": "file", "title": "The scene", "data": {"path": "D:/renders/kitchen.png"}}
```

Shows the path and size (`size` is added by The Architect), and a button that shows the file in its folder. The Architect never opens the file, because it could be a program.

### Your own types

```json
{"type": "vehicle-report", "title": "Truck 7", "text": "Truck 7: 3 defects, worst is the brake line.", "data": {"defects": 3, "worst": "brake line"}}
```

Any other name is accepted. The Architect shows `text`, or `data` as formatted JSON without it. Other programs can still read the data with `GET /v1/items/{id}`. This lets a program send a new type before The Architect can draw it.

## What the user picks

This is `target` in [an event](api.md#events). For the whole item it is null.

| Type | `target` | In the message to the agent |
|---|---|---|
| `image`, `drawing`, `pixels` | `{"x": 300, "y": 200, "width": 120, "height": 80}`, in the picture's own pixels or the drawing's units | `area 120×80 at 300,200` |
| `code` | `{"pane": 0, "title": "Disassembly", "lines": [41, 42], "text": "inc ecx\ncmp ecx, 10"}` | ``lines 41-42 of Disassembly `inc ecx cmp ecx, 10` `` |
| `diff` | `{"file": "cart.py", "lines": [2, 2], "removed": false, "rows": [4, 4], "text": "+    return sum(...)"}` | ``line 2 of cart.py `+ return sum(...)` `` |
| `table` | `{"row": 1, "values": {"Name": "parse", "Address": "0x1650", "Bytes": 2048}}` | ``row `parse \| 0x1650 \| 2048` `` |
| `graph` | `{"node": "free", "label": "free()", "detail": ""}` | ``box `free()` `` |
| `web` | `{"url": "https://..."}`, and with **Mark up** also `x`, `y`, `width`, `height` | `the page https://...` |
| others | null | |

- `pane` and `row` count from 0, in the order that you sent, whatever the user sorted. `lines` are the first and last number shown. In a diff they are the numbers after the change, or before it if only removed lines are picked (`removed`), and `rows` count the lines of the view.
- For an image, pixels or a marked-up page, the event's `picture` is a PNG of just the marked area, in `%TEMP%\architect`. Drawings give the area but no picture.

## Choosing a type

| You have | Send |
|---|---|
| A call tree, a control flow, dependencies, a plan | `graph` |
| Changes to code | `diff` |
| Assembly beside its decompiled code, or two versions side by side | `code` with two panes |
| Results to compare, a list with numbers | `table` |
| A viewport, a render, a screenshot | `image`, with a `key` if it repeats |
| A chart, or anything the user should play with | `web` with `html` |
| A sketch, a floor plan, a diagram with positions of your own | `drawing` |
| Pixel art, a sprite, a grid or map of cells | `pixels` |
| A drawing made of characters | `text`, with or without colours |
| A page that proves an answer | `web` with `url` |

**To explain something**, mix them. A `drawing` can hold anything that can be drawn with shapes and words, and a `web` page can move: a canvas, 3D with WebGL, sliders to try values. A picture made by another tool or program is an `image`. Show the same `key` again to build a drawing up step by step while you explain.

## For agents: draw, look, fix

1. **Draw.** `show` returns the item's `id`.
2. **Look.** `see` with that `id`, or [`GET /v1/items/{id}/picture`](api.md#get-v1itemsidpicture), returns an image, a drawing or pixels as they look on the display. Look for words that overlap, parts that are cut off, and colours that are hard to read.
3. **Fix.** `update` with only what changes. Look again.

What works well:

- **SVG:** a `viewBox`, with room around words. A letter is about 0.55 times as wide as the font size. Draw a background if your colours need one.
- **Something that grows or moves:** `update` the same item, or `show` the same `key` again. For pixels, send only `set`. For smooth motion, 3D or anything to play with, write a page with `show_page`.
- **Large pictures that a script computes:** save a PNG and show it as an `image`.
- **Characters:** draw with a grid in mind, as every letter has the same width.
- **Pages:** `see` does not cover them, nor text, graphs, tables and code. [Take a picture of a page with Edge](display-engine.md#look-at-a-page), and [send a large one with a script](display-engine.md#send-a-large-page).

## Add a type

1. Add it to `TYPES` in `board.rs`. `GET /v1` and the `show` tool then describe it to agents. Check its data in `load`, with errors that say how to fix it.
2. Draw it in `panel.rs`: a `Body`, made in `Body::new` and shown in `View::show`. Set `Target` when the user picks something: `value` goes to programs, `about` to the agent.
3. Add a section with an example here. `python tests\docs.py` sends every example on this page to a real window.

4. Say in `briefing.md` and in the instructions in `mcp.rs` when to use it, or agents will not.

The API and the way notes go back need no change. Keep types general: a call tree is a `graph`, whichever program it came from.

[The examples](../examples/README.md) have a larger page, and a script that shows any HTML file. To try items without an agent, put a list of them in a file and run `target\release\examples\display.exe items.json`, after `.\cargo build --release --workspace --examples`. `display.exe --check` tests menus and marking over a web page.
