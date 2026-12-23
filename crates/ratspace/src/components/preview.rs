//! Live, read-only rendering. Never execute project code or shell out to a pager.
use super::{
    explorer::project::{PREVIEW_BYTES, display},
    monitor::{BLUE, GREEN, MUTED, PANEL, TEXT},
};
use ratspace_component::prelude::*;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub(super) fn open(file: &str) -> anyhow::Result<()> {
    let id = std::env::var("RATSPACE_PANE")?;
    workspace::call(
        "component.open",
        &serde_json::json!({"id":id,"component":"preview","file":file}),
    )?;
    Ok(())
}

pub(super) fn run() -> anyhow::Result<()> {
    let path = std::env::var_os("RATSPACE_PREVIEW_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            ["README.md", "README", "Cargo.toml", "package.json"]
                .into_iter()
                .map(PathBuf::from)
                .find(|p| p.is_file())
                .unwrap_or_else(|| "README.md".into())
        });
    let mut preview = Preview {
        path,
        lines: vec![],
        offset: 0,
        horizontal: 0,
        height: 0,
        stamp: None,
    };
    preview.refresh();
    ratspace_component::run(preview)?;
    Ok(())
}

struct Preview {
    path: PathBuf,
    lines: Vec<Line<'static>>,
    offset: usize,
    horizontal: u16,
    height: usize,
    stamp: Option<(u64, u64, i64, i64)>,
}

fn read(path: &Path) -> anyhow::Result<Vec<Line<'static>>> {
    let file = fs::File::open(path)?;
    anyhow::ensure!(file.metadata()?.is_file(), "Not a regular file");
    let mut bytes = Vec::new();
    file.take(PREVIEW_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    let text = if ext == "json" && bytes.len() <= PREVIEW_BYTES {
        serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| serde_json::to_string_pretty(&v).ok())
            .unwrap_or_else(|| display(&bytes))
    } else {
        display(&bytes)
    };
    let mut code = false;
    let mut lines = Vec::new();
    for line in text.lines() {
        if lines.len() == 10_000 {
            lines.push(Line::from("… preview truncated").fg(MUTED));
            break;
        }
        lines.push(if matches!(ext, "md" | "markdown") {
            if line.starts_with("~~~") || line.starts_with("```") {
                code = !code;
                Line::from(line.to_string()).fg(MUTED)
            } else if code {
                Line::from(line.to_string()).fg(GREEN)
            } else if let Some(title) = line
                .trim_start_matches('#')
                .strip_prefix(' ')
                .filter(|_| line.starts_with('#'))
            {
                Line::from(title.to_owned()).fg(BLUE).bold()
            } else if let Some(item) = line.strip_prefix("- [x] ") {
                Line::from(format!("✓ {item}")).fg(GREEN)
            } else if let Some(item) = line.strip_prefix("- [ ] ") {
                Line::from(format!("○ {item}")).fg(MUTED)
            } else if let Some(item) = line.strip_prefix("- ") {
                Line::from(format!("• {item}"))
            } else {
                Line::from(line.to_owned())
            }
        } else {
            Line::from(line.to_owned())
        });
    }
    Ok(lines)
}
impl Preview {
    fn refresh(&mut self) -> bool {
        use std::os::unix::fs::MetadataExt;
        let stamp = fs::symlink_metadata(&self.path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| (m.ino(), m.len(), m.ctime(), m.ctime_nsec()));
        if self.stamp == stamp && !self.lines.is_empty() {
            return false;
        }
        self.stamp = stamp;
        self.lines = if stamp.is_none() {
            vec![Line::from("Waiting for a regular file…").fg(MUTED)]
        } else {
            match read(&self.path) {
                Ok(lines) if lines.is_empty() => vec![Line::from("Empty file").fg(MUTED)],
                Ok(lines) => lines,
                Err(error) => vec![Line::from(error.to_string()).fg(MUTED)],
            }
        };
        true
    }
    fn end(&self) -> usize {
        self.lines.len().saturating_sub(self.height.max(1))
    }
}
impl Component for Preview {
    fn tick(&mut self) -> bool {
        self.refresh()
    }
    fn event(&mut self, event: Event) -> bool {
        let key = match event {
            Event::Key(key) => key.code,
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollUp => KeyCode::Up,
                MouseEventKind::ScrollDown => KeyCode::Down,
                _ => return false,
            },
            Event::FocusGained => return self.refresh(),
            _ => return false,
        };
        match key {
            KeyCode::Up | KeyCode::Char('k') => self.offset = self.offset.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.offset = (self.offset + 1).min(self.end()),
            KeyCode::PageUp => self.offset = self.offset.saturating_sub(self.height),
            KeyCode::PageDown => self.offset = (self.offset + self.height).min(self.end()),
            KeyCode::Left | KeyCode::Char('h') => {
                self.horizontal = self.horizontal.saturating_sub(4)
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.horizontal = self.horizontal.saturating_add(4)
            }
            KeyCode::Home => {
                self.offset = 0;
                self.horizontal = 0;
            }
            KeyCode::End => self.offset = self.end(),
            KeyCode::Char('r') => {
                self.horizontal = 0;
                self.stamp = None;
                self.lines.clear();
                return self.refresh();
            }
            _ => return false,
        }
        true
    }
    fn render(&mut self, buf: &mut Buffer) {
        let area = buf.area;
        if area.is_empty() {
            return;
        }
        buf.set_style(area, Style::default().bg(PANEL).fg(TEXT));
        let name = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .replace(char::is_control, "");
        Line::from(vec![" Preview  ".bold(), name.fg(BLUE)])
            .render(area.rows().next().unwrap(), buf);
        let body = area.inner(Margin {
            horizontal: 1,
            vertical: 1,
        });
        self.height = body.height as usize;
        self.offset = self.offset.min(self.end());
        for (line, row) in self.lines.iter().skip(self.offset).zip(body.rows()) {
            if self.horizontal == 0 {
                line.render(row, buf);
            } else {
                Paragraph::new(line.clone())
                    .scroll((0, self.horizontal))
                    .render(row, buf);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previews_changes_and_replacements() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.md");
        let mut p = Preview {
            path: path.clone(),
            lines: vec![],
            offset: 0,
            height: 0,
            horizontal: 0,
            stamp: None,
        };
        assert!(p.refresh());
        fs::write(&path, "# Ready\n- [x] Tests").unwrap();
        assert!(p.refresh());
        assert_eq!(p.lines[0].to_string(), "Ready");
        assert!(!p.refresh());
        fs::remove_file(path).unwrap();
        assert!(p.refresh());
        assert!(p.stamp.is_none());
    }
}
