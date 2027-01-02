//! Themes: list, read, make, change, choose and remove them.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{aside, bad, Problem, Reply, Shared};
use crate::{backdrop, theme, theme_files};

pub fn routes() -> Router<Shared> {
    Router::new().route(
        "/v1/themes",
        get(themes).post(save_theme).delete(remove_theme),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeName {
    name: Option<String>,
}
fn find_theme(name: &str) -> Result<&'static theme::Theme, Problem> {
    let help = || format!("There is no theme called {name}. See GET /v1/themes");
    theme::find(name).ok_or_else(|| Problem(StatusCode::NOT_FOUND, help()))
}
async fn themes(Query(q): Query<ThemeName>) -> Reply {
    if let Some(name) = q.name {
        return Ok(Json(theme_files::describe(find_theme(&name)?)));
    }
    let list: Vec<Value> = theme::all()
        .iter()
        .map(|t| {
            json!({"name": t.name, "group": t.group, "light": t.light, "moves": t.rains() || !t.shader.is_empty()})
        })
        .collect();
    let problems: Vec<String> = theme::problems()
        .into_iter()
        .chain(backdrop::problem())
        .collect();
    Ok(Json(json!({
        "current": theme::current().name, "folder": theme_files::folder(), "themes": list, "problems": problems,
    })))
}
/// Makes or changes a theme if it is given anything but a name.
async fn save_theme(State(s): State<Shared>, body: Bytes) -> Reply {
    let mut given: serde_json::Map<String, Value> = serde_json::from_slice(&body).map_err(bad)?;
    let Some(Value::String(name)) = given.remove("name") else {
        return Err(bad("\"name\" must be the theme's name"));
    };
    let select = match given.remove("select") {
        None => false,
        Some(Value::Bool(on)) => on,
        Some(_) => return Err(bad("\"select\" must be true or false")),
    };
    if !given.is_empty() {
        let folder = theme_files::folder().ok_or_else(|| bad("There is no folder for themes"))?;
        let name = name.clone();
        aside(move || {
            theme_files::save(&folder, &name, given).map_err(bad)?;
            theme_files::reload();
            Ok::<_, Problem>(())
        })
        .await?;
    }
    let name = find_theme(&name)?.name;
    if select {
        theme::ask_for(name);
    }
    (s.repaint)();
    Ok(Json(
        json!({"name": name, "selected": select || theme::current().name == name}),
    ))
}
async fn remove_theme(State(s): State<Shared>, Query(q): Query<ThemeName>) -> Reply {
    let name = q
        .name
        .ok_or_else(|| bad("Add ?name= with the theme's name"))?;
    let folder = theme_files::folder().ok_or_else(|| bad("There is no folder for themes"))?;
    theme_files::remove(&folder, &name).map_err(bad)?;
    theme_files::reload();
    (s.repaint)();
    Ok(Json(json!({ "removed": name })))
}
