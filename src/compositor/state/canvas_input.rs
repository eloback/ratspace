//! Pointer interaction with the canvas.

use smithay::backend::input::{
    AbsolutePositionEvent, Axis, ButtonState, Event, GesturePinchUpdateEvent, InputBackend,
    InputEvent, MouseButton, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
};
use smithay::input::pointer::AxisFrame;

use super::State;

impl State {
    pub(super) fn process_canvas_pointer<I: InputBackend>(
        &mut self,
        event: InputEvent<I>,
    ) -> Option<InputEvent<I>> {
        match event {
            InputEvent::PointerMotionAbsolute { event } => {
                if let Some(output) = self.output.as_ref()
                    && let Some(geometry) = self.space.output_geometry(output)
                {
                    let point = event.position_transformed(geometry.size);
                    self.canvas_motion((point.x, point.y), Event::time(&event) as u32);
                }
                None
            }
            InputEvent::PointerMotion { event } => {
                let (x, y) = self.pointer_location.unwrap_or((0.0, 0.0));
                let delta = event.delta();
                let (width, height) = self
                    .output
                    .as_ref()
                    .and_then(|output| self.space.output_geometry(output))
                    .map(|g| (f64::from(g.size.w), f64::from(g.size.h)))
                    .unwrap_or((f64::from(self.output_size.0), f64::from(self.output_size.1)));
                self.canvas_motion(
                    (
                        (x + delta.x).clamp(0.0, width),
                        (y + delta.y).clamp(0.0, height),
                    ),
                    Event::time(&event) as u32,
                );
                None
            }
            InputEvent::PointerButton { event } => {
                let location = self.pointer_location.unwrap_or((0.0, 0.0));
                let time = Event::time(&event) as u32;
                if event.state() == ButtonState::Released {
                    let ends_drag = match &self.canvas.drag {
                        Some(super::canvas::Drag::Pan { button }) => *button == event.button_code(),
                        Some(super::canvas::Drag::Item { .. }) => {
                            event.button() == Some(MouseButton::Left)
                        }
                        None => false,
                    };
                    if ends_drag {
                        if let Some(super::canvas::Drag::Item {
                            target,
                            changed: true,
                        }) = self.canvas.drag.take()
                        {
                            self.reorder_canvas_pane(&target);
                        } else {
                            self.canvas.drag = None;
                        }
                    }
                    if self.canvas.pointer_to_app.remove(&event.button_code()) {
                        self.send_pointer_button(event.button_code(), event.state(), time);
                    }
                    return None;
                }
                if self.canvas.transition.is_some() {
                    return None;
                }
                if event.button() == Some(MouseButton::Middle) {
                    self.cancel_canvas_camera();
                    self.canvas.drag = Some(super::canvas::Drag::Pan {
                        button: event.button_code(),
                    });
                    return None;
                }
                if event.button() != Some(MouseButton::Left) {
                    if matches!(self.canvas.focus, Some(super::canvas::Target::App(_))) {
                        self.send_pointer_motion(location.into(), time);
                        self.send_pointer_button(event.button_code(), event.state(), time);
                        self.canvas.pointer_to_app.insert(event.button_code());
                    }
                    return None;
                }
                let world = self.canvas_point(location);
                self.cancel_canvas_camera();
                let target = self.canvas.at(world.0, world.1, &self.window_panes);
                if let Some(target) = target {
                    self.raise_canvas_pane(&target);
                    self.canvas.last_blank_click = None;
                    let is_header = matches!(target, super::canvas::Target::Terminal(_))
                        && self.canvas.item(&target).is_some_and(|item| {
                            world.1 < self.canvas.geometry(item).1.floor() + 1.0
                        });
                    if self.canvas.focus.as_ref() == Some(&target) && !is_header {
                        self.send_pointer_motion(location.into(), time);
                        self.send_pointer_button(event.button_code(), event.state(), time);
                        self.canvas.pointer_to_app.insert(event.button_code());
                        return None;
                    }
                    let double = self
                        .canvas
                        .last_click
                        .as_ref()
                        .is_some_and(|(when, previous)| {
                            previous == &target
                                && when.elapsed() < std::time::Duration::from_millis(400)
                        });
                    self.canvas.last_click = Some((std::time::Instant::now(), target.clone()));
                    self.canvas.selected = Some(target.clone());
                    if double && !is_header {
                        self.canvas_focus(Some(target));
                        self.canvas.last_click = None;
                    } else {
                        self.canvas_focus(None);
                        self.canvas.drag = Some(super::canvas::Drag::Item {
                            target,
                            changed: false,
                        });
                    }
                } else {
                    self.canvas_focus(None);
                    self.canvas.selected = None;
                    self.canvas.last_click = None;
                    let double = self.canvas.last_blank_click.is_some_and(|(when, point)| {
                        when.elapsed() < std::time::Duration::from_millis(400)
                            && (point.0 - location.0).abs() < 6.0
                            && (point.1 - location.1).abs() < 6.0
                    });
                    if double {
                        self.canvas.last_blank_click = None;
                        if let Err(error) = self.canvas_create_terminal(world.0, world.1) {
                            self.stop_with_error(error.context("create terminal"));
                        }
                    } else {
                        self.canvas.last_blank_click = Some((std::time::Instant::now(), location));
                        self.canvas.drag = Some(super::canvas::Drag::Pan {
                            button: event.button_code(),
                        });
                    }
                }
                let _ = self.redraw_terminal();
                self.request_redraw();
                None
            }
            InputEvent::GesturePinchBegin { .. } => {
                self.canvas.pinch_scale = Some(1.0);
                self.canvas.pinch_remainder = 0.0;
                self.cancel_canvas_camera();
                None
            }
            InputEvent::GesturePinchUpdate { event } => {
                let scale = event.scale();
                if scale.is_finite() && scale > 0.0 {
                    let previous = self.canvas.pinch_scale.replace(scale).unwrap_or(scale);
                    self.canvas.pinch_remainder += (scale / previous).ln() * 12.0;
                    // Reuse font sizes while retaining sub-step gesture movement.
                    let step = (self.canvas.pinch_remainder / 0.5).trunc() * 0.5;
                    self.canvas.pinch_remainder -= step;
                    self.canvas.pending_zoom += step as f32;
                    self.canvas.zoom_anchor = self.pointer_location.unwrap_or((0.0, 0.0));
                    self.canvas.last_zoom_input = Some(std::time::Instant::now());
                }
                None
            }
            InputEvent::GesturePinchEnd { .. } => {
                self.canvas.pinch_scale = None;
                self.canvas.pinch_remainder = 0.0;
                None
            }
            InputEvent::PointerAxis { event } => {
                if event.source() == smithay::backend::input::AxisSource::Finger
                    && event.amount(Axis::Vertical) == Some(0.0)
                {
                    self.terminal_scroll = (None, 0.0);
                }
                let vertical = event
                    .amount(Axis::Vertical)
                    .or_else(|| event.amount_v120(Axis::Vertical).map(|v| v / 8.0))
                    .unwrap_or(0.0);
                let horizontal = event
                    .amount(Axis::Horizontal)
                    .or_else(|| event.amount_v120(Axis::Horizontal).map(|v| v / 8.0))
                    .unwrap_or(0.0);
                let modifiers = self
                    .seat
                    .get_keyboard()
                    .expect("keyboard was created")
                    .modifier_state();
                let location = self.pointer_location.unwrap_or((0.0, 0.0));
                let point = self.canvas_point(location);
                let over_terminal = matches!(
                    self.canvas.at(point.0, point.1, &self.window_panes),
                    Some(super::canvas::Target::Terminal(_))
                );
                let can_swipe = over_terminal
                    && self.canvas.transition.is_none()
                    && !modifiers.ctrl
                    && !modifiers.alt
                    && !modifiers.logo
                    && !modifiers.shift
                    && self
                        .multiplexer
                        .as_ref()
                        .is_some_and(|mux| mux.tabs().count() > 1);
                if self.handle_tab_swipe(
                    event.source(),
                    event.amount(Axis::Horizontal),
                    event.amount(Axis::Vertical),
                    can_swipe,
                ) {
                    return None;
                }
                if modifiers.ctrl && vertical != 0.0 {
                    self.cancel_canvas_camera();
                    self.canvas.zoom_anchor = self.pointer_location.unwrap_or((0.0, 0.0));
                    let zoom = event
                        .amount_v120(Axis::Vertical)
                        .map(|value| -value / 120.0)
                        .unwrap_or(-vertical / 24.0);
                    self.canvas.pending_zoom += zoom as f32;
                    self.canvas.last_zoom_input = Some(std::time::Instant::now());
                    return None;
                } else if matches!(self.canvas.focus, Some(super::canvas::Target::Terminal(_)))
                    && vertical != 0.0
                    && self.scroll_terminal(
                        self.pointer_location.unwrap_or((0.0, 0.0)),
                        event
                            .amount_v120(Axis::Vertical)
                            .map(|v| v / 120.0)
                            .unwrap_or(vertical / 24.0),
                    )
                {
                    return None;
                } else if matches!(self.canvas.focus, Some(super::canvas::Target::App(_)))
                    && self
                        .surface_at_pointer(self.pointer_location.unwrap_or((0.0, 0.0)))
                        .is_some()
                {
                    let mut frame =
                        AxisFrame::new(Event::time(&event) as u32).source(event.source());
                    for axis in [Axis::Horizontal, Axis::Vertical] {
                        if let Some(value) = event.amount(axis) {
                            if value == 0.0
                                && event.source() == smithay::backend::input::AxisSource::Finger
                            {
                                frame = frame.stop(axis);
                            } else if value != 0.0 {
                                frame = frame.value(axis, value);
                            }
                        }
                        if let Some(steps) = event.amount_v120(axis) {
                            frame = frame.v120(axis, steps as i32);
                        }
                        frame = frame.relative_direction(axis, event.relative_direction(axis));
                    }
                    let pointer = self.seat.get_pointer().expect("pointer was created");
                    pointer.axis(self, frame);
                    pointer.frame(self);
                    return None;
                } else {
                    self.cancel_canvas_camera();
                    let before = (self.canvas.x.floor(), self.canvas.y.floor());
                    let (cw, ch) = self.canvas_cell_size().unwrap_or((10.0, 10.0));
                    self.canvas.x += horizontal / cw;
                    self.canvas.y += vertical / ch;
                    if before == (self.canvas.x.floor(), self.canvas.y.floor()) {
                        return None;
                    }
                }
                if let Err(error) = self.update_canvas_placements(false) {
                    self.stop_with_error(error.context("move canvas"));
                }
                self.request_redraw();
                None
            }
            event => Some(event),
        }
    }

    fn canvas_motion(&mut self, location: (f64, f64), time: u32) {
        let old = self.pointer_location.unwrap_or(location);
        self.set_pointer_location(location);
        if let Some(drag) = self.canvas.drag.take() {
            let before = self.canvas_point(old);
            let after = self.canvas_point(location);
            let delta = (after.0 - before.0, after.1 - before.1);
            if (location.0 - old.0).abs() + (location.1 - old.1).abs() > 1.0 {
                self.canvas.last_blank_click = None;
                self.canvas.last_click = None;
            }
            let mut changed = false;
            self.canvas.drag = Some(match drag {
                super::canvas::Drag::Pan { button } => {
                    let before = (self.canvas.x.floor(), self.canvas.y.floor());
                    self.canvas.x -= delta.0;
                    self.canvas.y -= delta.1;
                    changed = before != (self.canvas.x.floor(), self.canvas.y.floor());
                    super::canvas::Drag::Pan { button }
                }
                super::canvas::Drag::Item {
                    target,
                    changed: was_changed,
                } => {
                    let pane = match &target {
                        super::canvas::Target::Terminal(id) => Some(*id),
                        super::canvas::Target::App(surface) => self.window_pane_id(surface),
                    };
                    for item in &mut self.canvas.items {
                        let belongs = match &item.target {
                            super::canvas::Target::Terminal(id) => Some(*id) == pane,
                            super::canvas::Target::App(surface) => self
                                .window_panes
                                .iter()
                                .any(|(s, id)| s == surface && Some(*id) == pane),
                        };
                        if !belongs {
                            continue;
                        }
                        let before = (item.x.floor(), item.y.floor());
                        item.x += delta.0;
                        item.y += delta.1;
                        item.moved = true;
                        changed |= before != (item.x.floor(), item.y.floor());
                    }
                    super::canvas::Drag::Item {
                        target,
                        changed: was_changed || changed,
                    }
                }
            });
            if changed {
                if let Err(error) = self.update_canvas_placements(false) {
                    self.stop_with_error(error.context("move canvas object"));
                }
                self.request_redraw();
            }
        } else {
            self.send_pointer_motion(location.into(), time);
        }
    }
}
