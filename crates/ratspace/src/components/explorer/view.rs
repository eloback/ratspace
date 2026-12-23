//! Draw the tree and read-only previews in pane-local coordinates.
use super::{BLUE, Explorer, GOLD, GREEN, MUTED, Message, PANEL, RED, SELECTED, TEXT, Tree, clean};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::Widget,
};
use ratcn::List;

impl Explorer {
    fn draw_tree(&mut self, buffer: &mut Buffer, area: Rect) {
        if self.tree.entries.is_empty() {
            let message = if self.project.changed_only && !self.project.status_available {
                "  Git status unavailable"
            } else if self.project.changed_only {
                "  Working tree clean"
            } else {
                "  No files"
            };
            Line::from(message).fg(MUTED).render(area, buffer);
            return;
        }
        let tree = &self.tree;
        self.list
            .render_into(buffer, area, tree, &self.theme, |ctx| {
                let list = List::from_shared(tree.labels.clone())
                    .item_focus(|s: &Tree| Some(s.cursor), Message::Move)
                    .selection(|_: &Tree| None, Message::Open)
                    .scroll(|s: &Tree| s.offset, Message::Scroll)
                    .focus_symbol("")
                    .selected_marker("")
                    .unselected_marker("")
                    .style(|theme| {
                        let mut style = ratcn::ListStyle::from_theme(theme);
                        style.focused_background = PANEL;
                        style.focused_row_background = SELECTED;
                        style
                    })
                    .paint_item(|s, row| {
                        let entry = &s.entries[row.index];
                        let color = match entry.status {
                            'A' | '?' => GREEN,
                            'D' | 'U' => RED,
                            'M' | '•' => GOLD,
                            _ => MUTED,
                        };
                        let selected = s.cursor == row.index;
                        let name = if entry.directory { BLUE } else { TEXT };
                        let mut line = Line::from(vec![
                            Span::styled(format!(" {} ", entry.status), Style::new().fg(color)),
                            Span::styled(row.label.to_owned(), Style::new().fg(name)),
                        ]);
                        if selected {
                            line = line.bg(SELECTED).bold();
                        }
                        line
                    });
                ctx.component("files", list, area);
            });
    }

    pub(super) fn draw(&mut self, buffer: &mut Buffer) {
        let area = buffer.area;
        buffer.set_style(area, Style::new().bg(PANEL).fg(TEXT));
        let header = Rect::new(0, 0, area.width, 1);
        let footer = Rect::new(0, area.height.saturating_sub(1), area.width, 1);
        let content = Rect::new(0, 1, area.width, area.height.saturating_sub(2));
        if self.rows != usize::from(content.height).max(1) {
            self.rows = usize::from(content.height).max(1);
            self.reveal();
        }
        if let Some(view) = &mut self.preview {
            let name = clean(&self.tree.entries[self.tree.cursor].path.to_string_lossy());
            Line::from(vec![
                " ‹ ".fg(BLUE),
                name.bold(),
                if view.diff {
                    "  DIFF".fg(GOLD)
                } else {
                    "".into()
                },
            ])
            .render(header, buffer);
            view.offset = view.offset.min(view.lines.len().saturating_sub(self.rows));
            for (i, line) in view
                .lines
                .iter()
                .enumerate()
                .skip(view.offset)
                .take(usize::from(content.height))
            {
                let y = 1 + (i - view.offset) as u16;
                let color = match line.as_bytes().first() {
                    Some(b'+') if view.diff => GREEN,
                    Some(b'-') if view.diff => RED,
                    Some(b'@') if view.diff => BLUE,
                    _ => TEXT,
                };
                let gutter = if view.diff {
                    " ".to_owned()
                } else {
                    format!("{:>4} ", i + 1)
                };
                // Borrow the visible suffix instead of cloning an entire long line on each draw.
                let mut visible = line.chars();
                if view.horizontal > 0 {
                    visible.nth(view.horizontal - 1);
                }
                let (x, _) = buffer.set_stringn(0, y, gutter, usize::from(area.width), MUTED);
                if x < area.width {
                    buffer.set_string(x, y, visible.as_str(), color);
                }
            }
            if area.height > 1 {
                let hint = if !self.project.git || self.tree.entries[self.tree.cursor].status == 'D'
                {
                    " esc back"
                } else if view.diff {
                    " esc back   d file"
                } else {
                    " esc back   d diff"
                };
                Line::from(hint).fg(MUTED).render(footer, buffer);
            }
        } else {
            let name = clean(
                &self
                    .project
                    .root
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
            );
            let title = if self.project.changed_only {
                "Changes".to_owned()
            } else {
                name
            };
            let count = if self.project.git && !self.project.status_available {
                "  Git unavailable".to_owned()
            } else if self.project.changed_only {
                format!("  {}", self.project.count())
            } else if self.project.git {
                format!("  {} changed", self.project.count())
            } else {
                String::new()
            };
            Line::from(vec![format!(" {title}").fg(TEXT).bold(), count.fg(GOLD)])
                .render(header, buffer);
            if content.height > 0 {
                self.draw_tree(buffer, content);
            }
            if area.height > 1 {
                let hint = if !self.project.git {
                    " enter open   r refresh"
                } else if self.project.changed_only {
                    " c tree   d diff   ↵ open"
                } else {
                    " c changes   d diff   ↵ open"
                };
                Line::from(hint).fg(MUTED).render(footer, buffer);
            }
        }
    }
}
