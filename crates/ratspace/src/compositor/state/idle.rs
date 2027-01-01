//! Visible apps, such as a video player, can hold off the viewer's idle lock
//! (idle-inhibit-unstable-v1). The lock itself stays with the viewer.
use super::State;
use smithay::{
    delegate_idle_inhibit,
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    wayland::idle_inhibit::IdleInhibitHandler,
};

delegate_idle_inhibit!(State);

impl IdleInhibitHandler for State {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.push(surface);
        self.refresh_idle_inhibit();
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        // A surface can have several inhibitors. Each one counts.
        if let Some(i) = self.idle_inhibitors.iter().position(|s| *s == surface) {
            self.idle_inhibitors.swap_remove(i);
        }
        self.refresh_idle_inhibit();
    }
}

impl State {
    /// Runs for every frame too, since any change in visibility draws one.
    pub(super) fn refresh_idle_inhibit(&mut self) {
        // Everything counts as visible while it moves. Wait for the result.
        if self.space.transition.is_some() || self.tab_transition.is_some() {
            return;
        }
        self.idle_inhibitors.retain(Resource::is_alive);
        let inhibited = self.output.as_ref().is_some_and(|output| {
            self.idle_inhibitors.iter().any(|surface| {
                let root = self.app_root_surface(surface);
                self.window_pane_id(&root).is_some() && self.window_needs_frame(&root, output)
            })
        });
        self.report_idle_inhibit(inhibited);
    }
}
