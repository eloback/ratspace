//! Virtual keyboards (zwp_virtual_keyboard_v1), which wtype uses to type
//! into the focused window: pass-menu's Fill types logins this way.

use super::State;
use smithay::{
    delegate_virtual_keyboard_manager, reexports::wayland_server::DisplayHandle,
    wayland::virtual_keyboard::VirtualKeyboardManagerState,
};

/// Registers the global; it stays for the display lifetime.
pub(super) fn init(display: &DisplayHandle) {
    let _ = VirtualKeyboardManagerState::new::<State, _>(
        display,
        super::launch::local_clients_only(display),
    );
}

delegate_virtual_keyboard_manager!(State);
