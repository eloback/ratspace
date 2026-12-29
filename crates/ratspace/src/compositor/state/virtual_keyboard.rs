//! Virtual keyboards (zwp_virtual_keyboard_v1), so tools such as wtype can type
//! into the focused window.

use super::State;
use smithay::{
    delegate_virtual_keyboard_manager, reexports::wayland_server::DisplayHandle,
    wayland::virtual_keyboard::VirtualKeyboardManagerState,
};

/// Registers the global; it stays for the display lifetime.
pub(super) fn init(display: &DisplayHandle) {
    let _ = VirtualKeyboardManagerState::new::<State, _>(display, |_| true);
}

delegate_virtual_keyboard_manager!(State);
