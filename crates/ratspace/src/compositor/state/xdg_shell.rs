use smithay::{
    desktop::{Space, Window},
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Size},
    wayland::{
        compositor::with_states,
        shell::xdg::{XdgToplevelSurfaceData, XdgToplevelSurfaceRoleAttributes},
    },
};

fn window_for_surface<'a>(space: &'a Space<Window>, surface: &WlSurface) -> Option<&'a Window> {
    space.elements().find(|window| {
        window
            .toplevel()
            .is_some_and(|toplevel| toplevel.wl_surface() == surface)
    })
}

pub(super) fn resize_interactive(
    space: &Space<Window>,
    surface: &WlSurface,
    size: Size<i32, Logical>,
) {
    if let Some(window) = window_for_surface(space, surface) {
        resize_toplevel(window, size, true);
    }
}

/// Sends the initial XDG configure or catches up with an active resize.
pub(super) fn handle_commit(
    space: &Space<Window>,
    surface: &WlSurface,
    pane_size: Option<Size<i32, Logical>>,
    resizing: bool,
) {
    let Some(window) = window_for_surface(space, surface) else {
        return;
    };

    let Some(toplevel) = window.toplevel() else {
        return;
    };
    if !toplevel.is_initial_configure_sent() {
        let size = pane_size.or_else(|| {
            space
                .outputs()
                .next()
                .and_then(|output| space.output_geometry(output))
                .map(|geometry| geometry.size)
        });
        toplevel.with_pending_state(|state| state.size = size);
        toplevel.send_configure();
    } else if resizing && let Some(size) = pane_size {
        // The pointer may have moved again while this client was drawing.
        resize_toplevel(window, size, true);
    }
}

/// Requests a new size for a mapped window after its pane geometry changes.
pub(super) fn resize_toplevel(window: &Window, size: Size<i32, Logical>, resizing: bool) {
    let Some(toplevel) = window.toplevel() else {
        return;
    };
    if !toplevel.is_initial_configure_sent() {
        return;
    }

    // Keep at most one interactive resize in flight. Always send the final
    // size on release, even if the last interactive frame hasn't arrived.
    if resizing && with_toplevel_state(toplevel.wl_surface(), resize_pending) {
        return;
    }
    toplevel.with_pending_state(|state| {
        state.size = Some(size);
        if resizing {
            state.states.set(XdgState::Resizing);
        } else {
            state.states.unset(XdgState::Resizing);
        }
    });
    toplevel.send_pending_configure();
}

fn resize_pending(data: &XdgToplevelSurfaceRoleAttributes) -> bool {
    (data.current_serial != data.configure_serial || !data.pending_configures().is_empty())
        && (data.current.states.contains(XdgState::Resizing)
            || data
                .last_acked
                .as_ref()
                .is_some_and(|state| state.states.contains(XdgState::Resizing))
            || data
                .pending_configures()
                .iter()
                .any(|c| c.state.states.contains(XdgState::Resizing)))
}

/// Only clip a matching native buffer. Clients that enforce a minimum size
/// still need to fit inside the pane, even while the corner is grabbed.
pub(super) fn clip_during_resize(
    surface: &WlSurface,
    geometry: Size<i32, Logical>,
    keyboard_resize: bool,
) -> bool {
    with_toplevel_state(surface, |data| {
        data.current.size == Some(geometry) && (keyboard_resize || resize_pending(data))
    })
}

fn with_toplevel_state(
    surface: &WlSurface,
    f: impl FnOnce(&XdgToplevelSurfaceRoleAttributes) -> bool,
) -> bool {
    with_states(surface, |states| {
        let data = states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .expect("XDG toplevel surface state")
            .lock()
            .expect("XDG toplevel surface state lock");
        f(&data)
    })
}
