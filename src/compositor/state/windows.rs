//! Rendering and placement of Wayland application windows.

use super::State;
use crate::multiplexer::PaneId;
use anyhow::{Context, Result};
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
    utils::{Logical, Point, Rectangle, Scale},
};

/// App surface elements scaled and clipped to their assigned pane.
pub(crate) type PaneWindowRenderElement<R> = CropRenderElement<
    CropRenderElement<RelocateRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<R>>>>,
>;

impl State {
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
            if self.canvas.visible {
                let rank = window
                    .toplevel()
                    .and_then(|t| {
                        self.canvas.items.iter().position(|item| {
                            item.target == super::canvas::Target::App(t.wl_surface().clone())
                        })
                    })
                    .unwrap_or(0);
                return usize::MAX - rank;
            }
            let is_floating = window
                .toplevel()
                .and_then(|toplevel| self.window_pane_id(toplevel.wl_surface()))
                .is_some_and(|pane| {
                    self.multiplexer
                        .as_ref()
                        .is_some_and(|multiplexer| multiplexer.pane_is_floating(pane))
                });
            usize::from(!is_floating)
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
            if self.canvas.visible
                && self.canvas.focus == Some(super::canvas::Target::Terminal(pane_id))
            {
                continue;
            }
            if !self.canvas.visible
                && !self
                    .multiplexer
                    .as_ref()
                    .is_some_and(|multiplexer| multiplexer.pane_is_visible(pane_id))
            {
                continue;
            }
            let bounds_for_view = if self.canvas.visible {
                self.canvas_app_bounds(&surface)
            } else {
                self.pane_bounds(pane_id)
            };
            let Some((pane_location, pane_size)) = bounds_for_view else {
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

            let mut visible = vec![constrain];
            if self.canvas.visible {
                let app_index = self
                    .canvas
                    .items
                    .iter()
                    .position(|item| item.target == super::canvas::Target::App(surface.clone()))
                    .unwrap_or(self.canvas.items.len());
                let (cell_w, cell_h) = self
                    .terminal_renderer
                    .as_ref()
                    .map_or((1, 1), |r| r.cell_pixel_size());
                for item in self.canvas.items.iter().skip(app_index.saturating_add(1)) {
                    let super::canvas::Target::Terminal(id) = item.target else {
                        continue;
                    };
                    // Terminals replaced by an app do not cover anything themselves.
                    if self.canvas.focus != Some(super::canvas::Target::Terminal(id))
                        && self.window_panes.iter().any(|(_, pane)| *pane == id)
                    {
                        continue;
                    }
                    let (x, y, width, height) = self.canvas.geometry(item);
                    let rect = Rectangle::new(
                        (
                            ((x.floor() - self.canvas.x.floor()) * cell_w as f64) as i32,
                            ((y.floor() - self.canvas.y.floor()) * cell_h as f64) as i32,
                        )
                            .into(),
                        (
                            (usize::from(width) * cell_w) as i32,
                            (usize::from(height) * cell_h) as i32,
                        )
                            .into(),
                    );
                    visible = Rectangle::subtract_rects_many_in_place(visible, [rect]);
                    if visible.is_empty() {
                        break;
                    }
                }
            }
            for region in visible {
                let app_elements = constrain_as_render_elements::<
                    R,
                    Window,
                    CropRenderElement<
                        RelocateRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<R>>>,
                    >,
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
                );
                elements.extend(
                    app_elements.into_iter().filter_map(|element| {
                        CropRenderElement::from_element(element, scale, region)
                    }),
                );
            }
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
    pub(super) fn update_window_placements(&mut self) {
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

    pub(super) fn update_canvas_placements(&mut self, resize_apps: bool) -> Result<()> {
        if resize_apps {
            for item in &self.canvas.items {
                let super::canvas::Target::Terminal(id) = item.target else {
                    continue;
                };
                let (cols, rows) = (
                    item.width.saturating_sub(2).max(1),
                    item.height.saturating_sub(2).max(1),
                );
                if let Some(pane) = self.multiplexer.as_mut().and_then(|mux| mux.pane_mut(id)) {
                    let window = pane.terminal().screen().window();
                    if window.cols() != cols || window.rows() != rows {
                        pane.resize(cols, rows)?;
                    }
                }
            }
        }
        let windows: Vec<_> = self.space.elements().cloned().collect();
        let mut moved = false;
        for window in windows {
            let Some(surface) = window.toplevel().map(|t| t.wl_surface().clone()) else {
                continue;
            };
            if let Some((location, size)) = self.canvas_app_bounds(&surface) {
                if self.space.element_location(&window) != Some(location.into()) {
                    self.space.map_element(window.clone(), location, false);
                    moved = true;
                }
                if resize_apps {
                    super::xdg_shell::resize_toplevel(&window, size);
                }
            }
        }
        if moved {
            self.space.refresh();
        }
        if self.terminal_renderer.is_some() {
            self.redraw_terminal()?;
        }
        if resize_apps {
            self.display_handle
                .flush_clients()
                .context("flush canvas clients")?;
        }
        Ok(())
    }
}
