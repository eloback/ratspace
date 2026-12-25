//! Fullscreen panes: the pane's windows cover the whole output and are drawn
//! above everything else while its tab is visible. Toggled by
//! ToggleFullscreen outside Space, or by an app's xdg_toplevel.set_fullscreen
//! (games ask for it).

use smithay::{
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Size},
};

use super::State;
use crate::multiplexer::PaneId;

impl State {
    /// Output-sized bounds for the fullscreen pane, when it is on screen.
    pub(super) fn fullscreen_bounds(
        &self,
        pane: PaneId,
    ) -> Option<((i32, i32), Size<i32, Logical>)> {
        if self.fullscreen_pane != Some(pane) || self.space.visible {
            return None;
        }
        if !self.multiplexer.as_ref()?.pane_is_visible(pane) {
            return None;
        }
        let output = self.output.as_ref()?;
        Some(((0, 0), self.desktop.output_geometry(output)?.size))
    }

    pub(super) fn window_is_fullscreen(&self, surface: &WlSurface) -> bool {
        self.window_pane_id(surface)
            .is_some_and(|pane| self.fullscreen_bounds(pane).is_some())
    }

    /// Sets the pane holding the active window (or the active pane) fullscreen,
    /// or back; `on` None toggles.
    pub(super) fn set_pane_fullscreen(&mut self, pane: Option<PaneId>, on: Option<bool>) {
        let Some(pane) = pane.or_else(|| {
            self.app_focus
                .as_ref()
                .and_then(|surface| self.window_pane_id(&self.app_root_surface(surface)))
                .or_else(|| self.multiplexer.as_ref().map(|mux| mux.active_pane_id()))
        }) else {
            return;
        };
        let on = on.unwrap_or(self.fullscreen_pane != Some(pane));
        let previous = self.fullscreen_pane;
        if on {
            if !self.window_panes.iter().any(|(_, id)| *id == pane) {
                return;
            }
            self.fullscreen_pane = Some(pane);
        } else if previous == Some(pane) {
            self.fullscreen_pane = None;
        } else {
            return;
        }
        for (id, state) in [(previous, false), (self.fullscreen_pane, true)] {
            let Some(id) = id else { continue };
            for window in self.desktop.elements() {
                let Some(toplevel) = window.toplevel() else {
                    continue;
                };
                if self.window_pane_id(toplevel.wl_surface()) != Some(id) {
                    continue;
                }
                toplevel.with_pending_state(|pending| {
                    if state {
                        pending.states.set(XdgState::Fullscreen);
                    } else {
                        pending.states.unset(XdgState::Fullscreen);
                    }
                });
            }
        }
        if on {
            self.terminal_visible_panes.remove(&pane);
            if let Some(mux) = self.multiplexer.as_mut() {
                mux.focus_pane(pane);
            }
            let front = self
                .window_panes
                .iter()
                .rev()
                .find_map(|(surface, id)| (*id == pane).then(|| surface.clone()));
            if let Some(surface) = front {
                let window = self
                    .desktop
                    .elements()
                    .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == &surface))
                    .cloned();
                if let Some(window) = window {
                    self.desktop.raise_element(&window, true);
                }
                self.set_app_focus(Some(surface));
            }
        }
        // Sends the new size, and the state change when the size is equal.
        self.update_window_placements();
        for window in self.desktop.elements() {
            if let Some(toplevel) = window.toplevel()
                && toplevel.is_initial_configure_sent()
            {
                toplevel.send_pending_configure();
            }
        }
        if let Err(error) = self.redraw_terminal() {
            self.stop_with_error(error.context("toggle fullscreen"));
            return;
        }
        self.request_redraw();
    }
}
