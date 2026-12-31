//! Falling letters behind the terminal, for the Matrix Rain theme.
//!
//! The letters, which of them are flipped, and how they move follow Carl
//! Newton's study of the film's opening:
//! <https://carlnewton.github.io/digital-rain-analysis>

use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{vec2, Color32, FontId, Galley, Pos2, Rect, Ui, Vec2};

use crate::theme;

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
    let count = KANA.chars().count() + OTHERS.chars().count();
    let mut all = KANA.chars().chain(OTHERS.chars());
    all.nth(n % count).unwrap_or('0')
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

/// Draws the rain in the cells that are `free`.
pub fn draw(ui: &Ui, area: Rect, cell: Vec2, font: &FontId, free: impl Fn(usize, usize) -> bool) {
    let theme = theme::current();
    if !theme.rains() {
        return;
    }
    let painter = ui.painter_at(area);
    let (cols, rows) = (area.width() / cell.x, area.height() / cell.y);
    let time = ui.input(|i| i.time);
    // The rest is dimmer than any text.
    let (lit, plain) = (
        theme.foreground().lerp_to_gamma(Color32::WHITE, 0.6),
        theme.raised(0.36),
    );
    for x in 0..cols as usize {
        for (y, c, bright) in column(x, rows as usize, time) {
            if !free(x, y) {
                continue;
            }
            // Laid out without a colour, so that each letter is made once.
            let galley = painter.layout_no_wrap(c.into(), font.clone(), Color32::PLACEHOLDER);
            let at = area.min + vec2(x as f32 * cell.x, y as f32 * cell.y);
            painter.galley(
                at,
                shape(galley, c, cell.x),
                if bright { lit } else { plain },
            );
        }
    }
    ui.ctx().request_repaint_after(FRAME);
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
