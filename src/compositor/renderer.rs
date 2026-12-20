use anyhow::Result;
use fux_vt::{Mode, Screen};
use ratatui::style::{Color, Modifier, Style};
use ratatui::{buffer::Buffer as RatatuiBuffer, layout::Rect, widgets::Widget};
use ratatui_smithay::RatatuiSmithay;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;

use crate::{
    config::{FontConfig, ThemeConfig},
    multiplexer::{LayoutMode, Multiplexer, PaneId},
    terminal::{Terminal, buffer::Buffer},
};

use super::{palette::Palette, pane_style::PaneStyle, state::canvas::Canvas};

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

/// Draw a clipped box, including corners, without iterating over off-screen space.
fn draw_canvas_frame(
    cells: &mut RatatuiBuffer,
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
    style: Style,
) {
    if right <= left || bottom <= top {
        return;
    }
    let width = i64::from(cells.area.width);
    let height = i64::from(cells.area.height);
    let mut put = |x: i64, y: i64, symbol: &str| {
        if x >= 0 && y >= 0 && x < width && y < height {
            cells.set_string(x as u16, y as u16, symbol, style);
        }
    };
    for x in (left + 1).max(0)..right.min(width) {
        put(x, top, "━");
        put(x, bottom, "─");
    }
    for y in (top + 1).max(0)..bottom.min(height) {
        put(left, y, "│");
        put(right, y, "│");
    }
    put(left, top, "┍");
    put(right, top, "┑");
    put(left, bottom, "└");
    put(right, bottom, "┘");
}

/// Draw a stable star field in canvas coordinates so it moves with the world.
fn draw_canvas_stars(cells: &mut RatatuiBuffer, world_x: i32, world_y: i32, tick: u8) {
    const TILE_WIDTH: i64 = 8;
    const TILE_HEIGHT: i64 = 4;
    let left = i64::from(world_x);
    let top = i64::from(world_y);
    let right = left + i64::from(cells.area.width);
    let bottom = top + i64::from(cells.area.height);
    if right <= left || bottom <= top {
        return;
    }
    for tile_y in top.div_euclid(TILE_HEIGHT)..=(bottom - 1).div_euclid(TILE_HEIGHT) {
        for tile_x in left.div_euclid(TILE_WIDTH)..=(right - 1).div_euclid(TILE_WIDTH) {
            // Mix signed tile coordinates without a random seed or per-frame allocation.
            let mut hash = (tile_x as u64).wrapping_mul(0x9e3779b97f4a7c15)
                ^ (tile_y as u64).wrapping_mul(0xbf58476d1ce4e5b9);
            hash ^= hash >> 30;
            hash = hash.wrapping_mul(0xbf58476d1ce4e5b9);
            hash ^= hash >> 27;
            hash = hash.wrapping_mul(0x94d049bb133111eb);
            hash ^= hash >> 31;
            if hash & 1 == 0 {
                continue;
            }
            let x = tile_x * TILE_WIDTH + ((hash >> 1) % TILE_WIDTH as u64) as i64;
            let y = tile_y * TILE_HEIGHT + ((hash >> 4) % TILE_HEIGHT as u64) as i64;
            if x < left || x >= right || y < top || y >= bottom {
                continue;
            }
            let (symbol, (r, g, b)): (&str, (u8, u8, u8)) = match (hash >> 6) & 7 {
                0 => ("✦", (130, 149, 172)),
                1 | 2 => ("*", (99, 114, 133)),
                _ => ("·", (70, 81, 98)),
            };
            let glow = if (hash >> 9) & 1 == 0 {
                let phase = tick.wrapping_add((hash >> 11) as u8) % 32;
                3 * phase.min(32 - phase)
            } else {
                0
            };
            let color = Color::Rgb(r + glow, g + glow, b + glow);
            cells.set_string(
                (x - left) as u16,
                (y - top) as u16,
                symbol,
                Style::default().fg(color),
            );
        }
    }
}

/// Adapts VT screen changes into the Ratatui and Smithay terminal renderer.
pub(super) struct TerminalRenderer {
    renderer: RatatuiSmithay,
    tab_renderer: RatatuiSmithay,
    tab_cache: Option<(Vec<(usize, String)>, usize, i32, Option<LayoutMode>)>,
    tab_width: usize,
    tab_budget: u16,
    layout_width: usize,
    cells: RatatuiBuffer,
    palette: Palette,
    pane_style: PaneStyle,
    font_size: f32,
    default_font_size: f32,
}

impl TerminalRenderer {
    /// Draw the canvas and all live terminal screens in world coordinates.
    pub(super) fn draw_canvas(
        &mut self,
        canvas: &Canvas,
        mux: &Multiplexer,
        hidden: &[PaneId],
    ) -> Result<()> {
        use super::state::canvas::Target;
        let area = Self::area(&self.renderer);
        self.cells.reset();
        let world_x = canvas.x.floor() as i32;
        let world_y = canvas.y.floor() as i32;
        draw_canvas_stars(&mut self.cells, world_x, world_y, canvas.star_tick);
        let mut cursor = None;
        for item in &canvas.items {
            let Target::Terminal(id) = &item.target else {
                continue;
            };
            if hidden.contains(id) {
                continue;
            }
            let (ix, iy, width, height) = canvas.geometry(item);
            let x = ix.floor() as i32 - world_x;
            let y = iy.floor() as i32 - world_y;
            if x >= i32::from(area.width)
                || y >= i32::from(area.height)
                || x + i32::from(width) <= 0
                || y + i32::from(height) <= 0
            {
                continue;
            }
            let focused = canvas.focus.as_ref() == Some(&item.target);
            let selected = canvas.selected.as_ref() == Some(&item.target);
            let header = if focused {
                Style::default()
                    .fg(Color::White)
                    .bg(Color::Rgb(55, 93, 106))
            } else if selected {
                Style::default().fg(Color::White).bg(Color::Rgb(42, 55, 66))
            } else {
                Style::default()
                    .fg(Color::Rgb(162, 177, 183))
                    .bg(Color::Rgb(35, 41, 48))
            };
            // Paint a background and a small drag handle without reserving a pane layout.
            let left = x.max(0);
            let right = (x + i32::from(width)).min(i32::from(area.width));
            let top = y.max(0);
            let bottom = (y + i32::from(height)).min(i32::from(area.height));
            for sy in top..bottom {
                for sx in left..right {
                    let cell = &mut self.cells[(sx as u16, sy as u16)];
                    cell.reset();
                    if sy == y {
                        cell.set_style(header);
                    }
                }
            }
            let border = Style::default().fg(if focused {
                Color::Rgb(150, 158, 164)
            } else {
                Color::Rgb(95, 101, 106)
            });
            draw_canvas_frame(
                &mut self.cells,
                i64::from(x),
                i64::from(y),
                i64::from(x) + i64::from(width) - 1,
                i64::from(y) + i64::from(height) - 1,
                border,
            );
            if y >= 0 && y < i32::from(area.height) && x >= 0 && x < i32::from(area.width) {
                self.cells.set_stringn(
                    (x as u16).saturating_add(1),
                    y as u16,
                    "⠿",
                    usize::from(
                        width
                            .saturating_sub(2)
                            .min(area.width.saturating_sub((x as u16).saturating_add(1))),
                    ),
                    header,
                );
            }
            let Some(pane) = mux.pane(*id) else { continue };
            let screen = pane.terminal().screen();
            Buffer::render_clipped(
                screen,
                (x + 1, y + 1),
                (width.saturating_sub(2), height.saturating_sub(2)),
                pane.terminal().scroll_offset(),
                &mut self.cells,
            );
            if focused && pane.terminal().scroll_offset() == 0 && screen.mode(Mode::ShowCursor) {
                let (row, col) = screen.cursor_position();
                let (sx, sy) = (x + 1 + i32::from(col), y + 1 + i32::from(row));
                if row < height.saturating_sub(2)
                    && col < width.saturating_sub(2)
                    && sx >= 0
                    && sy >= 0
                    && sx < i32::from(area.width)
                    && sy < i32::from(area.height)
                {
                    cursor = Some((sx as u16, sy as u16));
                }
            }
        }
        let rows: Vec<_> = (0..area.height).collect();
        self.palette.resolve_rows(&mut self.cells, &rows);
        self.renderer.draw(&self.cells, &rows, cursor)
    }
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
        let tab_renderer = RatatuiSmithay::new(
            width,
            height,
            font.size,
            &font.family,
            palette.foreground_rgb(),
            [28, 35, 44],
        )?;
        let cells = RatatuiBuffer::empty(Self::area(&renderer));

        Ok(Self {
            renderer,
            tab_renderer,
            tab_cache: None,
            tab_width: 0,
            tab_budget: 0,
            layout_width: 0,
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

    /// Zoom the canvas further out than the normal terminal font limit.
    pub(super) fn adjust_canvas_font_size(&mut self, amount: f32) -> Result<bool> {
        self.set_canvas_font_size(self.font_size + amount)
    }

    pub(super) fn set_canvas_font_size(&mut self, size: f32) -> Result<bool> {
        self.set_font_size_with_minimum(size, 3.0)
    }

    /// Restores the font size loaded from configuration.
    pub(super) fn reset_font_size(&mut self) -> Result<bool> {
        self.set_font_size(self.default_font_size)
    }

    pub(super) fn set_font_size(&mut self, size: f32) -> Result<bool> {
        self.set_font_size_with_minimum(size, MIN_FONT_SIZE)
    }

    fn set_font_size_with_minimum(&mut self, size: f32, minimum: f32) -> Result<bool> {
        let size = size.clamp(minimum, MAX_FONT_SIZE);
        if size == self.font_size {
            return Ok(false);
        }

        self.renderer.set_font_size(size)?;
        self.font_size = size;
        self.cells = RatatuiBuffer::empty(Self::area(&self.renderer));
        Ok(true)
    }

    pub(super) fn font_size(&self) -> f32 {
        self.font_size
    }

    /// Returns the output size in terminal cells.
    pub(super) fn cell_size(&self) -> (u16, u16) {
        self.renderer.cell_size()
    }

    pub(super) fn cell_pixel_size(&self) -> (usize, usize) {
        self.renderer.cell_pixel_size()
    }

    /// Resizes the Smithay pixel buffer and resets the retained cell state.
    pub(super) fn resize(&mut self, width: i32, height: i32) {
        self.renderer.resize(width, height);
        self.cells = RatatuiBuffer::empty(Self::area(&self.renderer));
    }

    /// Combines pane screens into one output buffer and repaints changed cells.
    pub(super) fn draw_panes(
        &mut self,
        panes: &[(PaneId, &Terminal, Rect)],
        active_pane: PaneId,
        floating_panes: &[PaneId],
        hidden_panes: &[PaneId],
        grabbed_pane: Option<PaneId>,
        cursor_pane: Option<PaneId>,
    ) -> Result<()> {
        let area = Self::area(&self.renderer);
        self.cells = RatatuiBuffer::empty(area);
        for (_, screen, pane_area) in panes
            .iter()
            .filter(|(pane_id, _, _)| !floating_panes.contains(pane_id))
        {
            let content_area = self.pane_style.inner_area(*pane_area);
            let rows: Vec<_> = (0..content_area.height).collect();
            Buffer::new(screen.screen(), content_area, screen.scroll_offset())
                .render_rows(&rows, &mut self.cells);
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
            Buffer::new(screen.screen(), content_area, screen.scroll_offset())
                .render_rows(&rows, &mut self.cells);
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

        let cursor = cursor_pane.and_then(|active| {
            panes
                .iter()
                .find(|(id, _, _)| *id == active)
                .and_then(|(_, screen, pane_area)| {
                    (screen.scroll_offset() == 0)
                        .then(|| {
                            Self::visible_cursor(
                                screen.screen(),
                                self.pane_style.inner_area(*pane_area),
                            )
                        })
                        .flatten()
                })
        });
        self.renderer.draw(&self.cells, &changed_rows, cursor)?;
        Ok(())
    }

    /// Render the compact workspace overlay into its own buffer.
    pub(super) fn draw_tabs(
        &mut self,
        tabs: &[(usize, String)],
        active: usize,
        output_width: i32,
        layout: Option<LayoutMode>,
    ) -> Result<()> {
        if self
            .tab_cache
            .as_ref()
            .is_some_and(|(old_tabs, old_active, old_width, old_layout)| {
                old_tabs == tabs
                    && *old_active == active
                    && *old_width == output_width
                    && *old_layout == layout
            })
        {
            return Ok(());
        }
        self.tab_cache = Some((tabs.to_vec(), active, output_width, layout));
        let (cell_width, cell_height) = self.tab_renderer.cell_pixel_size();
        let max_cols = (output_width.max(1) as usize / cell_width).min(u16::MAX as usize) as u16;
        let label = layout.map(|mode| format!(" {} ", mode.label()));
        let label_cols = label.as_ref().map_or(0, |label| {
            ratatui::text::Line::from(label.as_str())
                .width()
                .min(u16::MAX as usize) as u16
        });
        let label_cols = label_cols.min(max_cols.saturating_sub(1));
        self.tab_budget = max_cols.saturating_sub(label_cols);
        let positions = tab_positions(tabs, active, self.tab_budget);
        let tab_cols = positions.last().map_or(0, |(_, x, width)| x + width);
        let cols = tab_cols.saturating_add(label_cols).max(1);
        self.tab_width = usize::from(tab_cols) * cell_width;
        self.layout_width = usize::from(label_cols) * cell_width;
        self.tab_renderer
            .resize((usize::from(cols) * cell_width) as i32, cell_height as i32);
        let mut cells = RatatuiBuffer::empty(Self::area(&self.tab_renderer));
        for (index, start, width) in positions {
            let Some((_, name)) = tabs.iter().find(|(tab, _)| *tab == index) else {
                continue;
            };
            let style = if index == active {
                Style::default()
                    .fg(Color::White)
                    .bg(Color::Rgb(71, 100, 120))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(Color::Rgb(180, 190, 200))
                    .bg(Color::Rgb(28, 35, 44))
            };
            cells.set_stringn(start, 0, format!(" {name} "), usize::from(width), style);
        }
        if let Some(label) = label {
            cells.set_stringn(
                tab_cols,
                0,
                label,
                usize::from(label_cols),
                Style::default().fg(Color::White).bg(Color::Rgb(42, 55, 66)),
            );
        }
        self.tab_renderer.draw(&cells, &[0], None)
    }

    pub(super) fn tab_budget(&self) -> u16 {
        self.tab_budget
    }

    pub(super) fn layout_pixels(&self) -> (&MemoryRenderBuffer, (usize, usize), usize) {
        let (_, height) = self.tab_renderer.cell_pixel_size();
        (
            self.tab_renderer.pixels(),
            (self.layout_width, height),
            self.tab_width,
        )
    }

    pub(super) fn tab_cell_width(&self) -> usize {
        self.tab_renderer.cell_pixel_size().0
    }

    pub(super) fn tab_pixels(&self) -> (&MemoryRenderBuffer, (usize, usize)) {
        let (_, height) = self.tab_renderer.cell_pixel_size();
        (self.tab_renderer.pixels(), (self.tab_width, height))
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
