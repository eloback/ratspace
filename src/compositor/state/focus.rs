//! Keyboard routing and focus transitions between pane shells and app surfaces.

use anyhow::Result;
use smithay::{reexports::wayland_server::protocol::wl_surface::WlSurface, utils::SERIAL_COUNTER};

use crate::{
    compositor::input as compositor_input,
    multiplexer::{Multiplexer, MultiplexerAction},
    terminal::input,
};

use super::State;

impl State {
    /// Focuses the next pane's app, or returns to its shell.
    pub(super) fn focus_next_pane(&mut self) -> Result<()> {
        let changed = self
            .multiplexer
            .as_mut()
            .is_some_and(Multiplexer::focus_next_pane);
        self.update_pane_focus(changed)
    }

    /// Focuses the previous pane's app, or returns to its shell.
    pub(super) fn focus_previous_pane(&mut self) -> Result<()> {
        let changed = self
            .multiplexer
            .as_mut()
            .is_some_and(Multiplexer::focus_previous_pane);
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
        use smithay::backend::input::{Event, InputEvent, KeyState, KeyboardKeyEvent};
        use smithay::input::keyboard::FilterResult;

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
