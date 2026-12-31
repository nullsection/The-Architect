//! Reads an agent's prompt box and voice indicator from the terminal screen.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::Term;

/// Claude's, which older consoles show as ">", then Codex's.
const MARKS: [char; 3] = ['❯', '>', '›'];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    /// What has been typed or dictated, without the greyed-out hint.
    pub text: String,
    /// Claude is still recording or transcribing.
    pub voice_busy: bool,
}

pub fn read<T: EventListener>(term: &Term<T>) -> Prompt {
    let grid = term.grid();
    let rows = (0..term.screen_lines()).map(|y| {
        let row = &grid[Line(y as i32)];
        let line = |keep_dim: bool| -> String {
            let cells = (0..term.columns()).map(|x| &row[Column(x)]);
            cells
                .filter(|c| !c.flags.contains(Flags::WIDE_CHAR_SPACER))
                .map(|c| {
                    if keep_dim || !c.flags.contains(Flags::DIM) {
                        c.c
                    } else {
                        ' '
                    }
                })
                .collect()
        };
        (line(true), line(false))
    });
    let rows: Vec<_> = rows.collect();
    let start = prompt_row(&rows);
    let mut prompt = parse(rows);
    // Hints and suggested messages are grey, which a mirrored console loses.
    // The cursor still sits before them, while typed text pushes it along.
    let cursor = grid.cursor.point;
    if start == usize::try_from(cursor.line.0).ok() && cursor.column == Column(2) {
        prompt.text.clear();
    }
    prompt
}

/// The prompt box is the last one on screen: "❯ text", closed by a rule in
/// Claude and by an empty line in Codex.
fn prompt_row(rows: &[(String, String)]) -> Option<usize> {
    rows.iter().rposition(|(full, _)| full.starts_with(MARKS))
}

/// Each row is given in full, and without dimmed text.
fn parse(rows: Vec<(String, String)>) -> Prompt {
    let Some(start) = prompt_row(&rows) else {
        return Prompt::default();
    };
    let below = &rows[start..];
    let codex = below[0].0.starts_with('›');
    let end = below
        .iter()
        .position(|(full, _)| full.starts_with('─') || (codex && full.trim().is_empty()))
        .unwrap_or(below.len());
    let text: Vec<&str> = below[..end]
        .iter()
        .map(|(_, solid)| solid.trim_start_matches(MARKS).trim())
        .collect();
    let voice_busy = below[end..].iter().any(|(full, _)| {
        ["keep holding…", "listening…", "Transcribing…"]
            .iter()
            .any(|s| full.contains(s))
    });
    Prompt {
        text: text.join("\n").trim().to_owned(),
        voice_busy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(rows: &[&str]) -> Prompt {
        parse(
            rows.iter()
                .map(|r| (r.to_string(), r.to_string()))
                .collect(),
        )
    }

    #[test]
    fn finds_text_and_indicator() {
        let p = screen(&[
            "❯ old message",
            "● listening… is a word",
            "────",
            "❯\u{a0}one",
            "  two",
            "────",
            " auto   Transcribing…",
        ]);
        assert_eq!(
            p,
            Prompt {
                text: "one\ntwo".into(),
                voice_busy: true
            }
        );
        let p = screen(&[
            "● listening… is a word",
            "────",
            "❯ hi",
            "────",
            " auto mode on",
        ]);
        assert_eq!(
            p,
            Prompt {
                text: "hi".into(),
                voice_busy: false
            }
        );
        assert_eq!(screen(&["nothing here"]), Prompt::default());
    }
    #[test]
    fn finds_codex_text() {
        let p = screen(&[
            "› old",
            "",
            "• done",
            "",
            "› one",
            "  two",
            "",
            "  GPT · folder",
        ]);
        assert_eq!(p.text, "one\ntwo");
    }
    #[test]
    fn ignores_the_dim_hint() {
        let p = parse(vec![("❯ Try \"fix lint\"".into(), "❯".into())]);
        assert_eq!(p.text, "");
    }
}
