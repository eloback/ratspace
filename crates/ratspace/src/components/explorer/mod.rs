//! Git-aware project browser. This runs as an ordinary SDK component.
pub(super) mod project;
mod view;
use project::{Entry, Project};
use ratspace_component::prelude::*;
use std::{path::Path, sync::Arc};

const MUTED: Color = Color::Rgb(142, 158, 181);
const TEXT: Color = Color::Rgb(213, 223, 236);
const BLUE: Color = Color::Rgb(147, 193, 240);
const GOLD: Color = Color::Rgb(229, 190, 114);
const GREEN: Color = Color::Rgb(154, 204, 164);
const RED: Color = Color::Rgb(234, 148, 151);
const PANEL: Color = Color::Rgb(22, 31, 46);
const SELECTED: Color = Color::Rgb(41, 58, 79);

struct Tree {
    entries: Vec<Entry>,
    labels: Arc<[ratcn::ListItem<usize>]>,
    cursor: usize,
    offset: usize,
}

enum Message {
    Move(usize, usize),
    Open(usize),
    Scroll(usize),
}

struct Preview {
    diff: bool,
    lines: Vec<String>,
    offset: usize,
    horizontal: usize,
}

struct Explorer {
    project: Project,
    tree: Tree,
    preview: Option<Preview>,
    list: Ratcn<Tree, Message>,
    theme: Theme,
    rows: usize,
    published: Option<Option<std::path::PathBuf>>,
}

pub(crate) fn run() -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;
    ratspace_component::run(Explorer::new(Project::new(&cwd)))?;
    Ok(())
}

fn clean(s: &str) -> String {
    s.chars()
        .map(|ch| if ch.is_control() { '�' } else { ch })
        .collect()
}

impl Explorer {
    fn new(project: Project) -> Self {
        let mut theme = Theme::default();
        theme.background = PANEL;
        theme.field = PANEL;
        theme.foreground = TEXT;
        theme.muted_foreground = MUTED;
        theme.primary = BLUE;
        let mut explorer = Self {
            project,
            tree: Tree {
                entries: vec![],
                labels: Arc::from([]),
                cursor: 0,
                offset: 0,
            },
            list: Ratcn::new(),
            preview: None,
            rows: 1,
            published: None,
            theme,
        };
        explorer.rebuild();
        explorer
    }

    fn rebuild(&mut self) {
        self.set_entries(self.project.entries());
    }

    fn set_entries(&mut self, entries: Vec<Entry>) {
        let old = self.tree.entries.get(self.tree.cursor);
        let cursor = old
            .and_then(|old| entries.iter().position(|entry| entry.path == old.path))
            .unwrap_or(self.tree.cursor.min(entries.len().saturating_sub(1)));
        let labels = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let name = if self.project.changed_only {
                    entry.path.as_os_str()
                } else {
                    entry.path.file_name().unwrap_or_default()
                };
                let icon = if entry.directory {
                    if self.project.expanded.contains(&entry.path) {
                        "▾ "
                    } else {
                        "▸ "
                    }
                } else {
                    ""
                };
                ratcn::ListItem::new(
                    index,
                    format!(
                        "{}{}{}",
                        "  ".repeat(entry.depth),
                        icon,
                        clean(&name.to_string_lossy())
                    ),
                )
            })
            .collect();
        self.tree = Tree {
            entries,
            labels,
            cursor,
            offset: self.tree.offset,
        };
        self.reveal();
    }

    fn reveal(&mut self) {
        let cursor = self.tree.cursor;
        self.tree.offset = self
            .tree
            .offset
            .min(cursor)
            .max((cursor + 1).saturating_sub(self.rows))
            .min(self.tree.entries.len().saturating_sub(self.rows));
    }

    fn open(&mut self, index: usize, diff: bool) {
        let Some(entry) = self.tree.entries.get(index) else {
            return;
        };
        self.tree.cursor = index;
        if entry.directory {
            if !self.project.expanded.remove(&entry.path) {
                self.project.expanded.insert(entry.path.clone());
            }
            self.rebuild();
        } else {
            let diff = self.project.git && (diff || entry.status == 'D');
            let text = self.project.preview(entry, diff);
            self.preview = Some(Preview {
                diff,
                lines: text.lines().map(str::to_owned).collect(),
                offset: 0,
                horizontal: 0,
            });
        }
    }

    fn follow_source(&mut self) -> bool {
        let Ok(inputs) = workspace::inputs() else {
            return false;
        };
        inputs
            .into_iter()
            .find_map(|p| p.cwd)
            .is_some_and(|cwd| self.change_directory(&cwd))
    }

    fn change_directory(&mut self, cwd: &Path) -> bool {
        if cwd == self.project.cwd || !cwd.is_dir() {
            return false;
        }
        let mut project = Project::new(cwd);
        project.changed_only = self.project.changed_only && project.git;
        // A preview and the retained list both refer to entries in the old directory.
        *self = Self::new(project);
        true
    }

    fn refresh(&mut self, force: bool) -> bool {
        let count = self.project.count();
        let available = self.project.status_available;
        self.project.refresh();
        let entries = self.project.entries();
        if !force
            && available == self.project.status_available
            && count == self.project.count()
            && self.tree.entries == entries
        {
            return false;
        }
        self.set_entries(entries);
        true
    }

    fn filter(&mut self) {
        if self.project.git {
            self.project.changed_only = !self.project.changed_only;
            self.tree.offset = 0;
            self.tree.entries.clear();
            self.tree.cursor = 0;
            self.rebuild();
        }
    }

    fn preview_event(&mut self, event: Event) -> bool {
        let Some(view) = &mut self.preview else {
            return false;
        };
        let key = match event {
            Event::Key(key) => key.code,
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) if mouse.row == 0 => KeyCode::Esc,
                MouseEventKind::ScrollUp => {
                    view.offset = view.offset.saturating_sub(3);
                    return true;
                }
                MouseEventKind::ScrollDown => {
                    view.offset = (view.offset + 3).min(view.lines.len().saturating_sub(self.rows));
                    return true;
                }
                _ => return false,
            },
            _ => return false,
        };
        let end = view.lines.len().saturating_sub(self.rows);
        match key {
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Char('q') => self.preview = None,
            KeyCode::Char('d' | 'r') => {
                let diff = if key == KeyCode::Char('d') {
                    !view.diff
                } else {
                    view.diff
                };
                self.open(self.tree.cursor, diff);
            }
            KeyCode::Down | KeyCode::Char('j') => view.offset = (view.offset + 1).min(end),
            KeyCode::Up | KeyCode::Char('k') => view.offset = view.offset.saturating_sub(1),
            KeyCode::PageDown => view.offset = (view.offset + self.rows).min(end),
            KeyCode::PageUp => view.offset = view.offset.saturating_sub(self.rows),
            KeyCode::Home => view.offset = 0,
            KeyCode::End => view.offset = end,
            KeyCode::Right | KeyCode::Char('l') => view.horizontal += 4,
            KeyCode::Left | KeyCode::Char('h') => {
                view.horizontal = view.horizontal.saturating_sub(4)
            }
            _ => return false,
        }
        true
    }
}

impl Component for Explorer {
    fn render(&mut self, buffer: &mut Buffer) {
        self.draw(buffer);
        let selected = self
            .tree
            .entries
            .get(self.tree.cursor)
            .filter(|e| !e.directory)
            .map(|e| self.project.root.join(&e.path));
        if self.published.as_ref() != Some(&selected) {
            let path = selected.as_deref().and_then(Path::to_str);
            if workspace::publish(&serde_json::json!({"file":path})).is_ok() {
                self.published = Some(selected);
            }
        }
    }

    fn event(&mut self, mut event: Event) -> bool {
        if matches!(
            event,
            Event::FocusGained
                | Event::Key(KeyEvent {
                    code: KeyCode::Char('r'),
                    ..
                })
        ) && self.follow_source()
        {
            return true;
        }
        if self.preview.is_some() {
            return self.preview_event(event);
        }
        match &mut event {
            Event::Key(key) => match key.code {
                KeyCode::Char('p') => {
                    if let Some(entry) = self
                        .tree
                        .entries
                        .get(self.tree.cursor)
                        .filter(|e| !e.directory)
                        && let Some(file) = self.project.root.join(&entry.path).to_str()
                    {
                        let _ = super::preview::open(file);
                    }
                    return true;
                }
                KeyCode::Char('c') => {
                    self.filter();
                    return true;
                }
                KeyCode::Char('r') => return self.refresh(true),
                KeyCode::Char('d') => {
                    self.open(self.tree.cursor, true);
                    return true;
                }
                KeyCode::Char('j') => key.code = KeyCode::Down,
                KeyCode::Char('k') => key.code = KeyCode::Up,
                KeyCode::Right | KeyCode::Char('l') => key.code = KeyCode::Enter,
                KeyCode::Left | KeyCode::Char('h') | KeyCode::Backspace => {
                    let Some(entry) = self.tree.entries.get(self.tree.cursor) else {
                        return false;
                    };
                    if !self.project.expanded.remove(&entry.path)
                        && let Some(parent) = entry.path.parent()
                        && let Some(i) = self.tree.entries.iter().position(|e| e.path == parent)
                    {
                        self.tree.cursor = i;
                    }
                    self.rebuild();
                    return true;
                }
                _ => {}
            },
            Event::Mouse(mouse)
                if mouse.row == 0 && mouse.kind == MouseEventKind::Down(MouseButton::Left) =>
            {
                self.filter();
                return true;
            }
            Event::Resize(..) => return true,
            _ => {}
        }
        if self.tree.entries.is_empty() {
            return false;
        }
        match self.list.handle_event(event, &self.tree) {
            EventResult::Emit(Message::Move(cursor, offset)) => {
                self.tree.cursor = cursor;
                self.tree.offset = offset;
            }
            EventResult::Emit(Message::Open(index)) => self.open(index, self.project.changed_only),
            EventResult::Emit(Message::Scroll(offset)) => self.tree.offset = offset,
            _ => return false,
        }
        true
    }

    fn tick(&mut self) -> bool {
        self.follow_source() || (self.preview.is_none() && self.refresh(false))
    }
}

#[cfg(test)]
mod tests;
