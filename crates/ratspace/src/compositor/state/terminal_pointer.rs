//! Mouse and touchpad input for terminal panes.
use super::{State, space::Target};
use crate::multiplexer::PaneId;
use fux_vt::keys::{
    Modifiers,
    mouse::{MouseAction, MouseButton, MouseEvent, ScrollLines},
};

impl State {
    fn terminal_pointer_position(&self, location: (f64, f64)) -> Option<(PaneId, u16, u16)> {
        if self.surface_at_pointer(location).is_some() {
            return None;
        }
        if self.space.visible {
            let Target::Terminal(id) = self.space.focus.as_ref()? else {
                return None;
            };
            let item = self.space.item(&Target::Terminal(*id))?;
            let (x, y, width, height) = self.space.geometry(item);
            let (inset_x, inset_y, content_width, content_height) =
                self.pane_style.space_content(width, height);
            let (px, py) = self.space_point(location);
            let col = px.floor() - x.floor() - f64::from(inset_x);
            let row = py.floor() - y.floor() - f64::from(inset_y);
            if col < 0.0
                || row < 0.0
                || col >= f64::from(content_width)
                || row >= f64::from(content_height)
            {
                return None;
            }
            return Some((*id, row as u16, col as u16));
        }
        let output = self.output.as_ref()?;
        let size = self.desktop.output_geometry(output)?.size;
        if size.w <= 0 || size.h <= 0 {
            return None;
        }
        let (cols, rows) = self.terminal_size();
        let col = (location.0 / f64::from(size.w) * f64::from(cols)).floor() as u16;
        let row = (location.1 / f64::from(size.h) * f64::from(rows)).floor() as u16;
        self.pane_arrangement()
            .into_iter()
            .rev()
            .find_map(|(id, area)| {
                let area = self.pane_style.inner_area(area);
                (col >= area.x && row >= area.y && col < area.right() && row < area.bottom())
                    .then_some((id, row.saturating_sub(area.y), col.saturating_sub(area.x)))
            })
    }
    fn terminal_mouse_event(
        &mut self,
        id: PaneId,
        row: u16,
        col: u16,
        action: MouseAction,
    ) -> bool {
        let modifiers = self
            .seat
            .get_keyboard()
            .expect("keyboard was created")
            .modifier_state();
        let event = MouseEvent {
            action,
            row,
            col,
            mods: Modifiers {
                ctrl: modifiers.ctrl,
                alt: modifiers.alt,
                shift: modifiers.shift,
            },
        };
        let bytes: Option<Vec<u8>> = self
            .multiplexer
            .as_ref()
            .and_then(|mux| mux.pane(id))
            .and_then(|pane| {
                pane.terminal()
                    .screen()
                    .encode_mouse(event, ScrollLines::new(3).unwrap())
            })
            .map(|chunks| chunks.flatten().collect());
        let Some(bytes) = bytes else { return false };
        if let Some(pane) = self.multiplexer.as_mut().and_then(|mux| mux.pane_mut(id))
            && let Err(error) = pane.write_to_shell(&bytes)
        {
            self.stop_with_error(error.context("send mouse input to terminal"));
        }
        true
    }
    pub(super) fn terminal_pointer_button(&mut self, button: u32, pressed: bool) -> bool {
        let button = match button {
            0x110 => MouseButton::Left,
            0x111 => MouseButton::Right,
            0x112 => MouseButton::Middle,
            _ => return false,
        };
        if !pressed
            && let Some((id, held, row, col)) = self.terminal_mouse_button
            && held == button
        {
            self.terminal_mouse_button = None;
            self.terminal_mouse_event(id, row, col, MouseAction::Release(Some(button)));
            return true;
        }
        if !pressed {
            return false;
        }
        let Some((id, row, col)) = self
            .pointer_location
            .and_then(|p| self.terminal_pointer_position(p))
        else {
            return false;
        };
        if self.terminal_mouse_event(id, row, col, MouseAction::Press(button)) {
            self.terminal_mouse_button = Some((id, button, row, col));
            return true;
        }
        false
    }

    pub(super) fn terminal_pointer_motion(&mut self, location: (f64, f64)) {
        let position = self.terminal_pointer_position(location);
        if let Some((id, button, old_row, old_col)) = self.terminal_mouse_button {
            let (row, col) = position
                .filter(|(pane, _, _)| *pane == id)
                .map(|(_, row, col)| (row, col))
                .unwrap_or((old_row, old_col));
            if (row, col) != (old_row, old_col) {
                self.terminal_mouse_button = Some((id, button, row, col));
                self.terminal_mouse_event(id, row, col, MouseAction::Motion(Some(button)));
            }
        } else if let Some((id, row, col)) = position {
            self.terminal_mouse_event(id, row, col, MouseAction::Motion(None));
        }
    }
    pub(super) fn scroll_terminal(&mut self, location: (f64, f64), amount: f64) -> bool {
        let Some((id, row, col)) = self.terminal_pointer_position(location) else {
            return false;
        };
        if self.terminal_scroll.0 != Some(id) {
            self.terminal_scroll = (Some(id), 0.0);
        }
        self.terminal_scroll.1 += amount;
        let steps = self.terminal_scroll.1.trunc().clamp(-20.0, 20.0) as i32;
        self.terminal_scroll.1 -= f64::from(steps);
        if steps == 0 {
            return true;
        }
        let button = if steps < 0 {
            MouseButton::WheelUp
        } else {
            MouseButton::WheelDown
        };
        let mut reported = false;
        for _ in 0..steps.unsigned_abs() {
            reported |= self.terminal_mouse_event(id, row, col, MouseAction::Press(button));
        }
        if !reported && let Some(pane) = self.multiplexer.as_mut().and_then(|mux| mux.pane_mut(id))
        {
            pane.terminal_mut().scroll(-(steps as isize) * 3);
            if let Err(error) = self.redraw_terminal() {
                self.stop_with_error(error.context("scroll terminal"));
            }
            self.request_redraw();
        }
        true
    }
}
