//! Report inactivity to clients such as swayidle (ext-idle-notify-v1), unless a
//! visible app keeps the display awake (idle-inhibit-unstable-v1).
use super::State;
use smithay::{
    delegate_idle_inhibit, delegate_idle_notify,
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    wayland::{
        idle_inhibit::IdleInhibitHandler,
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
    },
};

delegate_idle_notify!(State);
delegate_idle_inhibit!(State);

impl IdleNotifierHandler for State {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.idle_notifier
    }
}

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
    /// Input from the person at the display. Remote streams and the API don't
    /// count, so working from elsewhere never keeps this display unlocked.
    pub(super) fn user_activity(&mut self) -> anyhow::Result<()> {
        self.idle_notifier.notify_activity(&self.seat);
        self.set_output_power(true)
    }

    /// Nobody can be idle at a detached session. It must not lock itself or
    /// suspend the machine while another session is in use.
    pub(super) fn refresh_idle_inhibit(&mut self) {
        self.idle_inhibitors.retain(Resource::is_alive);
        let inhibited = self.detached()
            || self.output.as_ref().is_some_and(|output| {
                self.idle_inhibitors.iter().any(|surface| {
                    let root = self.app_root_surface(surface);
                    self.window_pane_id(&root).is_some() && self.window_needs_frame(&root, output)
                })
            });
        self.idle_notifier.set_is_inhibited(inhibited);
    }
}
