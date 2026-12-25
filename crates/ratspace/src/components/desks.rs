//! The desk switcher: open desks first, most recently used first, then the
//! projects a new desk can be opened for.
use super::fuzzy;
use super::monitor::{BLUE, MUTED, PANEL, SELECTED, TEXT};
use ratspace_component::prelude::*;
use serde_json::{Value, json};

enum Choice {
    Desk {
        id: String,
        name: String,
        detail: String,
        status: Option<String>,
        active: bool,
    },
    Project {
        name: String,
        detail: String,
        open: usize,
    },
}

impl Choice {
    fn text(&self) -> String {
        match self {
            Self::Desk { name, detail, .. } => format!("{name} {detail}"),
            Self::Project { name, detail, .. } => format!("{name} {detail}"),
        }
    }
}

#[derive(Default)]
struct Desks {
    choices: Vec<Choice>,
    query: String,
    matches: Vec<usize>,
    selected: usize,
    offset: usize,
    visible: usize,
    error: Option<String>,
}

pub(super) fn run() -> anyhow::Result<()> {
    let desks = workspace::call("desk.list", &json!({}))?;
    let projects = workspace::call("desk.projects", &json!({}))?;
    let mut choices = Vec::new();
    let mut desks: Vec<Value> = desks.as_array().cloned().unwrap_or_default();
    // The desk you came from first, the one you're on last.
    desks.sort_by_key(|d| (d["active"] == true, std::cmp::Reverse(d["used"].as_u64())));
    for desk in desks {
        let mut detail = Vec::new();
        if let Some(machine) = desk["machine"].as_str() {
            detail.push(format!("@{machine}"));
        }
        if let Some(project) = desk["project"].as_str()
            && desk["name"].as_str() != Some(project)
        {
            detail.push(project.to_owned());
        }
        let tabs = desk["tabs"].as_u64().unwrap_or(0);
        detail.push(format!("{tabs} tab{}", if tabs == 1 { "" } else { "s" }));
        choices.push(Choice::Desk {
            id: desk["id"].as_str().unwrap_or_default().to_owned(),
            name: desk["name"].as_str().unwrap_or_default().to_owned(),
            detail: detail.join("  "),
            status: desk["status"].as_str().map(str::to_owned),
            active: desk["active"] == true,
        });
    }
    for project in projects.as_array().into_iter().flatten() {
        let mut detail = project["path"].as_str().unwrap_or_default().to_owned();
        if let Some(machine) = project["machine"].as_str() {
            detail = format!("@{machine}  {detail}");
        }
        choices.push(Choice::Project {
            name: project["name"].as_str().unwrap_or_default().to_owned(),
            detail,
            open: project["desks"].as_array().map_or(0, Vec::len),
        });
    }
    let mut picker = Desks {
        choices,
        ..Default::default()
    };
    picker.filter();
    ratspace_component::run(picker)?;
    Ok(())
}

fn marker(status: Option<&str>) -> (&'static str, Color) {
    match status {
        Some("blocked") => ("?", Color::Yellow),
        Some("error") => ("!", Color::Red),
        Some("working") => ("●", Color::Cyan),
        Some("done") => ("✓", Color::Green),
        _ => (" ", MUTED),
    }
}

impl Desks {
    fn filter(&mut self) {
        let mut scored: Vec<(i64, usize)> = self
            .choices
            .iter()
            .enumerate()
            .filter_map(|(index, choice)| Some((fuzzy::score(&self.query, &choice.text())?, index)))
            .collect();
        if !self.query.is_empty() {
            // Best match first; ties keep the list order.
            scored.sort_by_key(|(score, index)| (std::cmp::Reverse(*score), *index));
        }
        self.matches = scored.into_iter().map(|(_, index)| index).collect();
        self.selected = 0;
        self.offset = 0;
    }

    fn choose(&mut self) {
        let Some(choice) = self.matches.get(self.selected).map(|i| &self.choices[*i]) else {
            return;
        };
        let result = match choice {
            Choice::Desk { id, .. } => workspace::call("desk.focus", &json!({"id": id})),
            Choice::Project { name, .. } => workspace::call("desk.open", &json!({"project": name})),
        };
        match result {
            // The switcher stays behind on the desk it was opened from; close it.
            Ok(_) => std::process::exit(0),
            Err(error) => self.error = Some(format!(" {error}")),
        }
    }
}

impl Component for Desks {
    fn render(&mut self, buf: &mut Buffer) {
        let area = buf.area;
        if area.is_empty() {
            return;
        }
        buf.set_style(area, Style::default().bg(PANEL).fg(TEXT));
        let mut lines = area.rows();
        Line::from(vec![
            " Desk ".fg(MUTED),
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
            let selected = row == self.selected;
            if selected {
                buf.set_style(line, Style::default().bg(SELECTED));
            }
            let name_color = if selected { BLUE } else { TEXT };
            let spans = match &self.choices[*index] {
                Choice::Desk {
                    name,
                    detail,
                    status,
                    active,
                    ..
                } => {
                    let (symbol, color) = marker(status.as_deref());
                    vec![
                        format!(" {symbol} ").fg(color),
                        format!("{name:<20}").fg(name_color).bold(),
                        format!(" {detail}").fg(MUTED),
                        if *active {
                            "  (here)".fg(MUTED)
                        } else {
                            "".into()
                        },
                    ]
                }
                Choice::Project { name, detail, open } => vec![
                    " + ".fg(MUTED),
                    format!("{name:<20}").fg(name_color),
                    format!(" {detail}").fg(MUTED),
                    if *open > 0 {
                        format!("  new desk ({open} open)").fg(MUTED)
                    } else {
                        "".into()
                    },
                ],
            };
            Line::from(spans).render(line, buf);
        }
        if self.matches.is_empty() {
            Line::from(" No matches")
                .fg(MUTED)
                .render(lines.next().unwrap(), buf);
        }
        Line::from(
            self.error
                .as_deref()
                .unwrap_or(" Type to filter   ↵ Switch or open   Esc Cancel"),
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
                KeyCode::Down | KeyCode::Tab => self.selected = (self.selected + 1).min(last),
                KeyCode::Enter => self.choose(),
                KeyCode::Backspace => {
                    self.query.pop();
                    self.filter();
                }
                KeyCode::Char(c) if self.query.len() < 96 => {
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
}
