//! Keyboard routing and focus transitions between pane shells and app surfaces.

use anyhow::Result;
use smithay::{
    desktop::WindowSurfaceType,
    input::pointer::{ButtonEvent as WaylandButtonEvent, MotionEvent},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, SERIAL_COUNTER},
};

use crate::{
    compositor::input as compositor_input,
    multiplexer::{Multiplexer, MultiplexerAction},
    terminal::input,
};

use super::State;

impl State {
    /// Focuses the next pane's app, or returns to its shell.
    pub(super) fn focus_next_pane(&mut self) -> Result<()> {
        let scrolling = self.multiplexer.as_ref().is_some_and(|multiplexer| {
            multiplexer.layout_mode() == crate::multiplexer::LayoutMode::Scrolling
        });
        if scrolling {
            self.begin_pane_animation();
        }
        let changed = self
            .multiplexer
            .as_mut()
            .is_some_and(Multiplexer::focus_next_pane);
        if scrolling && changed {
            self.finish_pane_animation();
            self.resize_terminal()?;
        } else if scrolling {
            self.pending_pane_geometry = None;
        }
        self.update_pane_focus(changed)
    }

    /// Focuses the previous pane's app, or returns to its shell.
    pub(super) fn focus_previous_pane(&mut self) -> Result<()> {
        let scrolling = self.multiplexer.as_ref().is_some_and(|multiplexer| {
            multiplexer.layout_mode() == crate::multiplexer::LayoutMode::Scrolling
        });
        if scrolling {
            self.begin_pane_animation();
        }
        let changed = self
            .multiplexer
            .as_mut()
            .is_some_and(Multiplexer::focus_previous_pane);
        if scrolling && changed {
            self.finish_pane_animation();
            self.resize_terminal()?;
        } else if scrolling {
            self.pending_pane_geometry = None;
        }
        self.update_pane_focus(changed)
    }

    /// Focuses the active pane's app or shell after pane navigation.
    fn update_pane_focus(&mut self, pane_changed: bool) -> Result<()> {
        let surface = if !pane_changed && self.app_focus.is_some() {
            None
        } else {
            self.focused_window_in_active_pane()
        };
        let focus_changed = self.app_focus != surface;
        if focus_changed {
            self.set_app_focus(surface);
        }
        if pane_changed || focus_changed {
            self.redraw_terminal()?;
            self.request_redraw();
        }
        Ok(())
    }

    /// Returns the most recently created app surface assigned to the active pane.
    fn focused_window_in_active_pane(&self) -> Option<WlSurface> {
        let active_pane = self.multiplexer.as_ref()?.active_pane_id();
        self.window_panes
            .iter()
            .rev()
            .find_map(|(surface, pane)| (*pane == active_pane).then(|| surface.clone()))
    }

    /// Toggles keyboard focus between the active pane's app and its shell.
    fn toggle_terminal_focus(&mut self) -> Result<()> {
        if self.app_focus.is_some() {
            self.terminal_on_top = true;
            self.set_app_focus(None);
        } else if let Some(surface) = self.focused_window_in_active_pane() {
            self.set_app_focus(Some(surface));
        } else {
            return Ok(());
        }
        self.redraw_terminal()?;
        self.request_redraw();
        Ok(())
    }

    /// Routes keyboard events to the focused Wayland app or the shell.
    pub(crate) fn process_input_event<I: smithay::backend::input::InputBackend>(
        &mut self,
        event: smithay::backend::input::InputEvent<I>,
    ) {
        let _ = self.process_input_event_inner(event, false);
    }

    /// Routes TTY keyboard events and returns a requested virtual terminal switch.
    #[cfg(feature = "tty")]
    pub(crate) fn process_tty_input_event<I: smithay::backend::input::InputBackend>(
        &mut self,
        event: smithay::backend::input::InputEvent<I>,
    ) -> Option<u8> {
        self.process_input_event_inner(event, true)
    }

    fn process_input_event_inner<I: smithay::backend::input::InputBackend>(
        &mut self,
        event: smithay::backend::input::InputEvent<I>,
        allow_vt_switch: bool,
    ) -> Option<u8> {
        use smithay::backend::input::{
            AbsolutePositionEvent, Axis, ButtonState, Event, InputEvent, KeyState,
            KeyboardKeyEvent, MouseButton, PointerAxisEvent, PointerButtonEvent,
            PointerMotionEvent,
        };
        use smithay::input::keyboard::FilterResult;
        use smithay::input::pointer::AxisFrame;

        let event = match event {
            InputEvent::PointerMotionAbsolute { event } => {
                if let Some(output) = self.output.as_ref()
                    && let Some(geometry) = self.space.output_geometry(output)
                {
                    let point = event.position_transformed(geometry.size);
                    self.pointer_location = Some((point.x, point.y));
                    if self.dragged_pane.is_some() {
                        self.update_drag_target((point.x, point.y));
                    } else {
                        self.send_pointer_motion(point, Event::time(&event) as u32);
                    }
                }
                return None;
            }
            InputEvent::PointerMotion { event } => {
                let (x, y) = self.pointer_location.unwrap_or((0.0, 0.0));
                let delta = event.delta();
                let (width, height) = self
                    .output
                    .as_ref()
                    .and_then(|output| self.space.output_geometry(output))
                    .map(|geometry| (f64::from(geometry.size.w), f64::from(geometry.size.h)))
                    .unwrap_or((f64::from(self.output_size.0), f64::from(self.output_size.1)));
                let point = Point::<f64, Logical>::from((
                    (x + delta.x).clamp(0.0, width),
                    (y + delta.y).clamp(0.0, height),
                ));
                self.pointer_location = Some((point.x, point.y));
                if self.dragged_pane.is_some() {
                    self.update_drag_target((point.x, point.y));
                } else {
                    self.send_pointer_motion(point, Event::time(&event) as u32);
                }
                return None;
            }
            InputEvent::PointerButton { event } => {
                if event.button() == Some(MouseButton::Left) {
                    let location = self.pointer_location.unwrap_or((0.0, 0.0));
                    let modifiers = self
                        .seat
                        .get_keyboard()
                        .expect("keyboard was created")
                        .modifier_state();
                    let leader_down = (!self
                        .mouse_drag_leader
                        .contains(crossterm::event::KeyModifiers::CONTROL)
                        || modifiers.ctrl)
                        && (!self
                            .mouse_drag_leader
                            .contains(crossterm::event::KeyModifiers::ALT)
                            || modifiers.alt)
                        && (!self
                            .mouse_drag_leader
                            .contains(crossterm::event::KeyModifiers::SHIFT)
                            || modifiers.shift)
                        && (!self
                            .mouse_drag_leader
                            .contains(crossterm::event::KeyModifiers::SUPER)
                            || modifiers.logo);
                    if event.state() == ButtonState::Released && self.mouse_tab_press {
                        self.mouse_tab_press = false;
                        return None;
                    }
                    if event.state() == ButtonState::Pressed
                        && !leader_down
                        && let Some(tab) = self.tab_at_pointer(location)
                    {
                        self.mouse_tab_press = true;
                        if let Err(error) = self.select_tab(tab) {
                            self.stop_with_error(error.context("select multiplexer tab"));
                        }
                        return None;
                    }
                    match event.state() {
                        ButtonState::Pressed => {
                            if let Some((pane, border)) = self.pane_at_pointer(location) {
                                let changed = self
                                    .multiplexer
                                    .as_mut()
                                    .is_some_and(|mux| mux.focus_pane(pane));
                                let dragging = leader_down;
                                self.dragged_pane = dragging.then_some(pane);
                                self.drag_target_pane = None;
                                self.drag_preview_area = None;
                                if changed || dragging || !border {
                                    let focused = (!self.terminal_on_top)
                                        .then(|| {
                                            self.surface_at_pointer(location)
                                                .map(|(surface, _)| surface)
                                        })
                                        .flatten();
                                    self.set_app_focus(focused);
                                    let _ = self.redraw_terminal();
                                    self.request_redraw();
                                }
                                if !dragging && !border {
                                    let point = Point::<f64, Logical>::from(location);
                                    self.send_pointer_motion(point, Event::time(&event) as u32);
                                    self.send_pointer_button(
                                        event.button_code(),
                                        event.state(),
                                        Event::time(&event) as u32,
                                    );
                                }
                            }
                        }
                        ButtonState::Released => {
                            let was_dragging = self.dragged_pane.is_some();
                            let had_target = self.drag_target_pane.is_some();
                            let had_preview = self.drag_preview_area.is_some();
                            if let Some(source) = self.dragged_pane {
                                let is_floating = self
                                    .multiplexer
                                    .as_ref()
                                    .is_some_and(|mux| mux.pane_is_floating(source));
                                let target = self
                                    .pane_at_pointer(location)
                                    .map(|(pane, _)| pane)
                                    .filter(|pane| *pane != source);
                                let cancel_preview =
                                    !is_floating && target.is_none() && (had_target || had_preview);
                                if cancel_preview {
                                    // Capture the still-visible candidate layout before clearing
                                    // the drag state so cancellation animates back to the source.
                                    self.begin_pane_animation();
                                }
                                let changed = if is_floating {
                                    self.drag_preview_area.is_some_and(|area| {
                                        self.begin_pane_animation();
                                        self.multiplexer.as_mut().is_some_and(|mux| {
                                            mux.move_floating_pane(source, area.x, area.y)
                                        })
                                    })
                                } else if let Some(target) = target {
                                    self.begin_pane_animation();
                                    self.multiplexer
                                        .as_mut()
                                        .is_some_and(|mux| mux.swap_panes(source, target))
                                } else {
                                    false
                                };
                                self.dragged_pane = None;
                                self.drag_target_pane = None;
                                self.drag_preview_area = None;
                                if changed {
                                    self.finish_pane_animation();
                                    if let Err(error) = self.resize_terminal() {
                                        self.stop_with_error(error.context("move pane"));
                                    }
                                    self.request_redraw();
                                } else if cancel_preview {
                                    self.finish_pane_animation();
                                }
                            }
                            if !was_dragging {
                                let point = Point::<f64, Logical>::from(location);
                                self.send_pointer_motion(point, Event::time(&event) as u32);
                                self.send_pointer_button(
                                    event.button_code(),
                                    event.state(),
                                    Event::time(&event) as u32,
                                );
                            }
                            if was_dragging || had_target || had_preview {
                                let _ = self.redraw_terminal();
                                self.request_redraw();
                            }
                        }
                    }
                } else {
                    let point =
                        Point::<f64, Logical>::from(self.pointer_location.unwrap_or((0.0, 0.0)));
                    self.send_pointer_motion(point, Event::time(&event) as u32);
                    self.send_pointer_button(
                        event.button_code(),
                        event.state(),
                        Event::time(&event) as u32,
                    );
                }
                return None;
            }
            InputEvent::PointerAxis { event } => {
                let point =
                    Point::<f64, Logical>::from(self.pointer_location.unwrap_or((0.0, 0.0)));
                let scrolling_shell = self.multiplexer.as_ref().is_some_and(|multiplexer| {
                    multiplexer.layout_mode() == crate::multiplexer::LayoutMode::Scrolling
                }) && self.surface_at_pointer((point.x, point.y)).is_none();
                let amount = event.amount(Axis::Vertical).unwrap_or(0.0)
                    + event.amount(Axis::Horizontal).unwrap_or(0.0);
                if scrolling_shell && amount != 0.0 {
                    let result = if amount > 0.0 {
                        self.focus_next_pane()
                    } else {
                        self.focus_previous_pane()
                    };
                    if let Err(error) = result {
                        self.stop_with_error(error.context("scroll pane layout"));
                    }
                    return None;
                }
                self.send_pointer_motion(point, Event::time(&event) as u32);
                let mut frame = AxisFrame::new(Event::time(&event) as u32).source(event.source());
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    if let Some(value) = event.amount(axis) {
                        frame = frame.value(axis, value);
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
            }
            event => event,
        };
        let InputEvent::Keyboard { event, .. } = event else {
            return None;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let time = Event::time(&event) as u32;
        let key_code = event.key_code();
        let key_state = event.state();
        let keyboard = self.seat.get_keyboard().expect("keyboard was created");
        // Defer focus changes until Smithay finishes dispatching the key event.
        let mut binding_action = None;
        let mut vt_switch = None;
        keyboard.input::<(), _>(
            self,
            key_code,
            key_state,
            serial,
            time,
            |state, modifiers, sym| {
                // Consume the release for any shortcut press intercepted earlier.
                if key_state == KeyState::Released && state.suppressed_keys.remove(&key_code) {
                    return FilterResult::Intercept(());
                }
                if key_state == KeyState::Released
                    && state
                        .shell_key_repeat
                        .as_ref()
                        .is_some_and(|repeat| repeat.key_code == key_code)
                {
                    state.shell_key_repeat = None;
                }
                if key_state == KeyState::Pressed
                    && allow_vt_switch
                    && let Some(vt) = compositor_input::vt_switch_target(
                        sym.raw_latin_sym_or_raw_current_sym(),
                        modifiers.ctrl,
                        modifiers.alt,
                    )
                {
                    state.suppressed_keys.insert(key_code);
                    vt_switch = Some(vt);
                    return FilterResult::Intercept(());
                }
                let key_event = compositor_input::crossterm_key(sym.modified_sym()).map(|key| {
                    let key = compositor_input::apply_caps_lock(
                        key,
                        modifiers.caps_lock,
                        modifiers.shift,
                    );
                    let mut key_modifiers = crossterm::event::KeyModifiers::empty();
                    if modifiers.shift {
                        key_modifiers |= crossterm::event::KeyModifiers::SHIFT;
                    }
                    if modifiers.ctrl {
                        key_modifiers |= crossterm::event::KeyModifiers::CONTROL;
                    }
                    if modifiers.alt {
                        key_modifiers |= crossterm::event::KeyModifiers::ALT;
                    }
                    if modifiers.logo {
                        key_modifiers |= crossterm::event::KeyModifiers::SUPER;
                    }
                    crossterm::event::KeyEvent::new(key, key_modifiers)
                });
                let action = (key_state == KeyState::Pressed)
                    .then(|| {
                        let event = key_event.as_ref()?;
                        let binding_sym = sym.raw_latin_sym_or_raw_current_sym()?;
                        let binding_key = compositor_input::crossterm_key(binding_sym)?;
                        state
                            .multiplexer_bindings
                            .iter()
                            .find(|binding| {
                                binding.key == binding_key && binding.modifiers == event.modifiers
                            })
                            .map(|binding| binding.action)
                    })
                    .flatten();

                // Match compositor bindings before routing keys to the focused app or shell.
                if state.app_focus.is_some() && action.is_none() {
                    return FilterResult::Forward;
                }
                if key_state == KeyState::Pressed {
                    if let Some(action) = action {
                        state.suppressed_keys.insert(key_code);
                        state.shell_key_repeat = None;
                        binding_action = Some(action);
                        return FilterResult::Intercept(());
                    }
                    let encoded = key_event.and_then(|event| {
                        state
                            .multiplexer
                            .as_ref()
                            .and_then(Multiplexer::active_pane)
                            .filter(|pane| pane.is_open())
                            .and_then(|pane| input::encode_key(event, pane.terminal()))
                    });
                    let should_repeat = encoded.is_some();
                    let write_error = if let Some(bytes) = encoded {
                        state
                            .multiplexer
                            .as_mut()
                            .and_then(Multiplexer::active_pane_mut)
                            .and_then(|pane| pane.write_to_shell(&bytes).err())
                    } else {
                        None
                    };
                    if write_error.is_none()
                        && should_repeat
                        && state.keyboard_repeat_rate > 0
                        && let Some(event) = key_event
                        && state
                            .multiplexer
                            .as_ref()
                            .and_then(Multiplexer::active_pane)
                            .is_some_and(|pane| pane.is_open())
                    {
                        state.shell_key_repeat = Some(super::ShellKeyRepeat {
                            key_code,
                            event,
                            next_repeat: std::time::Instant::now() + state.keyboard_repeat_delay,
                            interval: std::time::Duration::from_secs_f64(
                                1.0 / f64::from(state.keyboard_repeat_rate),
                            ),
                        });
                    }
                    if let Some(error) = write_error {
                        state.stop_with_error(error.context("write keyboard input to shell"));
                    }
                }
                FilterResult::Intercept(())
            },
        );

        match binding_action {
            Some(MultiplexerAction::NewPane) => {
                if let Err(error) = self.split_active_pane() {
                    self.stop_with_error(error.context("split terminal pane"));
                }
            }
            Some(MultiplexerAction::ToggleTerminalFocus) => {
                if let Err(error) = self.toggle_terminal_focus() {
                    self.stop_with_error(error.context("toggle app and terminal focus"));
                }
            }
            Some(MultiplexerAction::FocusNextPane) => {
                if let Err(error) = self.focus_next_pane() {
                    self.stop_with_error(error.context("focus terminal pane"));
                }
            }
            Some(MultiplexerAction::FocusPreviousPane) => {
                if let Err(error) = self.focus_previous_pane() {
                    self.stop_with_error(error.context("focus terminal pane"));
                }
            }
            Some(MultiplexerAction::NewTab) => {
                if let Err(error) = self.create_tab() {
                    self.stop_with_error(error.context("create multiplexer tab"));
                }
            }
            Some(MultiplexerAction::NextTab) => {
                if let Err(error) = self.switch_tab(1) {
                    self.stop_with_error(error.context("switch multiplexer tab"));
                }
            }
            Some(MultiplexerAction::PreviousTab) => {
                if let Err(error) = self.switch_tab(-1) {
                    self.stop_with_error(error.context("switch multiplexer tab"));
                }
            }
            Some(MultiplexerAction::CycleLayout) => {
                if let Err(error) = self.cycle_layout() {
                    self.stop_with_error(error.context("change pane layout"));
                }
            }
            Some(MultiplexerAction::ToggleFloatingPane) => {
                if let Err(error) = self.toggle_floating_pane() {
                    self.stop_with_error(error.context("toggle floating pane"));
                }
            }
            Some(
                action @ (MultiplexerAction::IncreaseFontSize
                | MultiplexerAction::DecreaseFontSize
                | MultiplexerAction::ResetFontSize),
            ) => {
                if let Err(error) = self.change_font_size(action) {
                    self.stop_with_error(error.context("change terminal font size"));
                }
            }
            None => {}
        }
        // Keyboard and focus events can be queued without triggering a frame.
        let _ = self.display_handle.flush_clients();
        vt_switch
    }

    fn surface_at_pointer(&self, location: (f64, f64)) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.terminal_on_top {
            return None;
        }
        let point = Point::<f64, Logical>::from(location);
        let mut windows: Vec<_> = self.space.elements().rev().cloned().collect();
        windows.sort_by_key(|window| {
            let is_floating = window
                .toplevel()
                .and_then(|toplevel| self.window_pane_id(toplevel.wl_surface()))
                .is_some_and(|pane| {
                    self.multiplexer
                        .as_ref()
                        .is_some_and(|multiplexer| multiplexer.pane_is_floating(pane))
                });
            !is_floating
        });
        windows.into_iter().find_map(|window| {
            let surface = window.toplevel()?.wl_surface();
            if !self.multiplexer.as_ref().is_some_and(|multiplexer| {
                self.window_pane_id(surface)
                    .is_some_and(|pane| multiplexer.pane_is_visible(pane))
            }) {
                return None;
            }
            let origin = self.space.element_location(&window)?;
            let origin_f = Point::<f64, Logical>::from((f64::from(origin.x), f64::from(origin.y)));
            let local = point - origin_f;
            let (surface, offset) = window.surface_under(local, WindowSurfaceType::ALL)?;
            let surface_origin = Point::<f64, Logical>::from((
                origin_f.x + f64::from(offset.x),
                origin_f.y + f64::from(offset.y),
            ));
            Some((surface, surface_origin))
        })
    }

    fn send_pointer_motion(&mut self, location: Point<f64, Logical>, time: u32) {
        let focus = self.surface_at_pointer((location.x, location.y));
        let pointer = self.seat.get_pointer().expect("pointer was created");
        pointer.motion(
            self,
            focus,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
    }

    fn send_pointer_button(
        &mut self,
        button: u32,
        state: smithay::backend::input::ButtonState,
        time: u32,
    ) {
        let pointer = self.seat.get_pointer().expect("pointer was created");
        pointer.button(
            self,
            &WaylandButtonEvent {
                button,
                state,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
    }

    fn update_drag_target(&mut self, location: (f64, f64)) {
        let source = self.dragged_pane;
        let floating = source.is_some_and(|source| {
            self.multiplexer
                .as_ref()
                .is_some_and(|multiplexer| multiplexer.pane_is_floating(source))
        });
        let target = (!floating)
            .then(|| self.pane_at_pointer(location).map(|(pane, _)| pane))
            .flatten()
            .filter(|pane| Some(*pane) != source);
        let preview = floating.then(|| self.drag_preview_at(location)).flatten();
        if self.drag_target_pane != target || self.drag_preview_area != preview {
            self.begin_pane_animation();
            self.drag_target_pane = target;
            self.drag_preview_area = preview;
            self.finish_pane_animation();
            let _ = self.redraw_terminal();
            self.request_redraw();
        }
    }

    fn drag_preview_at(&self, location: (f64, f64)) -> Option<ratatui::layout::Rect> {
        let source = self.dragged_pane?;
        let (_, source_area) = self
            .pane_arrangement()
            .into_iter()
            .find(|(pane, _)| *pane == source)?;
        let (cols, rows) = self.terminal_size();
        let output = self.output.as_ref()?;
        let output_size = self.space.output_geometry(output)?.size;
        if cols == 0 || rows == 0 || output_size.w <= 0 || output_size.h <= 0 {
            return None;
        }
        let col = (location.0 / f64::from(output_size.w) * f64::from(cols)).floor() as u16;
        let row = (location.1 / f64::from(output_size.h) * f64::from(rows)).floor() as u16;
        let width = source_area.width.min(cols).max(1);
        let height = source_area.height.min(rows.saturating_sub(1)).max(1);
        let x = col
            .saturating_sub(width / 2)
            .min(cols.saturating_sub(width));
        let y = row
            .saturating_sub(height / 2)
            .min(rows.saturating_sub(1).saturating_sub(height));
        Some(ratatui::layout::Rect::new(x, y, width, height))
    }

    /// Moves keyboard focus between a Wayland app and the shell.
    pub(super) fn set_app_focus(&mut self, surface: Option<WlSurface>) {
        self.shell_key_repeat = None;
        let keyboard = self.seat.get_keyboard().expect("keyboard was created");
        keyboard.set_focus(self, surface.clone(), SERIAL_COUNTER.next_serial());
        if surface.is_some() {
            self.terminal_on_top = false;
        }
        self.app_focus = surface;
    }
}
