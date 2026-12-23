//! A temporary pane replaced in place by the selected component.
use super::monitor::{BLUE, MUTED, PANEL, SELECTED, TEXT};
use ratspace_component::prelude::*;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct Entry {
    name: String,
    description: String,
}

#[derive(Default)]
struct Picker {
    entries: Vec<Entry>,
    query: String,
    selected: usize,
    offset: usize,
    visible: usize,
    stride: usize,
    error: Option<String>,
}

pub(super) fn run() -> anyhow::Result<()> {
    let entries = serde_json::from_value(workspace::call("component.list", &json!({}))?)?;
    ratspace_component::run(Picker {
        entries,
        ..Default::default()
    })?;
    Ok(())
}

impl Picker {
    fn choices(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| {
            e.name != "picker"
                && (e.name.contains(&self.query)
                    || e.description.to_lowercase().contains(&self.query))
        })
    }
    fn choose(&mut self) {
        let Some(entry) = self.choices().nth(self.selected) else {
            return;
        };
        self.error = workspace::call(
            "component.open",
            &json!({"id":std::env::var("RATSPACE_PANE").ok(),"component":entry.name, "scope":Scope::current()}),
        )
        .err()
        .map(|e| e.to_string());
    }
}

impl Component for Picker {
    fn render(&mut self, buf: &mut Buffer) {
        let area = buf.area;
        if area.is_empty() {
            return;
        }
        buf.set_style(area, Style::default().bg(PANEL).fg(TEXT));
        let mut lines = area.rows();
        Line::from(vec![
            " Components  ".bold(),
            format!("{}▏", self.query).fg(BLUE),
        ])
        .render(lines.next().unwrap(), buf);
        let count = self.choices().count();
        self.stride = if area.width < 56 && area.height >= 6 {
            2
        } else {
            1
        };
        self.visible = usize::from(area.height.saturating_sub(2)) / self.stride;
        if self.visible == 0 {
            return;
        }
        self.offset = self
            .offset
            .min(self.selected)
            .max((self.selected + 1).saturating_sub(self.visible));
        for (i, e) in self
            .choices()
            .enumerate()
            .skip(self.offset)
            .take(self.visible)
        {
            let Some(line) = lines.next() else { break };
            if i == self.selected {
                buf.set_style(line, Style::default().bg(SELECTED));
            }
            Line::from(vec![
                format!(" {:<12}", e.name)
                    .fg(if i == self.selected { BLUE } else { TEXT })
                    .bold(),
                (if self.stride == 1 {
                    &e.description[..]
                } else {
                    ""
                })
                .fg(MUTED),
            ])
            .render(line, buf);
            if self.stride == 2
                && let Some(line) = lines.next()
            {
                if i == self.selected {
                    buf.set_style(line, Style::default().bg(SELECTED));
                }
                Line::from(format!(" {}", e.description))
                    .fg(MUTED)
                    .render(line, buf);
            }
        }
        if count == 0 {
            Line::from(" No matches")
                .fg(MUTED)
                .render(lines.next().unwrap(), buf);
        }
        Line::from(
            self.error
                .as_deref()
                .unwrap_or(" Type to filter   ↵ Open   Esc Cancel"),
        )
        .fg(MUTED)
        .render(area.rows().next_back().unwrap(), buf);
    }
    fn event(&mut self, event: Event) -> bool {
        let last = self.choices().count().saturating_sub(1);
        self.error = None;
        match event {
            Event::Key(key) => match key.code {
                KeyCode::Esc => std::process::exit(0),
                KeyCode::Up => self.selected = self.selected.saturating_sub(1),
                KeyCode::Down | KeyCode::Tab => self.selected = (self.selected + 1).min(last),
                KeyCode::Enter => self.choose(),
                KeyCode::Backspace => {
                    self.query.pop();
                    self.selected = 0;
                }
                KeyCode::Char(c) if self.query.len() < 96 => {
                    self.query.extend(c.to_lowercase());
                    self.selected = 0;
                }
                _ => return false,
            },
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left)
                    if (1..=self.visible * self.stride).contains(&usize::from(mouse.row)) =>
                {
                    self.selected = self.offset + (usize::from(mouse.row) - 1) / self.stride;
                    self.choose();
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
