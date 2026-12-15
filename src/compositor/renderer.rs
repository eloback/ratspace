use anyhow::Result;
use fux_vt::{Mode, Screen};
use ratatui::style::{Color, Modifier, Style};
use ratatui::{buffer::Buffer as RatatuiBuffer, layout::Rect, widgets::Widget};
use ratatui_smithay::RatatuiSmithay;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;

use crate::{
    config::{FontConfig, ThemeConfig},
    multiplexer::PaneId,
    terminal::buffer::Buffer,
};

use super::{palette::Palette, pane_style::PaneStyle};

pub(super) const FONT_SIZE_STEP: f32 = 1.0;
const MIN_FONT_SIZE: f32 = 8.0;
const MAX_FONT_SIZE: f32 = 72.0;

/// Cell ranges for workspace numbers; shared with mouse hit testing.
pub(super) fn tab_positions(
    tabs: &[(usize, String)],
    active: usize,
    width: u16,
) -> Vec<(usize, u16, u16)> {
    if width == 0 || tabs.is_empty() {
        return Vec::new();
    }
    let budget = width;
    let active = tabs.iter().position(|(id, _)| *id == active).unwrap_or(0);
    let item_width = |i: usize| -> u16 {
        (ratatui::text::Line::from(tabs[i].1.as_str())
            .width()
            .saturating_add(2))
        .min(u16::MAX as usize) as u16
    };
    let mut start = active;
    let mut used = item_width(active).min(budget);
    while start > 0 && used.saturating_add(item_width(start - 1)) <= budget / 2 {
        start -= 1;
        used += item_width(start);
    }
    let mut end = active + 1;
    while end < tabs.len() && used.saturating_add(item_width(end)) <= budget {
        used += item_width(end);
        end += 1;
    }
    while start > 0 && used.saturating_add(item_width(start - 1)) <= budget {
        start -= 1;
        used += item_width(start);
    }
    let mut x = 0u16;
    (start..end)
        .filter_map(|i| {
            let w = item_width(i).min(budget.saturating_sub(x));
            let item = (tabs[i].0, x, w);
            x += w;
            (w > 0).then_some(item)
        })
        .collect()
}

/// Adapts VT screen changes into the Ratatui and Smithay terminal renderer.
pub(super) struct TerminalRenderer {
    renderer: RatatuiSmithay,
    cells: RatatuiBuffer,
    palette: Palette,
    pane_style: PaneStyle,
    font_size: f32,
    default_font_size: f32,
}

impl TerminalRenderer {
    /// Creates a font renderer and a cell buffer for one compositor output.
    pub(super) fn new(
        width: i32,
        height: i32,
        font: &FontConfig,
        theme: &ThemeConfig,
        pane_style: PaneStyle,
    ) -> Result<Self> {
        let palette = Palette::new(theme)?;
        let mut renderer = RatatuiSmithay::new(
            width,
            height,
            font.size,
            &font.family,
            palette.foreground_rgb(),
            palette.background_rgb(),
        )?;
        renderer.set_bottom_margin_color(palette.background_rgb());
        let cells = RatatuiBuffer::empty(Self::area(&renderer));

        Ok(Self {
            renderer,
            cells,
            palette,
            pane_style,
            font_size: font.size,
            default_font_size: font.size,
        })
    }

    /// Changes the terminal font size within its supported range.
    pub(super) fn adjust_font_size(&mut self, amount: f32) -> Result<bool> {
        self.set_font_size(self.font_size + amount)
    }

    /// Restores the font size loaded from configuration.
    pub(super) fn reset_font_size(&mut self) -> Result<bool> {
        self.set_font_size(self.default_font_size)
    }

    fn set_font_size(&mut self, size: f32) -> Result<bool> {
        let size = size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if size == self.font_size {
            return Ok(false);
        }

        self.renderer.set_font_size(size)?;
        self.font_size = size;
        self.cells = RatatuiBuffer::empty(Self::area(&self.renderer));
        Ok(true)
    }

    /// Returns the output size in terminal cells.
    pub(super) fn cell_size(&self) -> (u16, u16) {
        self.renderer.cell_size()
    }

    /// Resizes the Smithay pixel buffer and resets the retained cell state.
    pub(super) fn resize(&mut self, width: i32, height: i32) {
        self.renderer.resize(width, height);
        self.cells = RatatuiBuffer::empty(Self::area(&self.renderer));
    }

    /// Combines pane screens into one output buffer and repaints changed cells.
    pub(super) fn draw_panes(
        &mut self,
        panes: &[(PaneId, &Screen, Rect)],
        active_pane: PaneId,
        floating_panes: &[PaneId],
        hidden_panes: &[PaneId],
        grabbed_pane: Option<PaneId>,
        cursor_pane: Option<PaneId>,
        tabs: &[(usize, String)],
        active_tab: usize,
    ) -> Result<()> {
        let area = Self::area(&self.renderer);
        self.cells = RatatuiBuffer::empty(area);
        for (_, screen, pane_area) in panes
            .iter()
            .filter(|(pane_id, _, _)| !floating_panes.contains(pane_id))
        {
            let content_area = self.pane_style.inner_area(*pane_area);
            let rows: Vec<_> = (0..content_area.height).collect();
            Buffer::new(screen, content_area).render_rows(&rows, &mut self.cells);
        }

        let changed_rows: Vec<_> = (0..area.height).collect();
        self.palette.resolve_rows(&mut self.cells, &changed_rows);
        for (pane_id, _, pane_area) in panes
            .iter()
            .filter(|(pane_id, _, _)| !floating_panes.contains(pane_id))
        {
            self.pane_style
                .frame(*pane_id == active_pane, Some(*pane_id) == grabbed_pane)
                .render(*pane_area, &mut self.cells);
        }
        for (pane_id, screen, pane_area) in panes
            .iter()
            .filter(|(pane_id, _, _)| floating_panes.contains(pane_id))
        {
            let content_area = self.pane_style.inner_area(*pane_area);
            let rows: Vec<_> = (0..content_area.height).collect();
            Buffer::new(screen, content_area).render_rows(&rows, &mut self.cells);
            let visible_rows: Vec<_> = (content_area.y
                ..content_area.y.saturating_add(content_area.height))
                .filter(|row| *row < area.height)
                .collect();
            self.palette.resolve_rows(&mut self.cells, &visible_rows);
            self.pane_style
                .frame(*pane_id == active_pane, Some(*pane_id) == grabbed_pane)
                .render(*pane_area, &mut self.cells);
        }
        let mut hidden_rows = Vec::new();
        for (_, _, pane_area) in panes
            .iter()
            .filter(|(pane_id, _, _)| hidden_panes.contains(pane_id))
        {
            let clipped = pane_area.intersection(area);
            for y in clipped.y..clipped.y.saturating_add(clipped.height) {
                hidden_rows.push(y);
                for x in clipped.x..clipped.x.saturating_add(clipped.width) {
                    self.cells[(x, y)].reset();
                }
            }
        }
        hidden_rows.sort_unstable();
        hidden_rows.dedup();
        self.palette.resolve_rows(&mut self.cells, &hidden_rows);

        if area.height > 0 {
            let y = area.height - 1;
            self.cells.set_style(
                Rect::new(0, y, area.width, 1),
                Style::default().bg(Color::Rgb(28, 35, 44)),
            );
            for (index, start, width) in tab_positions(tabs, active_tab, area.width) {
                let Some((_, name)) = tabs.iter().find(|(tab, _)| *tab == index) else {
                    continue;
                };
                let style = if index == active_tab {
                    Style::default()
                        .fg(Color::White)
                        .bg(Color::Rgb(71, 100, 120))
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Rgb(150, 165, 180))
                };
                self.cells
                    .set_stringn(start, y, format!(" {name} "), usize::from(width), style);
            }
        }
        let cursor = cursor_pane.and_then(|active| {
            panes
                .iter()
                .find(|(id, _, _)| *id == active)
                .and_then(|(_, screen, pane_area)| {
                    Self::visible_cursor(screen, self.pane_style.inner_area(*pane_area))
                })
        });
        self.renderer.draw(&self.cells, &changed_rows, cursor)?;
        Ok(())
    }

    /// Returns the memory buffer used by the compositor output.
    pub(super) fn pixels(&self) -> &MemoryRenderBuffer {
        self.renderer.pixels()
    }

    /// Returns the terminal cell area matching the renderer's current size.
    fn area(renderer: &RatatuiSmithay) -> Rect {
        let (cols, rows) = renderer.cell_size();
        Rect::new(0, 0, cols, rows)
    }

    /// Returns the pane cursor in output-wide Ratatui x/y coordinates.
    fn visible_cursor(screen: &Screen, area: Rect) -> Option<(u16, u16)> {
        let (row, col) = screen.cursor_position();
        (screen.mode(Mode::ShowCursor) && row < area.height && col < area.width)
            .then_some((area.x.saturating_add(col), area.y.saturating_add(row)))
    }
}
