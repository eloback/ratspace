//! Relative pointer motion and pointer constraints (zwp_relative_pointer_v1,
//! zwp_pointer_constraints_v1), which games and Xwayland use to capture the
//! mouse. Without them a game only sees motion that stops at the screen edge.
//!
//! The viewer draws the cursor and reports where it is, so the session tells
//! it which part of the output the cursor may move in.
//!
//! Kept simple: a constraint covers the whole window rather than the region an
//! app asked for, and the cursor stays where it was when a lock ends. Viewers in
//! a window only report positions, so capturing needs a TTY viewer.

use super::State;
use crate::session::wire::Motion;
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

/// Normalized output coordinates: left, top, right, bottom.
pub(super) type Area = [f64; 4];

/// Registers both globals. They stay for the display lifetime.
pub(super) fn init(display: &DisplayHandle) {
    let _ = RelativePointerManagerState::new::<State>(display);
    let _ = PointerConstraintsState::new::<State>(display);
}

impl PointerConstraintsHandler for State {
    // The next motion activates a constraint.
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

pub(super) fn clamp([x, y]: [f64; 2], [left, top, right, bottom]: Area) -> [f64; 2] {
    [x.max(left).min(right), y.max(top).min(bottom)]
}

impl State {
    /// Sends relative motion to the app under the pointer and applies its
    /// constraint. Returns the area the cursor must stay in. An empty area
    /// means the pointer is locked in place.
    pub(super) fn constrain_pointer(&mut self, motion: &mut Motion) -> Option<Area> {
        // The desktop's own drags and Space move the cursor freely. A game keeps
        // no hold on the mouse behind a screen locker.
        if self.locked()
            || self.resize_drag.is_some()
            || self.dragged_pane.is_some()
            || (self.space.visible && self.fullscreen.is_none())
        {
            return None;
        }
        let [dx, dy, raw_dx, raw_dy] = motion.delta?;
        let pointer = self.seat.get_pointer().expect("pointer was created");
        let surface = pointer.current_focus()?;
        // Another tab, pane or menu may have covered the app without a motion.
        let (under, _) = self.surface_at_pointer(self.pointer_location?)?;
        if under != surface {
            return None;
        }
        // Without the keyboard, a game would hold the mouse while you type in
        // another pane.
        let keyboard = self.seat.get_keyboard().expect("keyboard was created");
        let root = self.app_root_surface(&surface);
        let focused = keyboard
            .current_focus()
            .is_some_and(|focus| self.app_root_surface(&focus) == root);
        let locked = with_pointer_constraint(&surface, &pointer, |constraint| {
            let constraint = constraint?;
            if !focused {
                if constraint.is_active() {
                    constraint.deactivate();
                }
                return None;
            }
            if !constraint.is_active() {
                constraint.activate();
            }
            Some(matches!(&*constraint, PointerConstraint::Locked(_)))
        });
        let location = pointer.current_location();
        pointer.relative_motion(
            self,
            Some((surface.clone(), location)),
            &RelativeMotionEvent {
                delta: (dx, dy).into(),
                delta_unaccel: (raw_dx, raw_dy).into(),
                utime: motion.time,
            },
        );
        pointer.frame(self);

        let output = self.output.as_ref()?;
        let size = self.output_geometry_size(output)?.to_f64();
        let area = if locked? {
            let (x, y) = self.pointer_location?;
            [x, y, x, y]
        } else {
            let window = self
                .desktop
                .elements()
                .find(|w| w.toplevel().is_some_and(|t| *t.wl_surface() == root))?;
            // Stop inside the last pixel, which still belongs to the window.
            let (left, top, right, bottom) = self.window_mapping(window)?.edges();
            [left, top, right - 1.0, bottom - 1.0]
        };
        let area = [
            area[0] / size.w,
            area[1] / size.h,
            area[2] / size.w,
            area[3] / size.h,
        ];
        motion.data = clamp(motion.data, area);
        Some(area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_area_holds_the_cursor_and_a_window_stops_it_at_its_edges() {
        assert_eq!(clamp([0.9, 0.1], [0.4, 0.5, 0.4, 0.5]), [0.4, 0.5]);
        let window = [0.25, 0.0, 0.5, 1.0];
        assert_eq!(clamp([0.9, 0.3], window), [0.5, 0.3]);
        assert_eq!(clamp([0.3, 0.3], window), [0.3, 0.3]);
    }
}
