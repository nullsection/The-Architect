# How the display works

What happens between an agent's call and the picture on the screen, and what can be made with it. The fields of each item are in [display.md](display.md), the requests in [api.md](api.md).

Contents: [In short](#in-short) · [The way of an item](#the-way-of-an-item) · [What draws each type](#what-draws-each-type) · [Looks](#looks) · [Pages](#pages) · [What can be made](#what-can-be-made) · [Pages that draw a lot](#pages-that-draw-a-lot) · [Limits](#limits)

## In short

There are two engines. Items such as drawings, tables and graphs are drawn by The Architect itself, with [egui](https://github.com/emilk/egui) on the graphics card. Pages are drawn by Edge's WebView2, in a child window on top. So an agent has two ways to show something:

- **Describe it**, and The Architect draws it: fast, in the colours of the theme, and the user can pick parts of it.
- **Write a page** that draws itself: anything a browser can do, including motion, 3D and controls.

```
 agent --> architect.exe --mcp --+
                                 +--> HTTP --> check and load --> board --> panel --> egui
 script, Blender, ... -----------+                                  ^         |
                                                                    |         +--> WebView2 (pages)
 agent <-- typed note, or get_feedback <-- event <-- the user's pick and note
```

## The way of an item

1. **It arrives** as JSON over HTTP on this PC (`api/items.rs`). Agents use MCP tools, which `architect.exe --mcp` turns into the same requests, adding which session they came from (`mcp.rs`).
2. **It is checked and loaded** on a thread of its own (`load` in `board.rs`), so a large file does not hold up the window. Files are read once, now: an item keeps showing what was there when it was sent. Mistakes go back to the sender in words that say how to fix them.
3. **It goes on the board**, a list in memory. It gets an `id` and a `revision`, which goes up with every change. An item with the same `key`, source and session takes the place of the old one and keeps its `id`. Nothing is saved to disk, so the board is empty after The Architect is closed.
4. **The panel makes it ready to draw** (`panel.rs`): a graph gets its places, a table its order, text its layout. This is done once, and again only when the revision or the look changes. Pictures are decoded on another thread, and then live on the graphics card as a texture.
5. **It is drawn.** Code, diffs and tables draw only the lines in view. An update keeps the user's zoom and place, and the old picture stays until the new one is ready, so a live preview does not flicker.
6. **The user picks** a part and writes. The pick becomes a `target` for programs and a few words for the agent. The note is typed into the session, and kept as an [event](api.md#events). A marked area of a picture is cut from the original into `%TEMP%\architect`.

`see` runs the same code as step 4 for images, drawings and pixels, and returns a PNG. What the agent sees is therefore what the user sees, in the look that is on.

## What draws each type

| Type | Made ready by | Notes |
|---|---|---|
| `image` | The `image` crate | GIFs show their first frame |
| `drawing` | resvg, at up to 4,096 pixels, so it stays sharp when enlarged | Not a browser: no scripts, motion or links |
| `pixels` | `pixels.rs`, which paints into a PNG | A change paints on that PNG, so only `set` has to be sent. Pixels stay sharp squares |
| `code`, `diff`, `table` | `panel.rs`, `changes.rs` | |
| `graph` | `layers` in `panel.rs`: each box comes after those that point to it, then each layer is ordered to follow the one before | Arrows that close a loop are ignored for this |
| `text` | egui; `ansi.rs` for colours | A drawing made of characters is recognised and not wrapped |
| `progress`, `file` | `panel.rs` | |
| `web` | WebView2, in `web.rs` | [Below](#pages) |
| Others | Shown as their `text`, or as JSON | |

## Looks

A look is a set of colours and a way to redraw pictures (`look.rs`). Items do not change, so the user can switch at any time.

- **E-ink paper** turns colours into 16 greys. Photos get 8, and what is lost in rounding is passed on to the pixels beside it, which gives the grain of an e-reader.
- **DOS** cuts a picture into cells of a text screen. For a photo, each cell gets the character whose shape is closest, in one of 16 colours. For a drawing, lines become box characters that meet, arrowheads become `►`, and words are taken from the SVG and written as text.
- **Pages** get a style sheet instead, so they change less.

## Pages

`show_page` gives an address, or a whole HTML document. A document is served to this view only, at `http://architect.localhost/`.

- It is real Edge: canvas, WebGL 2, CSS animation, SVG with motion, sound after a click, and libraries from the internet.
- It is not trusted: no local files, downloads, camera or microphone, and no access to The Architect's API. So a page cannot send anything back by itself. The user can do that with a note, or with **Mark up**, which freezes the page as a picture to draw on.
- It is a window of its own that Windows draws on top, so The Architect hides it while a menu or dialog is over it. It is closed a minute after something else is shown, and starts anew when it is shown again.
- `see` does not work on pages. [Take a picture with Edge](#look-at-a-page) instead.

## What can be made

| To show | Make |
|---|---|
| How something is built, a floor plan, a map, a labelled sketch | `drawing` |
| A picture that grows while you explain | `drawing` or `pixels` again with the same `key`, a step at a time |
| Live state: a board game, a maze being solved, memory in use, a heat map | `pixels`, sending only `set` |
| A viewport, or a render while it is being made | `image` with a `key`, sent again every second or so |
| A call tree, a state machine, a plan whose boxes turn green | `graph`, sent again with the same `key` |
| Tests, measurements, search results | `table` |
| A review | `diff`, where the user clicks a line and writes |
| Assembly beside C, or before and after | `code` with two panes |
| An ASCII banner, a terminal screenshot in colour | `text` with ANSI codes |
| A chart with a tooltip, a dashboard, a form of sliders to try values | A page |
| An algorithm step by step, a physics model, a simulation | A page with a canvas |
| A 3D model to turn, a particle system, a shader | A page with WebGL |
| A document with formatting, maths or many pictures | A page |
| A site or a local server you are working on | A page with its `url` |

[The universe](../examples/universe/) is an example of the last kinds: 2.7 MB with no libraries, from one planet to all we can see.

![A tour from Earth to the oldest light, drawn as particles on the display](../examples/universe/tour.gif)

## Pages that draw a lot

What made the universe work, and what to copy from it:

- **Fill the window and follow its size.** The display is often narrow, 400 to 900 pixels, and the user can drag it. Read `innerWidth` and `innerHeight` for each frame, and let rows of buttons wrap.
- **Draw your own background.** The page does not know the theme.
- **Put the data inside**, as base64 of 16-bit numbers or small JPEGs. That is a third of the size of JSON, and the page then works without a network.
- **Let the graphics card move the points.** Give it each point's orbit or speed once, and the time for each frame. Hundreds of thousands of points then cost the processor almost nothing.
- **Draw less when it is slow.** Measure the time between frames, and lower the number of points or the resolution when it stays high.
- **Say what is real.** If some of it is made up, write that on the page.

### Send a large page

A page that an agent writes into `show_page` passes through the agent, which is slow for a large one. Write it to a file, and send that with a script: [`examples/show.py`](../examples/show.py) does this in a few lines. Use the same `key` to replace it while you work on it.

### Look at a page

Edge can take a picture of it without a window:

```powershell
& "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe" --headless=new --window-size=760,820 --virtual-time-budget=2500 --screenshot="$env:TEMP\page.png" "file:///C:/work/page.html"
```

Give the page a way to start at any place, such as `page.html#Saturn`, to take a picture of each. Add `--enable-logging=stderr` to read its errors.

## Limits

| What | At most |
|---|---|
| Items | 500, and 512 MB together. The oldest are dropped first |
| `data` of an item, which includes the HTML of a page | 8 MB |
| A picture file | 64 MB, and 16,384 pixels each way. Shown at up to 8,192 |
| `pixels` | 4,096 each way, and 4 million in all |
| A graph | 2,000 boxes and 10,000 arrows |
| Events kept | 1,000 |
