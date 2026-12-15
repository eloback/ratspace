//! Shell PTY polling, terminal rendering, and pane geometry.

use anyhow::{Context, Result};
use ratatui::layout::Rect;
use smithay::{
    backend::renderer::{
        ImportAll, Renderer,
        element::{
            AsRenderElements,
            surface::WaylandSurfaceRenderElement,
            utils::{
                ConstrainAlign, ConstrainScaleBehavior, CropRenderElement, RelocateRenderElement,
                RescaleRenderElement, constrain_as_render_elements,
            },
        },
    },
    desktop::Window,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle, Scale, Size},
};

use crate::{
    multiplexer::{Multiplexer, MultiplexerAction, Pane, PaneId, SplitAxis},
    terminal::input,
    terminal::pty::OutputPoll,
};

use super::super::renderer::FONT_SIZE_STEP;
use super::{PaneTransition, State};

/// App surface elements scaled and clipped to their assigned pane.
pub(crate) type PaneWindowRenderElement<R> =
    CropRenderElement<RelocateRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<R>>>>;

impl State {
    /// Captures current pane rectangles before a split, tab, or layout change.
    pub(super) fn begin_pane_animation(&mut self) {
        self.pending_pane_geometry = Some(self.pane_arrangement().into_iter().collect());
    }

    /// Builds short eased rectangle transitions from the captured to target layout.
    pub(super) fn finish_pane_animation(&mut self) {
        if self.multiplexer.is_none() {
            return;
        }
        let (cols, rows) = self.terminal_size();
        let target = self.target_pane_arrangement();
        let old = self.pending_pane_geometry.take().unwrap_or_default();
        let center = Rect::new(cols / 2, rows.saturating_sub(1) / 2, 0, 0);
        let now = std::time::Instant::now();
        if self.last_pane_animation_frame.is_none() {
            self.last_pane_animation_frame = Some(now);
        }
        self.pane_animations = target
            .into_iter()
            .map(|(id, to)| {
                (
                    id,
                    PaneTransition {
                        from: old.get(&id).copied().unwrap_or(center),
                        to,
                        started: now,
                    },
                )
            })
            .collect();
    }

    /// Advances pane animation frames and redraws while a transition is active.
    pub(in crate::compositor) fn animate_panes(&mut self) -> Result<()> {
        if self.pane_animations.is_empty() {
            self.last_pane_animation_frame = None;
            return Ok(());
        }
        let now = std::time::Instant::now();
        let frame_interval = std::time::Duration::from_millis(16);
        if self
            .last_pane_animation_frame
            .is_some_and(|last| now.duration_since(last) < frame_interval)
        {
            return Ok(());
        }
        self.last_pane_animation_frame = Some(now);
        if self.pane_animations.values().all(|animation| {
            now.duration_since(animation.started) >= std::time::Duration::from_millis(220)
        }) {
            self.pane_animations.clear();
            self.last_pane_animation_frame = None;
        }
        self.redraw_terminal()?;
        self.request_redraw();
        Ok(())
    }

    pub(super) fn pane_arrangement(&self) -> Vec<(PaneId, Rect)> {
        if self.multiplexer.is_none() {
            return Vec::new();
        }
        self.target_pane_arrangement()
            .into_iter()
            .map(|(id, target)| {
                let Some(animation) = self.pane_animations.get(&id) else {
                    return (id, target);
                };
                let t = (animation.started.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - t).powi(3);
                let lerp = |from: u16, to: u16| {
                    (f32::from(from) + (f32::from(to) - f32::from(from)) * eased)
                        .round()
                        .max(0.0) as u16
                };
                (
                    id,
                    Rect::new(
                        lerp(animation.from.x, animation.to.x),
                        lerp(animation.from.y, animation.to.y),
                        lerp(animation.from.width, animation.to.width),
                        lerp(animation.from.height, animation.to.height),
                    ),
                )
            })
            .collect()
    }

    fn target_pane_arrangement(&self) -> Vec<(PaneId, Rect)> {
        let Some(multiplexer) = &self.multiplexer else {
            return Vec::new();
        };
        let (cols, rows) = self.terminal_size();
        let mut arrangement = multiplexer.arrange(Rect::new(0, 0, cols, rows));
        if let Some(source) = self.dragged_pane {
            if multiplexer.pane_is_floating(source) {
                if let Some(preview) = self.drag_preview_area
                    && let Some((_, area)) =
                        arrangement.iter_mut().find(|(pane, _)| *pane == source)
                {
                    area.x = preview.x;
                    area.y = preview.y;
                }
            } else if let Some(target) = self.drag_target_pane
                && source != target
            {
                let source_area = arrangement
                    .iter()
                    .find(|(pane, _)| *pane == source)
                    .map(|(_, area)| *area);
                let target_area = arrangement
                    .iter()
                    .find(|(pane, _)| *pane == target)
                    .map(|(_, area)| *area);
                if let (Some(source_area), Some(target_area)) = (source_area, target_area) {
                    if let Some((_, area)) =
                        arrangement.iter_mut().find(|(pane, _)| *pane == source)
                    {
                        *area = target_area;
                    }
                    if let Some((_, area)) =
                        arrangement.iter_mut().find(|(pane, _)| *pane == target)
                    {
                        *area = source_area;
                    }
                }
            }
        }
        arrangement
    }

    /// Applies a configured terminal font-size action and resizes pane contents.
    pub(super) fn change_font_size(&mut self, action: MultiplexerAction) -> Result<()> {
        let renderer = self
            .terminal_renderer
            .as_mut()
            .context("terminal renderer not initialized")?;
        let changed = match action {
            MultiplexerAction::IncreaseFontSize => renderer.adjust_font_size(FONT_SIZE_STEP)?,
            MultiplexerAction::DecreaseFontSize => renderer.adjust_font_size(-FONT_SIZE_STEP)?,
            MultiplexerAction::ResetFontSize => renderer.reset_font_size()?,
            _ => return Ok(()),
        };
        if changed {
            self.resize_terminal()?;
            self.request_redraw();
        }
        Ok(())
    }

    /// Drains available shell output, parses it, and redraws changed cells.
    pub(in crate::compositor) fn poll_shell(&mut self) -> Result<()> {
        if self.app_focus.is_none() {
            let now = std::time::Instant::now();
            let repeat_event = self.shell_key_repeat.as_mut().and_then(|repeat| {
                if now >= repeat.next_repeat {
                    repeat.next_repeat += repeat.interval;
                    Some(repeat.event)
                } else {
                    None
                }
            });
            if let Some(event) = repeat_event {
                let bytes = self
                    .multiplexer
                    .as_ref()
                    .and_then(Multiplexer::active_pane)
                    .filter(|pane| pane.is_open())
                    .and_then(|pane| input::encode_key(event, pane.terminal()));
                if let Some(bytes) = bytes {
                    self.multiplexer
                        .as_mut()
                        .and_then(Multiplexer::active_pane_mut)
                        .context("active pane disappeared")?
                        .write_to_shell(&bytes)
                        .context("write repeated keyboard input to shell")?;
                }
            }
        }

        let mut changed = false;
        let mut layout_changed = false;
        let pane_ids: Vec<_> = self
            .multiplexer
            .as_ref()
            .map(Multiplexer::pane_ids)
            .into_iter()
            .flatten()
            .collect();
        for pane_id in pane_ids {
            loop {
                let output = {
                    let Some(pane) = self
                        .multiplexer
                        .as_mut()
                        .and_then(|multiplexer| multiplexer.pane_mut(pane_id))
                    else {
                        break;
                    };
                    if !pane.is_open() {
                        break;
                    }
                    pane.poll_output()
                };
                match output {
                    OutputPoll::Data(bytes) => {
                        self.multiplexer
                            .as_mut()
                            .and_then(|multiplexer| multiplexer.pane_mut(pane_id))
                            .context("pane disappeared")?
                            .process_output(&bytes)?;
                        changed = true;
                    }
                    OutputPoll::Empty => break,
                    OutputPoll::Closed => {
                        let closed_pane_id = pane_id;
                        let previous_active =
                            self.multiplexer.as_ref().map(Multiplexer::active_pane_id);
                        self.begin_pane_animation();
                        let (mut pane, replacement_pane_id) = self
                            .multiplexer
                            .as_mut()
                            .and_then(|multiplexer| multiplexer.remove_closed_pane(closed_pane_id))
                            .context("closed pane disappeared")?;
                        pane.wait()?;
                        if let Some(replacement_pane_id) = replacement_pane_id {
                            for (_, assigned_pane_id) in &mut self.window_panes {
                                if *assigned_pane_id == closed_pane_id {
                                    *assigned_pane_id = replacement_pane_id;
                                }
                            }
                        } else {
                            self.window_panes.retain(|(_, assigned_pane_id)| {
                                *assigned_pane_id != closed_pane_id
                            });
                        }
                        self.finish_pane_animation();
                        if previous_active
                            != self.multiplexer.as_ref().map(Multiplexer::active_pane_id)
                        {
                            let focused = self.focused_window_for_active_pane();
                            self.set_app_focus(focused);
                        }
                        layout_changed = true;
                        changed = true;
                        break;
                    }
                }
            }
        }
        if changed {
            if layout_changed {
                self.resize_terminal()?;
            } else {
                self.redraw_terminal()?;
            }
            self.request_redraw();
        }
        if self
            .multiplexer
            .as_ref()
            .is_some_and(Multiplexer::all_panes_closed)
        {
            self.shell_closed = true;
            self.loop_signal.stop();
        }
        Ok(())
    }

    /// Composes all pane screens into the output-sized terminal pixel buffer.
    pub(super) fn redraw_terminal(&mut self) -> Result<()> {
        let Some(multiplexer) = &self.multiplexer else {
            return Ok(());
        };
        let pane_areas = self.pane_arrangement();
        let panes: Vec<_> = pane_areas
            .into_iter()
            .filter_map(|(id, pane_area)| {
                multiplexer
                    .pane(id)
                    .map(|pane| (id, pane.terminal().screen(), pane_area))
            })
            .collect();
        let tabs: Vec<_> = multiplexer
            .tabs()
            .map(|(index, name)| (index, name.to_owned()))
            .collect();
        let active_pane = multiplexer.active_pane_id();
        let floating_panes: Vec<_> = multiplexer.floating_pane_ids().collect();
        let mut hidden_panes = Vec::new();
        if !self.terminal_on_top {
            for (_, pane_id) in &self.window_panes {
                if multiplexer.pane_is_visible(*pane_id) && !hidden_panes.contains(pane_id) {
                    hidden_panes.push(*pane_id);
                }
            }
        }
        let cursor_pane = self.app_focus.is_none().then_some(active_pane);
        self.terminal_renderer
            .as_mut()
            .context("terminal renderer not initialized")?
            .draw_panes(
                &panes,
                active_pane,
                &floating_panes,
                &hidden_panes,
                self.dragged_pane,
                cursor_pane,
                &tabs,
                multiplexer.active_tab_index(),
                multiplexer.layout_mode(),
            )
    }

    /// Resizes every pane's VT screen and PTY to match its styled content area.
    pub(in crate::compositor) fn resize_terminal(&mut self) -> Result<()> {
        let (cols, rows) = self.terminal_size();
        let pane_areas = self
            .multiplexer
            .as_ref()
            .map(|multiplexer| multiplexer.arrange(Rect::new(0, 0, cols, rows)))
            .unwrap_or_default();
        for (pane_id, area) in pane_areas {
            let content_area = self.pane_style.inner_area(area);
            if let Some(pane) = self
                .multiplexer
                .as_mut()
                .and_then(|multiplexer| multiplexer.pane_mut(pane_id))
            {
                pane.resize(content_area.width, content_area.height)?;
            }
        }
        self.update_window_placements();
        if self.multiplexer.is_some() && self.terminal_renderer.is_some() {
            self.redraw_terminal()?;
        }
        self.display_handle
            .flush_clients()
            .context("flush Wayland clients after pane resize")?;
        Ok(())
    }

    /// Converts a pane's full cell area into Wayland logical coordinates.
    pub(super) fn pane_bounds(&self, pane_id: PaneId) -> Option<((i32, i32), Size<i32, Logical>)> {
        let output = self.output.as_ref()?;
        let output_size = self.space.output_geometry(output)?.size;
        let (cols, rows) = self.terminal_size();
        if cols == 0 || rows == 0 || output_size.w <= 0 || output_size.h <= 0 {
            return None;
        }
        let pane_area = self
            .pane_arrangement()
            .into_iter()
            .find_map(|(id, area)| (id == pane_id).then_some(area))?;
        let project = |start_cell: u16, length: u16, cells: u16, extent: i32| {
            let start_pixel = (i64::from(start_cell) * i64::from(extent) / i64::from(cells)) as i32;
            let end_cell = u32::from(start_cell) + u32::from(length);
            let end_pixel = (i64::from(end_cell) * i64::from(extent) / i64::from(cells)) as i32;
            (start_pixel, end_pixel - start_pixel)
        };
        let (x, width) = project(pane_area.x, pane_area.width, cols, output_size.w);
        let (y, height) = project(pane_area.y, pane_area.height, rows, output_size.h);
        Some(((x, y), (width, height).into()))
    }

    /// Finds the pane under the pointer and whether it is on a draggable edge.
    pub(super) fn pane_at_pointer(&self, location: (f64, f64)) -> Option<(PaneId, bool)> {
        let multiplexer = self.multiplexer.as_ref()?;
        let output = self.output.as_ref()?;
        let output_size = self.space.output_geometry(output)?.size;
        let (cols, rows) = self.terminal_size();
        if output_size.w <= 0 || output_size.h <= 0 || cols == 0 || rows == 0 {
            return None;
        }
        let col = (location.0 / f64::from(output_size.w) * f64::from(cols)).floor() as u16;
        let row = (location.1 / f64::from(output_size.h) * f64::from(rows)).floor() as u16;
        multiplexer
            .arrange(Rect::new(0, 0, cols, rows))
            .into_iter()
            .rev()
            .find_map(|(id, area)| {
                let inside = col >= area.x
                    && col < area.x.saturating_add(area.width)
                    && row >= area.y
                    && row < area.y.saturating_add(area.height);
                inside.then_some((
                    id,
                    col == area.x
                        || row == area.y
                        || col.saturating_add(1) == area.x.saturating_add(area.width)
                        || row.saturating_add(1) == area.y.saturating_add(area.height),
                ))
            })
    }

    pub(super) fn tab_at_pointer(&self, location: (f64, f64)) -> Option<usize> {
        let multiplexer = self.multiplexer.as_ref()?;
        let output = self.output.as_ref()?;
        let output_size = self.space.output_geometry(output)?.size;
        let (cols, rows) = self.terminal_size();
        if output_size.w <= 0 || output_size.h <= 0 || cols == 0 || rows == 0 {
            return None;
        }
        let col = (location.0 / f64::from(output_size.w) * f64::from(cols)).floor() as u16;
        let row = (location.1 / f64::from(output_size.h) * f64::from(rows)).floor() as u16;
        if row != rows.saturating_sub(1) {
            return None;
        }
        let mut start = 0u16;
        for (index, name) in multiplexer.tabs() {
            let width = name.chars().count() as u16 + 3;
            if start.saturating_add(width) >= cols {
                return None;
            }
            if col >= start && col < start.saturating_add(width) {
                return Some(index);
            }
            start = start.saturating_add(width);
        }
        None
    }

    /// Renders each app and its popups contained within its assigned pane.
    pub(crate) fn render_window_elements<R>(
        &self,
        renderer: &mut R,
        output_scale: f64,
    ) -> Vec<PaneWindowRenderElement<R>>
    where
        R: Renderer + ImportAll,
        R::TextureId: Clone + 'static,
        Window: AsRenderElements<R, RenderElement = WaylandSurfaceRenderElement<R>>,
    {
        let scale = Scale::from(output_scale);
        let mut elements = Vec::new();
        let mut windows: Vec<_> = self.space.elements().rev().cloned().collect();
        windows.sort_by_key(|window| {
            let is_floating = window
                .toplevel()
                .and_then(|toplevel| self.window_pane_id(toplevel.wl_surface()))
                .is_some_and(|pane| {
                    self.multiplexer
                        .as_ref()
                        .is_some_and(|multiplexer| multiplexer.pane_is_floating(pane))
                });
            !is_floating
        });
        for window in windows {
            let Some(surface) = window
                .toplevel()
                .map(|toplevel| toplevel.wl_surface().clone())
            else {
                continue;
            };
            let Some(pane_id) = self.window_pane_id(&surface) else {
                continue;
            };
            if !self
                .multiplexer
                .as_ref()
                .is_some_and(|multiplexer| multiplexer.pane_is_visible(pane_id))
            {
                continue;
            }
            let Some((pane_location, pane_size)) = self.pane_bounds(pane_id) else {
                continue;
            };
            let bounds = window.bbox();
            if bounds.size.w <= 0 || bounds.size.h <= 0 || pane_size.w <= 0 || pane_size.h <= 0 {
                continue;
            }

            let pane_location = Point::<i32, Logical>::from(pane_location);
            let pane_location_physical = pane_location.to_physical_precise_round(scale);
            let pane_size_physical = pane_size.to_physical_precise_round(scale);
            let constrain = Rectangle::new(pane_location_physical, pane_size_physical);
            // Use the full surface-tree bounds so client-side decorations and
            // subsurfaces are included when fitting the window into its pane.
            let reference = bounds.to_physical_precise_round(scale);
            let render_location = (pane_location - bounds.loc).to_physical_precise_round(scale);
            let scale_behavior = ConstrainScaleBehavior::Fit;

            elements.extend(constrain_as_render_elements::<
                R,
                Window,
                PaneWindowRenderElement<R>,
            >(
                &window,
                renderer,
                render_location,
                1.0,
                constrain,
                reference,
                scale_behavior,
                ConstrainAlign::CENTER,
                scale,
            ));
        }
        elements
    }

    /// Finds the pane assigned to a Wayland surface.
    pub(super) fn window_pane_id(&self, surface: &WlSurface) -> Option<PaneId> {
        self.window_panes
            .iter()
            .find_map(|(window, pane_id)| (window == surface).then_some(*pane_id))
    }

    /// Moves and resizes each application window to cover its assigned pane.
    fn update_window_placements(&mut self) {
        let windows: Vec<_> = self.space.elements().cloned().collect();
        for window in windows {
            let Some(surface) = window
                .toplevel()
                .map(|toplevel| toplevel.wl_surface().clone())
            else {
                continue;
            };
            let Some(pane_id) = self.window_pane_id(&surface) else {
                continue;
            };
            let Some((location, size)) = self.pane_bounds_target(pane_id) else {
                continue;
            };
            self.space.map_element(window.clone(), location, false);
            super::xdg_shell::resize_toplevel(&window, size);
        }
        self.space.refresh();
    }

    pub(super) fn pane_bounds_target(
        &self,
        pane_id: PaneId,
    ) -> Option<((i32, i32), Size<i32, Logical>)> {
        let multiplexer = self.multiplexer.as_ref()?;
        let output = self.output.as_ref()?;
        let output_size = self.space.output_geometry(output)?.size;
        let (cols, rows) = self.terminal_size();
        let area = multiplexer
            .arrange(Rect::new(0, 0, cols, rows))
            .into_iter()
            .find_map(|(id, area)| (id == pane_id).then_some(area))?;
        let project = |start: u16, length: u16, cells: u16, extent: i32| {
            let a = i64::from(start) * i64::from(extent) / i64::from(cells.max(1));
            let b = i64::from(start.saturating_add(length)) * i64::from(extent)
                / i64::from(cells.max(1));
            (a as i32, (b - a) as i32)
        };
        let (x, w) = project(area.x, area.width, cols, output_size.w);
        let (y, h) = project(area.y, area.height, rows, output_size.h);
        Some(((x, y), (w, h).into()))
    }

    /// Splits the active pane along its longer pixel dimension.
    pub(super) fn split_active_pane(&mut self) -> Result<()> {
        let (cols, rows) = self.terminal_size();
        let area = Rect::new(0, 0, cols, rows);
        let Some(multiplexer) = &self.multiplexer else {
            return Ok(());
        };
        let active_id = multiplexer.active_pane_id();
        let Some((_, active_area)) = multiplexer
            .arrange(area)
            .into_iter()
            .find(|(pane_id, _)| *pane_id == active_id)
        else {
            return Ok(());
        };
        let axis = SplitAxis::for_pane(active_area, self.output_size, (cols, rows));
        let dimension = match axis {
            SplitAxis::LeftRight => active_area.width,
            SplitAxis::TopBottom => active_area.height,
        };
        if dimension < 2 {
            return Ok(());
        }

        let (existing_pane_area, new_pane_area) = axis.divide(active_area);
        let existing_content_area = self.pane_style.inner_area(existing_pane_area);
        let new_content_area = self.pane_style.inner_area(new_pane_area);
        if existing_content_area.width == 0
            || existing_content_area.height == 0
            || new_content_area.width == 0
            || new_content_area.height == 0
        {
            return Ok(());
        }
        let pane = Pane::new(
            new_content_area.width,
            new_content_area.height,
            &self.socket_name,
            &self.environment,
        )?;
        self.begin_pane_animation();
        self.multiplexer
            .as_mut()
            .and_then(|multiplexer| multiplexer.split_active(pane, axis))
            .context("split active pane")?;
        self.finish_pane_animation();
        self.set_app_focus(None);
        self.resize_terminal()?;
        self.request_redraw();
        Ok(())
    }

    /// Starts a shell in a new tab and selects the tab.
    pub(super) fn create_tab(&mut self) -> Result<()> {
        let (cols, rows) = self.terminal_size();
        let area = Rect::new(0, 0, cols, rows.saturating_sub(1));
        let content_area = self.pane_style.inner_area(area);
        if content_area.width == 0 || content_area.height == 0 {
            return Ok(());
        }
        let pane = Pane::new(
            content_area.width,
            content_area.height,
            &self.socket_name,
            &self.environment,
        )?;
        self.begin_pane_animation();
        self.multiplexer
            .as_mut()
            .context("multiplexer is not running")?
            .add_tab(pane);
        self.finish_pane_animation();
        self.set_app_focus(None);
        self.resize_terminal()?;
        self.request_redraw();
        Ok(())
    }

    /// Selects an adjacent tab and focuses its active pane's app, if any.
    pub(super) fn switch_tab(&mut self, direction: isize) -> Result<()> {
        self.begin_pane_animation();
        let changed = self
            .multiplexer
            .as_mut()
            .is_some_and(|mux| mux.switch_tab(direction));
        if changed {
            self.finish_pane_animation();
            self.set_app_focus(self.focused_window_for_active_pane());
            self.resize_terminal()?;
            self.request_redraw();
        } else {
            self.pending_pane_geometry = None;
        }
        Ok(())
    }

    pub(super) fn select_tab(&mut self, index: usize) -> Result<()> {
        self.begin_pane_animation();
        let changed = self
            .multiplexer
            .as_mut()
            .is_some_and(|mux| mux.select_tab(index));
        if changed {
            self.finish_pane_animation();
            self.set_app_focus(self.focused_window_for_active_pane());
            self.resize_terminal()?;
            self.request_redraw();
        } else {
            self.pending_pane_geometry = None;
        }
        Ok(())
    }

    pub(super) fn cycle_layout(&mut self) -> Result<()> {
        self.begin_pane_animation();
        if let Some(multiplexer) = &mut self.multiplexer {
            multiplexer.cycle_layout();
        }
        self.finish_pane_animation();
        self.resize_terminal()?;
        self.request_redraw();
        Ok(())
    }

    pub(super) fn toggle_floating_pane(&mut self) -> Result<()> {
        self.begin_pane_animation();
        if let Some(multiplexer) = &mut self.multiplexer {
            multiplexer.toggle_active_floating();
        }
        self.finish_pane_animation();
        self.resize_terminal()?;
        self.request_redraw();
        Ok(())
    }

    fn focused_window_for_active_pane(
        &self,
    ) -> Option<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface> {
        let active = self.multiplexer.as_ref()?.active_pane_id();
        self.window_panes
            .iter()
            .rev()
            .find_map(|(surface, pane)| (*pane == active).then(|| surface.clone()))
    }
}
