use anyhow::Result;
use fux_vt::{Mode, Screen};
use ratatui::style::{Color, Modifier, Style};
use ratatui::{buffer::Buffer as RatatuiBuffer, layout::Rect, widgets::Widget};
use ratatui_smithay::RatatuiSmithay;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;

use crate::{
    config::{FontConfig, ThemeConfig},
    multiplexer::{LayoutMode, PaneId},
    terminal::buffer::Buffer,
};

use super::{palette::Palette, pane_style::PaneStyle};

pub(super) const FONT_SIZE_STEP: f32 = 1.0;
const MIN_FONT_SIZE: f32 = 8.0;
const MAX_FONT_SIZE: f32 = 72.0;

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
        let renderer = RatatuiSmithay::new(
            width,
            height,
            font.size,
            &font.family,
            palette.foreground_rgb(),
            palette.background_rgb(),
        )?;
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
        layout_mode: LayoutMode,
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

        let tab_style = Style::default().fg(Color::DarkGray);
        let active_style = Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD);
        let mut x = 0u16;
        for (index, name) in tabs {
            let marker = format!(" {}{} ", if *index == active_tab { "●" } else { "○" }, name);
            if x.saturating_add(marker.chars().count() as u16) >= area.width {
                break;
            }
            self.cells.set_string(
                x,
                area.height.saturating_sub(1),
                marker,
                if *index == active_tab {
                    active_style
                } else {
                    tab_style
                },
            );
            x = x.saturating_add(name.chars().count() as u16 + 3);
        }
        let label = match layout_mode {
            LayoutMode::Bsp => "BSP",
            LayoutMode::MasterStack => "MS",
            LayoutMode::Grid => "Grid",
            LayoutMode::Scrolling => "Scroll",
        };
        let label_x = area.width.saturating_sub(label.len() as u16);
        if label_x > x {
            self.cells
                .set_string(label_x, area.height.saturating_sub(1), label, tab_style);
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
