//! Arranges sessions, and what they started, as a tree for the sidebar.

use std::collections::HashSet;

use eframe::egui::{pos2, vec2, Color32, Rect, Response, Sense, Stroke, Ui};

use crate::agents::Agent;
use crate::registry::{Key, Sessions};
use crate::theme;

const INDENT: f32 = 16.0;
const DOT: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item<'a> {
    Session(Key),
    Agent(Key, &'a Agent),
    /// The line that shows or hides a session's finished agents, with the
    /// number now hidden.
    Finished(Key, usize),
}

/// One line of the sidebar.
#[derive(Debug, PartialEq)]
pub struct Line<'a> {
    pub item: Item<'a>,
    /// For each level above this line: does another branch follow below?
    rails: Vec<bool>,
    has_children: bool,
}

struct Node<'a> {
    item: Item<'a>,
    children: Vec<Node<'a>>,
}

/// True if the session is shown under the one that started it.
pub fn is_nested(key: Key, sessions: &Sessions) -> bool {
    let parent = sessions.get(&key).and_then(|i| i.parent);
    parent.is_some_and(|p| sessions.contains_key(&p))
}

/// The session and everything below it. Finished agents are only counted,
/// unless the session is in `expanded` or they still have one running.
pub fn lines<'a>(key: Key, sessions: &'a Sessions, expanded: &HashSet<Key>) -> Vec<Line<'a>> {
    let mut out = Vec::new();
    flatten(session(key, sessions, expanded), &mut Vec::new(), &mut out);
    out
}

fn session<'a>(key: Key, sessions: &'a Sessions, expanded: &HashSet<Key>) -> Node<'a> {
    let mut children = Vec::new();
    if let Some(info) = sessions.get(&key) {
        let known: HashSet<&str> = info.agents.iter().map(|a| a.id.as_str()).collect();
        let all = expanded.contains(&key);
        children = info
            .agents
            .iter()
            .filter(|a| a.parent.as_deref().is_none_or(|p| !known.contains(p)))
            .filter_map(|a| agent(key, a, &info.agents, all))
            .collect();
        let hidden = info.agents.len() - children.iter().map(size).sum::<usize>();
        if hidden > 0 || (all && info.agents.iter().any(|a| !a.running)) {
            children.push(Node {
                item: Item::Finished(key, hidden),
                children: vec![],
            });
        }
        let started = sessions.iter().filter(|(_, i)| i.parent == Some(key));
        children.extend(started.map(|(k, _)| session(*k, sessions, expanded)));
    }
    Node {
        item: Item::Session(key),
        children,
    }
}

fn size(node: &Node) -> usize {
    1 + node.children.iter().map(size).sum::<usize>()
}

fn agent<'a>(key: Key, a: &'a Agent, agents: &'a [Agent], all: bool) -> Option<Node<'a>> {
    let children: Vec<Node> = agents
        .iter()
        .filter(|c| c.parent.as_ref() == Some(&a.id))
        .filter_map(|c| agent(key, c, agents, all))
        .collect();
    (all || a.running || !children.is_empty()).then_some(Node {
        item: Item::Agent(key, a),
        children,
    })
}

fn flatten<'a>(node: Node<'a>, rails: &mut Vec<bool>, out: &mut Vec<Line<'a>>) {
    out.push(Line {
        item: node.item,
        rails: rails.clone(),
        has_children: !node.children.is_empty(),
    });
    let count = node.children.len();
    for (i, child) in node.children.into_iter().enumerate() {
        rails.push(i + 1 < count);
        flatten(child, rails, out);
        rails.pop();
    }
}

impl Line<'_> {
    /// Where the dot is across a line that fills `full`.
    pub fn dot(&self, full: Rect) -> f32 {
        full.left() + INDENT * self.rails.len() as f32 + DOT
    }

    /// Reserves the line and draws its branches. Returns the area for text.
    pub fn show(&self, ui: &mut Ui, height: f32, dot: Color32, selected: bool) -> (Rect, Response) {
        let size = vec2(ui.available_width(), height);
        let (full, response) = ui.allocate_exact_size(size, Sense::click());
        let rect = full.with_min_x(full.left() + INDENT * self.rails.len() as f32);
        let theme = theme::current();
        let fill = match (selected, response.hovered()) {
            (true, _) => theme.raised(0.12),
            (_, true) => theme.raised(0.07),
            _ => Color32::TRANSPARENT,
        };
        let painter = ui.painter();
        painter.rect_filled(rect, 6.0, fill);
        if selected {
            let edge =
                Rect::from_min_size(rect.left_top() + vec2(0.0, 10.0), vec2(3.0, height - 20.0));
            painter.rect_filled(edge, 1.5, theme.accent());
        }

        let stroke = Stroke::new(1.0, theme.raised(0.2));
        let (middle, gap) = (full.center().y, ui.spacing().item_spacing.y);
        for (level, &more) in self.rails.iter().enumerate() {
            let x = full.left() + DOT + INDENT * level as f32;
            let own = level + 1 == self.rails.len();
            if own || more {
                let bottom = if more { full.bottom() } else { middle };
                painter.vline(x, full.top() - gap..=bottom, stroke);
            }
            if own {
                painter.hline(x..=x + INDENT - 6.0, middle, stroke);
            }
        }
        let center = pos2(self.dot(full), middle);
        if self.has_children {
            painter.vline(center.x, middle + 7.0..=full.bottom(), stroke);
        }
        let radius = match self.item {
            Item::Session(_) => 4.0,
            _ => 3.0,
        };
        painter.circle_filled(center, radius, dot);
        (rect.with_min_x(rect.left() + 26.0), response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Info;
    use std::time::UNIX_EPOCH;

    fn agent(id: &str, parent: Option<&str>, running: bool) -> Agent {
        Agent {
            id: id.into(),
            parent: parent.map(Into::into),
            kind: String::new(),
            description: String::new(),
            model: String::new(),
            running,
            started: UNIX_EPOCH,
        }
    }
    fn draw(pid: u32, sessions: &Sessions, expanded: &[Key]) -> Vec<String> {
        let name = |i: &Item| match i {
            Item::Session(Key::Claude(p)) => format!("#{p}"),
            Item::Session(other) => format!("{other:?}"),
            Item::Agent(_, a) => a.id.clone(),
            Item::Finished(_, n) => format!("{n} finished"),
        };
        lines(
            Key::Claude(pid),
            sessions,
            &expanded.iter().copied().collect(),
        )
        .iter()
        .map(|l| format!("{}{}", "  ".repeat(l.rails.len()), name(&l.item)))
        .collect()
    }

    #[test]
    fn nests_agents_and_sessions() {
        let parent = Info {
            pid: 1,
            agents: vec![
                agent("done", None, false),
                agent("outer", None, false), // kept: its child still runs
                agent("inner", Some("outer"), true),
                agent("orphan", Some("unknown"), true),
            ],
            ..Default::default()
        };
        let child = Info {
            pid: 2,
            parent: Some(Key::Claude(1)),
            agents: vec![agent("deep", None, true)],
            ..Default::default()
        };
        let sessions: Sessions = [(Key::Claude(1), parent), (Key::Claude(2), child)].into();
        assert!(is_nested(Key::Claude(2), &sessions) && !is_nested(Key::Claude(1), &sessions));
        assert_eq!(
            draw(1, &sessions, &[]),
            [
                "#1",
                "  outer",
                "    inner",
                "  orphan",
                "  1 finished",
                "  #2",
                "    deep"
            ]
        );
        assert_eq!(draw(1, &sessions, &[Key::Claude(1)])[1], "  done");
        assert_eq!(draw(9, &sessions, &[]), ["#9"]); // not in Claude's list yet
        let all = lines(Key::Claude(1), &sessions, &HashSet::new());
        assert_eq!(all[2].rails, [true, false]); // inner: more below outer
        assert_eq!(all[6].rails, [false, false]); // deep: the last branch
    }
}
