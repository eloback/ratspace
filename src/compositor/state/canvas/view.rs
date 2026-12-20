//! Entering, leaving, and animating the canvas overview.

use anyhow::{Context, Result};
use std::time::Instant;

use super::super::State;
use super::{CanvasItem, Target, spaced_tabs, tab_grid_position};

impl State {
    pub(in crate::compositor::state) fn toggle_canvas(&mut self) -> Result<()> {
        if self.canvas.transition.is_some() {
            return Ok(());
        }
        let entering = !self.canvas.visible;
        if entering {
            self.canvas.original_app_focus = self.app_focus.clone();
            self.canvas.original_terminal_on_top = self.terminal_on_top;
            let (mux_cols, mux_rows) = self.terminal_size();
            self.canvas.layout_size = (mux_cols, mux_rows);
            let mux = self
                .multiplexer
                .as_ref()
                .context("multiplexer unavailable")?;
            let tabs =
                spaced_tabs(mux.canvas_tabs(ratatui::layout::Rect::new(0, 0, mux_cols, mux_rows)));
            // Saved canvas geometry is valid only while its tab layout is unchanged.
            for (tab, panes) in &tabs {
                if !self
                    .canvas
                    .saved_layout
                    .iter()
                    .any(|(old_tab, old_panes)| old_tab == tab && old_panes == panes)
                {
                    for (id, _) in panes {
                        self.canvas.saved.remove(id);
                    }
                }
            }
            let group_width = tabs
                .iter()
                .flat_map(|(_, panes)| panes.iter())
                .map(|(_, rect)| rect.x.saturating_add(rect.width))
                .max()
                .unwrap_or(mux_cols)
                .max(mux_cols);
            let group_height = tabs
                .iter()
                .flat_map(|(_, panes)| panes.iter())
                .map(|(_, rect)| rect.y.saturating_add(rect.height))
                .max()
                .unwrap_or(mux_rows)
                .max(mux_rows);
            let tab_count = tabs.len().max(1);
            let grid_columns = (tab_count as f64).sqrt().ceil() as usize;
            let stride_x = f64::from(group_width) + 16.0;
            let stride_y = f64::from(group_height) + 8.0;
            let active = mux.active_tab_index();
            let active_pane = mux.active_pane_id();
            let mut active_bounds = None;
            let mut tab_bounds: Option<(f64, f64, f64, f64)> = None;
            for (tab, panes) in &tabs {
                if *tab != active {
                    continue;
                }
                let (base, base_y) =
                    tab_grid_position(*tab, tab_count, grid_columns, stride_x, stride_y);
                for (id, rect) in panes {
                    let (x, y, width, height) = self.canvas.saved.get(id).copied().unwrap_or((
                        base + f64::from(rect.x),
                        base_y + f64::from(rect.y),
                        rect.width.max(1),
                        rect.height.max(1),
                    ));
                    let bounds = (x, y, x + f64::from(width), y + f64::from(height));
                    tab_bounds = Some(tab_bounds.map_or(bounds, |old| {
                        (
                            old.0.min(bounds.0),
                            old.1.min(bounds.1),
                            old.2.max(bounds.2),
                            old.3.max(bounds.3),
                        )
                    }));
                    if *id == active_pane {
                        active_bounds = Some((x, y, x + f64::from(width), y + f64::from(height)));
                    }
                }
            }
            let bounds = tab_bounds.unwrap_or((0.0, 0.0, f64::from(mux_cols), f64::from(mux_rows)));
            let initial = self.pane_arrangement();
            let font = self
                .terminal_renderer
                .as_ref()
                .context("renderer unavailable")?
                .font_size();
            self.canvas.mux_font_size = font;
            let view_bounds = active_bounds.unwrap_or(bounds);
            let (center, size) = if let Some(saved) = self.canvas.saved_camera {
                saved
            } else {
                (
                    (
                        (view_bounds.0 + view_bounds.2) / 2.0,
                        (view_bounds.1 + view_bounds.3) / 2.0,
                    ),
                    self.canvas_default_font(bounds, view_bounds, font)?,
                )
            };
            self.terminal_renderer
                .as_mut()
                .unwrap()
                .set_canvas_font_size(size)?;
            let (canvas_cols, canvas_rows) = self.terminal_size();
            let sx = f64::from(canvas_cols) / f64::from(mux_cols.max(1));
            let sy = f64::from(canvas_rows) / f64::from(mux_rows.max(1));
            self.canvas.items.clear();
            self.canvas.x = center.0 - f64::from(canvas_cols) / 2.0;
            self.canvas.y = center.1 - f64::from(canvas_rows) / 2.0;
            for (tab, panes) in tabs {
                let (base, base_y) =
                    tab_grid_position(tab, tab_count, grid_columns, stride_x, stride_y);
                for (id, rect) in panes {
                    let target = Target::Terminal(id);
                    let from = if tab == active {
                        initial.iter().find(|(p, _)| *p == id).map(|(_, r)| {
                            (
                                self.canvas.x + f64::from(r.x) * sx,
                                self.canvas.y + f64::from(r.y) * sy,
                                (f64::from(r.width) * sx) as u16,
                                (f64::from(r.height) * sy) as u16,
                            )
                        })
                    } else {
                        None
                    }
                    .unwrap_or((
                        self.canvas.x + f64::from(canvas_cols) / 2.0,
                        self.canvas.y + f64::from(canvas_rows) / 2.0,
                        1,
                        1,
                    ));
                    let (x, y, width, height) = self.canvas.saved.get(&id).copied().unwrap_or((
                        base + f64::from(rect.x),
                        base_y + f64::from(rect.y),
                        rect.width.max(1),
                        rect.height.max(1),
                    ));
                    let item = CanvasItem {
                        target: target.clone(),
                        x,
                        y,
                        width,
                        height,
                        from,
                        moved: self.canvas.saved.contains_key(&id),
                    };
                    for (surface, pane) in &self.window_panes {
                        if *pane == id {
                            let target = Target::App(surface.clone());
                            let (x, y, width, height) = (item.x, item.y, item.width, item.height);
                            let moved = item.moved;
                            self.canvas.items.push(CanvasItem {
                                target,
                                x,
                                y,
                                width,
                                height,
                                from,
                                moved,
                            });
                        }
                    }
                    self.canvas.items.push(item);
                }
            }
            self.canvas.visible = true;
            self.terminal_on_top = false;
            let target = self
                .canvas
                .original_app_focus
                .clone()
                .filter(|surface| self.canvas.item(&Target::App(surface.clone())).is_some())
                .map(Target::App)
                .unwrap_or(Target::Terminal(active_pane));
            self.canvas.selected = Some(target.clone());
            self.canvas_focus(Some(target));
            self.canvas.transition = Some((Instant::now(), false));
        } else {
            let (cols, rows) = self.terminal_size();
            let font = self
                .terminal_renderer
                .as_ref()
                .context("renderer unavailable")?
                .font_size();
            self.canvas.saved_camera = Some((
                (
                    self.canvas.x + f64::from(cols) / 2.0,
                    self.canvas.y + f64::from(rows) / 2.0,
                ),
                font,
            ));
            self.canvas.camera_animation = None;
            self.canvas.saved = self
                .canvas
                .items
                .iter()
                .filter_map(|item| {
                    let Target::Terminal(id) = item.target else {
                        return None;
                    };
                    Some((id, (item.x, item.y, item.width, item.height)))
                })
                .collect();
            let (layout_cols, layout_rows) = self.canvas.layout_size;
            self.canvas.saved_layout = spaced_tabs(
                self.multiplexer
                    .as_ref()
                    .unwrap()
                    .canvas_tabs(ratatui::layout::Rect::new(0, 0, layout_cols, layout_rows)),
            );
            self.canvas.pending_zoom = 0.0;
            self.canvas.app_resize_deferred = false;
            self.canvas.exit_focus = self.canvas.focus.clone();
            let (cols, rows) = self.terminal_size();
            let target = self
                .multiplexer
                .as_ref()
                .unwrap()
                .arrange(ratatui::layout::Rect::new(0, 0, cols, rows));
            for item in &mut self.canvas.items {
                item.from = (item.x, item.y, item.width, item.height);
                let pane = match &item.target {
                    Target::Terminal(id) => Some(*id),
                    Target::App(surface) => self
                        .window_panes
                        .iter()
                        .find_map(|(s, id)| (s == surface).then_some(*id)),
                };
                if let Some((_, rect)) = target.iter().find(|(id, _)| Some(*id) == pane) {
                    item.x = self.canvas.x + f64::from(rect.x);
                    item.y = self.canvas.y + f64::from(rect.y);
                    item.width = rect.width.max(1);
                    item.height = rect.height.max(1);
                } else {
                    item.x = self.canvas.x + f64::from(cols) / 2.0;
                    item.y = self.canvas.y + f64::from(rows) / 2.0;
                    item.width = 1;
                    item.height = 1;
                }
            }
            self.canvas.transition = Some((Instant::now(), true));
            self.canvas_focus(None);
        }
        self.notice = Some((
            Instant::now(),
            if entering { "Canvas" } else { "Multiplexer" },
        ));
        self.redraw_terminal()?;
        self.request_redraw();
        Ok(())
    }

    pub(in crate::compositor::state) fn animate_canvas(&mut self) -> Result<()> {
        if let Some(animation) = self.canvas.camera_animation.take() {
            let old_position = (self.canvas.x.floor(), self.canvas.y.floor());
            let progress = (animation.start.elapsed().as_secs_f64() / 0.32).clamp(0.0, 1.0);
            let t = progress * progress * (3.0 - 2.0 * progress);
            let lerp = |a: f64, b: f64| a + (b - a) * t;
            let size = if progress >= 1.0 {
                animation.to_font
            } else if animation.from_font == animation.to_font {
                animation.from_font
            } else {
                // Limit font rasterization to a small set of reusable zoom levels.
                let zoom_t = (t * 8.0).round() / 8.0;
                if zoom_t == 0.0 {
                    animation.from_font
                } else if zoom_t == 1.0 {
                    animation.to_font
                } else {
                    let size = f64::from(animation.from_font)
                        + f64::from(animation.to_font - animation.from_font) * zoom_t;
                    (size * 2.0).round() as f32 / 2.0
                }
            };
            let font_changed = self
                .terminal_renderer
                .as_mut()
                .context("renderer unavailable")?
                .set_canvas_font_size(size)?;
            let (cols, rows) = self.terminal_size();
            self.canvas.x =
                lerp(animation.from_center.0, animation.to_center.0) - f64::from(cols) / 2.0;
            self.canvas.y =
                lerp(animation.from_center.1, animation.to_center.1) - f64::from(rows) / 2.0;
            let finished = progress >= 1.0;
            if !finished {
                self.canvas.camera_animation = Some(animation);
            }
            if finished
                || font_changed
                || old_position != (self.canvas.x.floor(), self.canvas.y.floor())
            {
                self.update_canvas_placements(finished)?;
                self.request_redraw();
            }
        }
        if let Some((start, exiting)) = self.canvas.transition {
            let finished = start.elapsed() >= std::time::Duration::from_millis(260);
            if finished {
                self.canvas.transition = None;
                if exiting {
                    self.canvas.layout_dirty = false;
                    self.canvas.visible = false;
                    self.terminal_renderer
                        .as_mut()
                        .unwrap()
                        .set_font_size(self.canvas.mux_font_size)?;
                    match self.canvas.exit_focus.take() {
                        Some(Target::Terminal(_)) => {
                            self.terminal_on_top = true;
                            self.set_app_focus(None);
                        }
                        Some(Target::App(surface)) => self.set_app_focus(Some(surface)),
                        None => {
                            self.terminal_on_top = self.canvas.original_terminal_on_top;
                            let original =
                                self.canvas.original_app_focus.take().filter(|surface| {
                                    self.window_pane_id(surface).is_some_and(|id| {
                                        self.multiplexer
                                            .as_ref()
                                            .is_some_and(|mux| mux.active_pane_id() == id)
                                    })
                                });
                            self.set_app_focus(original);
                        }
                    }
                    self.resize_terminal()?;
                    self.request_redraw();
                    return Ok(());
                }
                if self.canvas.layout_dirty {
                    self.sync_canvas_layout();
                }
            }
            self.update_canvas_placements(finished)?;
            self.request_redraw();
        }
        Ok(())
    }
}
