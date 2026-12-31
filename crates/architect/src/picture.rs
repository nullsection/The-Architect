//! Decodes the images and drawings that programs send.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use eframe::egui::{Color32, ColorImage};
use image::{ImageReader, Limits, RgbaImage};
use resvg::{tiny_skia, usvg};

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
    let mut resolvers = usvg::Resolvers {
        font: fonts,
        ..Default::default()
    };
    // A drawing cannot read other files.
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    usvg::Tree::from_str(svg, &options, &resolvers).map_err(|e| format!("\"svg\": {e}"))
}
pub fn svg_size(svg: &str) -> Result<(u32, u32), String> {
    let size = tree(svg)?.size();
    Ok((size.width().ceil() as u32, size.height().ceil() as u32))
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
    let tree = tree(svg)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = (side.min(4096) as f32 / w.max(h)).min(4.0);
    let (width, height) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
    let mut map = tiny_skia::Pixmap::new(width.clamp(1, side), height.clamp(1, side))
        .ok_or("The drawing has no size")?;
    resvg::render(
        &tree,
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
        assert_eq!(image.resolution(), [40, 40]);
        assert_eq!(image.pixels()[0], Color32::from_rgb(0, 255, 0));
        assert!(image.pixels().iter().all(|p| p.r() == 0), "read the file");
    }
}
