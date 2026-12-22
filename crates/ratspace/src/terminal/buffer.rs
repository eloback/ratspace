use super::Terminal;
use fux_vt::{Attributes, Color as VtColor, Mode, UnderlineStyle};
use ratatui::{
    buffer::Buffer as RatatuiBuffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

/// Adapts a VT screen into Ratatui buffer cells.
pub(crate) struct Buffer<'a> {
    terminal: &'a Terminal,
    area: Rect,
}

impl<'a> Buffer<'a> {
    /// Creates a row renderer for the given VT screen and area.
    pub(crate) fn new(terminal: &'a Terminal, area: Rect) -> Self {
        Self { terminal, area }
    }

    /// Writes selected VT rows and styles into a retained Ratatui buffer.
    pub(crate) fn render_rows(&self, rows: &[u16], buffer: &mut RatatuiBuffer) {
        let screen = self.terminal.screen();
        let window = screen.window();
        for &row in rows {
            if row >= self.area.height || row >= window.rows() {
                continue;
            }
            let buffer_x_end = buffer.area.x.saturating_add(buffer.area.width);
            let visible_x_start = self.area.x.max(buffer.area.x);
            let visible_x_end = self
                .area
                .x
                .saturating_add(self.area.width)
                .min(buffer_x_end);
            let y = self.area.y.saturating_add(row);
            if y < buffer.area.y || y >= buffer.area.y.saturating_add(buffer.area.height) {
                continue;
            }
            for x in visible_x_start..visible_x_end {
                buffer[(x, y)].reset();
            }
            let start = screen
                .history_len()
                .saturating_sub(self.terminal.scroll_offset());
            let Some(screen_row) = screen.rows().nth(start + usize::from(row)) else {
                continue;
            };
            let first_col = visible_x_start.saturating_sub(self.area.x);
            let last_col = visible_x_end.saturating_sub(self.area.x).min(window.cols());
            for col in first_col..last_col {
                let Some(cell) = screen_row.cell(usize::from(col)) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }

                let attributes = cell.attributes();
                let symbol = if attributes.hidden() {
                    " "
                } else {
                    cell.shown()
                };
                buffer.set_stringn(
                    self.area.x.saturating_add(col),
                    y,
                    symbol,
                    if cell.is_wide() { 2 } else { 1 },
                    Self::cell_style(
                        attributes,
                        screen.mode(Mode::ReverseVideo)
                            ^ self
                                .terminal
                                .selection
                                .is_some_and(|s| s.contains(row, col, cell.is_wide())),
                    ),
                );
            }
        }
    }

    /// Render the visible portion of a screen directly into a clipped space.
    pub(crate) fn render_clipped(
        terminal: &Terminal,
        origin: (i32, i32),
        size: (u16, u16),
        buffer: &mut RatatuiBuffer,
    ) {
        let screen = terminal.screen();
        let window = screen.window();
        let (x, y) = origin;
        let width = i32::from(size.0.min(window.cols()));
        let height = i32::from(size.1.min(window.rows()));
        let left = x.max(i32::from(buffer.area.x));
        let top = y.max(i32::from(buffer.area.y));
        let right = x.saturating_add(width).min(i32::from(buffer.area.right()));
        let bottom = y
            .saturating_add(height)
            .min(i32::from(buffer.area.bottom()));
        if left >= right || top >= bottom {
            return;
        }
        let reverse = screen.mode(Mode::ReverseVideo);
        for dest_y in top..bottom {
            let start = screen
                .history_len()
                .saturating_sub(terminal.scroll_offset());
            let Some(row) = screen.rows().nth(start + (dest_y - y) as usize) else {
                continue;
            };
            for dest_x in left..right {
                let Some(cell) = row.cell((dest_x - x) as usize) else {
                    continue;
                };
                if cell.is_wide_continuation() || (cell.is_wide() && dest_x + 1 >= right) {
                    continue;
                }
                let attributes = cell.attributes();
                let symbol = if attributes.hidden() {
                    " "
                } else {
                    cell.shown()
                };
                buffer.set_stringn(
                    dest_x as u16,
                    dest_y as u16,
                    symbol,
                    if cell.is_wide() { 2 } else { 1 },
                    Self::cell_style(
                        attributes,
                        reverse
                            ^ terminal.selection.is_some_and(|s| {
                                s.contains((dest_y - y) as u16, (dest_x - x) as u16, cell.is_wide())
                            }),
                    ),
                );
            }
        }
    }

    fn cell_style(attributes: Attributes, reverse_video: bool) -> Style {
        let style = Style::default()
            .fg(Self::color(attributes.foreground()))
            .bg(Self::color(attributes.background()));
        let mut modifiers = Modifier::empty();
        if attributes.bold() {
            modifiers |= Modifier::BOLD;
        }
        if attributes.dim() {
            modifiers |= Modifier::DIM;
        }
        if attributes.italic() {
            modifiers |= Modifier::ITALIC;
        }
        if attributes.underline_style() != UnderlineStyle::None {
            modifiers |= Modifier::UNDERLINED;
        }
        if attributes.strikeout() {
            modifiers |= Modifier::CROSSED_OUT;
        }
        if attributes.inverse() ^ reverse_video {
            modifiers |= Modifier::REVERSED;
        }
        style.add_modifier(modifiers)
    }

    fn color(color: VtColor) -> Color {
        match color {
            VtColor::Default => Color::Reset,
            VtColor::Idx(index) => Color::Indexed(index),
            VtColor::Rgb(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        }
    }
}
