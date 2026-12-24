//! Selection coordinates are relative to the visible terminal, including scrollback.
use super::Terminal;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selection {
    start: (u16, u16),
    end: (u16, u16),
}

impl Selection {
    pub fn new(anchor: (u16, u16), head: (u16, u16)) -> Self {
        Self {
            start: anchor.min(head),
            end: anchor.max(head),
        }
    }

    pub fn contains(self, row: u16, col: u16, wide: bool) -> bool {
        (row, col) <= self.end && (row, col.saturating_add(u16::from(wide))) >= self.start
    }
}

impl Terminal {
    pub(crate) fn selected_text(&self) -> Option<String> {
        let selection = self.selection?;
        let mut text = String::new();
        let screen = self.screen();
        let start = screen.history_len().saturating_sub(self.scroll_offset());
        for (i, row) in screen
            .rows()
            .skip(start + usize::from(selection.start.0))
            .take(usize::from(selection.end.0 - selection.start.0) + 1)
            .enumerate()
        {
            let y = selection.start.0 + i as u16;
            let width = row
                .len()
                .saturating_sub(usize::from(row.ends_in_spacer()))
                .min(usize::from(screen.window().cols()));
            let line_start = text.len();
            for x in 0..width {
                let Some(cell) = row.cell(x) else { continue };
                if cell.is_wide_continuation() || !selection.contains(y, x as u16, cell.is_wide()) {
                    continue;
                }
                text.push_str(if cell.attributes().hidden() {
                    " "
                } else {
                    cell.shown()
                });
            }
            if !row.continues() || y == selection.end.0 {
                text.truncate(line_start + text[line_start..].trim_end_matches(' ').len());
                if y < selection.end.0 {
                    text.push('\n');
                }
            }
        }
        (!text.is_empty()).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversed_selection_joins_soft_wraps_and_preserves_line_breaks() {
        let mut term = Terminal::new(5, 4).unwrap();
        term.process_output(b"abcdef\r\nghi").unwrap();
        term.selection = Some(Selection::new((2, 1), (0, 1)));
        assert_eq!(term.selected_text().as_deref(), Some("bcdef\ngh"));
    }

    #[test]
    fn copy_wide_characters_once_and_omit_concealed_text() {
        let mut term = Terminal::new(15, 2).unwrap();
        term.process_output("界a\x1b[8msecret\x1b[28m!".as_bytes())
            .unwrap();
        term.selection = Some(Selection::new((0, 1), (0, 12)));
        assert_eq!(term.selected_text().as_deref(), Some("界a      !"));
    }

    #[test]
    fn switching_screens_clears_the_selection() {
        let mut term = Terminal::new(8, 2).unwrap();
        term.process_output(b"visible").unwrap();
        term.selection = Some(Selection::new((0, 0), (0, 7)));
        term.process_output(b"\x1b[?1049hother").unwrap();
        assert!(term.selected_text().is_none());
    }

    #[test]
    fn resizing_preserves_text_across_soft_wraps() {
        let mut term = Terminal::new(12, 4).unwrap();
        term.process_output(b"abcdefghi").unwrap();
        term.resize(5, 4).unwrap();
        term.selection = Some(Selection::new((0, 0), (1, 3)));
        assert_eq!(term.selected_text().as_deref(), Some("abcdefghi"));
        term.resize(12, 4).unwrap();
        term.selection = Some(Selection::new((0, 0), (0, 8)));
        assert_eq!(term.selected_text().as_deref(), Some("abcdefghi"));
    }

    #[test]
    fn copy_matches_the_scrolled_viewport() {
        let mut term = Terminal::new(8, 2).unwrap();
        term.process_output(b"past\r\nnow\r\nlater").unwrap();
        term.scroll(1);
        term.selection = Some(Selection::new((0, 0), (0, 7)));
        assert_eq!(term.selected_text().as_deref(), Some("past"));
        term.scroll_to_bottom();
        assert!(term.selected_text().is_none());
    }
}
