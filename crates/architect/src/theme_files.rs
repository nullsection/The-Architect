//! Themes as files, so that users and agents can make their own.
//!
//! Each is a folder in `%LOCALAPPDATA%\Architect\themes`, named after the
//! theme: `theme.json` has the colours, and `background.wgsl` draws behind the
//! terminal, if there is one. Changes show as soon as they are saved.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::scene;
use crate::theme::{self, Theme};

const COLORS: &str = "theme.json";
const SHADER: &str = "background.wgsl";
const CATEGORY: &str = "category.txt";
const MAX_THEMES: usize = 200;
/// The heading for the user's own themes.
pub const YOURS: &str = "Yours";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Colors {
    background: String,
    foreground: String,
    selection: Option<String>,
    colors: Option<Vec<String>>,
}

pub fn folder() -> Option<PathBuf> {
    // Tests leave the user's themes alone.
    let local = std::env::var_os("LOCALAPPDATA").filter(|_| !cfg!(test))?;
    Some(PathBuf::from(local).join(r"Architect\themes"))
}

/// Reads and checks a theme. It is kept until the program ends, like the
/// built-in ones, so each change while it is being made costs a few KB.
pub fn parse(name: &str, group: &'static str, colors: &str, shader: &str) -> Result<Theme, String> {
    let given: Colors = serde_json::from_str(colors).map_err(|e| format!("{COLORS}: {e}"))?;
    let hex = |text: &str| {
        let digits = text.strip_prefix('#').filter(|d| d.len() == 6);
        digits
            .and_then(|d| u32::from_str_radix(d, 16).ok())
            .ok_or_else(|| format!("{text:?} must be a colour such as \"#1a2b3c\""))
    };
    let ansi = match &given.colors {
        None => None,
        Some(list) => {
            let list: Vec<u32> = list.iter().map(|c| hex(c)).collect::<Result<_, _>>()?;
            let count = list.len();
            let all = <[u32; 16]>::try_from(list);
            Some(all.map_err(|_| format!("\"colors\" must have 16 colours, not {count}"))?)
        }
    };
    let selection = given.selection.as_deref().map(hex).transpose()?;
    if !shader.trim().is_empty() {
        scene::check(shader)?;
    }
    Theme::make(
        name.to_owned().leak(),
        group,
        hex(&given.background)?,
        hex(&given.foreground)?,
        selection,
        ansi,
        shader.trim().to_owned().leak(),
    )
}

/// The user's themes, and what is wrong with the rest.
fn read(folder: &Path) -> (Vec<&'static Theme>, Vec<String>) {
    let (mut themes, mut problems) = (Vec::new(), Vec::new());
    for path in folders(folder) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let result = check_name(&name).and_then(|()| {
            let (colors, shader) = load(&path)?;
            let label = std::fs::read_to_string(path.join(CATEGORY)).unwrap_or_default();
            let label = label.trim();
            let group = if label.is_empty()
                || label.chars().count() > 40
                || label.chars().any(char::is_control)
            {
                YOURS
            } else {
                label.to_owned().leak()
            };
            parse(&name, group, &colors, &shader)
        });
        match result {
            Ok(theme) => themes.push(&*Box::leak(Box::new(theme))),
            Err(e) => problems.push(format!("{name}: {e}")),
        }
    }
    (themes, problems)
}
fn folders(folder: &Path) -> Vec<PathBuf> {
    let all = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<_> = all.map(|e| e.path()).filter(|p| p.is_dir()).collect();
    all.sort();
    all.truncate(MAX_THEMES);
    all
}
fn load(path: &Path) -> Result<(String, String), String> {
    let text = |file: &str| {
        let path = path.join(file);
        let size = std::fs::metadata(&path).map_err(|e| format!("{file}: {e}"))?;
        if size.len() > scene::MAX_SHADER as u64 {
            return Err(format!("{file} is over {} KB", scene::MAX_SHADER / 1024));
        }
        std::fs::read_to_string(&path).map_err(|e| format!("{file}: {e}"))
    };
    let shader = match path.join(SHADER).exists() {
        true => text(SHADER)?,
        false => String::new(),
    };
    Ok((text(COLORS)?, shader))
}

fn check_name(name: &str) -> Result<(), String> {
    let fits = (1..=40).contains(&name.chars().count())
        && name.trim() == name
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    if !fits {
        return Err(
            "A theme's name is up to 40 letters, digits, spaces, hyphens and underscores".into(),
        );
    }
    let same = |t: &&Theme| t.name.to_lowercase() == name.to_lowercase();
    match theme::builtins().find(same) {
        Some(t) => Err(format!(
            "{} comes with The Architect. Choose another name",
            t.name
        )),
        None => Ok(()),
    }
}

/// Changes when any of the files does.
pub type Stamp = Vec<(PathBuf, Option<(SystemTime, u64)>)>;

pub fn stamp() -> Stamp {
    let folders = folder().map(|f| folders(&f)).unwrap_or_default();
    let files = folders
        .iter()
        .flat_map(|f| [f.join(COLORS), f.join(SHADER), f.join(CATEGORY)]);
    files
        .map(|f| {
            let about = std::fs::metadata(&f).ok();
            let about = about.and_then(|m| Some((m.modified().ok()?, m.len())));
            (f, about)
        })
        .collect()
}

/// Brings the list of themes up to date with the files.
pub fn reload() {
    if let Some(folder) = folder() {
        let (themes, problems) = read(&folder);
        theme::set_yours(themes, problems);
    }
}

/// Makes a theme, or changes the given parts of one of the user's. Nothing is
/// written unless all of it is right.
pub fn save(folder: &Path, name: &str, mut given: Map<String, Value>) -> Result<(), String> {
    check_name(name)?;
    let path = folder.join(name);
    let (colors, mut shader) = match path.join(COLORS).exists() {
        true => load(&path)?,
        false => ("{}".into(), String::new()),
    };
    match given.remove("shader") {
        Some(Value::String(text)) => shader = text,
        Some(Value::Null) => shader.clear(),
        Some(_) => return Err("\"shader\" must be text".into()),
        None => {}
    }
    let mut all: Map<String, Value> =
        serde_json::from_str(&colors).map_err(|e| format!("{COLORS}: {e}"))?;
    all.extend(given);
    let colors = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    parse(name, YOURS, &colors, &shader)?;
    let text = |e: std::io::Error| format!("Could not save the theme: {e}");
    std::fs::create_dir_all(&path).map_err(text)?;
    if shader.trim().is_empty() {
        if path.join(SHADER).exists() {
            std::fs::remove_file(path.join(SHADER)).map_err(text)?;
        }
    } else {
        std::fs::write(path.join(SHADER), shader).map_err(text)?;
    }
    std::fs::write(path.join(COLORS), colors).map_err(text)
}

/// Removes one of the user's themes, but not other files they keep with it.
pub fn remove(folder: &Path, name: &str) -> Result<(), String> {
    check_name(name)?;
    let path = folder.join(name);
    if !path.join(COLORS).exists() {
        return Err(format!("There is no theme of yours called {name}"));
    }
    for file in [SHADER, COLORS, CATEGORY].map(|f| path.join(f)) {
        if file.exists() {
            std::fs::remove_file(file).map_err(|e| e.to_string())?;
        }
    }
    let _ = std::fs::remove_dir(path); // only if nothing else is in it
    Ok(())
}

/// A theme as `save` takes it, to start another from.
pub fn describe(theme: &Theme) -> Value {
    let hex = |c: eframe::egui::Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    json!({
        "name": theme.name,
        "background": hex(theme.background()),
        "foreground": hex(theme.foreground()),
        "selection": hex(theme.selection()),
        "colors": (0..16).map(|i| hex(theme.ansi(i))).collect::<Vec<_>>(),
        "shader": (!theme.shader.is_empty()).then_some(theme.shader),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_changes_and_removes_a_theme() {
        let folder = std::env::temp_dir().join(format!("architect-themes-{}", std::process::id()));
        let give = |v: Value| match v {
            Value::Object(map) => map,
            _ => unreachable!(),
        };
        let shader = "fn background(pixel: vec2f) -> vec3f { return scene.ground.rgb; }";
        let made = json!({"background": "#000010", "foreground": "#ffffff", "shader": shader});
        save(&folder, "Deep Space", give(made)).unwrap();
        std::fs::write(folder.join("Deep Space").join(CATEGORY), "Environmental\n").unwrap();
        // Only what is given changes.
        save(
            &folder,
            "Deep Space",
            give(json!({"foreground": "#eeeeee"})),
        )
        .unwrap();
        let (themes, problems) = read(&folder);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(themes[0].group, "Environmental");
        let about = describe(themes[0]);
        assert_eq!(
            (&about["foreground"], &about["shader"]),
            (&json!("#eeeeee"), &json!(shader))
        );
        // What it describes can be saved again.
        let mut again = give(about);
        again.remove("name");
        save(&folder, "Copy", again).unwrap();

        // A mistake leaves the theme as it was.
        for (wrong, why) in [
            (json!({"shader": "fn nothing() {}"}), "fn background"),
            (json!({"foreground": "#000020"}), "hard to read"),
            (json!({"foreground": "red"}), "#1a2b3c"),
            (json!({"colors": ["#000000"]}), "16 colours"),
            (json!({"colour": "#000000"}), "unknown field"),
        ] {
            let e = save(&folder, "Deep Space", give(wrong)).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        assert_eq!(
            read(&folder).0[1].foreground(),
            eframe::egui::Color32::from_rgb(0xee, 0xee, 0xee)
        );
        for name in ["", "..", r"..\x", "a/b", "nord", "hyperspace", " x"] {
            assert!(save(&folder, name, Map::new()).is_err(), "{name}");
            assert!(remove(&folder, name).is_err(), "{name}");
        }

        std::fs::write(folder.join(r"Copy\notes.txt"), "mine").unwrap();
        remove(&folder, "Copy").unwrap();
        assert!(folder.join(r"Copy\notes.txt").exists());
        remove(&folder, "Deep Space").unwrap();
        assert!(!folder.join("Deep Space").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
