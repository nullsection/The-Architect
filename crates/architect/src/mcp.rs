//! `architect.exe --mcp`: gives an agent the local API as MCP tools.
//!
//! The agent starts this itself and talks to it over stdio. It only passes
//! calls on, and adds which session they came from.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler, ServiceExt};
use serde_json::{json, Map, Value};

use crate::api::Access;
use crate::board::{now, TYPES};
use crate::{agents, registry};

pub const ARGUMENT: &str = "--mcp";
/// Agents give up on a tool after about a minute.
const MAX_WAIT: u64 = 45;

/// Runs until the agent closes its end.
pub fn run() -> i32 {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return 1;
    };
    let done = runtime.block_on(async {
        let helper = Helper(Arc::new(AtomicU64::new(now())));
        let service = helper.serve(rmcp::transport::stdio()).await.ok()?;
        service.waiting().await.ok()
    });
    i32::from(done.is_none())
}

/// Holds the number of the last event this agent has seen.
struct Helper(Arc<AtomicU64>);

fn tools() -> Vec<Tool> {
    let types: String = TYPES
        .iter()
        .filter(|t| t.name != "web")
        .map(|t| format!("\n- {}: {} data = {}", t.name, t.about, t.data))
        .collect();
    let show = format!(
        "Show something to the user in the Architect window, beside this session: images, renders, drawings, \
         code or disassembly, tables, graphs, progress. Returns the item's id. Types:{types}\n\
         Any other type is accepted and shown as its text."
    );
    let tool = |name: &'static str, about: String, properties: Value, required: &[&str]| {
        let schema = json!({"type": "object", "properties": properties, "required": required});
        let Value::Object(schema) = schema else {
            unreachable!()
        };
        // Codex asks the user before tools that do not say what they can affect.
        let effect = ToolAnnotations::new()
            .read_only(
                [
                    "see",
                    "get_feedback",
                    "list_agents",
                    "get_answer",
                    "get_themes",
                ]
                .contains(&name),
            )
            // Another agent can do anything the user lets it.
            .destructive(["remove", "start_agent", "message_agent", "set_theme"].contains(&name))
            .open_world(["show_page", "start_agent", "message_agent"].contains(&name));
        Tool::new(name, about, Arc::new(schema)).with_annotations(effect)
    };
    let text = |about: &str| json!({"type": "string", "description": about});
    let look = json!({"type": "string", "enum": ["window", "paper", "dos"], "description":
        "How the display looks with it: like the window, an e-ink reader in shades of grey, or DOS in text mode, where \
         pictures and drawings are redrawn in characters. Leave it out unless the user asks or it fits. The user can choose another."});
    let id = json!({"type": "integer", "description": "The id that show returned"});
    vec![
        tool(
            "show",
            show,
            json!({
                "type": text("One of the types above, or your own"),
                "title": text("A short title"),
                "data": {"type": "object", "description": "The type's fields"},
                "text": text("What to show if The Architect does not know the type"),
                "key": text("A name for something you will show again, such as a live preview. The same key replaces it."),
                "source": text("The program it came from, such as Blender or Ghidra"),
                "look": look,
            }),
            &["type", "title", "data"],
        ),
        tool(
            "show_page",
            "Open a live web page for the user in the Architect window, beside this session. Give \"url\" for a site \
             or a local server, or \"html\" for a page you write, up to 8 MB: an interactive chart, a simulation, 3D or particles with WebGL. \
             It is real Edge, often only 400 to 900 pixels wide, so follow the window's size and draw a background. Use it to show the \
             page an answer came from: open the exact page, not a search or home page, and end the address with \
             #:~:text= and a few percent-encoded words from the page to scroll to them and highlight them. You \
             cannot see the page: read a site with your own tools first, and check your own page in a browser. Returns the item's id."
                .into(),
            json!({
                "title": text("A short title, such as the shop and the price"),
                "url": text("A full http or https address"),
                "html": text("A whole HTML document, instead of url"),
                "key": text("A name for a page you will show again. The same key replaces it."),
                "source": text("Where it is from"),
                "look": look,
            }),
            &["title"],
        ),
        tool(
            "update",
            "Change an item in place. Fields in data are merged into the present ones; null removes one.".into(),
            json!({"id": id, "title": text("A new title"), "data": {"type": "object"}, "text": text("New text"), "look": look}),
            &["id"],
        ),
        tool(
            "see",
            "See an image, drawing or pixels that you showed, as it looks on the display. Use it after you draw \
             something, and fix what overlaps, is cut off or cannot be read with update."
                .into(),
            json!({
                "id": id,
                "size": {"type": "integer", "description": "The longest side in pixels, up to 4096. 1024 by default; more shows finer detail"},
            }),
            &["id"],
        ),
        tool("remove", "Remove an item you showed.".into(), json!({ "id": id }), &["id"]),
        tool(
            "get_feedback",
            "Get what the user picked, marked or asked about your items since the last call. Notes are usually typed \
             into this session by themselves; use this when you are told to, or to wait for an answer."
                .into(),
            json!({"wait_seconds": {"type": "integer", "description": "How long to wait for something, up to 45. 0 by default."}}),
            &[],
        ),
        tool(
            "list_agents",
            "List the Claude and Codex sessions on this computer: id, name, folder, and whether each is idle, busy or \
             waiting for the user."
                .into(),
            json!({}),
            &[],
        ),
        tool(
            "start_agent",
            "Start another agent, Claude or Codex, in a session of its own that the user can see, and give it a task. \
             Use it when the user asks for this, such as having Codex review your work. It knows nothing about your \
             conversation, so say all it needs, with full paths. It uses the user's allowance. Returns its session \
             id for get_answer. Works only if the user has allowed it."
                .into(),
            json!({
                "agent": {"type": "string", "enum": ["claude", "codex"]},
                "folder": text("The full path of the folder it works in"),
                "message": text("The task"),
            }),
            &["agent", "folder", "message"],
        ),
        tool(
            "message_agent",
            "Send a message to another agent's session that is open in The Architect. It is told that the message is \
             from you and not from the user. Read the reply with get_answer."
                .into(),
            json!({"session": text("The session's id"), "text": text("The message")}),
            &["session", "text"],
        ),
        tool(
            "get_answer",
            "Get another agent's answer to your last message, once it has finished. If answer is null, it is still \
             busy, or its status is waiting and the user has to answer it first; call again to go on waiting."
                .into(),
            json!({
                "session": text("The session's id"),
                "wait_seconds": {"type": "integer", "description": "How long to wait, up to 45, which is the default"},
            }),
            &["session"],
        ),
        tool(
            "get_themes",
            "List the window's themes, the current one, the folder of the user's own, and mistakes in those. With a \
             name, get that theme's colours and shader, for example to start a new one from Hyperspace, Event Horizon \
             or Nebula. Also gives the code that shaders can use, so call it before you write one."
                .into(),
            json!({"name": text("A theme's name")}),
            &[],
        ),
        tool(
            "set_theme",
            "Switch the window to a theme, or make one or change one of the user's when they ask for that. Give only \
             the name to switch. A new theme needs background and foreground; parts you leave out of an existing one \
             stay. The shader draws behind the terminal, also in motion. It is WGSL with this function: \
             fn background(pixel: vec2f) -> vec3f, which gives the colour (0 to 1) of a pixel counted from the top \
             left. Keep it dark (or light, for a light theme) and calm, as text is on top, and without long loops, as \
             it runs for every pixel of every frame. Mistakes come back with their line. You cannot see the result, so \
             ask the user how it looks. get_themes gives the time, signals and functions that it can use."
                .into(),
            json!({
                "name": text("The theme's name"),
                "background": text("A colour such as #05060f"),
                "foreground": text("The text's colour"),
                "selection": text("Behind selected text. Must leave the text readable"),
                "colors": {"type": "array", "items": {"type": "string"}, "description":
                    "The 16 terminal colours: black, red, green, yellow, blue, magenta, cyan, white, then bright ones"},
                "shader": text("The WGSL code"),
            }),
            &["name"],
        ),
    ]
}

impl ServerHandler for Helper {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("architect", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Shows anything to the user in the Architect window, in any colour. Use it when they ask to see, show or draw \
                 something, or when seeing it would help them more than reading about it. Choose what fits: show with type drawing \
                 (SVG) for diagrams and sketches, pixels for pixel art and exact pixels, text for drawings made of characters, \
                 which take ANSI colours, image for renders and screenshots, graph for call trees, code, diff, table, progress; \
                 show_page for web pages, and for what moves, is 3D or interactive, as HTML you write. After you draw, call see to look \
                 at it, and fix with update what overlaps, is cut off or is hard to read. Use update or the same key for live \
                 previews, not a new item each time. start_agent, message_agent and get_answer work with other Claude and Codex \
                 sessions, and set_theme changes the window, for when the user asks for that.",
            )
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let meta = serde_json::to_value(&context.meta).unwrap_or_default();
        let given = serde_json::to_value(&request.meta).unwrap_or_default();
        let seen = self.0.clone();
        let work = move || {
            let sessions = sessions(if given["threadId"].is_string() {
                &given
            } else {
                &meta
            });
            let given = request.arguments.unwrap_or_default();
            if request.name == "see" {
                let png = base64::engine::general_purpose::STANDARD.encode(see(&given)?);
                return Ok(ContentBlock::image(png, "image/png"));
            }
            let value = call(&request.name, given, &sessions, &seen)?;
            Ok(ContentBlock::text(value.to_string()))
        };
        let done = tokio::task::spawn_blocking(work)
            .await
            .unwrap_or_else(|e| Err::<_, String>(e.to_string()));
        Ok(match done {
            Ok(content) => CallToolResult::success(vec![content]),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
        }
        .into())
    }
}

/// The session this call came from, best guess first. Codex names it in every
/// call. Claude starts one helper per session, so it is the one above this
/// process; its id can change, so it is looked up each time.
fn sessions(meta: &Value) -> Vec<String> {
    let turn = &meta["x-codex-turn-metadata"];
    // A subagent has a thread of its own, within its parent's session.
    let codex = [
        &meta["threadId"],
        &turn["thread_id"],
        &meta["sessionId"],
        &turn["session_id"],
    ];
    let mut names: Vec<String> = codex
        .iter()
        .filter_map(|v| v.as_str())
        .map(String::from)
        .collect();
    names.dedup();
    if names.is_empty() {
        let above =
            agents::session_above(std::process::id(), |pid| registry::lookup(pid).is_some());
        let id = above.and_then(registry::lookup).and_then(|i| i.session_id);
        names.extend(id.or_else(|| std::env::var("CLAUDE_CODE_SESSION_ID").ok()));
    }
    names
}

fn call(
    name: &str,
    mut given: Map<String, Value>,
    sessions: &[String],
    seen: &AtomicU64,
) -> Result<Value, String> {
    // Some agents send an object as its text.
    if let Some(Value::String(text)) = given.get("data") {
        if let Ok(data @ Value::Object(_)) = serde_json::from_str(text) {
            given.insert("data".into(), data);
        }
    }
    match name {
        "show" if given.get("type").is_some_and(|t| t == "web") => {
            Err("Use show_page for web pages".into())
        }
        "show_page" => {
            let mut data = Map::new();
            for field in ["url", "html"] {
                data.extend(given.remove(field).map(|v| (field.to_string(), v)));
            }
            given.insert("type".into(), "web".into());
            given.insert("data".into(), data.into());
            given.insert("session".into(), json!(sessions));
            request("POST", "/v1/items", Some(&Value::Object(given)), 60)
        }
        // This tool says that it does not reach the internet.
        "update"
            if ["url", "html"]
                .iter()
                .any(|f| given.get("data").is_some_and(|d| !d[f].is_null())) =>
        {
            Err("Use show_page with the same key to change a page".into())
        }
        "show" => {
            given.insert("session".into(), json!(sessions));
            request("POST", "/v1/items", Some(&Value::Object(given)), 60)
        }
        "update" | "remove" => {
            let id = given
                .remove("id")
                .and_then(|v| v.as_u64())
                .ok_or("\"id\" must be a number")?;
            let path = format!("/v1/items/{id}");
            match name {
                "update" => request("PATCH", &path, Some(&Value::Object(given)), 60),
                _ => request("DELETE", &path, None, 10),
            }
        }
        "get_feedback" => {
            let wait = given
                .get("wait_seconds")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(MAX_WAIT);
            let after = seen.load(Ordering::SeqCst);
            let path = format!(
                "/v1/events?after={after}&wait={wait}&session={}",
                sessions.join(",")
            );
            let mut news = request("GET", &path, None, wait + 10)?;
            seen.fetch_max(news["last"].as_u64().unwrap_or(0), Ordering::SeqCst);
            // The agent has already read the ones typed into its session.
            if let Some(events) = news["events"].as_array_mut() {
                // Without a session of its own, it must not get what the user
                // wrote to others.
                let ours = |e: &Value| !sessions.is_empty() || e["session"].is_null();
                events.retain(|e| e["delivered"] == false && ours(e));
            }
            Ok(json!({ "feedback": news["events"] }))
        }
        "list_agents" => request("GET", "/v1/sessions", None, 10),
        "get_themes" => {
            let name = given.get("name").and_then(Value::as_str);
            let query = name.map_or(String::new(), |n| format!("?name={}", encode(n)));
            let mut found = request("GET", &format!("/v1/themes{query}"), None, 10)?;
            found["shaders_can_use"] = crate::scene::HELPERS.trim().into();
            Ok(found)
        }
        "set_theme" => {
            given.insert("select".into(), true.into());
            request("POST", "/v1/themes", Some(&Value::Object(given)), 20)
        }
        "start_agent" => {
            given.insert("from".into(), json!(sessions));
            request("POST", "/v1/sessions", Some(&Value::Object(given)), 58)
        }
        "message_agent" => {
            let id = session_id(&given)?;
            let body = json!({"text": given.get("text"), "from": sessions});
            request(
                "POST",
                &format!("/v1/sessions/{id}/messages"),
                Some(&body),
                45,
            )
        }
        "get_answer" => {
            let id = session_id(&given)?;
            let wait = given.get("wait_seconds").and_then(Value::as_u64);
            let wait = wait.unwrap_or(MAX_WAIT).min(MAX_WAIT);
            let path = format!("/v1/sessions/{id}/answer?wait={wait}");
            request("GET", &path, None, wait + 10)
        }
        _ => Err(format!("There is no tool called {name}")),
    }
}

/// Makes any text fit in an address.
fn encode(text: &str) -> String {
    let each = text.bytes().map(|b| match b {
        b if b.is_ascii_alphanumeric() => char::from(b).to_string(),
        b => format!("%{b:02X}"),
    });
    each.collect()
}

/// Checked, as it becomes part of an address.
fn session_id(given: &Map<String, Value>) -> Result<&str, String> {
    let id = given.get("session").and_then(Value::as_str);
    id.filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .ok_or("\"session\" must be a session's id. See list_agents".into())
}

fn see(given: &Map<String, Value>) -> Result<Vec<u8>, String> {
    let id = given.get("id").and_then(Value::as_u64);
    let id = id.ok_or("\"id\" must be a number")?;
    let size = given.get("size").and_then(Value::as_u64).unwrap_or(1024);
    let path = format!("/v1/items/{id}/picture?size={}", size.min(4096));
    let mut reply = send("GET", &path, None, 40)?;
    if reply.status().is_success() {
        let bytes = reply.body_mut().with_config().limit(64 << 20).read_to_vec();
        return bytes.map_err(|e| e.to_string());
    }
    Err(read(reply).err().unwrap_or_default())
}

fn request(method: &str, path: &str, body: Option<&Value>, seconds: u64) -> Result<Value, String> {
    read(send(method, path, body, seconds)?)
}
fn read(mut reply: Reply) -> Result<Value, String> {
    let value: Value = reply.body_mut().read_json().map_err(|e| e.to_string())?;
    match value["error"].as_str() {
        Some(e) => Err(e.into()),
        None => Ok(value),
    }
}

type Reply = ureq::http::Response<ureq::Body>;
fn send(method: &str, path: &str, body: Option<&Value>, seconds: u64) -> Result<Reply, String> {
    const CLOSED: &str = "The Architect is not open, so this did nothing. Carry on without it.";
    let access = Access::load().ok_or(CLOSED)?;
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(seconds)))
        .http_status_as_error(false)
        .proxy(None)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let (url, key) = (
        format!("{}{path}", access.url),
        format!("Bearer {}", access.key),
    );
    let sent = match (method, body) {
        ("POST", Some(body)) => agent.post(url).header("Authorization", key).send_json(body),
        ("PATCH", Some(body)) => agent
            .patch(url)
            .header("Authorization", key)
            .send_json(body),
        ("DELETE", _) => agent.delete(url).header("Authorization", key).call(),
        _ => agent.get(url).header("Authorization", key).call(),
    };
    sent.map_err(|e| match e {
        ureq::Error::Timeout(_) => "The Architect did not answer in time".to_owned(),
        _ => CLOSED.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_tools_can_do() {
        for tool in tools() {
            let effect = tool.annotations.unwrap();
            let acts = ["start_agent", "message_agent"].contains(&&*tool.name);
            assert!(!acts || effect.read_only_hint == Some(false));
            assert!(!acts || effect.destructive_hint == Some(true));
            assert!(!acts || effect.open_world_hint == Some(true));
        }
        let id = |s: &str| session_id(json!({ "session": s }).as_object().unwrap()).is_ok();
        assert!(id("01a2-b3") && !id("../items") && !id(""));
        assert_eq!(encode("Deep Spåce&x"), "Deep%20Sp%C3%A5ce%26x");
    }

    #[test]
    fn codex_names_its_session() {
        let meta = json!({"threadId": "sub", "sessionId": "main", "x-codex-turn-metadata": {"thread_id": "sub"}});
        assert_eq!(sessions(&meta), ["sub", "main"]);
    }
}
