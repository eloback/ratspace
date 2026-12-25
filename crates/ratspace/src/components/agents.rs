//! Agents on every desk and machine: panes that report a program status,
//! or run a known coding agent. Type to search, Tab to filter by status,
//! Enter to go to the agent's pane, switching desk if needed.
use super::fuzzy;
use super::monitor::{BLUE, MUTED, PANEL, SELECTED, TEXT};
use ratspace_component::prelude::*;
use serde_json::{Value, json};

/// Programs listed even when they report no status.
const KNOWN: &[&str] = &[
    "claude",
    "codex",
    "aider",
    "gemini",
    "opencode",
    "goose",
    "amp",
    "crush",
    "qwen",
    "cursor-agent",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Blocked,
    Working,
    Done,
    Error,
    Idle,
}

impl Filter {
    fn next(self) -> Self {
        match self {
            Self::All => Self::Blocked,
            Self::Blocked => Self::Working,
            Self::Working => Self::Done,
            Self::Done => Self::Error,
            Self::Error => Self::Idle,
            Self::Idle => Self::All,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Blocked => "needs you",
            Self::Working => "working",
            Self::Done => "done",
            Self::Error => "failed",
            Self::Idle => "idle",
        }
    }

    fn accepts(self, state: &str) -> bool {
        match self {
            Self::All => true,
            Self::Blocked => state == "blocked",
            Self::Working => state == "working",
            Self::Done => state == "done",
            Self::Error => state == "error",
            Self::Idle => state == "idle" || state.is_empty(),
        }
    }
}

struct Agent {
    pane: String,
    name: String,
    state: String,
    message: String,
    place: String,
    here: bool,
}

impl Agent {
    fn text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.name, self.place, self.message, self.state
        )
    }
}

struct Agents {
    agents: Vec<Agent>,
    query: String,
    filter: Filter,
    matches: Vec<usize>,
    selected: usize,
    offset: usize,
    visible: usize,
    error: Option<String>,
}

pub(super) fn run() -> anyhow::Result<()> {
    let mut agents = Agents {
        agents: Vec::new(),
        query: String::new(),
        filter: Filter::All,
        matches: Vec::new(),
        selected: 0,
        offset: 0,
        visible: 0,
        error: None,
    };
    agents.refresh();
    ratspace_component::run(agents)?;
    Ok(())
}

fn rank(state: &str) -> u8 {
    match state {
        "blocked" => 5,
        "error" => 4,
        "done" => 3,
        "working" => 2,
        "idle" => 1,
        _ => 0,
    }
}

fn marker(state: &str) -> (&'static str, Color) {
    match state {
        "blocked" => ("?", Color::Yellow),
        "error" => ("!", Color::Red),
        "working" => ("●", Color::Cyan),
        "done" => ("✓", Color::Green),
        _ => ("·", MUTED),
    }
}

/// The agents in a workspace snapshot, most in need of attention first.
fn agents(snapshot: &Value) -> Vec<Agent> {
    let list = |key: &str| snapshot[key].as_array().cloned().unwrap_or_default();
    let desks = list("desks");
    let tabs = list("tabs");
    // The pane this panel was opened for.
    let me = std::env::var("RATSPACE_PANE").ok().and_then(|me| {
        list("panes")
            .iter()
            .find(|pane| pane["id"].as_str() == Some(me.as_str()))
            .and_then(|pane| pane["source_pane"].as_str().map(str::to_owned))
    });
    let mut agents: Vec<Agent> = list("panes")
        .iter()
        .filter(|pane| pane["component"].is_null() && pane["open"] != false)
        .filter_map(|pane| {
            let records = pane["statuses"].as_array().cloned().unwrap_or_default();
            let title = pane["title"].as_str().unwrap_or_default();
            let job = title.split(" · ").next().unwrap_or_default();
            let command = pane["command"].as_str().unwrap_or_default();
            // The program's name, without Nix wrapper decorations.
            let program = command
                .split_whitespace()
                .next()
                .and_then(|path| path.rsplit('/').next())
                .map(|name| name.trim_start_matches('.').trim_end_matches("-wrapped"))
                .unwrap_or_default();
            let known = KNOWN
                .iter()
                .any(|name| job.eq_ignore_ascii_case(name) || program == *name);
            if records.is_empty() && !known {
                return None;
            }
            // The record that most needs attention speaks for the pane.
            let record = records
                .iter()
                .max_by_key(|r| rank(r["state"].as_str().unwrap_or_default()));
            let field = |key: &str| {
                record
                    .and_then(|r| r[key].as_str())
                    .unwrap_or_default()
                    .to_owned()
            };
            let app = field("app");
            let name = if !app.is_empty() {
                app
            } else if let Some(label) = pane["label"].as_str() {
                label.to_owned()
            } else {
                title.to_owned()
            };
            let desk = desks.iter().find(|d| d["id"] == pane["desk"]);
            let tab = tabs.iter().find(|t| t["id"] == pane["tab"]);
            let mut place = desk
                .and_then(|d| d["name"].as_str())
                .unwrap_or_default()
                .to_owned();
            if let Some(machine) = desk.and_then(|d| d["machine"].as_str()) {
                place.push_str(&format!(" @{machine}"));
            }
            match tab.map(|t| &t["number"]) {
                Some(Value::Number(number)) => place.push_str(&format!(" · {number}")),
                Some(Value::String(number)) => place.push_str(&format!(" · {number}")),
                _ => {}
            }
            let message = [field("message"), field("title")]
                .into_iter()
                .find(|m| !m.is_empty())
                .unwrap_or_else(|| title.split(" · ").nth(1).unwrap_or_default().to_owned());
            let pane_id = pane["id"].as_str().unwrap_or_default().to_owned();
            Some(Agent {
                here: me.as_deref() == Some(pane_id.as_str()),
                pane: pane_id,
                name,
                state: field("state"),
                message,
                place,
            })
        })
        .collect();
    agents.sort_by_key(|a| (std::cmp::Reverse(rank(&a.state)), a.place.clone()));
    agents
}

impl Agents {
    fn refresh(&mut self) {
        match workspace::call("workspace.snapshot", &json!({})) {
            Ok(snapshot) => {
                self.error = None;
                let selected = self
                    .matches
                    .get(self.selected)
                    .map(|i| self.agents[*i].pane.clone());
                self.agents = agents(&snapshot);
                self.filter();
                // Keep the selection on the same agent as the list moves.
                if let Some(pane) = selected
                    && let Some(row) = self
                        .matches
                        .iter()
                        .position(|i| self.agents[*i].pane == pane)
                {
                    self.selected = row;
                }
            }
            Err(error) => self.error = Some(format!(" {error}")),
        }
    }

    fn filter(&mut self) {
        let mut scored: Vec<(i64, usize)> = self
            .agents
            .iter()
            .enumerate()
            .filter(|(_, agent)| self.filter.accepts(&agent.state))
            .filter_map(|(index, agent)| Some((fuzzy::score(&self.query, &agent.text())?, index)))
            .collect();
        if !self.query.is_empty() {
            scored.sort_by_key(|(score, index)| (std::cmp::Reverse(*score), *index));
        }
        self.matches = scored.into_iter().map(|(_, index)| index).collect();
        self.selected = self.selected.min(self.matches.len().saturating_sub(1));
    }

    fn choose(&mut self) {
        let Some(agent) = self.matches.get(self.selected).map(|i| &self.agents[*i]) else {
            return;
        };
        match workspace::call("pane.focus", &json!({"id": agent.pane})) {
            Ok(_) => std::process::exit(0),
            Err(error) => self.error = Some(format!(" {error}")),
        }
    }
}

impl Component for Agents {
    fn render(&mut self, buf: &mut Buffer) {
        let area = buf.area;
        if area.is_empty() {
            return;
        }
        buf.set_style(area, Style::default().bg(PANEL).fg(TEXT));
        let mut lines = area.rows();
        Line::from(vec![
            " Agents ".fg(MUTED),
            format!("[{}] ", self.filter.label()).fg(Color::Yellow),
            format!("{}▏", self.query).fg(BLUE),
        ])
        .render(lines.next().unwrap(), buf);
        self.visible = usize::from(area.height.saturating_sub(2));
        if self.visible == 0 {
            return;
        }
        self.offset = self
            .offset
            .min(self.selected)
            .max((self.selected + 1).saturating_sub(self.visible));
        for (row, index) in self
            .matches
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(self.visible)
        {
            let Some(line) = lines.next() else { break };
            let agent = &self.agents[*index];
            let selected = row == self.selected;
            if selected {
                buf.set_style(line, Style::default().bg(SELECTED));
            }
            let (symbol, color) = marker(&agent.state);
            // Narrow panes keep the message in view.
            let (name_width, place_width) = if area.width < 80 { (12, 14) } else { (18, 22) };
            Line::from(vec![
                format!(" {symbol} ").fg(color),
                format!("{:<name_width$.name_width$}", agent.name)
                    .fg(if selected { BLUE } else { TEXT })
                    .bold(),
                format!(" {:<place_width$.place_width$}", agent.place).fg(MUTED),
                format!(" {}", agent.message).fg(TEXT),
                if agent.here {
                    "  (this pane)".fg(MUTED)
                } else {
                    "".into()
                },
            ])
            .render(line, buf);
        }
        if self.matches.is_empty() {
            Line::from(" No agents")
                .fg(MUTED)
                .render(lines.next().unwrap(), buf);
        }
        Line::from(
            self.error
                .as_deref()
                .unwrap_or(" Type to search   Tab Filter   ↵ Go to the agent   Esc Close"),
        )
        .fg(MUTED)
        .render(area.rows().next_back().unwrap(), buf);
    }

    fn event(&mut self, event: Event) -> bool {
        let last = self.matches.len().saturating_sub(1);
        self.error = None;
        match event {
            Event::Key(key) => match key.code {
                KeyCode::Esc => std::process::exit(0),
                KeyCode::Up => self.selected = self.selected.saturating_sub(1),
                KeyCode::Down => self.selected = (self.selected + 1).min(last),
                KeyCode::Tab => {
                    self.filter = self.filter.next();
                    self.filter();
                }
                KeyCode::BackTab => {
                    for _ in 0..5 {
                        self.filter = self.filter.next();
                    }
                    self.filter();
                }
                KeyCode::Enter => self.choose(),
                KeyCode::Backspace => {
                    self.query.pop();
                    self.filter();
                }
                KeyCode::Char(c)
                    if self.query.len() < 96
                        && !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.query.extend(c.to_lowercase());
                    self.filter();
                }
                _ => return false,
            },
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left)
                    if (1..=self.visible).contains(&usize::from(mouse.row)) =>
                {
                    self.selected = self.offset + usize::from(mouse.row) - 1;
                    if self.selected <= last {
                        self.choose();
                    }
                    self.selected = self.selected.min(last);
                }
                MouseEventKind::ScrollUp => self.selected = self.selected.saturating_sub(1),
                MouseEventKind::ScrollDown => self.selected = (self.selected + 1).min(last),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn tick(&mut self) -> bool {
        self.refresh();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_agents_most_urgent_first_with_their_desk() {
        let snapshot = json!({
            "desks": [{"id": "desk-1", "name": "home"}, {"id": "desk-2", "name": "api", "machine": "box"}],
            "tabs": [{"id": "tab-1", "number": 1}, {"id": "tab-2", "number": 1}],
            "panes": [
                {"id": "pane-1", "desk": "desk-1", "tab": "tab-1", "title": "zsh · ~", "statuses": []},
                {"id": "pane-2", "desk": "desk-1", "tab": "tab-1", "title": "claude · ~/web", "statuses": []},
                {"id": "pane-5", "desk": "desk-1", "tab": "tab-1", "title": "x", "command": "/nix/store/x/bin/.stamp-wrapped", "statuses": []},
                {"id": "pane-3", "desk": "desk-2", "tab": "tab-2", "title": "x", "statuses": [
                    {"state": "working", "app": "codex"},
                    {"state": "blocked", "app": "codex", "message": "Allow rm?"}
                ]},
                {"id": "pane-4", "desk": "desk-1", "tab": "tab-1", "component": "costs", "statuses": [{"state": "done"}]}
            ]
        });
        let list = agents(&snapshot);
        let panes: Vec<_> = list.iter().map(|a| a.pane.as_str()).collect();
        assert_eq!(panes, ["pane-3", "pane-2"]);
        assert_eq!(list[0].state, "blocked");
        assert_eq!(list[0].message, "Allow rm?");
        assert_eq!(list[0].place, "api @box · 1");
        assert_eq!(list[1].name, "claude · ~/web");
        assert!(Filter::Blocked.accepts("blocked") && !Filter::Blocked.accepts("working"));
        assert!(Filter::Idle.accepts(""));
    }
}
