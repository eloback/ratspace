//! Every top-level window gets its own tiled pane, as in a traditional
//! window manager. The first window of a pane fills that pane; each further
//! window without a parent (not a dialog) splits it with a placeholder
//! component (RATSPACE_WINDOW_SLOT) that only holds the place. Closing the
//! window closes its pane, and closing the pane closes the window.

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;

use super::State;
use crate::multiplexer::PaneId;

impl State {
    /// Runs on a window's first commit, once xdg_toplevel.set_parent has
    /// arrived: a dialog stays over its parent, anything else gets a pane.
    pub(super) fn place_new_window(&mut self, surface: &WlSurface) {
        let Some(index) = self.pending_window_panes.iter().position(|s| s == surface) else {
            return;
        };
        self.pending_window_panes.swap_remove(index);
        let Ok(slot) = std::env::var("RATSPACE_WINDOW_SLOT") else {
            return;
        };
        if self.space.visible {
            return;
        }
        let toplevel = self
            .desktop
            .elements()
            .filter_map(|window| window.toplevel())
            .find(|toplevel| toplevel.wl_surface() == surface)
            .cloned();
        let Some(toplevel) = toplevel else {
            return;
        };
        if toplevel.parent().is_some() || toplevel.is_initial_configure_sent() {
            return;
        }
        let Some(owner) = self.window_pane_id(surface) else {
            return;
        };
        if !self
            .window_panes
            .iter()
            .any(|(other, id)| *id == owner && other != surface)
        {
            return;
        }
        // Only within the visible tab; elsewhere the window stacks as before.
        let Some(mux) = self.multiplexer.as_mut() else {
            return;
        };
        let previous = mux.active_pane_id();
        if !mux.active_tab_pane_ids().contains(&owner) {
            return;
        }
        mux.focus_pane(owner);
        let split = self.split_active_pane(Some(crate::components::Launch {
            name: &slot,
            // Workspace scope: the slot outlives the pane it split from.
            scope: ratspace_component::workspace::Scope::Workspace,
            file: None,
        }));
        let new = self.multiplexer.as_ref().map(|mux| mux.active_pane_id());
        let Some(new) = new.filter(|new| split.is_ok() && *new != owner) else {
            if let Err(error) = split {
                eprintln!("ratspace: open window pane: {error:#}");
            }
            if let Some(mux) = self.multiplexer.as_mut() {
                mux.focus_pane(previous);
            }
            return;
        };
        if let Some(entry) = self.window_panes.iter_mut().find(|(s, _)| s == surface) {
            entry.1 = new;
        }
        self.window_slots.push((new, owner));
        self.terminal_visible_panes.remove(&new);
        self.update_window_placements();
        self.set_app_focus(Some(surface.clone()));
        if let Err(error) = self.redraw_terminal() {
            self.stop_with_error(error.context("open window pane"));
        }
        self.request_redraw();
    }

    /// Called when the last window of a pane is gone. A window pane closes;
    /// a pane that spawned window panes takes the oldest one's windows back,
    /// so Steam's main window returns once its splash screen closes.
    /// Returns true when it closed the pane itself.
    pub(super) fn window_pane_emptied(&mut self, pane: PaneId) -> bool {
        if let Some(index) = self.window_slots.iter().position(|(slot, _)| *slot == pane) {
            let (_, origin) = self.window_slots.remove(index);
            for entry in &mut self.window_slots {
                if entry.1 == pane {
                    entry.1 = origin;
                }
            }
            if self.closing_panes.contains(&pane) {
                // A requested close finishes through the usual path.
                return false;
            }
            if let Err(error) = self.finish_close_pane(pane) {
                self.stop_with_error(error.context("close window pane"));
            }
            return true;
        }
        if self.closing_panes.contains(&pane) {
            return false;
        }
        let Some(index) = self
            .window_slots
            .iter()
            .position(|(_, origin)| *origin == pane)
        else {
            return false;
        };
        let (slot, _) = self.window_slots.remove(index);
        for entry in &mut self.window_panes {
            if entry.1 == slot {
                entry.1 = pane;
            }
        }
        for entry in &mut self.window_slots {
            if entry.1 == slot {
                entry.1 = pane;
            }
        }
        if let Err(error) = self.finish_close_pane(slot) {
            self.stop_with_error(error.context("close window pane"));
            return true;
        }
        self.terminal_visible_panes.remove(&pane);
        self.update_window_placements();
        false
    }
}
