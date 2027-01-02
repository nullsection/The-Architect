//! Falling letters behind the terminal, for the Matrix Rain theme.
//!
//! The letters, which of them are flipped, and how they move follow Carl
//! Newton's study of the film's opening:
//! <https://carlnewton.github.io/digital-rain-analysis>
//!
//! It falls faster and brighter the harder the agent works, and turns red
//! when the agent needs the user. Now and then something from the film shows.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use eframe::egui::{vec2, Align2, Color32, FontId, Galley, Pos2, Rect, Ui, Vec2};

use crate::{scene, theme};

const FRAME: Duration = Duration::from_millis(66);

/// Scrambles a place into a number that looks random but stays the same.
fn noise(a: usize, b: usize) -> usize {
    let mut n = (a as u64) << 32 ^ b as u64 ^ 0x9e37_79b9_7f4a_7c15;
    for _ in 0..2 {
        n = (n ^ n >> 31).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    }
    (n >> 33) as usize
}

const KANA: &str = "ﾊﾋｼﾂｳｰﾅﾐﾓﾆｻﾜｵﾘﾎﾏｴｷﾑﾃｹﾒｶﾕﾗｾﾈｽﾀﾇ";
/// 6 and 9 look the same in the film.
const OTHERS: &str = "日Z012345789*+:=.<>\"|¦_";

fn letter(n: usize) -> char {
    static ALL: LazyLock<Vec<char>> =
        LazyLock::new(|| KANA.chars().chain(OTHERS.chars()).collect());
    ALL[n % ALL.len()]
}

/// Whether a letter is flipped left to right, and top to bottom.
fn flips(c: char) -> (bool, bool) {
    (matches!(c, '2' | '5' | '9') || KANA.contains(c), c == '3')
}

/// The letters in one column: row, letter, and whether it is lit up. Letters
/// stay where they are; new ones appear below, and the top ones are wiped.
fn column(x: usize, rows: usize, time: f64) -> impl Iterator<Item = (usize, char, bool)> {
    let kind = noise(x, 1);
    let length = 7 + kind % 18;
    let speed = 5.0 + (kind / 18 % 12) as f64;
    let cycle = rows + length + kind / 216 % 25;
    let fallen = time * speed + (noise(x, 2) % 1000) as f64;
    let (head, round) = (fallen as usize % cycle, fallen as usize / cycle);
    let string = noise(x, round + 3);
    // Some columns rest for a round, some are lit at the end, and in some all
    // letters change.
    let falls = !string.is_multiple_of(4);
    let lit = (string / 4).is_multiple_of(5);
    let restless = (string / 20).is_multiple_of(8);
    // Letters that change all do so at the same moment.
    let turn = (time * 5.0) as usize;
    (0..length)
        .filter(move |_| falls)
        .filter_map(move |behind| {
            let y = head.checked_sub(behind).filter(|y| *y < rows)?;
            let place = noise(string, y);
            let changes = restless || place.is_multiple_of(6);
            let c = letter(noise(place, if changes { turn } else { 0 }));
            Some((y, c, lit && behind == 0))
        })
}

/// Something may happen once in this many seconds.
const ROUND: f64 = 45.0;
const LASTS: f64 = 9.0;
const SAYINGS: [&str; 9] = [
    "Wake up, Neo…",
    "The Matrix has you…",
    "Follow the white rabbit.",
    "Knock, knock, Neo.",
    "There is no spoon.",
    "I know kung fu.",
    "Free your mind.",
    "He is the One.",
    "Dodge this.",
];
const RABBIT: [&str; 3] = [r"(\_/)", "(o.o)", r#"(")(")"#];

#[derive(Debug, PartialEq)]
enum Happening {
    /// A line that types itself, and the row it is in, as a part of them all.
    Says(&'static str, f32),
    /// The white rabbit hops past.
    Rabbit,
    /// A glitch: the rain repeats the same moment.
    DejaVu,
    Nothing,
}
fn happening(round: usize) -> Happening {
    let n = noise(round, 77);
    match n % 8 {
        0..=3 => Happening::Says(
            SAYINGS[n / 8 % SAYINGS.len()],
            0.2 + 0.6 * (n / 512 % 100) as f32 / 100.0,
        ),
        4 => Happening::Rabbit,
        5 => Happening::DejaVu,
        _ => Happening::Nothing,
    }
}

/// Draws the rain in the cells that are `free`.
pub fn draw(ui: &Ui, area: Rect, cell: Vec2, font: &FontId, free: impl Fn(usize, usize) -> bool) {
    let theme = theme::current();
    if !theme.rains() {
        return;
    }
    let painter = ui.painter_at(area);
    let (cols, rows) = (area.width() / cell.x, area.height() / cell.y);
    let moves = theme::moves();
    let now = if moves {
        scene::clock(ui.input(|i| i.time))
    } else {
        20.0
    };
    let signals = if moves {
        scene::signals(ui)
    } else {
        Default::default()
    };
    let (round, since) = ((now / ROUND) as usize, now % ROUND);
    let happening = match moves && since < LASTS {
        true => happening(round),
        false => Happening::Nothing,
    };
    let mut time = now + f64::from(signals.rush()) * 2.5;
    if happening == Happening::DejaVu && since < 2.4 {
        time -= since - since % 0.6; // the same again, four times
    }
    // The rest is dimmer than any text.
    let bright = 0.36 + 0.2 * signals.power() + 0.25 * signals.finished();
    let red = theme.red();
    let (lit, plain) = (
        theme.foreground().lerp_to_gamma(Color32::WHITE, 0.6),
        theme
            .raised(bright)
            .lerp_to_gamma(red.gamma_multiply(0.6), signals.waiting() * 0.8),
    );
    let extra = written(&happening, since, cols as usize, rows as usize);
    // All of it or nothing, as half a line says little.
    let extra = match extra.iter().all(|(x, y, _)| free(*x, *y)) {
        true => extra,
        false => Vec::new(),
    };
    for (x, y, c) in &extra {
        let at = area.min + vec2(*x as f32 * cell.x, *y as f32 * cell.y);
        painter.text(at, Align2::LEFT_TOP, *c, font.clone(), lit);
    }
    let free = |x: usize, y: usize| {
        let near = |(a, b, _): &(usize, usize, char)| *b == y && a.abs_diff(x) < 2;
        free(x, y) && !extra.iter().any(near)
    };
    // A frame shows each letter many times. They are not kept for longer, as
    // egui may move them in its texture.
    let mut shapes: HashMap<char, Arc<Galley>> = HashMap::new();
    for x in 0..cols as usize {
        for (y, c, bright) in column(x, rows as usize, time) {
            if !free(x, y) {
                continue;
            }
            let galley = shapes.entry(c).or_insert_with(|| {
                // Without a colour, which differs.
                let plain = painter.layout_no_wrap(c.into(), font.clone(), Color32::PLACEHOLDER);
                shape(plain, c, cell.x)
            });
            let at = area.min + vec2(x as f32 * cell.x, y as f32 * cell.y);
            painter.galley(at, galley.clone(), if bright { lit } else { plain });
        }
    }
    if moves {
        let focused = ui.input(|i| i.focused);
        ui.ctx()
            .request_repaint_after(if focused { FRAME } else { scene::SLOW_FRAME });
    }
}

/// The characters to write in the rain: column, row, character.
fn written(
    happening: &Happening,
    since: f64,
    cols: usize,
    rows: usize,
) -> Vec<(usize, usize, char)> {
    match happening {
        Happening::Says(text, place) => {
            let typed = (since * 9.0) as usize;
            let y = (rows as f32 * place) as usize;
            let x = cols.saturating_sub(text.chars().count()) / 2;
            let letters = text.chars().take(typed).enumerate();
            letters
                .filter(|(i, c)| *c != ' ' && x + i < cols)
                .map(|(i, c)| (x + i, y, c))
                .collect()
        }
        Happening::Rabbit => {
            let x = (since / LASTS * (cols + 5) as f64) as usize;
            let hop = usize::from((since * 3.0) as usize % 2 == 1);
            let top = (rows * 3 / 4).saturating_sub(hop);
            let lines = RABBIT.iter().enumerate();
            lines
                .flat_map(|(y, line)| line.chars().enumerate().map(move |(i, c)| (i, top + y, c)))
                .filter_map(|(i, y, c)| Some(((x + i).checked_sub(5)?, y, c)))
                .filter(|(x, y, _)| *x < cols && *y < rows)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Flips a letter as in the film, and narrows it if it is wider than a cell.
fn shape(galley: Arc<Galley>, c: char, width: f32) -> Arc<Galley> {
    let (across, over) = flips(c);
    let scale = (width / galley.size().x).min(1.0);
    if !across && !over && scale == 1.0 {
        return galley;
    }
    let mut galley = (*galley).clone();
    for placed in &mut galley.rows {
        let mesh = &mut Arc::make_mut(&mut placed.row).visuals.mesh;
        let ends = |of: fn(&Pos2) -> f32| {
            let all = mesh.vertices.iter().map(|v| of(&v.pos));
            all.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)))
        };
        let (top, bottom) = ends(|p| p.y);
        for v in &mut mesh.vertices {
            v.pos.x *= scale;
            if across {
                v.pos.x = width - v.pos.x;
            }
            if over {
                v.pos.y = top + bottom - v.pos.y;
            }
        }
    }
    Arc::new(galley)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_the_films() {
        assert_eq!(KANA.chars().count(), 30);
        assert!(('ｦ'..='ﾝ').contains(&letter(0)) && flips('ﾊ') == (true, false));
        assert_eq!((flips('3'), flips('7')), ((false, true), (false, false)));
        assert!((0..200).all(|n| letter(n) != '6'));
    }
    #[test]
    fn surprises_come_by_and_fit() {
        let mut seen = [false; 4];
        for round in 0..200 {
            let what = happening(round);
            seen[match what {
                Happening::Says(..) => 0,
                Happening::Rabbit => 1,
                Happening::DejaVu => 2,
                Happening::Nothing => 3,
            }] = true;
            for (cols, rows) in [(100, 40), (12, 3)] {
                for tenth in 0..90 {
                    let all = written(&what, f64::from(tenth) / 10.0, cols, rows);
                    assert!(all.iter().all(|(x, y, _)| *x < cols && *y < rows));
                }
            }
        }
        assert_eq!(seen, [true; 4]);
    }
    #[test]
    fn falls_and_stays_in_the_window() {
        let head = |time| column(3, 40, time).map(|(y, ..)| y).max();
        assert!((0..200).any(|i| {
            let time = i as f64 / 10.0;
            matches!((head(time), head(time + 0.4)), (Some(a), Some(b)) if b > a)
        }));
        for x in 0..300 {
            assert!(column(x, 40, x as f64 * 0.37).all(|(y, ..)| y < 40));
        }
    }
}
