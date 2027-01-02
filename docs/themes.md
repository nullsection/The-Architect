# Themes

The Architect comes with 48 themes, chosen in **⚙ Settings**. Twelve of them move: Matrix Rain, three in space, five for hackers and three to relax with. You can make your own, or ask an agent to.

![Hyperspace at warp while its agent works, Event Horizon, and Nebula](images/space.jpg)

Contents: [Ask an agent](#ask-an-agent) · [Files](#files) · [Backgrounds that move](#backgrounds-that-move) · [Over the API](#over-the-api) · [If something goes wrong](#if-something-goes-wrong)

![Reactor, Circuit Board, Arcade and Neon Drive, while their agents work](images/machines.jpg)

![Hacker: pictures made of letters come out of a wall of code](images/hacker.gif)

<sub>Hacker, shown brighter and faster than it is. Behind the terminal it is dim, so that text stays easy to read.</sub>

![Storm, Campfire and Koi Pond](images/chill.jpg)

| Theme | While the agent works |
|---|---|
| Hyperspace | Stars stretch into warp |
| Event Horizon | The disc around a black hole spins faster |
| Nebula | The gas stirs and glows |
| Reactor | The core glows, brighter with more effort. A red lamp turns when it needs you |
| Circuit Board | Signals run along the tracks, and the processor lights up with its effort |
| Arcade | The gunner shoots bugs. A saucer crosses when it needs you |
| Neon Drive | You drive faster towards the sun |
| Hacker | A wall of code decodes faster. Pictures made of letters come out of it, one every half minute |
| Storm | A little more rain runs down the window. Lightning glows far away when it finishes |
| Campfire | The fire burns higher, and a lamp is on in the tent. Sparks fly up when it finishes |
| Koi Pond | The koi swim livelier, and more drops fall |

**Matrix Rain** falls faster and brighter the harder the agent works, and turns red when it needs you. About every 45 seconds something from the film may show.

The display can also look like e-ink paper or a DOS screen, whatever the theme. See [Looks](display.md#looks).

## Ask an agent

Agents started in The Architect have the tools for it. For example:

> Make me an Architect theme like a thunderstorm at night. It should flash when you finish.

The agent cannot see the result, so say what to change: darker, slower, more rain.

Agents made these two from a description. They do not come with The Architect:

![Infected: the logos of Anthropic and OpenAI bleed, melt, and become a laughing skull and a biohazard sign](images/infected.gif)

![Hello Friend: a hooded hacker types at night, and a mask appears on a screen](images/hello-friend.gif)

## Files

Each theme of yours is a folder in `%LOCALAPPDATA%\Architect\themes`, which **Your themes** in Settings opens. The folder's name is the theme's name: up to 40 letters, digits, spaces, hyphens and underscores, and not the name of a theme that comes with The Architect.

| File | Holds |
|---|---|
| `theme.json` | The colours |
| `category.txt` | Optional heading in Settings. Write one line of up to 40 characters. The default is Yours. A heading that is there already, such as Environmental or Hacker, puts the theme below it |
| `background.wgsl` | The [background](#backgrounds-that-move), if it is more than a colour |

Save a file, and the window changes within about a second. To share a theme, share its folder.

```json
{
  "background": "#05060f",
  "foreground": "#dbe6ff",
  "selection": "#26407a",
  "colors": ["#10142a", "#ff6b81", "#6fe3a8", "#ffce6b", "#6aa8ff", "#b18cff", "#63e0ff", "#c9d6f5",
             "#6676a8", "#ff93a3", "#9af0c4", "#ffe09c", "#9cc6ff", "#cdb4ff", "#9cecff", "#ffffff"]
}
```

| Field | Meaning |
|---|---|
| `background`, `foreground` | **Required.** The ground and the text. The rest of the window is mixed from these |
| `selection` | Behind selected text. Made from the two above if left out |
| `colors` | The terminal's 16 colours: black, red, green, yellow, blue, magenta, cyan, white, then the bright ones. Those of a built-in theme if left out. Green, yellow and red also mark ready, working and waiting |

Text must be readable: its contrast must be at least 4.5 on the background and 3 on the selection. A light background makes a light theme.

## Backgrounds that move

`background.wgsl` is a small program in [WGSL](https://www.w3.org/TR/WGSL/) that the graphics card runs for every pixel behind the terminal. It needs one function, which gets the pixel's place, counted from the top left, and returns its colour as red, green and blue from 0 to 1:

```wgsl
// Embers drift up, faster while the agent works.
fn background(pixel: vec2f) -> vec3f {
    let p = pixel / scene.size.y;
    let drift = scene.time * 0.05 + scene.work * 0.2;
    let smoke = clouds(p * 3.0 + vec2f(0.0, drift));
    let ember = scene.colors[1].rgb * smoothstep(0.5, 0.9, smoke) * (0.4 + 0.4 * scene.busy);
    return scene.ground.rgb + ember + alerts(pixel);
}
```

What it can use:

| Name | Is |
|---|---|
| `scene.size` | Width and height of the area, in pixels |
| `scene.time` | Seconds, always running |
| `scene.work` | Seconds the agent has spent working. Add it to the time to move faster then, without a jump |
| `scene.busy` | 0 to 1: the agent is working |
| `scene.waiting` | 0 to 1: the agent needs you |
| `scene.finished` | 1 when the agent finishes, then back to 0 within 3 seconds |
| `scene.effort` | 0 to 1: how hard the agent thinks. Low is 0.2, medium 0.4, high 0.6, xhigh 0.8 and max 1 |
| `scene.voice` | 0 to 1: how loud you are talking, while you hold the key |
| `scene.ground`, `scene.text`, `scene.colors[0]` to `[15]` | The theme's colours. Use `.rgb` |
| `random(p)` | 0 to 1, looks random, but is always the same for the same place |
| `noise(p)` | 0 to 1, smooth hills about one unit wide |
| `clouds(p)` | 0 to 1, like smoke |
| `alerts(pixel)` | Light to add: the edges glow while the agent needs you, and a ring spreads when it finishes |

**Effort** is known for Codex, and for Claude sessions started in The Architect, a few seconds after it changes. It is 0.4 if unknown: for Claude sessions in other windows, models without levels, and if you have a status line of your own. Claude does not say there whether ultracode is on.

`p` is a `vec2f`. Names of your own must differ from these. The code of the built-in ones is in [`themes`](../crates/architect/themes) and the helpers are in [`scene_helpers.wgsl`](../crates/architect/src/scene_helpers.wgsl).

Tips:

- Keep it calm and mostly close to the background's colour. Text gets a faint ground of its own, but what moves behind it still distracts.
- Divide by `scene.size.y`, not by both sizes, so that circles stay round.
- Avoid long loops. It runs for every pixel, 60 times a second.
- Move slowly. What crosses more than about the whole height in a second looks like stutter, however fast the graphics card is.
- Keep tables small. A table of hundreds of numbers, such as a sprite, can slow down every pixel, also those that never read it. Several large ones in a heavy background took a whole graphics card and restarted its driver. The same numbers as `switch` cases that return a `vec4u` cost a third or less. **[tested on one NVIDIA card]**
- For something that happens now and then, cut the time into rounds: `random(vec2f(floor(scene.time / 40.0), 1.0))` is one number for each 40 seconds. The time starts somewhere else each time the app opens.
- Files are limited to 64 KB, and `override` is not allowed.

**Load.** At 60 pictures a second on a full screen of 2560 by 1440, they take 2 to 4% of an RTX 5080 and up to 15% of one processor core **[tested]**. While you work in another window it is 10 pictures a second. **Moving backgrounds** in Settings turns the motion off.

**On a slow computer** the pictures come less often by themselves, so that the background takes at most about a third of the graphics card's time, and motion about a fifth of one processor core. Without a graphics card, as in some virtual machines, the background stands still, because the processor has to draw it **[tested with Windows' own renderer]**. A theme without a moving background costs the least.

## Over the API

Programs can do the same over HTTP, and agents with the tools `get_themes` and `set_theme`. This uses `call` from the [quick start](api.md#quick-start):

```python
call("POST", "/v1/themes", {"name": "Embers", "background": "#100402", "foreground": "#ffe0c0", "select": True,
                            "shader": "fn background(pixel: vec2f) -> vec3f { return scene.ground.rgb + alerts(pixel); }"})
call("POST", "/v1/themes", {"name": "Embers", "foreground": "#fff0e0"})   # only this changes
print(call("GET", "/v1/themes")["current"])
call("DELETE", "/v1/themes?name=Embers")
```

Mistakes come back with their line, such as ``Line 2 of the shader: no definition in scope for identifier: `oops` ``, and then nothing is saved. See [the reference](api.md#themes).

## If something goes wrong

- **The background takes a while to come.** The graphics card first has to translate it. The last one stays until then, and the window goes on working. With Vulkan, which The Architect uses if it is there, that is milliseconds. With DirectX 12 the built-in ones took up to half a second, and one of 59 KB took 15 seconds **[tested on one NVIDIA card]**.
- **A theme is missing from the list.** Settings says what is wrong with it, in red, and so does `GET /v1/themes`.
- **The window stops or closes.** A background that is far too heavy can make Windows restart the graphics driver. If The Architect did not get past the first 60 pictures of one, it starts without it the next time, and says so.
- **Only use backgrounds you trust or can read.** They cannot read files, use the network or run anything on the processor, but a bad one can slow down the whole screen.
