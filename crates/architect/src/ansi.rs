//! Text with colours, as terminals take it: `\u{1b}[31m` and the like.

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId, Stroke};

use crate::look::Look;
use crate::terminal_view::xterm;
use crate::theme::Theme;

const ESCAPE: char = '\u{1b}';

pub fn is_colored(text: &str) -> bool {
    text.contains("\u{1b}[")
}

/// Parts of the text, each with the codes before it. Other escapes than
/// colours are left out.
fn parts(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split(ESCAPE).enumerate().map(|(n, part)| {
        let code = part.strip_prefix('[').filter(|_| n > 0);
        let Some(code) = code else {
            return ("", part);
        };
        let Some(end) = code.find(|c: char| ('@'..='~').contains(&c)) else {
            return ("", "");
        };
        let is_color = code[end..].starts_with('m');
        (if is_color { &code[..=end] } else { "" }, &code[end + 1..])
    })
}

/// The text alone.
pub fn plain(text: &str) -> String {
    parts(text).map(|(_, text)| text).collect()
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Style {
    front: Option<Color32>,
    back: Option<Color32>,
    underline: bool,
    strike: bool,
    italic: bool,
    dim: bool,
    swap: bool,
}
impl Style {
    fn apply(&mut self, codes: &str, theme: &Theme, look: Look) {
        // Colons are as good as semicolons.
        let mut codes = codes
            .split([';', ':'])
            .map(|c| c.parse::<u16>().unwrap_or(0));
        while let Some(code) = codes.next() {
            let bright = |n: u16| usize::from(n % 10) + if n >= 90 { 8 } else { 0 };
            match code {
                0 => *self = Self::default(),
                2 => self.dim = true,
                3 => self.italic = true,
                4 => self.underline = true,
                7 => self.swap = true,
                9 => self.strike = true,
                22 => self.dim = false,
                23 => self.italic = false,
                24 => self.underline = false,
                27 => self.swap = false,
                29 => self.strike = false,
                30..=37 | 90..=97 => self.front = Some(theme.ansi(bright(code))),
                40..=47 => self.back = Some(theme.ansi(bright(code))),
                100..=107 => self.back = Some(theme.ansi(bright(code))),
                38 | 48 => {
                    let mut next = || codes.next().map(|n| n.min(255) as u8);
                    let color = match next() {
                        Some(5) => next().map(|i| match i {
                            0..=15 => theme.ansi(i.into()),
                            _ => look.tint(xterm(i)),
                        }),
                        Some(2) => match (next(), next(), next()) {
                            (Some(r), Some(g), Some(b)) => {
                                Some(look.tint(Color32::from_rgb(r, g, b)))
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    match code {
                        38 => self.front = color.or(self.front),
                        _ => self.back = color.or(self.back),
                    }
                }
                39 => self.front = None,
                49 => self.back = None,
                _ => {}
            }
        }
    }
    fn format(&self, font: &FontId, theme: &Theme, look: Look) -> TextFormat {
        let (mut front, mut back) = (self.front.unwrap_or(theme.foreground()), self.back);
        if self.swap {
            (front, back) = (back.unwrap_or(theme.background()), Some(front));
        }
        if self.dim {
            front = front.gamma_multiply(0.6);
        }
        // The sender chose colours without knowing the ground of a look.
        if look.theme().is_some() && back.is_none() {
            front = theme.legible(front, theme.background(), 3.0);
        }
        let line = |on| match on {
            true => Stroke::new(1.0, front),
            false => Stroke::NONE,
        };
        TextFormat {
            font_id: font.clone(),
            color: front,
            background: back.unwrap_or(Color32::TRANSPARENT),
            // Or the background would stick out and cover its neighbours.
            expand_bg: 0.0,
            italics: self.italic,
            underline: line(self.underline),
            strikethrough: line(self.strike),
            ..Default::default()
        }
    }
}

pub fn layout(text: &str, font: &FontId, theme: &Theme, look: Look) -> LayoutJob {
    let (mut job, mut style) = (LayoutJob::default(), Style::default());
    for (codes, text) in parts(text) {
        if let Some(codes) = codes.strip_suffix('m') {
            style.apply(codes, theme, look);
        }
        if !text.is_empty() {
            job.append(text, 0.0, style.format(font, theme, look));
        }
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::THEMES;

    #[test]
    fn reads_colours_and_leaves_out_the_rest() {
        let text =
            "a\u{1b}[38;2;255;136;0mb\u{1b}[1;48;5;232mc\u{1b}[0md\u{1b}[2Je\u{1b}[31mf\u{1b}[9";
        assert_eq!(plain(text), "abcdef");
        assert!(is_colored(text) && !is_colored("[31m"));
        let theme = &THEMES[0];
        let job = layout(text, &FontId::monospace(13.0), theme, Look::Window);
        assert_eq!(job.text, "abcdef");
        let orange = Color32::from_rgb(255, 136, 0);
        let fronts: Vec<_> = job.sections.iter().map(|s| s.format.color).collect();
        let usual = theme.foreground();
        // Neighbours that look the same are joined.
        assert_eq!(fronts, [usual, orange, orange, usual, theme.ansi(1)]);
        assert_eq!(job.sections[2].format.background, Color32::from_gray(8));
        assert_eq!(job.sections[3].format.background, Color32::TRANSPARENT);

        let text = "\u{1b}[38;2;255;240;90mpale\u{1b}[48;2;250;80;80mon red";
        for (look, grey) in [(Look::Paper, true), (Look::Dos, false)] {
            let theme = look.theme().unwrap();
            let job = layout(text, &FontId::monospace(13.0), theme, look);
            let [pale, on_red] = [0, 1].map(|i| &job.sections[i].format);
            let readable = theme.legible(pale.color, theme.background(), 3.0);
            assert_eq!(pale.color, readable, "{look:?}");
            let red = on_red.background;
            assert_eq!(red.r().abs_diff(red.b()) < 20, grey, "{look:?} {red:?}");
        }
    }
}
