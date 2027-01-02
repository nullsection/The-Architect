#![windows_subsystem = "windows"]

use std::path::PathBuf;

/// Optional arguments open sessions: a folder starts Claude there, and a
/// number connects to the running Claude with that process id. `--fresh`
/// leaves out the sessions that were open last time.
fn main() -> eframe::Result {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some(architect::console::ARGUMENT) => {
            let pid = args.next().and_then(|a| a.parse().ok()).unwrap_or(0);
            std::process::exit(architect::console::mirror(pid));
        }
        Some(architect::host::ARGUMENT) => std::process::exit(architect::host::run()),
        Some(architect::usage::ARGUMENT) => std::process::exit(architect::usage::run()),
        Some(architect::mcp::ARGUMENT) => std::process::exit(architect::mcp::run()),
        _ => {}
    }
    let mut folders: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let given = folders.len();
    folders.retain(|f| f.as_os_str() != "--fresh");
    let fresh = folders.len() < given;
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("The Architect")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../icon/architect.png"))
                    .unwrap_or_default(),
            )
            .with_app_id("Architect") // also names the settings folder
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([720.0, 420.0]),
        wgpu_options: architect::backdrop::options(),
        // Another settings file, for tests.
        persistence_path: std::env::var_os("ARCHITECT_SETTINGS_FILE").map(PathBuf::from),
        ..Default::default()
    };
    eframe::run_native(
        "The Architect",
        options,
        Box::new(|cc| {
            Ok(Box::new({
                let mut app = architect::app::Architect::new(cc, folders);
                if !fresh {
                    app.restore();
                }
                app
            }))
        }),
    )
}
