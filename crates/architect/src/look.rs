//! Looks for the display: an e-ink reader, and DOS in text mode.
//!
//! A look is a set of colours for everything that is made of text and lines,
//! and a way to redraw pictures: shades of grey for the e-ink reader, and
//! characters in 16 colours for DOS.

use std::cell::Cell;
use std::sync::{LazyLock, OnceLock};

use eframe::egui::{self, Color32, ColorImage, CornerRadius, FontFamily, Ui};
use font8x8::UnicodeFonts;
use image::{imageops, RgbImage};
use serde::{Deserialize, Serialize};

use crate::theme::Theme;

/// The font family for the e-ink look.
pub const BOOK: &str = "book";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    /// What the sender asked for, or else like the window.
    #[default]
    Auto,
    Window,
    Paper,
    Dos,
}
impl Look {
    pub const ALL: [(Self, &'static str, &'static str); 4] = [
        (
            Self::Auto,
            "Automatic",
            "As the agent asked, or like the window",
        ),
        (Self::Window, "Like the window", "The colours of your theme"),
        (
            Self::Paper,
            "E-ink paper",
            "Shades of grey, like an e-book reader",
        ),
        (Self::Dos, "DOS", "Text mode: pictures become characters"),
    ];
    /// The names that programs use.
    pub fn named(name: &str) -> Result<Self, String> {
        match name {
            "window" => Ok(Self::Window),
            "paper" => Ok(Self::Paper),
            "dos" => Ok(Self::Dos),
            _ => Err("\"look\" must be \"window\", \"paper\" or \"dos\"".into()),
        }
    }
    /// The user's choice goes before the sender's.
    pub fn or(self, sent: Option<&str>) -> Self {
        match self {
            Self::Auto => sent
                .and_then(|name| Self::named(name).ok())
                .unwrap_or(Self::Window),
            chosen => chosen,
        }
    }
    pub fn theme(self) -> Option<&'static Theme> {
        static LOOKS: LazyLock<[Theme; 2]> = LazyLock::new(|| {
            #[rustfmt::skip]
            let paper = [
                0x1d1c1a, 0x2e2d2a, 0x5d5b55, 0x77746c, 0x3f3d39, 0x504e49, 0x66635c, 0x1d1c1a,
                0x807d75, 0x2e2d2a, 0x5d5b55, 0x77746c, 0x3f3d39, 0x504e49, 0x66635c, 0x000000,
            ];
            #[rustfmt::skip]
            let dos = [
                0x000000, 0xff5555, 0x55ff55, 0xffff55, 0x55ffff, 0xff55ff, 0x55ffff, 0xffffff,
                0xaaaaaa, 0xff5555, 0x55ff55, 0xffff55, 0x55ffff, 0xff55ff, 0x55ffff, 0xffffff,
            ];
            let make = |name, back, text, selection, ansi| {
                Theme::make(back, text, Some(selection), Some(ansi)).map(|t| t.called(name, "", ""))
            };
            [
                make("E-ink paper", 0xe8e5db, 0x1d1c1a, 0xc4c0b4, paper),
                make("DOS", 0x0000aa, 0xffffff, 0x555555, dos),
            ]
            .map(|theme| theme.expect("the colours of a look are readable"))
        });
        match self {
            Self::Paper => Some(&LOOKS[0]),
            Self::Dos => Some(&LOOKS[1]),
            Self::Auto | Self::Window => None,
        }
    }
    /// Gives buttons and text in `ui` this look too.
    pub fn dress(self, ui: &mut Ui) {
        let Some(theme) = self.theme() else { return };
        let style = ui.style_mut();
        style.visuals = theme.visuals();
        let family = match self {
            Self::Dos => FontFamily::Monospace,
            _ => FontFamily::Name(BOOK.into()),
        };
        for (kind, font) in &mut style.text_styles {
            if *kind != egui::TextStyle::Monospace {
                font.family = family.clone();
            }
            if self == Self::Dos {
                font.size = (font.size * 0.92).round();
            }
        }
        if self == Self::Dos {
            let w = &mut style.visuals.widgets;
            for widget in [
                &mut w.noninteractive,
                &mut w.inactive,
                &mut w.hovered,
                &mut w.active,
                &mut w.open,
            ] {
                widget.corner_radius = CornerRadius::ZERO;
            }
        }
    }
    /// The closest colour that this look has.
    pub fn tint(self, color: Color32) -> Color32 {
        let [r, g, b, _] = color.to_array().map(|v| f32::from(v) / 255.0);
        match self {
            Self::Paper => shade((bright([r, g, b]) * 15.0).round() / 15.0),
            Self::Dos => {
                let [r, g, b] = CGA[nearest([r, g, b])];
                Color32::from_rgb(r, g, b)
            }
            Self::Auto | Self::Window => color,
        }
    }
    /// How pages are changed to fit. Their own layout stays.
    pub fn css(self) -> &'static str {
        match self {
            Self::Paper => "html{filter:grayscale(1) contrast(1.12) sepia(.14) brightness(.95)}",
            Self::Dos => {
                "*:not(i):not([class*=icon]){font-family:Consolas,monospace!important}\
                 *{border-radius:0!important;box-shadow:none!important;text-shadow:none!important}\
                 img,video,canvas{image-rendering:pixelated}\
                 html{filter:saturate(1.9) contrast(1.35)}"
            }
            Self::Auto | Self::Window => "",
        }
    }
}

thread_local! {
    static WORN: Cell<Option<&'static Theme>> = const { Cell::new(None) };
}
/// The theme of the look that is being drawn.
pub fn worn() -> Option<&'static Theme> {
    WORN.get()
}
/// Draws with the colours of a look instead of the window's theme.
pub fn wear<T>(look: Look, draw: impl FnOnce() -> T) -> T {
    let before = WORN.replace(look.theme());
    let done = draw();
    WORN.set(before);
    done
}

/// A line of text in a drawing: where it starts, how wide it is, and its
/// middle, as parts of the drawing's size.
#[derive(Clone, Debug)]
pub struct Words {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub color: Color32,
}

fn bright(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// Puts a picture on a ground. One that is mostly see-through and was drawn
/// for the other kind of ground gets its brightness turned round.
fn flatten(image: &ColorImage, ground: [f32; 3]) -> (RgbImage, bool) {
    let (mut covered, mut light) = (0.0f64, 0.0f64);
    for p in image.pixels() {
        let [r, g, b, a] = p.to_array().map(|v| f32::from(v) / 255.0);
        covered += f64::from(a);
        light += f64::from(bright([r, g, b])); // already times alpha
    }
    let light = (light / covered.max(1.0)) as f32;
    let open = covered < image.pixels().len() as f64 * 0.6;
    let hidden = (light - bright(ground)).abs() < 0.25;
    let turn = open && hidden;
    let [width, height] = image.resolution().map(|n| n as u32);
    let pixels = image.pixels().iter().flat_map(|p| {
        let [r, g, b, a] = p.to_array().map(|v| f32::from(v) / 255.0);
        let mut c = [r, g, b];
        if turn {
            let shift = a - 2.0 * bright(c);
            c = c.map(|v| (v + shift).clamp(0.0, a));
        }
        [0, 1, 2].map(|i| ((c[i] + ground[i] * (1.0 - a)) * 255.0).round() as u8)
    });
    let pixels: Vec<u8> = pixels.collect();
    let made = RgbImage::from_raw(width, height, pixels);
    (made.unwrap_or_else(|| RgbImage::new(1, 1)), turn)
}

/// Redraws a picture for a look. `words` are the texts of a drawing, which
/// then is without them.
pub fn redraw(look: Look, image: ColorImage, words: Option<&[Words]>) -> ColorImage {
    match look {
        Look::Paper => paper(&image, words.is_some()),
        Look::Dos => match words {
            Some(words) => diagram(&image, words).draw(),
            None => photo(&image),
        },
        Look::Auto | Look::Window => image,
    }
}

/// The greys of an e-ink screen. Photos get its grain too, as its few greys
/// are mixed from dots.
fn paper(image: &ColorImage, drawing: bool) -> ColorImage {
    let (flat, _) = flatten(image, [1.0; 3]);
    let (side, steps) = if drawing { (2400, 15.0) } else { (900, 7.0) };
    let flat = shrink(flat, side);
    let (w, h) = (flat.width() as usize, flat.height() as usize);
    let mut grey: Vec<f32> = flat
        .pixels()
        .map(|p| bright(p.0.map(|v| f32::from(v) / 255.0)))
        // Lines in the middle colours of a diagram would be pale.
        .map(|v| if drawing { v * v } else { v })
        .collect();
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let wanted = grey[y * w + x];
            // A little chance keeps the dots from forming patterns.
            let chance = if drawing {
                0.0
            } else {
                chance(y * w + x) - 0.5
            };
            let step = (wanted * steps + chance * 0.9).round() / steps;
            let step = step.clamp(0.0, 1.0);
            if !drawing {
                // The rest goes to the neighbours that are still to come.
                let rest = wanted - step;
                let mut pass = |dx: isize, dy: usize, part: f32| {
                    let at = x as isize + dx;
                    if (0..w as isize).contains(&at) && y + dy < h {
                        grey[(y + dy) * w + at as usize] += rest * part / 16.0;
                    }
                };
                pass(1, 0, 7.0);
                pass(-1, 1, 3.0);
                pass(0, 1, 5.0);
                pass(1, 1, 1.0);
            }
            pixels.push(shade(step));
        }
    }
    ColorImage::new([w, h], pixels)
}

/// From ink at 0 to the page at 1.
fn shade(step: f32) -> Color32 {
    let (ink, page) = ([29.0, 28.0, 26.0], [232.0, 229.0, 219.0]);
    let [r, g, b] = [0, 1, 2].map(|i| (ink[i] + (page[i] - ink[i]) * step) as u8);
    Color32::from_rgb(r, g, b)
}

/// Looks random from 0 to 1, but is the same every time.
fn chance(n: usize) -> f32 {
    let mut n = (n as u32).wrapping_mul(0x9e37_79b9);
    n = (n ^ n >> 15).wrapping_mul(0x85eb_ca6b);
    (n ^ n >> 13) as f32 / u32::MAX as f32
}

fn shrink(image: RgbImage, side: u32) -> RgbImage {
    let longest = image.width().max(image.height());
    if longest <= side {
        return image;
    }
    let size = |n: u32| (n * side / longest).max(1);
    let (w, h) = (size(image.width()), size(image.height()));
    imageops::resize(&image, w, h, imageops::FilterType::Triangle)
}

/// The 16 colours of the time, dark ones first.
#[rustfmt::skip]
const CGA: [[u8; 3]; 16] = [
    [0, 0, 0], [0, 0, 170], [0, 170, 0], [0, 170, 170], [170, 0, 0], [170, 0, 170], [170, 85, 0], [170, 170, 170],
    [85, 85, 85], [85, 85, 255], [85, 255, 85], [85, 255, 255], [255, 85, 85], [255, 85, 255], [255, 255, 85], [255, 255, 255],
];
const BLUE: usize = 1;

fn nearest(c: [f32; 3]) -> usize {
    let away = |i: &usize| -> f32 {
        let d = [0, 1, 2].map(|k| f32::from(CGA[*i][k]) / 255.0 - c[k]);
        d.iter().map(|d| d * d).sum()
    };
    let order = |a: &usize, b: &usize| away(a).total_cmp(&away(b));
    (0..16).min_by(order).unwrap_or(0)
}

/// 8 by 8 dots, one byte to a row, the left dot in the lowest bit.
type Glyph = [u8; 8];

fn glyph(c: char) -> Glyph {
    // The font lacks the arrowheads that DOS had.
    match c {
        '►' => return [0x03, 0x0f, 0x3f, 0xff, 0xff, 0x3f, 0x0f, 0x03],
        '◄' => return [0xc0, 0xf0, 0xfc, 0xff, 0xff, 0xfc, 0xf0, 0xc0],
        '▲' => return [0x18, 0x18, 0x3c, 0x3c, 0x7e, 0x7e, 0xff, 0xff],
        '▼' => return [0xff, 0xff, 0x7e, 0x7e, 0x3c, 0x3c, 0x18, 0x18],
        _ => {}
    }
    let c = match c {
        '–' | '—' | '−' => '-',
        '‘' | '’' => '\'',
        '“' | '”' => '"',
        '•' | '●' => '*',
        '…' => '.',
        '→' | '▶' => '>',
        '←' | '◀' => '<',
        '↑' => '^',
        '↓' => 'v',
        '×' => 'x',
        other => other,
    };
    font8x8::BASIC_FONTS
        .get(c)
        .or_else(|| font8x8::LATIN_FONTS.get(c))
        .or_else(|| font8x8::BOX_FONTS.get(c))
        .or_else(|| font8x8::BLOCK_FONTS.get(c))
        .or_else(|| font8x8::GREEK_FONTS.get(c))
        .or_else(|| font8x8::HIRAGANA_FONTS.get(c))
        .or_else(|| font8x8::BASIC_FONTS.get('?'))
        .unwrap_or_default()
}

/// One place on a text screen: a character and its two colours.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    c: char,
    front: usize,
    back: usize,
}
struct Screen {
    columns: usize,
    spots: Vec<Spot>,
}
impl Screen {
    /// Characters are twice as high as wide.
    fn draw(&self) -> ColorImage {
        let rows = self.spots.len() / self.columns;
        let (w, h) = (self.columns * 8, rows * 16);
        let mut pixels = vec![Color32::BLACK; w * h];
        for (n, spot) in self.spots.iter().enumerate() {
            let (x, y) = (n % self.columns * 8, n / self.columns * 16);
            let dots = glyph(spot.c);
            let [front, back] = [spot.front, spot.back].map(|i| {
                let [r, g, b] = CGA[i];
                Color32::from_rgb(r, g, b)
            });
            for dy in 0..16 {
                for dx in 0..8 {
                    let on = dots[dy / 2] >> dx & 1 == 1;
                    pixels[(y + dy) * w + x + dx] = if on { front } else { back };
                }
            }
        }
        ColorImage::new([w, h], pixels)
    }
}

/// More would be a picture too high for the graphics card.
const MAX_ROWS: usize = 500;
/// As many columns as wanted, or fewer for a picture that is long and narrow.
fn fitting(image: &RgbImage, wanted: usize) -> usize {
    let most = 2 * MAX_ROWS * image.width() as usize / image.height().max(1) as usize;
    wanted.min(most.max(1))
}

/// Cuts a picture into the cells of a text screen of this many columns, each
/// 8 by 8 dots. `lines` keeps thin lines and their colours.
fn cells(image: &RgbImage, columns: usize, lines: bool) -> Vec<[[f32; 3]; 64]> {
    let (w, h) = (image.width() as f32, image.height() as f32);
    let rows = (h / w * columns as f32 / 2.0).round().max(1.0) as usize;
    let rows = rows.min(MAX_ROWS);
    let (wide, high) = (columns as u32 * 8, rows as u32 * 8);
    let mut small = imageops::resize(image, wide, high, imageops::FilterType::Triangle);
    if lines && image.width() > wide {
        // Of all that falls on a dot, take what stands out the most in its cell.
        let means = imageops::resize(
            image,
            columns as u32,
            rows as u32,
            imageops::FilterType::Triangle,
        );
        let part = |i: u32, of: u32, whole: u32| {
            let at = |i: u32| (u64::from(i) * u64::from(whole) / u64::from(of)) as u32;
            at(i)..at(i + 1).max(at(i) + 1).min(whole)
        };
        for (x, y, dot) in small.enumerate_pixels_mut() {
            let mean = means.get_pixel(x / 8, y / 8).0;
            let away = |p: &[u8; 3]| -> u32 {
                let each = p.iter().zip(mean);
                each.map(|(a, b)| u32::from(a.abs_diff(b)).pow(2)).sum()
            };
            let all = part(y, high, image.height())
                .flat_map(|y| part(x, wide, image.width()).map(move |x| (x, y)))
                .map(|(x, y)| image.get_pixel(x, y).0);
            dot.0 = all.max_by_key(away).unwrap_or(mean);
        }
    }
    (0..rows * columns)
        .map(|n| {
            let (x, y) = (n % columns * 8, n / columns * 8);
            std::array::from_fn(|i| {
                let p = small.get_pixel((x + i % 8) as u32, (y + i / 8) as u32);
                p.0.map(|v| f32::from(v) / 255.0)
            })
        })
        .collect()
}

/// A softer copy, so that shapes match even if they are a dot apart.
fn soften(from: &[f32; 64]) -> [f32; 64] {
    std::array::from_fn(|i| {
        let (x, y) = (i % 8, i / 8);
        let (mut sum, mut count) = (0.0, 0.0);
        for ny in y.saturating_sub(1)..=(y + 1).min(7) {
            for nx in x.saturating_sub(1)..=(x + 1).min(7) {
                sum += from[ny * 8 + nx];
                count += 1.0;
            }
        }
        sum / count
    })
}

/// A photo in coloured characters on black. Each character is the one whose
/// shape and weight come closest to its part of the photo.
fn photo(image: &ColorImage) -> ColorImage {
    static SHAPES: OnceLock<Vec<(char, [f32; 64])>> = OnceLock::new();
    let shapes = SHAPES.get_or_init(|| {
        let all = (' '..='~').chain(['░', '▒', '▓', '█']);
        all.map(|c| {
            let dots = glyph(c);
            let dots = std::array::from_fn(|i| f32::from(dots[i / 8] >> (i % 8) & 1));
            (c, soften(&dots))
        })
        .collect()
    });
    let (flat, _) = flatten(image, [0.0; 3]);
    let columns = fitting(&flat, (flat.width() as usize / 8).clamp(40, 110));
    let all = cells(&flat, columns, false).into_iter().enumerate();
    let spots = all.map(|(n, cell)| {
        let mean = [0, 1, 2].map(|k| cell.iter().map(|p| p[k]).sum::<f32>() / 64.0);
        let high = mean[0].max(mean[1]).max(mean[2]);
        // The colour at full strength; the character then sets how much of it.
        let strength = if high < 0.3 { 0.667 } else { 1.0 };
        let front = match nearest(mean.map(|v| v / high.max(0.01) * strength)) {
            0 => 8,
            other => other,
        };
        let full = bright(CGA[front].map(|v| f32::from(v) / 255.0));
        // Dots on black look darker than they are, so give them more.
        let wanted = cell.map(|p| (bright(p).powf(0.85) / full).min(1.0));
        let wanted = soften(&wanted);
        let weight = wanted.iter().sum::<f32>() / 64.0;
        let even = wanted.iter().all(|v| (v - weight).abs() < 0.12);
        if even {
            // Nothing to draw here, so fill it by weight, mixing neighbours.
            const WEIGHTS: &[u8] = b" .,:;+*oxO%#@";
            let at = weight * 1.7 * (WEIGHTS.len() - 1) as f32 + chance(n) - 0.5;
            let at = (at.round().max(0.0) as usize).min(WEIGHTS.len() - 1);
            let c = char::from(WEIGHTS[at]);
            return Spot { c, front, back: 0 };
        }
        let miss = |shape: &[f32; 64]| -> f32 {
            let each = wanted.iter().zip(shape).map(|(a, b)| (a - b) * (a - b));
            each.sum()
        };
        let best = shapes
            .iter()
            .min_by(|a, b| miss(&a.1).total_cmp(&miss(&b.1)));
        Spot {
            c: best.map_or(' ', |b| b.0),
            front,
            back: 0,
        }
    });
    let spots = spots.collect();
    Screen { columns, spots }.draw()
}

// The sides by which lines leave a cell.
const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const UP: u8 = 4;
const DOWN: u8 = 8;
const LINES: [(char, u8); 11] = [
    ('─', LEFT | RIGHT),
    ('│', UP | DOWN),
    ('┌', RIGHT | DOWN),
    ('┐', LEFT | DOWN),
    ('└', RIGHT | UP),
    ('┘', LEFT | UP),
    ('├', RIGHT | UP | DOWN),
    ('┤', LEFT | UP | DOWN),
    ('┬', LEFT | RIGHT | DOWN),
    ('┴', LEFT | RIGHT | UP),
    ('┼', LEFT | RIGHT | UP | DOWN),
];
fn sides(c: char) -> u8 {
    LINES.iter().find(|l| l.0 == c).map_or(0, |l| l.1)
}
fn line(sides: u8) -> char {
    match sides {
        0 => ' ',
        LEFT | RIGHT => '─', // where a line ends
        UP | DOWN => '│',
        _ => LINES.iter().find(|l| l.1 == sides).map_or(' ', |l| l.0),
    }
}

/// Makes lines meet. One that lies on the border of two cells shows up in
/// both, and the edge of something filled looks like a line.
fn tidy(spots: &mut [Spot], columns: usize) {
    let count = spots.len();
    let next = move |n: usize, side: u8| match side {
        LEFT => (!n.is_multiple_of(columns)).then(|| n - 1),
        RIGHT => (!(n + 1).is_multiple_of(columns)).then_some(n + 1),
        UP => n.checked_sub(columns),
        _ => Some(n + columns).filter(|n| *n < count),
    };
    let before = spots.to_vec();
    for (n, spot) in spots.iter_mut().enumerate() {
        if sides(spot.c) == 0 {
            continue;
        }
        for (side, half) in [(UP, '▀'), (DOWN, '▄'), (LEFT, '▌'), (RIGHT, '▐')] {
            let beside = next(n, side).map(|n| before[n]);
            if beside.is_some_and(|b| b.c == ' ' && b.back == spot.front) {
                spot.c = half;
            }
        }
    }
    for (along, step) in [(UP | DOWN, RIGHT), (LEFT | RIGHT, DOWN)] {
        for n in 0..count {
            let Some(other) = next(n, step) else { continue };
            let (one, two) = (sides(spots[n].c), sides(spots[other].c));
            // All but the last cell of a doubled line go through.
            if one & along != 0 && two & along != 0 && (one & two & along).count_ones() > 0 {
                let left = two & !along;
                spots[other].c = if left.count_ones() > 1 {
                    line(left)
                } else {
                    ' '
                };
            }
        }
    }
    // A side of a box can end below the last cell but one of its top. Join
    // them there, and drop what sticks out.
    let before = spots.to_vec();
    let mut joined = vec![false; count];
    for (n, spot) in spots.iter_mut().enumerate() {
        for (side, back) in [(LEFT, RIGHT), (RIGHT, LEFT), (UP, DOWN), (DOWN, UP)] {
            let all = sides(spot.c);
            let beside = next(n, side).map_or(0, |n| sides(before[n].c));
            if all != 0 && all & side == 0 && beside & back != 0 {
                spot.c = line(all | side);
                joined[n] = true;
            }
        }
    }
    for n in (0..count).filter(|n| joined[*n]) {
        for (side, back) in [(LEFT, RIGHT), (RIGHT, LEFT), (UP, DOWN), (DOWN, UP)] {
            let Some(end) = next(n, side).filter(|_| sides(spots[n].c) & side != 0) else {
                continue;
            };
            let all = sides(spots[end].c);
            let goes_on = [LEFT, RIGHT, UP, DOWN].into_iter().any(|s| {
                let on = next(end, s).map_or(' ', |n| spots[n].c);
                s != back && all & s != 0 && on != ' '
            });
            if all != 0 && !goes_on {
                spots[end].c = ' ';
            }
        }
    }
    let before = spots.to_vec();
    for (n, spot) in spots.iter_mut().enumerate() {
        let all = sides(spot.c);
        let meets = |side: &u8| {
            let beside = next(n, *side).map_or(' ', |n| before[n].c);
            let back = match *side {
                LEFT => RIGHT,
                RIGHT => LEFT,
                UP => DOWN,
                _ => UP,
            };
            // Shapes and letters take a line from any side.
            beside != ' ' && (sides(beside) == 0 || sides(beside) & back != 0)
        };
        if all != 0 {
            let kept = [LEFT, RIGHT, UP, DOWN].into_iter().filter(|s| all & s != 0);
            spot.c = line(kept.filter(meets).sum());
        }
    }
}

/// The character for the dots that stand out in a cell.
fn stroke(dots: u64) -> char {
    let count = dots.count_ones();
    // Lines are at most four dots thick.
    let block = |n: usize| 0x1f_1f1f_1f1fu64 << n;
    let solid = (0..4).any(|y| (0..4).any(|x| dots & block(y * 8 + x) == block(y * 8 + x)));
    let on = |x: usize, y: usize| dots >> (y * 8 + x) & 1 == 1;
    let side = |at: &dyn Fn(usize) -> bool| {
        let places: Vec<usize> = (0..8).filter(|i| at(*i)).collect();
        let middle = places.iter().sum::<usize>() as f32 / places.len().max(1) as f32;
        // A line along this side only touches it.
        (1..=5).contains(&places.len()).then_some(middle)
    };
    let left = side(&|y| on(0, y));
    let right = side(&|y| on(7, y));
    let top = side(&|x| on(x, 0));
    let bottom = side(&|x| on(x, 7));
    if !solid {
        let slope = |a: Option<f32>, b: Option<f32>| a.zip(b).map_or(0.0, |(a, b)| b - a);
        let steep = [slope(left, right), slope(top, bottom)];
        match steep.into_iter().find(|s| s.abs() > 3.5) {
            Some(s) if s > 0.0 => return '\\',
            Some(_) => return '/',
            None => {}
        }
        let sides = [left, right, top, bottom].map(|s| s.is_some());
        // Lines along an edge of the cell count too.
        let along = |row: usize| (0..8).filter(|x| on(*x, row)).count() >= 7;
        let down = |column: usize| (0..8).filter(|y| on(column, *y)).count() >= 7;
        let flat = [0, 1, 6, 7].into_iter().any(along) && count <= 32;
        let upright = [0, 1, 6, 7].into_iter().any(down) && count <= 32;
        let all = [
            (LEFT, sides[0] || flat),
            (RIGHT, sides[1] || flat),
            (UP, sides[2] || upright),
            (DOWN, sides[3] || upright),
        ];
        let all: u8 = all.into_iter().filter(|s| s.1).map(|s| s.0).sum();
        if all.count_ones() > 1 {
            return line(all);
        }
    }
    let shapes = [
        ' ', '·', '.', '\'', '-', '/', '\\', 'o', '*', '►', '◄', '▲', '▼', '▀', '▄', '▌', '▐', '█',
        '▖', '▗', '▘', '▝', '▙', '▛', '▜', '▟',
    ];
    let miss = |c: &char| (u64::from_le_bytes(glyph(*c)) ^ dots).count_ones();
    shapes.into_iter().min_by_key(miss).unwrap_or(' ')
}

/// A drawing as a text screen: lines become box characters, and its words
/// stay words.
fn diagram(image: &ColorImage, words: &[Words]) -> Screen {
    let ground = CGA[BLUE].map(|v| f32::from(v) / 255.0);
    let (flat, turned) = flatten(image, ground);
    // Wide enough for most of the words to fit in their place.
    let mut each: Vec<f32> = words
        .iter()
        .filter(|w| w.width > 0.0)
        .map(|w| w.text.chars().count() as f32 / w.width)
        .collect();
    each.sort_by(f32::total_cmp);
    let wanted = each.get(each.len() * 9 / 10).copied().unwrap_or(100.0);
    let columns = fitting(&flat, (wanted.ceil() as usize).clamp(60, 200));
    let mut spots: Vec<Spot> = cells(&flat, columns, true).iter().map(draw_cell).collect();
    tidy(&mut spots, columns);
    let rows = spots.len() / columns;
    for w in words {
        let text: Vec<char> = w.text.chars().collect();
        let middle = (w.x + w.width / 2.0) * columns as f32;
        let start = (middle - text.len() as f32 / 2.0).round().max(0.0) as usize;
        let row = ((w.y * rows as f32) as usize).min(rows - 1);
        for (i, c) in text.into_iter().enumerate() {
            let x = start + i;
            if x >= columns {
                break;
            }
            let spot = &mut spots[row * columns + x];
            let mut color = w.color.to_array().map(|v| f32::from(v) / 255.0);
            if turned {
                let shift = 1.0 - 2.0 * bright([color[0], color[1], color[2]]);
                color = color.map(|v| (v + shift).clamp(0.0, 1.0));
            }
            let light = |i: usize| bright(CGA[i].map(|v| f32::from(v) / 255.0));
            let mut front = nearest([color[0], color[1], color[2]]);
            if (light(front) - light(spot.back)).abs() < 0.3 {
                front = if light(spot.back) > 0.5 { 0 } else { 15 };
            }
            *spot = Spot {
                c,
                front,
                back: spot.back,
            };
        }
    }
    Screen { columns, spots }
}

fn draw_cell(cell: &[[f32; 3]; 64]) -> Spot {
    // The two dots that differ most are the two colours.
    let away =
        |a: &[f32; 3], b: &[f32; 3]| -> f32 { (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum() };
    let furthest = |from: &[f32; 3]| {
        let order = |a: &&[f32; 3], b: &&[f32; 3]| away(a, from).total_cmp(&away(b, from));
        cell.iter().max_by(order).copied().unwrap_or(*from)
    };
    let one = furthest(&cell[27]);
    let two = furthest(&one);
    if away(&one, &two) < 0.03 {
        let back = nearest(one);
        return Spot {
            c: ' ',
            front: back,
            back,
        };
    }
    let near_two = |p: &[f32; 3]| away(p, &two) < away(p, &one);
    let mut dots = 0u64;
    for (i, p) in cell.iter().enumerate() {
        dots |= u64::from(near_two(p)) << i;
    }
    let (mut back, mut front) = (one, two);
    if dots.count_ones() > 32 {
        (back, front) = (two, one);
        dots = !dots;
    }
    let (back, front) = (nearest(back), nearest(front));
    let c = if back == front { ' ' } else { stroke(dots) };
    Spot { c, front, back }
}

/// Whether a text is a drawing made of characters, which falls apart if it is
/// wrapped or in a font with letters of different widths.
pub fn is_character_art(text: &str) -> bool {
    let drawn = |c: char| ('\u{2500}'..='\u{259f}').contains(&c);
    let gaps = |line: &&str| line.trim().contains("   ");
    let art = |line: &&str| {
        let signs = line.chars().filter(|c| "|/\\_+-=<>*#".contains(*c)).count();
        signs >= 3 && signs * 3 >= line.chars().filter(|c| !c.is_whitespace()).count()
    };
    text.contains(drawn)
        || text.lines().filter(gaps).count() >= 2
        || text.lines().filter(art).count() >= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_chooses_before_the_sender() {
        assert_eq!(Look::Auto.or(Some("paper")), Look::Paper);
        assert_eq!(Look::Auto.or(None), Look::Window);
        assert_eq!(Look::Dos.or(Some("paper")), Look::Dos);
        assert!(Look::named("crt").is_err());
        for (look, ..) in Look::ALL {
            let name = look.theme().map(|t| t.name);
            assert_eq!(wear(look, || worn().map(|t| t.name)), name);
        }
        assert!(worn().is_none());
    }

    #[test]
    fn paper_is_grey_and_keeps_light_drawings_visible() {
        let white = Color32::WHITE;
        let mut pixels = vec![Color32::TRANSPARENT; 100];
        pixels[40..50].fill(white);
        let drawn = redraw(Look::Paper, ColorImage::new([10, 10], pixels), Some(&[]));
        let light = |i: usize| drawn.pixels()[i].r();
        assert!(light(0) > 200 && light(45) < 60, "a white line is lost");
        let red = ColorImage::new([64, 64], vec![Color32::from_rgb(200, 30, 30); 64 * 64]);
        let seen = redraw(Look::Paper, red, None);
        assert!(seen.pixels().iter().all(|p| p.r().abs_diff(p.b()) < 20));
    }

    #[test]
    fn dos_draws_lines_and_keeps_words() {
        // A box on nothing, at the size drawings have before they shrink.
        let (w, h) = (2560, 1280);
        let mut pixels = vec![Color32::TRANSPARENT; w * h];
        for y in 0..h {
            for x in 0..w {
                let across = (332..=1600).contains(&x);
                let down = (332..=985).contains(&y);
                let edge = across && ((332..=344).contains(&y) || (972..=985).contains(&y))
                    || down && (332..=344).contains(&x);
                if edge {
                    pixels[y * w + x] = Color32::from_rgb(255, 255, 85);
                }
            }
        }
        let image = ColorImage::new([w, h], pixels);
        let (flat, _) = flatten(&image, CGA[BLUE].map(|v| f32::from(v) / 255.0));
        let mut spots: Vec<Spot> = cells(&flat, 80, true).iter().map(draw_cell).collect();
        tidy(&mut spots, 80);
        let line = |row: usize| -> String { spots[row * 80..][..80].iter().map(|s| s.c).collect() };
        let all: Vec<String> = (0..20).map(line).collect();
        let all = all.join("\n");
        assert!(line(5).contains("┌───────"), "{all}");
        assert!(line(10).contains('│'), "{all}");
        assert!(line(15).contains("└───────"), "{all}");
        assert_eq!((spots[0].c, spots[0].back), (' ', BLUE));
        assert_eq!(CGA[spots[5 * 80 + 20].front], [255, 255, 85], "pale");

        let words = [Words {
            text: "HELLO".into(),
            x: 0.5,
            y: 0.5,
            width: 5.0 / 80.0,
            color: Color32::WHITE,
        }];
        let size = redraw(Look::Dos, image, Some(&words)).resolution();
        assert_eq!(size, [640, 320]);
        let grey = ColorImage::new([300, 200], vec![Color32::from_gray(128); 60_000]);
        let seen = redraw(Look::Dos, grey, None);
        assert!(seen.pixels().iter().any(|p| p.r() > 0));
    }

    /// A texture that is too large ends the program.
    #[test]
    fn any_shape_fits_the_graphics_card() {
        for (w, h) in [(1, 8192), (8192, 1), (100, 8000), (400, 8192), (1, 1)] {
            for look in [Look::Paper, Look::Dos] {
                for words in [None, Some(&[][..])] {
                    let image = ColorImage::new([w, h], vec![Color32::from_gray(99); w * h]);
                    let size = redraw(look, image, words).resolution();
                    assert!(
                        size.iter().all(|n| (1..=8192).contains(n)),
                        "{w} x {h}: {size:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_diagram_becomes_a_text_screen() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 400" font-family="Segoe UI" font-size="15">
<defs><marker id="a" markerWidth="8" markerHeight="8" refX="7" refY="4" orient="auto"><path d="M0 0L8 4L0 8z" fill="#888"/></marker></defs>
<g fill="none" stroke-width="2"><rect x="20" y="40" width="140" height="70" stroke="#4a90d9"/><rect x="250" y="40" width="150" height="70" stroke="#5cb85c"/><rect x="480" y="40" width="140" height="70" stroke="#e0a030"/><rect x="250" y="250" width="150" height="90" stroke="#d9534f"/></g>
<g stroke="#888" stroke-width="2" fill="none" marker-end="url(#a)"><path d="M160 75H248"/><path d="M400 75H478"/><path d="M325 110V248"/><path d="M550 110V295H402"/></g>
<g fill="#4a90d9" text-anchor="middle"><text x="90" y="80">Microphone</text></g><text x="325" y="72" fill="#5cb85c" text-anchor="middle">Voice hook</text><text x="325" y="95" fill="#5cb85c" text-anchor="middle">48 to 16 kHz</text>
<text x="550" y="80" fill="#e0a030" text-anchor="middle">Transcriber</text><text x="325" y="290" fill="#d9534f" text-anchor="middle">Claude</text><text x="325" y="315" fill="#d9534f" text-anchor="middle">reads the words</text>
<text x="20" y="25" fill="#888">How your voice reaches the agent</text><circle cx="90" cy="290" r="50" fill="#4a90d9"/></svg>"##;
        let (image, words) = crate::picture::draw_apart(svg, 4096).unwrap();
        let screen = diagram(&image, &words);
        let lines = screen.spots.chunks(screen.columns);
        let lines: Vec<String> = lines.map(|l| l.iter().map(|s| s.c).collect()).collect();
        let all = lines.join("\n");
        for part in [
            "How your voice",
            "Microphone",
            "┌──────",
            "──────┐",
            "└──────",
            "│",
            "─►",
            "◄─",
            "▼",
        ] {
            assert!(all.contains(part), "{part} in\n{all}");
        }
        for corner in ["┌", "┐", "└", "┘"] {
            assert!(all.matches(corner).count() >= 4, "{corner} in\n{all}");
        }
    }

    #[test]
    fn knows_drawings_made_of_characters() {
        assert!(is_character_art("┌──┐\n│hi│\n└──┘"));
        assert!(is_character_art("+----+\n| hi |\n+----+\n"));
        assert!(!is_character_art(
            "Two things changed - see below.\n- One\n- Two\n- Three"
        ));
    }
}
