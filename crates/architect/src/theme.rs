//! Colour themes for the window and the terminal.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use eframe::egui::{self, Color32, Stroke};

use crate::look;
use crate::session::lock;
use crate::theme_files;

pub struct Theme {
    pub name: &'static str,
    /// The heading it is listed under in the settings.
    pub group: &'static str,
    pub light: bool,
    /// Draws an animated background behind the terminal, if not empty.
    pub shader: &'static str,
    background: u32,
    foreground: u32,
    selection: u32,
    /// The 16 terminal colours: black, red, green, yellow, blue, magenta,
    /// cyan, white, then their bright versions.
    ansi: [u32; 16],
}

/// The first one is the default.
#[rustfmt::skip]
pub const THEMES: [Theme; 37] = [
    Theme { name: "The Architect", group: "Original", light: false, shader: "", background: 0x121418, foreground: 0xd4d7dd, selection: 0x2f4a6d, ansi: [
        0x1b1e24, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8ccd4,
        0x6b7280, 0xf08a92, 0xb1d995, 0xf2d399, 0x82c4ff, 0xd896ec, 0x76d0dc, 0xffffff] },
    Theme { name: "Amber Terminal", group: "Original", light: false, shader: "", background: 0x140c02, foreground: 0xffb648, selection: 0x5a3a08, ansi: [
        0x241707, 0xff6a3d, 0xd8a020, 0xffd257, 0xe08a2c, 0xff9d5c, 0xf0c070, 0xffd9a0,
        0x94692c, 0xff8a63, 0xf0bd45, 0xffe08a, 0xf5a94e, 0xffb888, 0xffd79a, 0xfff0d6] },
    Theme { name: "Night City", group: "Original", light: false, shader: "", background: 0x0c0a14, foreground: 0xfcee0a, selection: 0x4a1240, ansi: [
        0x1d1830, 0xff2a6d, 0x05ffa1, 0xfcee0a, 0x01c8ff, 0xff3cf0, 0x00f0ff, 0xe8e6f0,
        0x8a7f2a, 0xff5c8f, 0x5cffc0, 0xfff66b, 0x5cdcff, 0xff7df5, 0x7df9ff, 0xffffff] },
    Theme { name: "Blood Moon", group: "Original", light: false, shader: "", background: 0x160708, foreground: 0xf0d0c4, selection: 0x5c1a1e, ansi: [
        0x2a1012, 0xff4538, 0xb5a642, 0xf2a03d, 0xc9576b, 0xe0708a, 0xd99a7c, 0xf0d0c4,
        0x8f5a55, 0xff7a6b, 0xd1c25e, 0xffc06b, 0xe07f8f, 0xf598ab, 0xf0bda0, 0xfff0ea] },
    Theme { name: "Abyss", group: "Original", light: false, shader: "", background: 0x03111f, foreground: 0x9fe8e0, selection: 0x0d4358, ansi: [
        0x08233a, 0xff6f7d, 0x3df5b0, 0xffd48a, 0x2fa8ff, 0xa78bff, 0x2ce6e0, 0xc9f5f0,
        0x3f7d8c, 0xff97a1, 0x7dffce, 0xffe6b8, 0x74c6ff, 0xc7b5ff, 0x80fff5, 0xf0fffd] },
    Theme { name: "Bioluminescence", group: "Original", light: false, shader: "", background: 0x070b12, foreground: 0xc8f7dc, selection: 0x1b4a44, ansi: [
        0x121c26, 0xff5f8f, 0x3dffa8, 0xe4ff6b, 0x4d8dff, 0xc06bff, 0x2bffe6, 0xd8f5e6,
        0x4f7a78, 0xff8fb0, 0x85ffc8, 0xf0ffa0, 0x8cb5ff, 0xd9a3ff, 0x85fff2, 0xffffff] },
    Theme { name: "Blueprint", group: "Original", light: false, shader: "", background: 0x0b3a75, foreground: 0xe6f0ff, selection: 0x2a66b0, ansi: [
        0x0a2d5c, 0xff9d8a, 0xa6f0b5, 0xffe27a, 0x9cc9ff, 0xe0bbff, 0x9ff0ff, 0xe6f0ff,
        0x86a9d6, 0xffbcae, 0xc6ffd2, 0xfff0ad, 0xc2deff, 0xf0d9ff, 0xc9f8ff, 0xffffff] },
    Theme { name: "Breadbin 64", group: "Original", light: false, shader: "", background: 0x352879, foreground: 0xb8b0ff, selection: 0x5e4fc4, ansi: [
        0x241a5c, 0xe08a7a, 0x9ae29b, 0xeeee88, 0x8f9bff, 0xd58be0, 0x8ae0e6, 0xd6d2ff,
        0x8f85d8, 0xffb0a0, 0xb8ffb8, 0xffffaa, 0xb0b8ff, 0xeeb0ff, 0xb0ffff, 0xffffff] },
    Theme { name: "Outrun Sunset", group: "Original", light: false, shader: "", background: 0x2b0f3a, foreground: 0xffd9b8, selection: 0x70285c, ansi: [
        0x3d1a50, 0xff4f6d, 0x7fe3a0, 0xffb03a, 0x6a8cff, 0xff5fc4, 0x5fe0e6, 0xffe8d6,
        0xa06a95, 0xff7f93, 0xa8f5bf, 0xffcf7a, 0x9ab0ff, 0xff93da, 0x9af2f5, 0xfff7f0] },
    Theme { name: "Toxic Waste", group: "Original", light: false, shader: "", background: 0x10140a, foreground: 0xd2f53c, selection: 0x3c5210, ansi: [
        0x1f2912, 0xff5c2b, 0x9dff00, 0xf5e800, 0x5cc8a0, 0xd070ff, 0x60f0c0, 0xe6f5b0,
        0x74852f, 0xff865f, 0xbeff57, 0xfff75c, 0x8ce0c0, 0xe2a0ff, 0x98ffdc, 0xf9ffe0] },
    Theme { name: "Martian Dust", group: "Original", light: false, shader: "", background: 0x24130d, foreground: 0xf2c9a1, selection: 0x63331f, ansi: [
        0x3a2018, 0xff6b4a, 0xa8b56a, 0xf5b04c, 0x7fa8b8, 0xd98a9c, 0x8fc4b0, 0xf2dcc4,
        0x9a6e55, 0xff9478, 0xc5d18a, 0xffcb7d, 0xa3c8d6, 0xeeadbb, 0xb0dfcd, 0xfff3e6] },
    Theme { name: "Obsidian Gold", group: "Original", light: false, shader: "", background: 0x0a0a0b, foreground: 0xe8dcc0, selection: 0x4a3c16, ansi: [
        0x1a1a1c, 0xd9534f, 0xa3a65a, 0xe6b422, 0x8c8fa8, 0xc79a6b, 0xb8ad8a, 0xe8dcc0,
        0x756b50, 0xf07b75, 0xc2c57d, 0xffd35c, 0xb0b3cc, 0xe0b98d, 0xd6cba8, 0xfffaeb] },
    Theme { name: "Aurora", group: "Original", light: false, shader: "", background: 0x0d1526, foreground: 0xd6f5ea, selection: 0x234a68, ansi: [
        0x18243c, 0xff6e8a, 0x57f2a5, 0xf5e27a, 0x6aa5ff, 0xb77dff, 0x4fe3d3, 0xdcebf5,
        0x5f7f99, 0xff9bb0, 0x90ffc8, 0xfff0a8, 0x9dc4ff, 0xd2abff, 0x8ff5ea, 0xffffff] },
    Theme { name: "Handheld 1989", group: "Original", light: true, shader: "", background: 0x9bbc0f, foreground: 0x0f380f, selection: 0x7c9a0c, ansi: [
        0x0f380f, 0x7a1f1f, 0x1f5a1f, 0x5c4a00, 0x1f3f6b, 0x5a2060, 0x0f5050, 0x306230,
        0x306230, 0x8a2a2a, 0x2a6a2a, 0x6b5700, 0x2a4d80, 0x6b2d72, 0x1a5f5f, 0x4a7a2a] },
    Theme { name: "Sakura", group: "Original", light: true, shader: "", background: 0xfff0f3, foreground: 0x5c2a3c, selection: 0xffcfda, ansi: [
        0x5c2a3c, 0xc9184a, 0x4f8a5b, 0xb8651b, 0x5a6fc0, 0xb5479a, 0x3d8f94, 0xb99aa4,
        0x9a6478, 0xe0355f, 0x62a070, 0xcc7a2e, 0x7084d6, 0xcc60b0, 0x52a5aa, 0xd9bcc5] },
    Theme { name: "Matcha", group: "Original", light: true, shader: "", background: 0xeef2dc, foreground: 0x35452b, selection: 0xcddbb0, ansi: [
        0x35452b, 0xb0412e, 0x4f7a28, 0x9a6f10, 0x3f6f8a, 0x8a5080, 0x3a8070, 0x98a585,
        0x6f8060, 0xc9553f, 0x639438, 0xb38522, 0x5586a3, 0xa36898, 0x4f9887, 0xb8c4a5] },
    Theme { name: "Broadsheet", group: "Original", light: true, shader: "", background: 0xf4efe4, foreground: 0x1c1a17, selection: 0xd9cfb8, ansi: [
        0x1c1a17, 0xa3180f, 0x3a5f2c, 0x8a5a00, 0x1f4a80, 0x6f2f66, 0x24666b, 0x8c8577,
        0x6b6558, 0xc22a1f, 0x4d7a3c, 0xa66f0a, 0x32629e, 0x8a437f, 0x35808a, 0xa8a192] },
    Theme { name: "Dracula", group: "Classic", light: false, shader: "", background: 0x282a36, foreground: 0xf8f8f2, selection: 0x44475a, ansi: [
        0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
        0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff] },
    Theme { name: "Nord", group: "Classic", light: false, shader: "", background: 0x2e3440, foreground: 0xd8dee9, selection: 0x434c5e, ansi: [
        0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
        0x616e88, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4] },
    Theme { name: "Tokyo Night", group: "Classic", light: false, shader: "", background: 0x1a1b26, foreground: 0xc0caf5, selection: 0x33467c, ansi: [
        0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6,
        0x565f89, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5] },
    Theme { name: "Catppuccin Mocha", group: "Classic", light: false, shader: "", background: 0x1e1e2e, foreground: 0xcdd6f4, selection: 0x45475a, ansi: [
        0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de,
        0x6c7086, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xffffff] },
    Theme { name: "Gruvbox Dark", group: "Classic", light: false, shader: "", background: 0x282828, foreground: 0xebdbb2, selection: 0x504945, ansi: [
        0x3c3836, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xd5c4a1,
        0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xfbf1c7] },
    Theme { name: "One Dark", group: "Classic", light: false, shader: "", background: 0x282c34, foreground: 0xabb2bf, selection: 0x3e4451, ansi: [
        0x3f4451, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xd7dae0,
        0x5c6370, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xffffff] },
    Theme { name: "Monokai", group: "Classic", light: false, shader: "", background: 0x272822, foreground: 0xf8f8f2, selection: 0x49483e, ansi: [
        0x3b3c35, 0xf92672, 0xa6e22e, 0xf4bf75, 0x66d9ef, 0xae81ff, 0xa1efe4, 0xf8f8f2,
        0x75715e, 0xf92672, 0xa6e22e, 0xf4bf75, 0x66d9ef, 0xae81ff, 0xa1efe4, 0xf9f8f5] },
    Theme { name: "Solarized Dark", group: "Classic", light: false, shader: "", background: 0x002b36, foreground: 0x93a1a1, selection: 0x174652, ansi: [
        0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
        0x586e75, 0xcb4b16, 0x859900, 0xb58900, 0x268bd2, 0x6c71c4, 0x2aa198, 0xfdf6e3] },
    Theme { name: "Rosé Pine", group: "Classic", light: false, shader: "", background: 0x191724, foreground: 0xe0def4, selection: 0x403d52, ansi: [
        0x26233a, 0xeb6f92, 0x9ccfd8, 0xf6c177, 0x31748f, 0xc4a7e7, 0xebbcba, 0xe0def4,
        0x6e6a86, 0xeb6f92, 0x9ccfd8, 0xf6c177, 0x3e8fb0, 0xc4a7e7, 0xebbcba, 0xffffff] },
    Theme { name: "Everforest", group: "Classic", light: false, shader: "", background: 0x2d353b, foreground: 0xd3c6aa, selection: 0x475258, ansi: [
        0x475258, 0xe67e80, 0xa7c080, 0xdbbc7f, 0x7fbbb3, 0xd699b6, 0x83c092, 0xd3c6aa,
        0x859289, 0xe67e80, 0xa7c080, 0xdbbc7f, 0x7fbbb3, 0xd699b6, 0x83c092, 0xfffbef] },
    Theme { name: "Kanagawa", group: "Classic", light: false, shader: "", background: 0x1f1f28, foreground: 0xdcd7ba, selection: 0x2d4f67, ansi: [
        0x16161d, 0xe46876, 0x98bb6c, 0xe6c384, 0x7e9cd8, 0x957fb8, 0x7aa89f, 0xc8c093,
        0x727169, 0xe82424, 0x98bb6c, 0xe6c384, 0x7fb4ca, 0x938aa9, 0x7aa89f, 0xffffff] },
    Theme { name: "Synthwave", group: "Classic", light: false, shader: "", background: 0x241b2f, foreground: 0xf4eeff, selection: 0x463465, ansi: [
        0x34294f, 0xfe4450, 0x72f1b8, 0xfede5d, 0x03edf9, 0xff7edb, 0x36f9f6, 0xe6e0f0,
        0x848bbd, 0xfe4450, 0x72f1b8, 0xf3e70f, 0x03edf9, 0xff7edb, 0x36f9f6, 0xffffff] },
    Theme { name: "Matrix", group: "Classic", light: false, shader: "", background: 0x050a05, foreground: 0x7dff8a, selection: 0x14491c, ansi: [
        0x0d1a0d, 0xff5f56, 0x33ff57, 0xd4ff5c, 0x3ddc84, 0x8affc1, 0x5cffb0, 0xb6ffbe,
        0x3f8f4a, 0xff7b72, 0x66ff80, 0xe4ff8f, 0x6ff0a5, 0xadffd4, 0x8dffc8, 0xffffff] },
    Theme { name: "Matrix Rain", group: "Environmental", light: false, shader: "", background: 0x000300, foreground: 0x00ff41, selection: 0x0b4a18, ansi: [
        0x071207, 0xff4b4b, 0x00e83a, 0xc8ff3d, 0x2fd46a, 0x7dffb0, 0x4dffa0, 0x9dffae,
        0x2c8a3e, 0xff6f69, 0x4dff78, 0xdcff7a, 0x5ff09a, 0xa5ffcb, 0x85ffc0, 0xd8ffdf] },
    Theme { name: "High Contrast", group: "Classic", light: false, shader: "", background: 0x000000, foreground: 0xffffff, selection: 0x264f78, ansi: [
        0x1a1a1a, 0xff6b6b, 0x4dff4d, 0xffff4d, 0x6cb6ff, 0xff8cff, 0x4dffff, 0xffffff,
        0xa6a6a6, 0xff8f8f, 0x80ff80, 0xffff80, 0x99ccff, 0xffb3ff, 0x80ffff, 0xffffff] },
    Theme { name: "GitHub Light", group: "Light", light: true, shader: "", background: 0xffffff, foreground: 0x1f2328, selection: 0xb6d7ff, ansi: [
        0x24292f, 0xcf222e, 0x116329, 0x7d4e00, 0x0969da, 0x8250df, 0x1b7c83, 0x6e7781,
        0x57606a, 0xa40e26, 0x1a7f37, 0x633c01, 0x218bff, 0xa475f9, 0x3192aa, 0x8c959f] },
    Theme { name: "Solarized Light", group: "Light", light: true, shader: "", background: 0xfdf6e3, foreground: 0x586e75, selection: 0xe0d9c2, ansi: [
        0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
        0x93a1a1, 0xcb4b16, 0x859900, 0xb58900, 0x268bd2, 0x6c71c4, 0x2aa198, 0xfdf6e3] },
    Theme { name: "Catppuccin Latte", group: "Light", light: true, shader: "", background: 0xeff1f5, foreground: 0x4c4f69, selection: 0xccd0da, ansi: [
        0x5c5f77, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xacb0be,
        0x6c6f85, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xbcc0cc] },
    Theme { name: "Gruvbox Light", group: "Light", light: true, shader: "", background: 0xfbf1c7, foreground: 0x3c3836, selection: 0xe3d3a5, ansi: [
        0x282828, 0x9d0006, 0x79740e, 0xb57614, 0x076678, 0x8f3f71, 0x427b58, 0x7c6f64,
        0x928374, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984] },
    Theme { name: "Rosé Pine Dawn", group: "Light", light: true, shader: "", background: 0xfaf4ed, foreground: 0x575279, selection: 0xdfdad9, ansi: [
        0x575279, 0xb4637a, 0x56949f, 0xea9d34, 0x286983, 0x907aa9, 0xd7827e, 0x9893a5,
        0x797593, 0xb4637a, 0x56949f, 0xea9d34, 0x286983, 0x907aa9, 0xd7827e, 0xcecacd] },
];

/// Themes with a background of their own. They are made in the same way as the
/// user's, and serve as examples.
static MOVING: LazyLock<Vec<Theme>> = LazyLock::new(|| {
    macro_rules! files {
        ($($name:literal),*) => {
            [$((
                $name,
                include_str!(concat!("../themes/", $name, "/theme.json")),
                include_str!(concat!("../themes/", $name, "/background.wgsl")),
            )),*]
        };
    }
    let landscapes = files!(
        "Storm",
        "Campfire",
        "Koi Pond",
        "Hyperspace",
        "Event Horizon",
        "Nebula"
    );
    let machines = files!("Reactor", "Circuit Board", "Arcade", "Neon Drive", "Hacker");
    landscapes
        .iter()
        .map(|files| ("Environmental", files))
        .chain(machines.iter().map(|files| ("Hacker", files)))
        .filter_map(|(group, (name, colors, shader))| {
            // The tests check the shaders, which takes too long at each start.
            Some(
                theme_files::colors(colors)
                    .ok()?
                    .called(name, group, shader),
            )
        })
        .collect()
});
static YOURS: Mutex<(Vec<&'static Theme>, Vec<String>)> = Mutex::new((Vec::new(), Vec::new()));
static CURRENT: Mutex<&'static Theme> = Mutex::new(&THEMES[0]);
/// A theme that a program asked for.
static WANTED: Mutex<Option<String>> = Mutex::new(None);
static MOVES: AtomicBool = AtomicBool::new(true);
/// There is a graphics card for it. Without one, the processor draws.
static CAN_MOVE: AtomicBool = AtomicBool::new(true);
/// The user's themes changed, and the window has not looked yet.
static CHANGED: AtomicBool = AtomicBool::new(false);

pub fn current() -> &'static Theme {
    look::worn().unwrap_or_else(|| *lock(&CURRENT))
}

pub fn builtins() -> impl Iterator<Item = &'static Theme> {
    THEMES.iter().chain(MOVING.iter())
}

/// Keep personal and bundled themes with the same heading in one grid.
fn grouped(mut list: Vec<&'static Theme>) -> Vec<&'static Theme> {
    list.extend(builtins());
    list.sort_by_key(|t| match t.group {
        "Original" => (1, ""),
        "Environmental" => (2, ""),
        "Hacker" => (3, ""),
        "Classic" => (4, ""),
        "Light" => (5, ""),
        group => (0, group),
    });
    list
}

pub fn all() -> Vec<&'static Theme> {
    grouped(lock(&YOURS).0.clone())
}
pub fn find(name: &str) -> Option<&'static Theme> {
    let all = all();
    let same = |t: &&&Theme| t.name.to_lowercase() == name.to_lowercase();
    let exact = all.iter().find(|t| t.name == name);
    exact.or_else(|| all.iter().find(same)).copied()
}

/// The user's own themes, and what is wrong with the ones that do not work.
pub fn set_yours(themes: Vec<&'static Theme>, problems: Vec<String>) {
    *lock(&YOURS) = (themes, problems);
    CHANGED.store(true, Ordering::Release);
}
pub fn changed() -> bool {
    CHANGED.swap(false, Ordering::AcqRel)
}
pub fn problems() -> Vec<String> {
    lock(&YOURS).1.clone()
}

/// Asks the window to switch.
pub fn ask_for(name: &str) {
    *lock(&WANTED) = Some(name.into());
}
pub fn asked_for() -> Option<String> {
    lock(&WANTED).take()
}

/// Whether backgrounds may move.
pub fn moves() -> bool {
    MOVES.load(Ordering::Relaxed) && can_move()
}
pub fn can_move() -> bool {
    CAN_MOVE.load(Ordering::Relaxed)
}
pub fn set_can_move(can: bool) {
    CAN_MOVE.store(can, Ordering::Relaxed);
}
pub fn set_moves(on: bool) {
    MOVES.store(on, Ordering::Relaxed);
}

/// Switches to a theme by name; an unknown name gives the default.
pub fn select(name: &str, ctx: &egui::Context) {
    let theme = find(name).unwrap_or(&THEMES[0]);
    *lock(&CURRENT) = theme;
    let kind = if theme.light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    ctx.set_visuals_of(kind, theme.visuals());
    ctx.set_theme(kind);
}

fn rgb(hex: u32) -> Color32 {
    let [_, r, g, b] = hex.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

impl Theme {
    /// A theme from colours someone chose, still without a name. Without
    /// `ansi` it gets those of a built-in theme.
    pub fn make(
        background: u32,
        foreground: u32,
        selection: Option<u32>,
        ansi: Option<[u32; 16]>,
    ) -> Result<Self, String> {
        let (back, text) = (rgb(background), rgb(foreground));
        let light = luminance(back) > 0.18;
        let usual = |t: &&Theme| {
            t.name
                == if light {
                    "GitHub Light"
                } else {
                    THEMES[0].name
                }
        };
        let usual = THEMES.iter().find(usual).unwrap_or(&THEMES[0]);
        let selection = selection.unwrap_or_else(|| {
            let [r, g, b, _] = back.lerp_to_gamma(text, 0.2).to_array();
            u32::from_be_bytes([0, r, g, b])
        });
        for (behind, what, least) in [
            (back, "background", 4.5),
            (rgb(selection), "selection", 3.0),
        ] {
            let has = contrast(text, behind);
            if has < least {
                return Err(format!(
                    "\"foreground\" is hard to read on \"{what}\": the contrast is {has:.1} and must be at least {least}"
                ));
            }
        }
        Ok(Self {
            name: "",
            group: "",
            light,
            shader: "",
            background,
            foreground,
            selection,
            ansi: ansi.unwrap_or(usual.ansi),
        })
    }
    pub fn called(self, name: &'static str, group: &'static str, shader: &'static str) -> Self {
        Self {
            name,
            group,
            shader,
            ..self
        }
    }
    pub fn background(&self) -> Color32 {
        rgb(self.background)
    }
    pub fn foreground(&self) -> Color32 {
        rgb(self.foreground)
    }
    pub fn selection(&self) -> Color32 {
        rgb(self.selection)
    }
    pub fn ansi(&self, i: usize) -> Color32 {
        rgb(self.ansi[i])
    }
    /// Has letters falling behind the terminal.
    pub fn rains(&self) -> bool {
        self.name == "Matrix Rain"
    }
    /// Built around one strong text colour, such as green on black. Blue and
    /// purple then only mean "different", and show as the text colour.
    fn one_ink(&self) -> bool {
        hue(self.foreground()).1 >= 0.5
    }
    /// One of the terminal's 16 colours, as text or behind it.
    pub fn terminal(&self, i: usize, behind: bool) -> Color32 {
        let color = match i {
            7 | 15 => return self.foreground(),
            0 | 8 => return self.ansi(i),
            4..=6 | 12..=14 if self.one_ink() => self.foreground(),
            _ => self.ansi(i),
        };
        if behind {
            let strength = if i > 8 { 0.5 } else { 0.3 };
            self.background().lerp_to_gamma(color, strength)
        } else {
            color
        }
    }
    /// Turns a colour an agent chose itself into this theme's nearest one.
    pub fn adapt(&self, color: Color32, behind: bool) -> Color32 {
        let (hue, saturation, value) = hue(color);
        if saturation < 0.2 || value < 0.1 {
            // Agents assume a dark window unless told otherwise.
            let page = self.light && behind && value > 0.7;
            return self.raised(if page { 1.0 - value } else { value });
        }
        let i = match hue as u32 {
            0..=11 | 330.. => 1,
            12..=69 => 3,
            70..=164 => 2,
            165..=199 => 6,
            200..=254 => 4,
            _ => 5,
        };
        let strength = if behind {
            value.powf(1.3)
        } else {
            (value + 0.3).min(1.0)
        };
        self.background()
            .lerp_to_gamma(self.terminal(i, false), strength)
    }
    /// Moves a text colour towards the theme's own until it can be read.
    pub fn legible(&self, color: Color32, behind: Color32, ratio: f32) -> Color32 {
        if contrast(color, behind) >= ratio {
            return color;
        }
        let ends = [self.foreground(), self.background()];
        let [text, back] = ends.map(|c| contrast(c, behind));
        let end = if text >= back { ends[0] } else { ends[1] };
        (1..=5)
            .map(|i| color.lerp_to_gamma(end, i as f32 / 5.0))
            .find(|c| contrast(*c, behind) >= ratio)
            .unwrap_or_else(|| readable(end, behind, ratio))
    }
    /// The background moved towards the text colour, for panels and buttons.
    pub fn raised(&self, amount: f32) -> Color32 {
        self.background().lerp_to_gamma(self.foreground(), amount)
    }
    pub fn panel(&self) -> Color32 {
        self.raised(0.04)
    }
    pub fn muted(&self) -> Color32 {
        readable(self.raised(0.5), self.panel(), 3.5)
    }
    pub fn red(&self) -> Color32 {
        readable(self.ansi(1), self.panel(), 3.5)
    }
    pub fn green(&self) -> Color32 {
        readable(self.ansi(2), self.panel(), 3.5)
    }
    pub fn amber(&self) -> Color32 {
        readable(self.ansi(3), self.panel(), 3.5)
    }
    pub fn accent(&self) -> Color32 {
        readable(self.terminal(4, false), self.panel(), 3.0)
    }

    pub fn visuals(&self) -> egui::Visuals {
        let mut v = if self.light {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        let text = self.foreground();
        let strong = if self.light {
            text.lerp_to_gamma(Color32::BLACK, 0.3)
        } else {
            let whiter = if self.one_ink() { 0.15 } else { 0.4 };
            text.lerp_to_gamma(Color32::WHITE, whiter)
        };
        let border = Stroke::new(1.0, self.raised(0.2));
        v.panel_fill = self.panel();
        v.window_fill = self.raised(0.06);
        v.window_stroke = border;
        v.extreme_bg_color = self.background();
        v.faint_bg_color = self.raised(0.08);
        v.weak_text_color = Some(self.muted());
        v.hyperlink_color = self.accent();
        v.error_fg_color = self.red();
        v.warn_fg_color = self.amber();
        v.selection.bg_fill = self.selection();
        v.selection.stroke = Stroke::new(1.0, readable(strong, self.selection(), 4.5));
        let w = &mut v.widgets;
        for (widget, fill, color) in [
            (&mut w.noninteractive, 0.06, text),
            (&mut w.inactive, 0.13, text),
            (&mut w.hovered, 0.2, strong),
            (&mut w.active, 0.26, strong),
            (&mut w.open, 0.16, text),
        ] {
            widget.bg_fill = self.raised(fill);
            widget.weak_bg_fill = self.raised(fill);
            widget.fg_stroke.color = color;
        }
        w.noninteractive.bg_stroke = border;
        w.hovered.bg_stroke = Stroke::new(1.0, self.raised(0.35));
        w.active.bg_stroke = Stroke::new(1.0, self.accent());
        w.open.bg_stroke = border;
        v
    }
}

/// Hue in degrees, then saturation and value from 0 to 1.
fn hue(c: Color32) -> (f32, f32, f32) {
    let hsv = egui::ecolor::Hsva::from(c);
    let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0);
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let saturation = if high > 0.0 { 1.0 - low / high } else { 0.0 };
    (hsv.h * 360.0, saturation, high)
}

fn luminance(c: Color32) -> f32 {
    let linear = egui::Rgba::from(c);
    0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b()
}

/// The WCAG contrast ratio: 1 is invisible, 21 is black on white.
fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

/// Darkens or lightens `color` just enough to be read on `background`.
pub fn readable(color: Color32, background: Color32, ratio: f32) -> Color32 {
    let away = if luminance(background) > 0.18 {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    (0..=10)
        .map(|i| color.lerp_to_gamma(away, i as f32 / 10.0))
        .find(|c| contrast(*c, background) >= ratio)
        .unwrap_or(away)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_join_personal_and_bundled_themes() {
        let make = |name, group| {
            let colors = r##"{"background":"#000000","foreground":"#ffffff"}"##;
            let theme = theme_files::colors(colors).unwrap();
            &*Box::leak(Box::new(theme.called(name, group, "")))
        };
        let themes = grouped(vec![
            make("Pikachu", "Pokemon"),
            make("Dante", "DMC"),
            make("Mist", "Environmental"),
            make("Squirtle", "Pokemon"),
        ]);
        let sections: Vec<_> = themes.chunk_by(|a, b| a.group == b.group).collect();
        for (group, names) in [
            ("Pokemon", &["Pikachu", "Squirtle"][..]),
            ("DMC", &["Dante"][..]),
            (
                "Hacker",
                &["Reactor", "Circuit Board", "Arcade", "Neon Drive", "Hacker"][..],
            ),
            (
                "Environmental",
                &[
                    "Storm",
                    "Matrix Rain",
                    "Mist",
                    "Hyperspace",
                    "Nebula",
                    "Event Horizon",
                ][..],
            ),
        ] {
            let section = sections.iter().find(|v| v[0].group == group).unwrap();
            assert!(names
                .iter()
                .all(|name| section.iter().any(|t| t.name == *name)));
        }
    }

    #[test]
    fn every_theme_is_readable() {
        let themes = all();
        assert_eq!(themes.len(), 48, "a theme in a file has a mistake");
        let grouped = themes.chunk_by(|a, b| a.group == b.group).count();
        assert_eq!(grouped, 5, "a group is split up");
        for (i, t) in themes.iter().enumerate() {
            let n = t.name;
            if !t.shader.is_empty() {
                assert_eq!(crate::scene::check(t.shader), Ok(()), "{n}");
            }
            assert!(
                themes[..i].iter().all(|o| o.name != n),
                "{n} is listed twice"
            );
            assert_eq!(t.light, luminance(t.background()) > 0.18, "{n}");
            assert!(contrast(t.foreground(), t.background()) >= 4.5, "{n} text");
            assert!(
                contrast(t.foreground(), t.selection()) >= 3.0,
                "{n} selection"
            );
            for c in [t.muted(), t.red(), t.green(), t.amber(), t.accent()] {
                assert!(contrast(c, t.panel()) >= 3.0, "{n} {c:?}");
            }
        }
    }
    #[test]
    fn agents_colours_follow_the_theme() {
        let rgb = Color32::from_rgb;
        for t in all() {
            let n = t.name;
            for i in [7, 15] {
                assert_eq!(t.terminal(i, false), t.foreground(), "{n}");
            }
            assert_eq!(t.adapt(Color32::WHITE, false), t.foreground(), "{n}");
            // Claude's red, on its own and behind changed lines.
            assert_eq!(t.adapt(rgb(255, 107, 128), false), t.ansi(1), "{n}");
            let removed = t.adapt(rgb(122, 41, 54), true);
            for behind in [removed, t.terminal(2, true), t.terminal(10, true)] {
                for i in 0..16 {
                    let text = t.legible(t.terminal(i, false), behind, 3.0);
                    assert!(contrast(text, behind) >= 2.95, "{n} {i} on {behind:?}");
                }
            }
        }
        let ink = |name: &str| {
            let t = THEMES.iter().find(|t| t.name == name).unwrap();
            t.adapt(rgb(87, 105, 247), false) == t.foreground()
        };
        assert!(ink("Matrix") && ink("Night City") && ink("Amber Terminal"));
        assert!(!ink("Nord") && !ink("Dracula"));
    }
    #[test]
    fn readable_changes_only_what_it_must() {
        assert_eq!(
            readable(Color32::WHITE, Color32::BLACK, 3.0),
            Color32::WHITE
        );
        let fixed = readable(Color32::WHITE, Color32::WHITE, 3.0);
        assert!(contrast(fixed, Color32::WHITE) >= 3.0);
    }
}
