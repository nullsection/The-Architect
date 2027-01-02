# The Architect

```text
  | 0 1           =0 8       2                   :=    >   *  .1      8   Z 9
 *Z . 2           +0 5                            >    3   3  "*   Z  8   : |
 01   1           <>0+       █████  █   █  █████  1 1 9*     0|1*  0  >   1 :
 +   =1           >1:"         █    █   █  █      0 3 39     178>  =      :
 1   Z            91"  5       █    █████  ████   2 0 80     +  1  3      .
 5   0           105   7       █    █   █  █      2 = 0=     0  +  7
 5               "41   =       █    █   █  █████  1 3 1      8  4  :7
        |        4:.   3                            3 |         08  |
                                                                       +
          ███   ████    ████  █   █  ███  █████  █████   ████  █████   *   4
         █   █  █   █  █      █   █   █     █    █      █        █     2   "
         █████  ████   █      █████   █     █    ████   █        █     3   1
         █   █  █  █   █      █   █   █     █    █      █        █     0   Z
         █   █  █   █   ████  █   █  ███    █    █████   ████    █         0
9                                                                          0
Z                     9    09   "1   |< 2          * |      =     *  1
*                     9    0    89   13 0            0      0     3  0
```

<div align="center">

[![Rust 1.96 or later](https://img.shields.io/badge/Rust-1.96%2B-003b00?style=for-the-badge&labelColor=0d0208&logoColor=00ff41&logo=rust)](INSTALL.md)
[![Windows 10 and 11, x64](https://img.shields.io/badge/Windows-x64-003b00?style=for-the-badge&labelColor=0d0208&logoColor=00ff41)](INSTALL.md)
[![MIT licence](https://img.shields.io/badge/licence-MIT-003b00?style=for-the-badge&labelColor=0d0208&logoColor=00ff41)](LICENSE)<br>
[![Works with Claude Code](https://img.shields.io/badge/Claude_Code-ready-003b00?style=for-the-badge&labelColor=0d0208&logoColor=00ff41&logo=claude)](docs/voice-injection.md)
[![Works with Codex](https://img.shields.io/badge/Codex-ready-003b00?style=for-the-badge&labelColor=0d0208&logoColor=00ff41)](docs/codex.md)
[![MCP tools](https://img.shields.io/badge/MCP-built_in-003b00?style=for-the-badge&labelColor=0d0208&logoColor=00ff41&logo=modelcontextprotocol)](docs/api.md)
[![Voice: hold F9](https://img.shields.io/badge/voice-hold_F9-003b00?style=for-the-badge&labelColor=0d0208&logoColor=00ff41)](docs/guide.md)
[![48 themes](https://img.shields.io/badge/themes-48-003b00?style=for-the-badge&labelColor=0d0208&logoColor=00ff41)](docs/themes.md)

**All your AI agents in one place.**

Run Claude Code and Codex side by side, talk to them, and see what they make.<br>
A native Windows app, written in Rust.

![The Architect with the Matrix Rain theme: Claude starts two subagents, offers a red pill and a blue pill on the display, then draws itself there as a robot in a suit and sunglasses](docs/images/architect.gif)

<sub>Real agents, playing along. Waiting is shortened. The rain is one of 48 themes.</sub>

</div>

## Why The Architect

Coding agents live in terminals. With one, that is fine. With five, you hunt through tabs for the one that is waiting for you, and they can only answer in text.

| | An agent per terminal tab | The Architect |
|---|---|---|
| **Overview** | One tab at a time | Every Claude and Codex session in one list, showing which are working, ready or waiting for you |
| **Subagents** | Inside each session | A live tree below the session that started them |
| **Voice** | Set up in each agent | One key for both. It goes to the session you are looking at |
| **Results** | Text | Drawings, pixel art, images, code, tables, graphs and live web pages beside the terminal. Pick a part and reply about it |
| **Reviewing code** | Open an editor, then describe the line in words | See the changes in red and green, click a line, say what to fix |
| **Working together** | You copy text between them | Claude can have Codex review its work, and the other way round |
| **Closing the window** | Usually ends the agent | Agents work on, and are there when you come back |
| **Sessions you already have open** | Stay where they are | Click one to see it, type and talk to it |

It uses the real `claude` and `codex` programs with your own sign-in, settings, skills and MCP servers. There is no extra account and no server in between.

## Features

- **Sessions.** Start, rename, reload, disconnect and reopen. A session ends only when you choose **Close**, not when you quit the app.
- **It calls you.** A notification when an agent finishes or asks something, and **F8** goes to the next one that waits.
- **Changes.** What is not committed, in red and green. Click a line and tell the agent what to fix.
- **Agents that work together.** Let Claude and Codex start each other, hand over work and read the answer. Off until you allow it.
- **Usage left** of your Claude and Codex limits, always in view.
- **Voice.** Hold **F9**, speak, let go. Your words are transcribed and sent by the agent's own speech service.
- **Voice calls.** Press **Call** and talk with Claude out loud. A program can take the call instead: [sound goes in and out as bytes](docs/voice-calls.md), so a phone or a chat bot can carry it.
- **Agents can draw.** Diagrams, pixel art, coloured ASCII, charts, 3D scenes you can turn: ask for a picture, in any colour. They [look at what they drew](docs/display.md#for-agents-draw-look-fix) and fix it.
- **Display.** Agents started here know how to use it. Click a line of code, a box in a graph or an area of a picture, and ask about it. Make it look like [e-ink paper or a DOS screen](docs/display.md#looks).
- **Open to your own tools.** Anything that can send HTTP can show things and follow what your agents do, on this PC only and with a key. Agents get the same as [MCP tools](docs/api.md).
- **Safe typing.** Voice and Send never answer a permission question by accident.
- **48 themes**, and twelve of them move with your agent: stars stretch into warp, an arcade game shoots bugs while it works, and there is rain on a window, a campfire or a koi pond for a calm evening. Write your own in a few lines, or [ask an agent for one](docs/themes.md).

![Space themes: Hyperspace, Event Horizon and Nebula](docs/images/space.jpg)

![Hacker themes: Reactor, Circuit Board, Arcade and Neon Drive](docs/images/machines.jpg)

![Calm themes: Storm, Campfire and Koi Pond](docs/images/chill.jpg)

<div align="center">

<img src="docs/images/hacker.gif" width="49%" alt="The Hacker theme: pictures made of letters come out of a wall of code"> <img src="docs/images/infected.gif" width="49%" alt="Infected: the logos of Anthropic and OpenAI bleed, melt, and become a laughing skull and a biohazard sign">

<img src="docs/images/hello-friend.gif" width="98%" alt="Hello Friend: a hooded hacker types at night, and a mask appears on a screen">

<sub>Hacker comes with The Architect, and is dimmer behind your text. Infected and Hello Friend are not included: an agent made them from a description, and can make yours.</sub>

</div>

### One display, three looks

An agent drew all of this. The rows show the same drawing, pixel art and picture: like the window, as e-ink paper, and in DOS.

![A moon rocket, a flying saucer that takes a cow, and ray-traced balls, in the three looks](docs/images/looks.jpg)

### Ask for it, and watch it move

You say:

> Give me a comprehensive particle representation of the universe and planets.

And the agent builds it on the display, here after a few rounds of "slower" and "how accurate is it?":

<div align="center">

<img src="examples/universe/solar-system.gif" width="98%" alt="The inner planets and the asteroid belt as particles, then the whole Solar System with the Kuiper belt">

<img src="examples/universe/tour.gif" width="49%" alt="A flight from Earth past the Moon, the Solar System and the Milky Way to the oldest light"> <img src="examples/universe/planets.gif" width="49%" alt="Saturn and its rings, then Jupiter with its moons going round">

<sub>Real planets, asteroids, stars and galaxies, in one page that you can turn and zoom. <a href="examples/universe/">Try it, and see how accurate it is</a>.</sub>

</div>

## Install

You build it from source, and an agent can do that for you. Clone the repository, start Claude Code or Codex in it, and say:

> Follow INSTALL.md to install The Architect on this PC. Ask me before you install anything or change my settings.

Or by hand:

```powershell
powershell -ExecutionPolicy Bypass -File tools\setup.ps1 -CheckOnly   # what is missing?
powershell -ExecutionPolicy Bypass -File tools\setup.ps1 -Install     # install that, and build
target\release\architect.exe
```

You need Windows x64 and Claude Code or Codex, installed and signed in. [INSTALL.md](INSTALL.md) has the details.

## Before you use it

- **Claude voice is unofficial.** It loads a small DLL into the running Claude Code process, which Anthropic does not document or support, and a Claude update can break it. Nothing on disk is changed. Codex needs no DLL. [SECURITY.md](SECURITY.md) says exactly what happens.
- **Agents keep working after you quit**, and keep using your allowance, until they finish or you close them.
- **Tested with** Claude Code 2.1.358 and Codex CLI 0.180.0 on Windows 11. See the other [limits](docs/guide.md#limits).

## Documentation

| Read | To |
|---|---|
| [Guide](docs/guide.md) | Use every part of the window |
| [Install](INSTALL.md) | Install, update, remove, and solve problems |
| [Display](docs/display.md) | Show and draw things: every type of item, with examples |
| [How the display works](docs/display-engine.md) | From an agent's call to the screen, and what can be made with it |
| [Examples](examples/README.md) | Things drawn for the display, such as the universe as particles |
| [Themes](docs/themes.md) | Make your own, also ones that move |
| [API](docs/api.md) | Use it from a program or an agent, over HTTP or MCP |
| [Voice hook](docs/voice-injection.md) | Understand or repair Claude voice, or add a source such as a phone or chat bot |
| [Voice calls](docs/voice-calls.md) | Talk with Claude out loud, and carry a call from any program, as bytes |
| [Codex](docs/codex.md) | See how Codex sessions, subagents and voice work |
| [Architecture](docs/architecture.md) | Find your way in the code, extend it, and run the tests |
| [Security](SECURITY.md) | Know what it does to your PC and what it trusts |

Coding agents that change The Architect should start with [AGENTS.md](AGENTS.md).

## Licence

[MIT](LICENSE): use it, change it and share it for free, as long as you keep the copyright notice.

---

The Architect is an independent project, not made or supported by Anthropic or OpenAI, and has nothing to do with the makers of *The Matrix*.
