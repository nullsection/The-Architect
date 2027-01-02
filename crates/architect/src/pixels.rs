//! Pictures that agents make pixel by pixel.
//!
//! `rows` are lines of characters, one to a pixel, with a colour for each
//! character. `set` paints single pixels and boxes, also on top of a picture
//! that is there already. The result is kept as a PNG, so all that works with
//! images works with it.

use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;
use std::sync::Arc;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{Rgba, RgbaImage};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::board::{parse, Item};

const MAX_SIDE: u32 = 4096;
const MAX_AREA: u32 = 4 << 20;
/// Painting more than this in one go would take long.
const MAX_PAINT: u64 = 1 << 28;
const CLEAR: Rgba<u8> = Rgba([0; 4]);

#[derive(Deserialize)]
struct Given {
    width: Option<u32>,
    height: Option<u32>,
    background: Option<String>,
    #[serde(default)]
    colors: BTreeMap<String, String>,
    rows: Option<Vec<String>>,
    #[serde(default)]
    set: Vec<Value>,
}

/// Draws what `data` says, and leaves in it only what the next change needs.
pub fn paint(data: &mut Value, before: Option<&Item>) -> Result<Arc<Vec<u8>>, String> {
    let given: Given = parse(data)?;
    let mut palette = HashMap::from([(' ', CLEAR)]);
    for (name, value) in &given.colors {
        let mut letters = name.chars();
        let (Some(c), None) = (letters.next(), letters.next()) else {
            return Err(format!("\"colors\": {name:?} must be one character"));
        };
        palette.insert(c, color(value)?);
    }
    let old = before.and_then(|b| b.picture.as_ref());
    let mut picture = match (&given.rows, old) {
        (Some(rows), _) => from_rows(rows, &palette)?,
        (None, old) => {
            let (Some(width), Some(height)) = (given.width, given.height) else {
                return Err("Pixels need \"rows\", or \"width\" and \"height\"".into());
            };
            check_size(width as usize, height as usize)?;
            let ground = given.background.as_deref().map_or(Ok(CLEAR), color)?;
            let mut new = RgbaImage::from_pixel(width, height, ground);
            if let Some(old) = old {
                let old = image::load_from_memory(old).map_err(|e| e.to_string())?;
                image::imageops::replace(&mut new, &old.into_rgba8(), 0, 0);
            }
            new
        }
    };
    let mut painted = 0;
    for (n, part) in given.set.iter().enumerate() {
        painted += paint_box(&mut picture, part, &palette)
            .map_err(|e| format!("\"set\", entry {n}: {e}"))?;
        if painted > MAX_PAINT {
            return Err("\"set\" paints over the same pixels too often".into());
        }
    }
    let mut png = Cursor::new(Vec::new());
    picture
        .write_with_encoder(PngEncoder::new_with_quality(
            &mut png,
            CompressionType::Fast,
            FilterType::Adaptive,
        ))
        .map_err(|e| e.to_string())?;
    let fields = data.as_object_mut().ok_or("\"data\" must be an object")?;
    keep(fields, &picture);
    Ok(Arc::new(png.into_inner()))
}

/// What is drawn is in the picture now.
fn keep(fields: &mut Map<String, Value>, picture: &RgbaImage) {
    fields.remove("rows");
    fields.remove("set");
    fields.insert("width".into(), picture.width().into());
    fields.insert("height".into(), picture.height().into());
}

fn check_size(width: usize, height: usize) -> Result<(), String> {
    let sides = 1..=MAX_SIDE as usize;
    if sides.contains(&width) && sides.contains(&height) && width * height <= MAX_AREA as usize {
        return Ok(());
    }
    Err(format!(
        "{width} by {height} pixels: each side must be 1 to {MAX_SIDE}, and all of it at most 4 million"
    ))
}

fn from_rows(rows: &[String], palette: &HashMap<char, Rgba<u8>>) -> Result<RgbaImage, String> {
    let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    check_size(width, rows.len())?;
    let mut picture = RgbaImage::new(width as u32, rows.len() as u32);
    for (y, row) in rows.iter().enumerate() {
        for (x, c) in row.chars().enumerate() {
            let color = palette
                .get(&c)
                .ok_or_else(|| format!("Row {y} has {c:?}, which is not in \"colors\""))?;
            picture.put_pixel(x as u32, y as u32, *color);
        }
    }
    Ok(picture)
}

/// `[x, y, color]` or `[x, y, width, height, color]`. What lies outside of the
/// picture is left out. Returns how many pixels it painted.
fn paint_box(
    picture: &mut RgbaImage,
    part: &Value,
    palette: &HashMap<char, Rgba<u8>>,
) -> Result<u64, String> {
    const FORM: &str = "must be [x, y, color] or [x, y, width, height, color]";
    let part = part.as_array().ok_or(FORM)?;
    let (Some(Value::String(name)), 3 | 5) = (part.last(), part.len()) else {
        return Err(FORM.into());
    };
    let numbers: Option<Vec<f64>> = part[..part.len() - 1].iter().map(Value::as_f64).collect();
    let (x, y, w, h) = match numbers.ok_or(FORM)?[..] {
        [x, y] => (x, y, 1.0, 1.0),
        [x, y, w, h] => (x, y, w, h),
        _ => return Err(FORM.into()),
    };
    let mut letters = name.chars();
    let known = match (letters.next(), letters.next()) {
        (Some(c), None) => palette.get(&c).copied(),
        _ => None,
    };
    let color = known.map_or_else(|| color(name), Ok)?;
    let range = |from: f64, long: f64, end: u32| {
        let at = |v: f64| v.floor().clamp(0.0, f64::from(end)) as u32;
        at(from)..at(from.floor() + long)
    };
    let (across, down) = (range(x, w, picture.width()), range(y, h, picture.height()));
    for y in down.clone() {
        for x in across.clone() {
            picture.put_pixel(x, y, color);
        }
    }
    Ok(across.len() as u64 * down.len() as u64)
}

/// Any colour that CSS knows by name or number.
fn color(text: &str) -> Result<Rgba<u8>, String> {
    let c: svgtypes::Color = text.trim().parse().map_err(|_| {
        format!("{text:?} is not a colour such as \"#ff8800\", \"#ff880080\", \"rgb(255, 136, 0)\" or \"orange\"")
    })?;
    Ok(Rgba([c.red, c.green, c.blue, c.alpha]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn made(mut data: Value) -> Result<(Value, RgbaImage), String> {
        let png = paint(&mut data, None)?;
        Ok((data, image::load_from_memory(&png).unwrap().into_rgba8()))
    }

    #[test]
    fn puts_any_colour_anywhere() {
        let (data, p) = made(
            json!({"colors": {"#": "red", "é": "#00ff0080"}, "rows": ["# é", "##"],
            "set": [[1, 0, "rgb(1, 2, 3)"], [-5, 1, 6, 9, "é"], [99, 99, "blue"]]}),
        )
        .unwrap();
        assert_eq!(p.dimensions(), (3, 2));
        assert_eq!(p[(0, 0)], Rgba([255, 0, 0, 255]));
        assert_eq!(p[(1, 0)], Rgba([1, 2, 3, 255]));
        assert_eq!(p[(2, 0)], Rgba([0, 255, 0, 128]));
        assert_eq!(p[(0, 1)], Rgba([0, 255, 0, 128]));
        assert_eq!(p[(1, 1)], Rgba([255, 0, 0, 255]));
        assert_eq!(p[(2, 1)], CLEAR);
        assert!(data["rows"].is_null() && data["set"].is_null() && data["width"] == 3);
        let (_, p) = made(json!({"width": 2, "height": 1, "background": "navy"})).unwrap();
        assert_eq!(p[(1, 0)], Rgba([0, 0, 128, 255]));
    }

    #[test]
    fn says_what_is_wrong() {
        for (data, why) in [
            (json!({}), "width"),
            (json!({"rows": []}), "0 by 0"),
            (json!({"rows": ["x"]}), "'x'"),
            (json!({"width": 5000, "height": 1}), "4096"),
            (json!({"width": 4096, "height": 4096}), "4 million"),
            (json!({"rows": ["#"], "colors": {"#": "redd"}}), "redd"),
            (
                json!({"rows": ["#"], "colors": {"##": "red"}}),
                "one character",
            ),
            (
                json!({"width": 1, "height": 1, "set": [[0, 0, "red"], [0, 0]]}),
                "entry 1",
            ),
        ] {
            let e = made(data).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
    }
}
