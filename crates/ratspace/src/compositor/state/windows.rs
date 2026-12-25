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
    utils::{Logical, Physical, Point, Rectangle, Scale, Size},
};

/// App surface elements scaled and clipped to their assigned pane.
pub(crate) type PaneWindowRenderElement<R> = CropRenderElement<
    CropRenderElement<RelocateRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<R>>>>,
>;

/// Drawing and hit testing must use the same origin and buffer scale.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowFit {
    Center,
    TopLeft,
    Native,
}

impl WindowFit {
    fn alignment(self) -> ConstrainAlign {
        match self {
            Self::Center => ConstrainAlign::CENTER,
            Self::TopLeft | Self::Native => ConstrainAlign::TOP_LEFT,
        }
    }

    fn behavior(self) -> ConstrainScaleBehavior {
        match self {
            Self::Center | Self::TopLeft => ConstrainScaleBehavior::Fit,
            Self::Native => ConstrainScaleBehavior::CutOff,
        }
    }
}

/// Maps a window's XDG geometry to its assigned pane, preserving aspect ratio.
pub(super) struct WindowMapping {
    bounds: Rectangle<i32, Logical>,
    scale: f64,
    origin: Point<f64, Logical>,
}

impl WindowMapping {
    fn new(
        geometry: Rectangle<i32, Logical>,
        location: (i32, i32),
        size: Size<i32, Logical>,
        output_scale: f64,
        fit: WindowFit,
    ) -> Option<Self> {
        if geometry.size.w <= 0 || geometry.size.h <= 0 || size.w <= 0 || size.h <= 0 {
            return None;
        }
        // Match Smithay's physical-pixel rounding in constrain_render_elements.
        let reference: Rectangle<i32, Physical> = geometry.to_physical_precise_round(output_scale);
        let target_size: Size<i32, Physical> = size.to_physical_precise_round(output_scale);
        if reference.size.w <= 0 || reference.size.h <= 0 {
            return None;
        }
        let scale = if fit == WindowFit::Native {
            1.0
        } else {
            (f64::from(target_size.w) / f64::from(reference.size.w))
                .min(f64::from(target_size.h) / f64::from(reference.size.h))
        };
        if scale <= 0.0 {
            return None;
        }
        let origin: Point<i32, Physical> = (Point::<i32, Logical>::from(location) - geometry.loc)
            .to_physical_precise_round(output_scale);
        let offset = |start, length, target| {
            let mut offset = f64::from(start) * (1.0 - scale);
            if fit == WindowFit::Center {
                offset += (f64::from(target) - f64::from(length) * scale) / 2.0;
            }
            offset.round()
        };
        let offset_x = offset(reference.loc.x, reference.size.w, target_size.w);
        let offset_y = offset(reference.loc.y, reference.size.h, target_size.h);
        Some(Self {
            bounds: Rectangle::new(location.into(), size),
            scale,
            origin: (
                (f64::from(origin.x) + offset_x) / output_scale,
                (f64::from(origin.y) + offset_y) / output_scale,
            )
                .into(),
        })
    }

    pub(super) fn contains(&self, point: Point<f64, Logical>) -> bool {
        point.x >= f64::from(self.bounds.loc.x)
            && point.y >= f64::from(self.bounds.loc.y)
            && point.x < f64::from(self.bounds.loc.x + self.bounds.size.w)
            && point.y < f64::from(self.bounds.loc.y + self.bounds.size.h)
    }

    pub(super) fn window_point(&self, point: Point<f64, Logical>) -> Point<f64, Logical> {
        (
            (point.x - self.origin.x) / self.scale,
            (point.y - self.origin.y) / self.scale,
        )
            .into()
    }
}

impl State {
    fn window_fit(
        &self,
        surface: &WlSurface,
        previous_tab: bool,
        geometry: Size<i32, Logical>,
        size: Size<i32, Logical>,
    ) -> WindowFit {
        if previous_tab || !self.space.visible {
            WindowFit::Center
        } else if geometry != size
            && self.space.transition.is_none()
            && super::xdg_shell::clip_during_resize(
                surface,
                geometry,
                self.pane_mode == Some(super::PaneMode::Resize),
            )
        {
            WindowFit::Native
        } else {
            WindowFit::TopLeft
        }
    }

    pub(super) fn window_mapping(&self, window: &Window) -> Option<WindowMapping> {
        let surface = window.toplevel()?.wl_surface();
        let (location, size) = if self.space.visible {
            self.space_app_bounds(surface)?
        } else {
            self.pane_bounds(self.window_pane_id(surface)?)?
        };
        let scale = self.output.as_ref()?.current_scale().fractional_scale();
        let geometry = window.geometry();
        WindowMapping::new(
            geometry,
            location,
            size,
            scale,
            self.window_fit(surface, false, geometry.size, size),
        )
    }

    /// Renders each app and its popups contained within its assigned pane.
    pub(crate) fn render_window_elements<R>(
        &self,
        renderer: &mut R,
        output_scale: f64,
        previous_tab: bool,
    ) -> Vec<PaneWindowRenderElement<R>>
    where
        R: Renderer + ImportAll,
        R::TextureId: Clone + 'static,
        Window: AsRenderElements<R, RenderElement = WaylandSurfaceRenderElement<R>>,
    {
        let scale = Scale::from(output_scale);
        let mut elements = Vec::new();
        let mut windows: Vec<_> = self.desktop.elements().rev().cloned().collect();
        windows.sort_by_key(|window| {
            if previous_tab {
                let floating = window.toplevel().is_some_and(|toplevel| {
                    self.tab_transition.as_ref().is_some_and(|tab| {
                        tab.windows.iter().any(|(surface, _, floating)| {
                            surface == toplevel.wl_surface() && *floating
                        })
                    })
                });
                return usize::from(!floating);
            }
            if self.space.visible {
                let rank = window
                    .toplevel()
                    .and_then(|t| {
                        self.space.items.iter().position(|item| {
                            item.target == super::space::Target::App(t.wl_surface().clone())
                        })
                    })
                    .unwrap_or(0);
                return usize::MAX - rank;
            }
            // Front first: a fullscreen window, then floating, then tiled.
            if window
                .toplevel()
                .is_some_and(|toplevel| self.window_is_fullscreen(toplevel.wl_surface()))
            {
                return 0;
            }
            let is_floating = window
                .toplevel()
                .and_then(|toplevel| self.window_pane_id(toplevel.wl_surface()))
                .is_some_and(|pane| {
                    self.multiplexer
                        .as_ref()
                        .is_some_and(|multiplexer| multiplexer.pane_is_floating(pane))
                });
            1 + usize::from(!is_floating)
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
            let window_fade = (!previous_tab)
                .then(|| self.window_fade.as_ref())
                .flatten()
                .filter(|animation| animation.surface == surface)
                .map(|animation| 1.0 - animation.amount());
            if !previous_tab
                && self.terminal_visible_panes.contains(&pane_id)
                && window_fade.is_none()
            {
                continue;
            }
            if !previous_tab
                && !self.space.visible
                && !self
                    .multiplexer
                    .as_ref()
                    .is_some_and(|multiplexer| multiplexer.pane_is_visible(pane_id))
            {
                continue;
            }
            let bounds_for_view = if previous_tab {
                self.tab_transition.as_ref().and_then(|tab| {
                    tab.windows.iter().find_map(|(old_surface, bounds, _)| {
                        (old_surface == &surface).then_some(*bounds)
                    })
                })
            } else if self.space.visible {
                self.space_app_bounds(&surface)
            } else {
                self.pane_bounds(pane_id)
            };
            let Some((pane_location, pane_size)) = bounds_for_view else {
                continue;
            };
            let bounds = window.geometry();
            if bounds.size.w <= 0 || bounds.size.h <= 0 || pane_size.w <= 0 || pane_size.h <= 0 {
                continue;
            }

            let pane_location = Point::<i32, Logical>::from(pane_location);
            let pane_location_physical = pane_location.to_physical_precise_round(scale);
            let pane_size_physical = pane_size.to_physical_precise_round(scale);
            let constrain = Rectangle::new(pane_location_physical, pane_size_physical);
            // XDG geometry excludes client shadows and represents the size
            // configured for the window. Popups remain part of the surface tree.
            let reference = bounds.to_physical_precise_round(scale);
            let render_location = (pane_location - bounds.loc).to_physical_precise_round(scale);
            let fit = self.window_fit(&surface, previous_tab, bounds.size, pane_size);

            let mut visible = vec![constrain];
            if !previous_tab && self.space.visible {
                let app_index = self
                    .space
                    .items
                    .iter()
                    .position(|item| item.target == super::space::Target::App(surface.clone()))
                    .unwrap_or(self.space.items.len());
                let (cell_w, cell_h) = self
                    .terminal_renderer
                    .as_ref()
                    .map_or((1, 1), |r| r.cell_pixel_size());
                for item in self.space.items.iter().skip(app_index.saturating_add(1)) {
                    let super::space::Target::Terminal(id) = item.target else {
                        continue;
                    };
                    // The transitioning pane is behind its fading app.
                    if window_fade.is_some()
                        && self
                            .window_fade
                            .as_ref()
                            .is_some_and(|animation| animation.pane == id)
                    {
                        continue;
                    }
                    // Terminals replaced by an app do not cover anything themselves.
                    if !self.terminal_visible_panes.contains(&id)
                        && self.window_panes.iter().any(|(_, pane)| *pane == id)
                    {
                        continue;
                    }
                    let (x, y, width, height) = self.space.geometry(item);
                    let rect = Rectangle::new(
                        (
                            ((x.floor() - self.space.x.floor()) * cell_w as f64) as i32,
                            ((y.floor() - self.space.y.floor()) * cell_h as f64) as i32,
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
                    window_fade.unwrap_or(1.0),
                    constrain,
                    reference,
                    fit.behavior(),
                    fit.alignment(),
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
        self.sync_fullscreen_state();
        let windows: Vec<_> = self.desktop.elements().cloned().collect();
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
            self.desktop.map_element(window.clone(), location, false);
            super::xdg_shell::resize_toplevel(&window, size, false);
        }
        self.desktop.refresh();
    }

    pub(super) fn update_space_placements(&mut self, resize_apps: bool) -> Result<()> {
        if resize_apps {
            for item in &self.space.items {
                let super::space::Target::Terminal(id) = item.target else {
                    continue;
                };
                let (_, _, cols, rows) = self.pane_style.space_content(item.width, item.height);
                if let Some(pane) = self.multiplexer.as_mut().and_then(|mux| mux.pane_mut(id)) {
                    pane.fit(cols, rows, self.space.text_scale())?;
                }
            }
        }
        let windows: Vec<_> = self.desktop.elements().cloned().collect();
        let mut moved = false;
        for window in windows {
            let Some(surface) = window.toplevel().map(|t| t.wl_surface().clone()) else {
                continue;
            };
            if let Some((location, size)) = self.space_app_bounds(&surface) {
                if self.desktop.element_location(&window) != Some(location.into()) {
                    self.desktop.map_element(window.clone(), location, false);
                    moved = true;
                }
                if resize_apps {
                    let resizing = self.space.resizing_app() == Some(&surface);
                    super::xdg_shell::resize_toplevel(&window, size, resizing);
                }
            }
        }
        if moved {
            self.desktop.refresh();
        }
        if self.terminal_renderer.is_some() {
            self.redraw_terminal()?;
        }
        if resize_apps {
            self.display_handle
                .flush_clients()
                .context("flush space clients")?;
        }
        Ok(())
    }
}
