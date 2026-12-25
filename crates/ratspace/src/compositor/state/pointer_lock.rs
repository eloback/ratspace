//! Relative pointer motion and pointer locks (zwp_relative_pointer_v1,
//! zwp_pointer_constraints_v1), which games and Xwayland use to capture the
//! mouse. Without them a game only sees absolute motion that stops at the
//! window edge.

use super::State;
use smithay::{
    delegate_pointer_constraints, delegate_relative_pointer,
    input::pointer::{PointerHandle, RelativeMotionEvent},
    reexports::wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    utils::{Logical, Point},
    wayland::{
        pointer_constraints::{
            PointerConstraint, PointerConstraintsHandler, PointerConstraintsState,
            with_pointer_constraint,
        },
        relative_pointer::RelativePointerManagerState,
    },
};

/// Registers both globals; they stay for the display lifetime.
pub(super) fn init(display: &DisplayHandle) {
    let _ = RelativePointerManagerState::new::<State>(display);
    let _ = PointerConstraintsState::new::<State>(display);
}

impl PointerConstraintsHandler for State {
    // relative_pointer_motion activates a constraint on the next motion.
    fn new_constraint(&mut self, _surface: &WlSurface, _pointer: &PointerHandle<Self>) {}

    fn cursor_position_hint(
        &mut self,
        _surface: &WlSurface,
        _pointer: &PointerHandle<Self>,
        _location: Point<f64, Logical>,
    ) {
    }
}

delegate_pointer_constraints!(State);
delegate_relative_pointer!(State);

/// The constraint on the surface under the pointer.
pub(super) enum PointerLock {
    None,
    /// The cursor stays where it is; the client only reads relative motion.
    Locked,
    /// The cursor moves but may not leave this surface.
    Confined(WlSurface),
}

impl State {
    /// Sends relative motion to the surface under the pointer, activating its
    /// constraint if it has one, and reports that constraint.
    pub(super) fn relative_pointer_motion(
        &mut self,
        delta: Point<f64, Logical>,
        delta_unaccel: Point<f64, Logical>,
        utime: u64,
    ) -> PointerLock {
        let pointer = self.seat.get_pointer().expect("pointer was created");
        let Some(surface) = pointer.current_focus() else {
            return PointerLock::None;
        };
        let lock = with_pointer_constraint(&surface, &pointer, |constraint| {
            let Some(constraint) = constraint else {
                return PointerLock::None;
            };
            if !constraint.is_active() {
                constraint.activate();
            }
            match &*constraint {
                PointerConstraint::Locked(_) => PointerLock::Locked,
                PointerConstraint::Confined(_) => PointerLock::Confined(surface.clone()),
            }
        });
        let location = pointer.current_location();
        pointer.relative_motion(
            self,
            Some((surface, location)),
            &RelativeMotionEvent {
                delta,
                delta_unaccel,
                utime,
            },
        );
        if matches!(lock, PointerLock::Locked) {
            pointer.frame(self);
        }
        lock
    }

    /// Keeps a confined cursor on its surface: moves as far as it can along
    /// each axis, or stays put.
    pub(super) fn confine_point(
        &self,
        surface: &WlSurface,
        from: (f64, f64),
        to: Point<f64, Logical>,
    ) -> Point<f64, Logical> {
        let inside = |point: (f64, f64)| {
            self.surface_at_pointer(point)
                .is_some_and(|(under, _)| &under == surface)
        };
        [(to.x, to.y), (to.x, from.1), (from.0, to.y)]
            .into_iter()
            .find(|point| inside(*point))
            .unwrap_or(from)
            .into()
    }
}
