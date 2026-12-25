//! New desk: pick the machine it runs on; it opens with one terminal in the
//! home directory there. Its directory and name come later (desk-directory).
use super::monitor::{BLUE, MUTED, PANEL, SELECTED, TEXT};
use ratspace_component::prelude::*;
use serde_json::json;

struct NewDesk {
    /// Machine names; `None` is this machine.
    machines: Vec<(Option<String>, String)>,
    here: String,
    visible: usize,
    selected: usize,
    error: Option<String>,
}

pub(super) fn run() -> anyhow::Result<()> {
    let listed = workspace::call("desk.machines", &json!({}))?;
    let here = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "this machine".into());
    let machines_here = vec![(None, format!("{here}  (this machine)"))];
    let mut machines = machines_here;
    for machine in listed.as_array().into_iter().flatten() {
        if let Some(name) = machine["name"].as_str() {
            let ssh = machine["ssh"].as_str().unwrap_or(name);
            let detail = if ssh == name {
                String::new()
            } else {
                format!("  {ssh}")
            };
            machines.push((Some(name.to_owned()), format!("{name}{detail}")));
        }
    }
    let mut picker = NewDesk {
        machines,
        here,
        visible: 0,
        selected: 0,
        error: None,
    };
    // Nothing to choose: open it here.
    if picker.machines.len() == 1 {
        picker.choose();
    }
    ratspace_component::run(picker)?;
    Ok(())
}

impl NewDesk {
    fn choose(&mut self) {
        let Some((machine, _)) = self.machines.get(self.selected) else {
            return;
        };
        let params = match machine {
            Some(machine) => json!({"machine": machine}),
            // Named after the machine, as remote desks are.
            None => json!({"name": self.here}),
        };
        match workspace::call("desk.open", &params) {
            Ok(_) => std::process::exit(0),
            Err(error) => self.error = Some(format!(" {error}")),
        }
    }
}

impl Component for NewDesk {
    fn render(&mut self, buf: &mut Buffer) {
        let area = buf.area;
        if area.is_empty() {
            return;
        }
        buf.set_style(area, Style::default().bg(PANEL).fg(TEXT));
        let mut lines = area.rows();
        Line::from(" New desk on".fg(MUTED)).render(lines.next().unwrap(), buf);
        let rows = usize::from(area.height.saturating_sub(2));
        self.visible = rows;
        for (index, (_, label)) in self.machines.iter().enumerate().take(rows) {
            let Some(line) = lines.next() else { break };
            let selected = index == self.selected;
            if selected {
                buf.set_style(line, Style::default().bg(SELECTED));
            }
            let color = if selected { BLUE } else { TEXT };
            Line::from(format!(" {label}").fg(color)).render(line, buf);
        }
        Line::from(
            self.error
                .as_deref()
                .unwrap_or(" ↑↓ Choose   ↵ Open   Esc Cancel"),
        )
        .fg(MUTED)
        .render(area.rows().next_back().unwrap(), buf);
    }

    fn event(&mut self, event: Event) -> bool {
        let last = self.machines.len().saturating_sub(1);
        self.error = None;
        match event {
            Event::Key(key) => match key.code {
                KeyCode::Esc => std::process::exit(0),
                KeyCode::Up | KeyCode::BackTab | KeyCode::Char('k') => {
                    self.selected = self.selected.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') => {
                    self.selected = (self.selected + 1).min(last)
                }
                KeyCode::Enter => self.choose(),
                KeyCode::Char(c @ '1'..='9') => {
                    let index = usize::from(c as u8 - b'1');
                    if index <= last {
                        self.selected = index;
                        self.choose();
                    }
                }
                _ => return false,
            },
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left)
                    if (1..=self.visible).contains(&usize::from(mouse.row)) =>
                {
                    let index = usize::from(mouse.row) - 1;
                    if index <= last {
                        self.selected = index;
                        self.choose();
                    }
                }
                _ => return false,
            },
            _ => return false,
        }
        true
    }
}
