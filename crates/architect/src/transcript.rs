//! Earlier output of a Claude session in another window.
//!
//! Most terminals do not let another program read what has scrolled away. But
//! Claude saves each conversation, one JSON object per line, in
//! `~/.claude/projects/<project>/<session id>.jsonl`. This turns the latest
//! part into terminal lines. The format is undocumented, so anything
//! unexpected is left out.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use serde_json::Value;

use crate::registry;

/// Long conversations are read from here on.
const MAX_BYTES: u64 = 32 << 20;
const MAX_LINES: usize = 5000;
const RESULT_LINES: usize = 4;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[90m";

/// The conversation up to what `screen` already shows.
pub fn before(pid: u32, cols: usize, screen: &[String]) -> Vec<String> {
    let text = registry::lookup(pid)
        .and_then(|i| i.session_id)
        .and_then(|id| read(&id))
        .unwrap_or_default();
    let mut lines = render(&text, cols);
    lines.truncate(overlap(&lines, screen));
    lines.split_off(lines.len().saturating_sub(MAX_LINES))
}

/// Where Claude saved a conversation. There is none before the first message.
pub fn find(session: &str) -> Option<PathBuf> {
    let name = format!("{session}.jsonl");
    std::fs::read_dir(registry::root()?.join("projects"))
        .ok()?
        .flatten()
        .map(|p| p.path().join(&name))
        .find(|p| p.is_file())
}

/// How long the saved conversation is now.
pub fn length(session: &str) -> u64 {
    let file = find(session).and_then(|f| f.metadata().ok());
    file.map_or(0, |m| m.len())
}

/// Claude's last message after this place in the file, if nothing followed it.
pub fn answer(session: &str, from: u64) -> Option<String> {
    last_message(&read_from(session, from)?)
}
fn last_message(text: &str) -> Option<String> {
    let entries = text
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let mut said = entries
        .filter(|e| e["isSidechain"] != true && e["isMeta"] != true)
        .filter(|e| e["type"] == "assistant" || e["type"] == "user");
    // A tool's result comes last until Claude has written about it.
    let last = said.next().filter(|e| e["type"] == "assistant")?;
    let blocks = last["message"]["content"].as_array()?;
    let text = blocks.iter().rev().find(|b| b["type"] == "text")?;
    Some(text["text"].as_str()?.into())
}

fn read(session: &str) -> Option<String> {
    read_from(session, 0)
}
fn read_from(session: &str, from: u64) -> Option<String> {
    let mut file = File::open(find(session)?).ok()?;
    let skip = file
        .metadata()
        .ok()?
        .len()
        .saturating_sub(MAX_BYTES)
        .max(from);
    file.seek(SeekFrom::Start(skip)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn render(text: &str, cols: usize) -> Vec<String> {
    let mut out = Vec::new();
    for entry in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        // Subagents' work, and notes Claude Code adds for the model.
        if entry["isSidechain"] == true || entry["isMeta"] == true {
            continue;
        }
        let user = match entry["type"].as_str() {
            Some("user") => true,
            Some("assistant") => false,
            _ => continue,
        };
        match &entry["message"]["content"] {
            Value::String(text) => say(user, text, cols, &mut out),
            Value::Array(blocks) => {
                for block in blocks {
                    match block["type"].as_str() {
                        Some("text") => {
                            say(user, block["text"].as_str().unwrap_or(""), cols, &mut out)
                        }
                        Some("tool_use") => tool(block, cols, &mut out),
                        Some("tool_result") => result(&block["content"], cols, &mut out),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn say(user: bool, text: &str, cols: usize, out: &mut Vec<String>) {
    let text = text.trim();
    // Such as command output, which Claude wraps in tags of its own.
    if text.is_empty() || (user && text.starts_with('<')) {
        return;
    }
    out.push(String::new());
    let (mark, style) = if user { ("❯ ", BOLD) } else { ("● ", "") };
    let mut first = true;
    for line in text.lines() {
        for part in wrap(line, cols.saturating_sub(2)) {
            let lead = if first { mark } else { "  " };
            first = false;
            out.push(format!("{style}{lead}{part}{RESET}"));
        }
    }
}

fn tool(block: &Value, cols: usize, out: &mut Vec<String>) {
    let input = &block["input"];
    let about = ["description", "file_path", "command", "pattern", "query"]
        .iter()
        .find_map(|k| input[k].as_str())
        .unwrap_or_default();
    let name = block["name"].as_str().unwrap_or("Tool");
    let line = format!("{name}({})", about.lines().next().unwrap_or_default());
    out.push(String::new());
    out.push(format!("● {}", cut(&line, cols.saturating_sub(2))));
}

fn result(content: &Value, cols: usize, out: &mut Vec<String>) {
    let text = match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return,
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    for (i, line) in lines.iter().take(RESULT_LINES).enumerate() {
        let lead = if i == 0 { "  ⎿  " } else { "     " };
        let line = cut(line, cols.saturating_sub(5));
        out.push(format!("{DIM}{lead}{line}{RESET}"));
    }
    if lines.len() > RESULT_LINES {
        let more = lines.len() - RESULT_LINES;
        out.push(format!("{DIM}     … +{more} lines{RESET}"));
    }
}

/// Without control characters, which could otherwise act on the terminal.
fn plain(text: &str) -> String {
    let text = text.replace('\t', "    ").replace("**", "");
    text.chars().filter(|c| !c.is_control()).collect()
}
fn cut(text: &str, cols: usize) -> String {
    let text = plain(text);
    if text.chars().count() <= cols {
        return text;
    }
    let mut short: String = text.chars().take(cols.saturating_sub(1)).collect();
    short.push('…');
    short
}
fn wrap(text: &str, cols: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for word in plain(text).split_inclusive(' ') {
        let mut word: Vec<char> = word.chars().collect();
        if used > 0 && used + word.len() > cols {
            lines.push(String::new());
            used = 0;
        }
        while word.len() > cols.max(1) {
            let rest = word.split_off(cols.max(1));
            lines.last_mut().unwrap().extend(word);
            lines.push(String::new());
            word = rest;
        }
        used += word.len();
        lines.last_mut().unwrap().extend(word);
    }
    lines
}

/// The number of lines that come before what is on the screen.
fn overlap(lines: &[String], screen: &[String]) -> usize {
    // Marks, spacing and colours differ, so only letters and digits count.
    let letters = |text: &str| -> String {
        let mut escape = false;
        text.chars()
            .filter(|c| {
                let hidden = escape || *c == '\x1b';
                escape = hidden && *c != 'm';
                !hidden && c.is_alphanumeric()
            })
            .collect()
    };
    let lines: Vec<String> = lines.iter().map(|l| letters(l)).collect();
    for (above, row) in screen.iter().enumerate() {
        let row = letters(row);
        if row.chars().count() < 16 {
            continue;
        }
        let start: String = row.chars().take(16).collect();
        // What the screen shows takes no more room here, and the same words
        // further up are something older.
        let recent = lines.len().saturating_sub(screen.len());
        let found = lines[recent..].iter().rposition(|l| l.starts_with(&start));
        if let Some(at) = found {
            return (recent + at).saturating_sub(above);
        }
    }
    lines.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_answer() {
        let line = |kind: &str, block: &str| {
            format!("{{\"type\":\"{kind}\",\"message\":{{\"content\":[{{\"type\":\"{block}\",\"text\":\"{kind} {block}\"}}]}}}}\n")
        };
        let mut text =
            line("user", "text") + &line("assistant", "tool_use") + &line("user", "tool_result");
        assert_eq!(last_message(&text), None);
        text += &line("assistant", "text");
        text += "{\"type\":\"last-prompt\"}\n";
        assert_eq!(last_message(&text).unwrap(), "assistant text");
    }

    #[test]
    fn renders_a_conversation() {
        let text = [
            r#"cut off mid-line"}"#,
            r#"{"type":"user","message":{"content":"Fix the\u001b[2J bug"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"hidden"}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"hidden"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"hidden"},{"type":"text","text":"I will **look** at it now"},{"type":"tool_use","name":"Bash","input":{"command":"ls\nrm"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"1\n2\n3\n4\n5\n6"}]}}"#,
        ]
        .join("\n");
        let shown = render(&text, 16).join("\n");
        assert!(!shown.contains("hidden") && !shown.contains("\x1b[2J"));
        let shown = shown.replace(RESET, "").replace(DIM, "").replace(BOLD, "");
        assert_eq!(
            shown,
            "\n❯ Fix the[2J bug\n\n● I will look \n  at it now\n\n● Bash(ls)\n  ⎿  1\n     2\n     3\n     4\n     … +2 lines"
        );
    }

    #[test]
    fn stops_where_the_screen_starts() {
        let s = |lines: &[&str]| -> Vec<String> { lines.iter().map(|l| l.to_string()).collect() };
        let lines = s(&[
            "● The first long answer here",
            "● The second long answer here",
            "tail",
        ]);
        let screen = s(&["", "* The second long answer here, wrapped"]);
        assert_eq!(overlap(&lines, &screen), 0);
        let screen = s(&["The second long answer here", "tail"]);
        assert_eq!(overlap(&lines, &screen), 1);
        assert_eq!(overlap(&lines, &s(&["nothing in common at all"])), 3);
        // The same words long ago are not where the screen starts.
        let long: Vec<String> = (0..50)
            .map(|n| format!("some line of output {n}"))
            .collect();
        let lines = [s(&["The second long answer here"]), long].concat();
        assert_eq!(overlap(&lines, &screen), 51);
    }
}
