//! Decodes the images and drawings that programs send.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use eframe::egui::{vec2, Color32, ColorImage, Vec2};
use image::{ImageReader, Limits, RgbaImage};
use resvg::{tiny_skia, usvg};

use crate::board::Item;
use crate::look::{self, Look, Words};
use crate::theme;

const MAX_SIDE: u32 = 16384;

fn reader(bytes: &[u8]) -> Result<ImageReader<Cursor<&[u8]>>, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    Ok(reader)
}
/// Reads only the start of the file.
pub fn size(bytes: &[u8]) -> Result<(u32, u32), String> {
    let size = reader(bytes)?.into_dimensions();
    size.map_err(|e| format!("Not an image The Architect can read: {e}"))
}

fn tree(svg: &str) -> Result<usvg::Tree, String> {
    parse(svg, true)
}
/// Without fonts, text is left out.
fn parse(svg: &str, with_text: bool) -> Result<usvg::Tree, String> {
    static FONTS: OnceLock<usvg::FontdbResolver> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        usvg::FontdbResolver::new(|| {
            let mut fonts = usvg::fontdb::Database::new();
            fonts.load_system_fonts();
            Arc::new(fonts)
        })
    });
    let options = usvg::Options {
        font_family: "Segoe UI".into(),
        ..Default::default()
    };
    let mut resolvers = usvg::Resolvers::default();
    if with_text {
        resolvers.font = fonts;
    }
    // A drawing cannot read other files.
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    usvg::Tree::from_str(svg, &options, &resolvers).map_err(|e| format!("\"svg\": {e}"))
}
pub fn svg_size(svg: &str) -> Result<(u32, u32), String> {
    let size = tree(svg)?.size();
    Ok((size.width().ceil() as u32, size.height().ceil() as u32))
}

/// Whether an item is a picture, which `shown` can draw.
pub fn is_picture(item: &Item) -> bool {
    matches!(&*item.kind, "image" | "drawing" | "pixels")
}

/// An image, drawing or pixels as the display shows it.
pub fn shown(item: &Item, look: Look, side: u32) -> Result<ColorImage, String> {
    let is_art = item.kind == "pixels";
    match (&item.picture, item.data["svg"].as_str()) {
        (Some(bytes), _) => {
            let image = decode(bytes, side)?;
            let image = match look {
                // Characters need more than a few pixels to follow.
                Look::Dos => enlarge(image, 320),
                _ => image,
            };
            // The grain of a photo would ruin it.
            let clean = (is_art && look == Look::Paper).then_some(&[][..]);
            Ok(look::redraw(look, image, clean))
        }
        (_, Some(svg)) if look == Look::Dos => {
            let (image, words) = draw_apart(svg, side)?;
            Ok(look::redraw(look, image, Some(&words)))
        }
        (_, Some(svg)) => Ok(look::redraw(look, draw(svg, side)?, Some(&[]))),
        _ => Err("There is no picture".into()),
    }
}

/// The same as a PNG on the window's ground, for the agent that made it.
pub fn seen(item: &Item, look: Look, side: u32) -> Result<Vec<u8>, String> {
    let image = enlarge(shown(item, look, 8192)?, side.min(512) as usize);
    let ground = look.theme().unwrap_or_else(theme::current).background();
    let [width, height] = image.resolution().map(|n| n as u32);
    let pixels = image.pixels().iter().flat_map(|p| {
        let [r, g, b, _] = ground.blend(*p).to_array();
        [r, g, b]
    });
    let flat = image::RgbImage::from_raw(width, height, pixels.collect()).ok_or("No picture")?;
    let mut flat = image::DynamicImage::from(flat);
    if width.max(height) > side {
        flat = flat.resize(side, side, image::imageops::FilterType::Triangle);
    }
    let mut png = Cursor::new(Vec::new());
    flat.write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png.into_inner())
}

/// Makes each pixel of a small picture a larger square, so that it comes close
/// to `least` pixels.
fn enlarge(image: ColorImage, least: usize) -> ColorImage {
    let [width, height] = image.resolution();
    let times = least / width.max(height).max(1);
    if times < 2 {
        return image;
    }
    let size = [width * times, height * times];
    let pixels = (0..size[0] * size[1])
        .map(|n| image.pixels()[n / size[0] / times * width + n % size[0] / times]);
    ColorImage::new(size, pixels.collect())
}

/// Decodes to at most `side` pixels each way.
pub fn decode(bytes: &[u8], side: u32) -> Result<ColorImage, String> {
    let image = reader(bytes)?.decode().map_err(|e| e.to_string())?;
    let image = if image.width().max(image.height()) > side {
        image.resize(side, side, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let image = image.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, &image))
}

/// Draws large enough to stay sharp when zoomed in.
pub fn draw(svg: &str, side: u32) -> Result<ColorImage, String> {
    render(&tree(svg)?, side)
}

/// A drawing without its text and arrowheads, which are too fine for a text
/// screen, and those as characters with their places.
pub fn draw_apart(svg: &str, side: u32) -> Result<(ColorImage, Vec<Words>), String> {
    let all = tree(svg)?;
    let (width, height) = (all.size().width(), all.size().height());
    let (mut words, mut heads) = (Vec::new(), Vec::new());
    collect(all.root(), &mut words);
    arrowheads(all.root(), width.max(height) * 0.05, &mut heads);
    let mut image = render(&parse(svg, false)?, side)?;
    for head in &heads {
        head.thin(&mut image, width);
        words.push(head.character());
    }
    for w in &mut words {
        (w.x, w.width, w.y) = (w.x / width, w.width / width, w.y / height);
    }
    words.retain(|w| !w.text.trim().is_empty() && (0.0..=1.0).contains(&w.y));
    Ok((image, words))
}

/// A small filled triangle: its tip, the middle of its base, and half the base.
struct Arrowhead {
    tip: Vec2,
    base: Vec2,
    half: f32,
    color: Color32,
}
impl Arrowhead {
    fn new(path: &usvg::Path, longest: f32) -> Option<Self> {
        let Some(usvg::Paint::Color(fill)) = path.fill().map(|f| f.paint()) else {
            return None;
        };
        let mut corners: Vec<Vec2> = Vec::new();
        for part in path.data().segments() {
            use tiny_skia::PathSegment::{Close, LineTo, MoveTo};
            match part {
                MoveTo(mut p) | LineTo(mut p) => {
                    path.abs_transform().map_point(&mut p);
                    let p = vec2(p.x, p.y);
                    if corners.iter().all(|c| (*c - p).length() > 0.01) {
                        corners.push(p);
                    }
                }
                Close => {}
                _ => return None,
            }
        }
        let [a, b, c]: [Vec2; 3] = corners.try_into().ok()?;
        // The tip is where the two sides are the most alike.
        let uneven =
            |(tip, b, c): &(Vec2, Vec2, Vec2)| ((*tip - *b).length() - (*tip - *c).length()).abs();
        let all = [(a, b, c), (b, c, a), (c, a, b)];
        let (tip, b, c) = all
            .into_iter()
            .min_by(|a, b| uneven(a).total_cmp(&uneven(b)))?;
        let base = (b + c) / 2.0;
        let small = (tip - base).length().max((b - c).length()) <= longest;
        (small && path.is_visible() && tip != base).then_some(Self {
            tip,
            base,
            half: (b - c).length() / 2.0,
            color: Color32::from_rgb(fill.red, fill.green, fill.blue),
        })
    }

    /// Leaves only a line from the base to the tip.
    fn thin(&self, image: &mut ColorImage, width: f32) {
        let [w, h] = image.resolution();
        let scale = w as f32 / width;
        let long = (self.tip - self.base).length();
        let way = (self.tip - self.base) / long;
        let reach = long + self.half + 2.0;
        let range = |middle: f32, end: usize| {
            let at = |v: f32| ((v * scale).max(0.0) as usize).min(end);
            at(middle - reach)..at(middle + reach)
        };
        for y in range(self.base.y, h) {
            for x in range(self.base.x, w) {
                let from = vec2(x as f32 + 0.5, y as f32 + 0.5) / scale - self.base;
                let along = from.dot(way);
                let across = from.dot(way.rot90()).abs();
                let edge = self.half * (1.0 - along / long);
                // Its soft edge goes too.
                if (-0.5..long).contains(&along) && across > self.half * 0.14 && across < edge + 0.7
                {
                    image[(x, y)] = Color32::TRANSPARENT;
                }
            }
        }
    }

    fn character(&self) -> Words {
        let way = self.tip - self.base;
        let text = match (way.x.abs() >= way.y.abs(), way.x > 0.0, way.y > 0.0) {
            (true, true, _) => "►",
            (true, false, _) => "◄",
            (false, _, true) => "▼",
            (false, _, false) => "▲",
        };
        let place = self.tip - way * 0.35;
        Words {
            text: text.into(),
            x: place.x,
            y: place.y,
            width: 0.0,
            color: self.color,
        }
    }
}
fn arrowheads(group: &usvg::Group, longest: f32, heads: &mut Vec<Arrowhead>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(inner) => arrowheads(inner, longest, heads),
            usvg::Node::Path(path) => heads.extend(Arrowhead::new(path, longest)),
            _ => {}
        }
    }
}
fn collect(group: &usvg::Group, words: &mut Vec<Words>) {
    for node in group.children() {
        let text = match node {
            usvg::Node::Group(inner) => {
                collect(inner, words);
                continue;
            }
            usvg::Node::Text(text) => text,
            _ => continue,
        };
        for span in text.layouted().iter().filter(|s| s.visible) {
            let color = match span.fill.as_ref().map(|f| f.paint()) {
                Some(usvg::Paint::Color(c)) => Color32::from_rgb(c.red, c.green, c.blue),
                _ => Color32::GRAY,
            };
            let first = words.len();
            for glyph in &span.positioned_glyphs {
                let place = text.abs_transform().pre_concat(glyph.outline_transform());
                let size = glyph.font_size() * text.abs_transform().get_scale().1;
                // From the line that letters stand on to their middle.
                let (x, y) = (place.tx, place.ty - size * 0.34);
                let same = words[first..].last_mut().filter(|w| {
                    (w.y - y).abs() < size * 0.5
                        && (-0.6..1.6).contains(&((x - w.x - w.width) / size))
                });
                // The next letter tells how wide this one is.
                match same {
                    Some(w) => {
                        w.text += &glyph.text;
                        w.width = x + size * 0.5 - w.x;
                    }
                    None => words.push(Words {
                        text: glyph.text.clone(),
                        x,
                        y,
                        width: size * 0.5,
                        color,
                    }),
                }
            }
        }
    }
}

fn render(tree: &usvg::Tree, side: u32) -> Result<ColorImage, String> {
    let (w, h) = (tree.size().width(), tree.size().height());
    // Small ones, such as icons, are shown much larger.
    let largest = (2048.0 / w.max(h)).max(4.0);
    let scale = (side.min(4096) as f32 / w.max(h)).min(largest);
    let (width, height) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
    let mut map = tiny_skia::Pixmap::new(width.clamp(1, side), height.clamp(1, side))
        .ok_or("The drawing has no size")?;
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut map.as_mut(),
    );
    let size = [map.width() as usize, map.height() as usize];
    let pixels = map.pixels().iter();
    let pixels =
        pixels.map(|p| Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha()));
    Ok(ColorImage::new(size, pixels.collect()))
}

/// Saves a part of an image, in its own pixels, for an agent to look at.
pub fn crop(bytes: &[u8], [x, y, w, h]: [u32; 4], id: u64) -> Result<PathBuf, String> {
    let image: RgbaImage = reader(bytes)?
        .decode()
        .map_err(|e| e.to_string())?
        .into_rgba8();
    let part = image::imageops::crop_imm(&image, x, y, w, h).to_image();
    let folder = std::env::temp_dir().join("architect");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let path = folder.join(format!("marked-{id}.png"));
    part.save(&path).map_err(|e| e.to_string())?;
    Ok(path)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawings_cannot_read_files() {
        let photo = std::env::temp_dir().join("architect-test-red.png");
        RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]))
            .save(&photo)
            .unwrap();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><image href="{}" width="10" height="10"/><rect width="2" height="2" fill="lime"/></svg>"#,
            photo.display()
        );
        let image = draw(&svg, 4096).unwrap();
        std::fs::remove_file(photo).unwrap();
        assert_eq!(image.resolution(), [2048, 2048]);
        assert_eq!(image.pixels()[0], Color32::from_rgb(0, 255, 0));
        assert!(image.pixels().iter().all(|p| p.r() == 0), "read the file");
    }
}
