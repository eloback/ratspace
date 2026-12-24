//! Mouse and touchpad input for terminal panes.
use super::{State, space::Target};
use crate::{multiplexer::PaneId, terminal::selection::Selection};
use fux_vt::keys::{
    Modifiers,
    mouse::{MouseAction, MouseButton, MouseEvent, ScrollLines},
};

#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub(super) id: PaneId,
    anchor: (u16, u16),
}

impl State {
    pub(super) fn terminal_grabbed(&self) -> bool {
        self.terminal_mouse_button.is_some() || self.selecting.is_some()
    }

    fn set_selection(&mut self, id: PaneId, selection: Option<Selection>) {
        let Some(pane) = self.multiplexer.as_mut().and_then(|mux| mux.pane_mut(id)) else {
            return;
        };
        let Some(terminal) = pane.terminal_mut() else {
            return;
        };
        if terminal.selection == selection {
            return;
        }
        terminal.selection = selection;
        if let Err(error) = self.redraw_terminal() {
            self.stop_with_error(error.context("draw terminal selection"));
        }
        self.request_redraw();
    }

    fn terminal_pointer_position(&self, location: (f64, f64)) -> Option<(PaneId, u16, u16)> {
        if self.selecting.is_none() && self.surface_at_pointer(location).is_some() {
            return None;
        }
        if self.space.visible {
            let id = match (self.selecting, self.space.focus.as_ref()) {
                (Some(drag), _) => drag.id,
                (_, Some(Target::Terminal(id))) => *id,
                _ => return None,
            };
            let item = self.space.item(&Target::Terminal(id))?;
            let (x, y, width, height) = self.space.geometry(item);
            let (inset_x, inset_y, content_width, content_height) =
                self.pane_style.space_content(width, height);
            let (px, py) = self.space_point(location);
            return self.pane_cell(
                id,
                (
                    px - x.floor() - f64::from(inset_x),
                    py - y.floor() - f64::from(inset_y),
                ),
                (content_width, content_height),
            );
        }
        let size = self.desktop.output_geometry(self.output.as_ref()?)?.size;
        if size.w <= 0 || size.h <= 0 {
            return None;
        }
        let (cols, rows) = self.terminal_size();
        let col = location.0 / f64::from(size.w) * f64::from(cols);
        let row = location.1 / f64::from(size.h) * f64::from(rows);
        // A floating header must not pass clicks through to a pane behind it.
        let (id, frame) = self
            .pane_arrangement()
            .into_iter()
            .rev()
            .find(|(id, area)| {
                if let Some(drag) = self.selecting {
                    drag.id == *id
                } else {
                    area.contains((col as u16, row as u16).into())
                }
            })?;
        let area = self.pane_style.inner_area(frame);
        self.pane_cell(
            id,
            (col - f64::from(area.x), row - f64::from(area.y)),
            (area.width, area.height),
        )
    }

    fn pane_cell(
        &self,
        id: PaneId,
        (x, y): (f64, f64),
        (width, height): (u16, u16),
    ) -> Option<(PaneId, u16, u16)> {
        if width == 0 || height == 0 {
            return None;
        }
        if let Some(drag) = self.selecting {
            if drag.id != id {
                return None;
            }
        } else if x < 0.0 || y < 0.0 || x >= f64::from(width) || y >= f64::from(height) {
            return None;
        }
        let pane = self.multiplexer.as_ref()?.pane(id)?;
        let (cols, rows) = if pane.font_scale * self.space.text_scale() == 1.0 {
            (width, height)
        } else {
            pane.size()
        };
        let col = local_cell(x, width, cols);
        let row = local_cell(y, height, rows);
        Some((id, row, col))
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
        if let Some(pane) = self.multiplexer.as_ref().and_then(|mux| mux.pane(id))
            && pane.component_name().is_some()
        {
            use crossterm::event::{Event, MouseButton as Button, MouseEventKind as Kind};
            let button = |b| match b {
                MouseButton::Middle => Button::Middle,
                MouseButton::Right => Button::Right,
                _ => Button::Left,
            };
            let kind = match action {
                MouseAction::Press(MouseButton::WheelUp) => Kind::ScrollUp,
                MouseAction::Press(MouseButton::WheelDown) => Kind::ScrollDown,
                MouseAction::Press(b) => Kind::Down(button(b)),
                MouseAction::Release(Some(b)) => Kind::Up(button(b)),
                MouseAction::Motion(Some(b)) => Kind::Drag(button(b)),
                _ => Kind::Moved,
            };
            return pane.component_event(Event::Mouse(crossterm::event::MouseEvent {
                kind,
                column: col,
                row,
                modifiers: super::compositor_input::held_modifiers(&modifiers),
            }));
        }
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
                pane.terminal()?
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
        let force_select = button == MouseButton::Left
            && self
                .seat
                .get_keyboard()
                .is_some_and(|kb| kb.modifier_state().shift);
        let component = self
            .multiplexer
            .as_ref()
            .and_then(|mux| mux.pane(id))
            .is_some_and(|p| p.component_name().is_some());
        if (component || !force_select)
            && self.terminal_mouse_event(id, row, col, MouseAction::Press(button))
        {
            self.terminal_mouse_button = Some((id, button, row, col));
            return true;
        }
        if button == MouseButton::Left {
            self.selecting = Some(Drag {
                id,
                anchor: (row, col),
            });
            self.set_selection(id, None);
            return true;
        }
        false
    }

    pub(super) fn terminal_pointer_motion(&mut self, location: (f64, f64)) {
        let position = self.terminal_pointer_position(location);
        if let Some(drag) = self.selecting {
            if let Some((id, row, col)) = position {
                self.set_selection(id, Some(Selection::new(drag.anchor, (row, col))));
            }
            return;
        }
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
            if let Some(terminal) = pane.terminal_mut() {
                terminal.scroll(-(steps as isize) * 3);
            }
            if let Err(error) = self.redraw_terminal() {
                self.stop_with_error(error.context("scroll terminal"));
            }
            self.request_redraw();
        }
        true
    }
}

/// Keep the fractional position until after mapping to the pane's text grid.
fn local_cell(position: f64, extent: u16, cells: u16) -> u16 {
    ((position * f64::from(cells) / f64::from(extent)) as u16).min(cells.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_tracks_local_text_and_clamps_selection_at_both_edges() {
        assert_eq!(local_cell(0.75, 40, 80), 1);
        assert_eq!(local_cell(20.5, 40, 20), 10);
        assert_eq!(local_cell(-1.0, 40, 20), 0);
        assert_eq!(local_cell(41.0, 40, 20), 19);
    }
}
