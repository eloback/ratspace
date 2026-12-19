//! Canvas camera positioning, zoom, and overview controls.

use anyhow::{Context, Result};
use std::time::Instant;

use super::super::State;
use super::{CameraAnimation, Target};

impl State {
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

    pub(in crate::compositor::state) fn focus_canvas_tab(&mut self) -> Result<()> {
        self.canvas.pending_zoom = 0.0;
        self.canvas.app_resize_deferred = false;
        let size = self
            .canvas
            .overview_font_size
            .take()
            .unwrap_or_else(|| self.terminal_renderer.as_ref().unwrap().font_size());
        self.center_canvas_pane(size);
        Ok(())
    }

    /// Follow keyboard pane navigation while the canvas is in its focused view.
    pub(in crate::compositor::state) fn follow_canvas_pane(&mut self) {
        if self.canvas.overview_font_size.is_some() {
            return;
        }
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

    pub(in crate::compositor::state) fn toggle_canvas_overview(&mut self) -> Result<()> {
        if self.canvas.transition.is_some() {
            return Ok(());
        }
        if self.canvas.overview_font_size.is_some() {
            return self.focus_canvas_tab();
        }
        self.canvas.pending_zoom = 0.0;
        self.canvas.app_resize_deferred = false;
        let Some(bounds) = self.canvas_bounds(None) else {
            return Ok(());
        };
        let size = self
            .terminal_renderer
            .as_ref()
            .context("renderer unavailable")?
            .font_size();
        self.canvas.overview_font_size = Some(size);
        let target = self.fit_canvas_bounds(bounds, size)?;
        self.terminal_renderer
            .as_mut()
            .unwrap()
            .set_canvas_font_size(size)?;
        self.animate_canvas_camera(bounds, target);
        Ok(())
    }
}
