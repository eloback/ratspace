//! Live, read-only rendering. Never execute project code or shell out to a pager.
mod markdown;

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
        ..Default::default()
    };
    preview.refresh();
    ratspace_component::run(preview)?;
    Ok(())
}

#[derive(Default)]
struct Preview {
    path: PathBuf,
    lines: Vec<Line<'static>>,
    offset: usize,
    horizontal: u16,
    height: usize,
    width: u16,
    // Only tables need another layout pass when the pane width changes.
    table_source: Option<String>,
    stamp: Option<(u64, u64, i64, i64)>,
}

fn read(path: &Path) -> anyhow::Result<String> {
    let file = fs::File::open(path)?;
    anyhow::ensure!(file.metadata()?.is_file(), "Not a regular file");
    let mut bytes = Vec::new();
    file.take(PREVIEW_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() <= PREVIEW_BYTES
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes)
    {
        return Ok(serde_json::to_string_pretty(&value)?);
    }
    Ok(display(&bytes))
}

const MAX_LINES: usize = 10_000;

fn limited(lines: impl Iterator<Item = Line<'static>>) -> Vec<Line<'static>> {
    let mut lines: Vec<_> = lines.take(MAX_LINES + 1).collect();
    if let Some(last) = lines.get_mut(MAX_LINES) {
        *last = Line::from("… preview truncated").fg(MUTED);
    }
    lines
}

impl Preview {
    fn format(&mut self, text: String) -> Vec<Line<'static>> {
        let ext = self
            .path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown") {
            let has_table = text.contains('|');
            let lines = if has_table && self.width == 0 {
                // Wait for the first frame to supply the available table width.
                Vec::new()
            } else {
                markdown::render(&text, self.width)
            };
            self.table_source = has_table.then_some(text);
            lines
        } else {
            limited(text.lines().map(|line| Line::from(line.to_owned())))
        }
    }

    fn refresh(&mut self) -> bool {
        use std::os::unix::fs::MetadataExt;
        let stamp = fs::symlink_metadata(&self.path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| (m.ino(), m.len(), m.ctime(), m.ctime_nsec()));
        if self.stamp == stamp && (stamp.is_some() || !self.lines.is_empty()) {
            return false;
        }
        self.stamp = stamp;
        self.table_source = None;
        self.lines = if stamp.is_none() {
            vec![Line::from("Waiting for a regular file…").fg(MUTED)]
        } else {
            match read(&self.path) {
                Ok(text) if text.is_empty() => vec![Line::from("Empty file").fg(MUTED)],
                Ok(text) => self.format(text),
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
        if self.width != body.width && body.width != 0 {
            self.width = body.width;
            if let Some(source) = &self.table_source {
                self.lines = markdown::render(source, self.width);
            }
        }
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
    fn inline_styles_are_preserved_and_plain_text_is_literal() {
        let mut preview = Preview {
            path: "guide.MD".into(),
            ..Default::default()
        };
        let lines = preview.format("**Build** with `cargo`".into());
        assert_eq!(lines[0].to_string(), "Build with cargo");
        assert!(lines[0].spans.iter().any(
            |span| span.content == "Build" && span.style.add_modifier.contains(Modifier::BOLD)
        ));
        assert!(
            lines[0]
                .spans
                .iter()
                .any(|span| span.content == "cargo" && span.style.fg == Some(GREEN))
        );
        preview.path = "guide.txt".into();
        assert_eq!(
            preview.format("**Build**".into())[0].to_string(),
            "**Build**"
        );
    }

    #[test]
    fn code_blocks_preserve_literal_checklists() {
        let lines = markdown::render("~~~text\n- [x] Literal\n~~~", 40);
        assert!(lines.iter().any(|l| l.to_string() == "- [x] Literal"));
    }

    #[test]
    fn tables_reflow_on_resize_without_a_file_change() {
        let mut preview = Preview {
            path: "guide.markdown".into(),
            ..Default::default()
        };
        preview.lines = preview
            .format("| Job | Status |\n| --- | --- |\n| Build | Waiting for approval |".into());
        preview.render(&mut Buffer::empty(Rect::new(0, 0, 24, 20)));
        assert!(preview.lines.iter().all(|l| l.width() <= 22));
        let height = preview.lines.len();
        preview.render(&mut Buffer::empty(Rect::new(0, 0, 60, 20)));
        assert!(preview.lines.len() < height);
        assert!(
            preview
                .lines
                .iter()
                .any(|l| l.to_string().contains("Waiting for approval"))
        );
    }

    #[test]
    fn previews_changes_and_replacements() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.md");
        let mut p = Preview {
            path: path.clone(),
            ..Default::default()
        };
        assert!(p.refresh());
        fs::write(&path, "# Ready\n- [x] Tests").unwrap();
        assert!(p.refresh());
        assert_eq!(p.lines[0].to_string(), "Ready");
        assert_eq!(p.lines.last().unwrap().to_string(), "✓ Tests");
        assert!(!p.refresh());
        fs::remove_file(path).unwrap();
        assert!(p.refresh());
        assert!(p.stamp.is_none());
    }
}
