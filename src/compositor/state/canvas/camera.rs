//! Canvas camera positioning, zoom, and overview controls.

use anyhow::{Context, Result};
use std::time::Instant;

use super::super::State;
use super::{CameraAnimation, Target};

impl State {
    /// Choose a modest zoom around the active pane and its tab.
    pub(super) fn canvas_default_font(
        &mut self,
        bounds: (f64, f64, f64, f64),
        pane: (f64, f64, f64, f64),
        font: f32,
    ) -> Result<f32> {
        let x = (pane.0 + pane.2) / 2.0;
        let y = (pane.1 + pane.3) / 2.0;
        let width = (x - bounds.0).max(bounds.2 - x);
        let height = (y - bounds.1).max(bounds.3 - y);
        Ok(self
            .fit_canvas_bounds((x - width, y - height, x + width, y + height), font * 0.85)?
            .max(font * 0.75))
    }

    pub(in crate::compositor::state) fn reset_canvas_camera(&mut self) -> Result<()> {
        if self.canvas.transition.is_some() {
            return Ok(());
        }
        self.canvas.before_fullscreen = None;
        let Some(mux) = self.multiplexer.as_ref() else {
            return Ok(());
        };
        let Some(bounds) = self.canvas_bounds(Some(mux.active_tab_index())) else {
            return Ok(());
        };
        let pane = self
            .canvas
            .item(&Target::Terminal(mux.active_pane_id()))
            .map_or(bounds, |item| {
                (
                    item.x,
                    item.y,
                    item.x + f64::from(item.width),
                    item.y + f64::from(item.height),
                )
            });
        let old_font = self
            .terminal_renderer
            .as_ref()
            .context("renderer unavailable")?
            .font_size();
        let font = self.canvas_default_font(bounds, pane, self.canvas.mux_font_size)?;
        self.terminal_renderer
            .as_mut()
            .unwrap()
            .set_canvas_font_size(old_font)?;
        self.canvas.pending_zoom = 0.0;
        self.canvas.app_resize_deferred = false;
        self.animate_canvas_camera(pane, font);
        Ok(())
    }

    pub(in crate::compositor::state) fn toggle_canvas_fullscreen(&mut self) -> Result<()> {
        if self.canvas.transition.is_some() {
            return Ok(());
        }
        self.canvas.pending_zoom = 0.0;
        self.canvas.app_resize_deferred = false;
        if let Some((center, font)) = self.canvas.before_fullscreen.take() {
            self.animate_canvas_camera((center.0, center.1, center.0, center.1), font);
            return Ok(());
        }
        let Some(bounds) = self.canvas_bounds(None) else {
            return Ok(());
        };
        let (cols, rows) = self.terminal_size();
        let center = (
            self.canvas.x + f64::from(cols) / 2.0,
            self.canvas.y + f64::from(rows) / 2.0,
        );
        let current_font = self
            .terminal_renderer
            .as_ref()
            .context("renderer unavailable")?
            .font_size();
        let font = self.fit_canvas_bounds(bounds, self.canvas.mux_font_size)?;
        self.terminal_renderer
            .as_mut()
            .unwrap()
            .set_canvas_font_size(current_font)?;
        self.canvas.before_fullscreen = Some((center, current_font));
        self.animate_canvas_camera(bounds, font);
        Ok(())
    }

    /// Choose a font size that fits the bounds, allowing for rounded cell metrics.
    pub(super) fn fit_canvas_bounds(
        &mut self,
        bounds: (f64, f64, f64, f64),
        size: f32,
    ) -> Result<f32> {
        let renderer = self
            .terminal_renderer
            .as_mut()
            .context("renderer unavailable")?;
        renderer.set_canvas_font_size(size)?;
        let (cols, rows) = renderer.cell_size();
        let width = (bounds.2 - bounds.0 + 4.0).max(1.0);
        let height = (bounds.3 - bounds.1 + 4.0).max(1.0);
        let scale = (f64::from(cols) / width)
            .min(f64::from(rows) / height)
            .min(1.0);
        let mut target = if scale < 1.0 {
            (size * scale as f32 - 0.5).max(3.0)
        } else {
            size
        };
        renderer.set_canvas_font_size(target)?;
        loop {
            let (cols, rows) = renderer.cell_size();
            if (f64::from(cols) >= width && f64::from(rows) >= height) || target <= 3.0 {
                break;
            }
            target = (target - 0.5).max(3.0);
            renderer.set_canvas_font_size(target)?;
        }
        Ok(target)
    }

    pub(in crate::compositor::state) fn cancel_canvas_camera(&mut self) {
        if self.canvas.camera_animation.take().is_some() {
            self.canvas.app_resize_deferred = true;
            self.canvas.last_zoom_input = Some(Instant::now());
        }
    }

    fn canvas_bounds(&self, tab: Option<usize>) -> Option<(f64, f64, f64, f64)> {
        let mux = self.multiplexer.as_ref()?;
        self.canvas
            .items
            .iter()
            .filter_map(|item| {
                let Target::Terminal(id) = item.target else {
                    return None;
                };
                if tab.is_some_and(|tab| mux.tab_for_pane(id) != Some(tab)) {
                    return None;
                }
                Some((
                    item.x,
                    item.y,
                    item.x + f64::from(item.width),
                    item.y + f64::from(item.height),
                ))
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
    }

    fn animate_canvas_camera(&mut self, bounds: (f64, f64, f64, f64), font: f32) {
        let (cols, rows) = self.terminal_size();
        let from_center = (
            self.canvas.x + f64::from(cols) / 2.0,
            self.canvas.y + f64::from(rows) / 2.0,
        );
        let to_center = ((bounds.0 + bounds.2) / 2.0, (bounds.1 + bounds.3) / 2.0);
        let from_font = self.terminal_renderer.as_ref().unwrap().font_size();
        self.canvas.camera_animation = Some(CameraAnimation {
            start: Instant::now(),
            from_center,
            to_center,
            from_font,
            to_font: font,
        });
        self.request_redraw();
    }

    /// Follow keyboard pane navigation.
    pub(in crate::compositor::state) fn follow_canvas_pane(&mut self) {
        let size = self.canvas.camera_animation.as_ref().map_or_else(
            || self.terminal_renderer.as_ref().unwrap().font_size(),
            |animation| animation.to_font,
        );
        self.center_canvas_pane(size);
    }

    fn center_canvas_pane(&mut self, size: f32) {
        let selected = self.canvas.selected.as_ref().or(self.canvas.focus.as_ref());
        let item = selected
            .and_then(|target| self.canvas.item(target))
            .or_else(|| {
                self.multiplexer
                    .as_ref()
                    .and_then(|mux| self.canvas.item(&Target::Terminal(mux.active_pane_id())))
            });
        if let Some(item) = item {
            let bounds = (
                item.x,
                item.y,
                item.x + f64::from(item.width),
                item.y + f64::from(item.height),
            );
            self.animate_canvas_camera(bounds, size);
        }
    }

    pub(in crate::compositor::state) fn pan_canvas_tab(&mut self) {
        if let Some(bounds) =
            self.canvas_bounds(self.multiplexer.as_ref().map(|mux| mux.active_tab_index()))
        {
            let font = self.terminal_renderer.as_ref().unwrap().font_size();
            self.animate_canvas_camera(bounds, font);
        }
    }
}
