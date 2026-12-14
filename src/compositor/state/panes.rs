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
use super::State;

/// App surface elements scaled and clipped to their assigned pane.
pub(crate) type PaneWindowRenderElement<R> =
    CropRenderElement<RelocateRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<R>>>>;

impl State {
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
                        let mut pane = self
                            .multiplexer
                            .as_mut()
                            .and_then(|multiplexer| multiplexer.remove_closed_pane(closed_pane_id))
                            .context("closed pane disappeared")?;
                        pane.wait()?;
                        let active_pane_id = self.multiplexer.as_ref().and_then(|multiplexer| {
                            multiplexer
                                .active_pane()
                                .map(|_| multiplexer.active_pane_id())
                        });
                        if let Some(active_pane_id) = active_pane_id {
                            for (_, assigned_pane_id) in &mut self.window_panes {
                                if *assigned_pane_id == closed_pane_id {
                                    *assigned_pane_id = active_pane_id;
                                }
                            }
                        } else {
                            self.window_panes.retain(|(_, assigned_pane_id)| {
                                *assigned_pane_id != closed_pane_id
                            });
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
        let (cols, rows) = self.terminal_size();
        let area = Rect::new(0, 0, cols, rows);
        let panes: Vec<_> = multiplexer
            .arrange(area, self.pane_style.shares_borders())
            .into_iter()
            .filter_map(|(id, pane_area)| {
                multiplexer
                    .pane(id)
                    .map(|pane| (id, pane.terminal().screen(), pane_area))
            })
            .collect();
        let active_pane = multiplexer.active_pane_id();
        let cursor_pane = self.app_focus.is_none().then_some(active_pane);
        self.terminal_renderer
            .as_mut()
            .context("terminal renderer not initialized")?
            .draw_panes(&panes, active_pane, cursor_pane)
    }

    /// Resizes every pane's VT screen and PTY to match its styled content area.
    pub(in crate::compositor) fn resize_terminal(&mut self) -> Result<()> {
        let (cols, rows) = self.terminal_size();
        let pane_areas = self
            .multiplexer
            .as_ref()
            .map(|multiplexer| {
                multiplexer.arrange(
                    Rect::new(0, 0, cols, rows),
                    self.pane_style.shares_borders(),
                )
            })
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

    /// Converts a pane's content-cell area into Wayland logical coordinates.
    pub(super) fn pane_bounds(&self, pane_id: PaneId) -> Option<((i32, i32), Size<i32, Logical>)> {
        let multiplexer = self.multiplexer.as_ref()?;
        let output = self.output.as_ref()?;
        let output_size = self.space.output_geometry(output)?.size;
        let (cols, rows) = self.terminal_size();
        if cols == 0 || rows == 0 || output_size.w <= 0 || output_size.h <= 0 {
            return None;
        }
        let pane_area = multiplexer
            .arrange(
                Rect::new(0, 0, cols, rows),
                self.pane_style.shares_borders(),
            )
            .into_iter()
            .find_map(|(id, area)| (id == pane_id).then_some(self.pane_style.inner_area(area)))?;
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
        for window in self.space.elements().rev() {
            let Some(surface) = window
                .toplevel()
                .map(|toplevel| toplevel.wl_surface().clone())
            else {
                continue;
            };
            let Some(pane_id) = self.window_pane_id(&surface) else {
                continue;
            };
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
            let scale_behavior = if bounds.size.w > pane_size.w || bounds.size.h > pane_size.h {
                ConstrainScaleBehavior::Fit
            } else {
                ConstrainScaleBehavior::CutOff
            };

            elements.extend(constrain_as_render_elements::<
                R,
                Window,
                PaneWindowRenderElement<R>,
            >(
                window,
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

    /// Moves and resizes each application window to its assigned pane.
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
            let Some((location, size)) = self.pane_bounds(pane_id) else {
                continue;
            };
            self.space.map_element(window.clone(), location, false);
            super::xdg_shell::resize_toplevel(&window, size);
        }
        self.space.refresh();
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
            .arrange(area, self.pane_style.shares_borders())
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

        let share_border = self.pane_style.shares_borders();
        let (existing_pane_area, new_pane_area) = axis.divide(active_area, share_border);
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
        self.multiplexer
            .as_mut()
            .and_then(|multiplexer| multiplexer.split_active(pane, axis))
            .context("split active pane")?;
        self.set_app_focus(None);
        self.resize_terminal()?;
        self.request_redraw();
        Ok(())
    }
}
