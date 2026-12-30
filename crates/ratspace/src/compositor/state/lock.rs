//! Screen lockers (ext-session-lock-v1), such as swaylock and hyprlock.
//!
//! The host owns the lock, so detaching or opening another viewer never reveals
//! the desktop. Losing the locker keeps it locked until a new one takes over.
use super::State;
use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Event, InputBackend, InputEvent, KeyState, Keycode,
            PointerButtonEvent,
        },
        renderer::{
            ImportAll, Renderer,
            element::{
                Id, Kind,
                solid::SolidColorRenderElement,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            utils::CommitCounter,
        },
    },
    desktop::{
        WindowSurfaceType,
        utils::{send_frames_surface_tree, under_from_surface_tree},
    },
    input::{
        keyboard::FilterResult,
        pointer::{ButtonEvent, CursorImageStatus, MotionEvent},
    },
    output::Output,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_protocols::ext::session_lock::v1::server::{
            ext_session_lock_manager_v1::ExtSessionLockManagerV1,
            ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
            ext_session_lock_v1::{self, ExtSessionLockV1},
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, Resource,
            backend::ClientId,
            delegate_dispatch, delegate_global_dispatch,
            protocol::{wl_output::WlOutput, wl_surface::WlSurface},
        },
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::session_lock::{
        ExtLockSurfaceUserData, LockSurface, SessionLockHandler, SessionLockManagerGlobalData,
        SessionLockManagerState, SessionLockState, SessionLocker,
    },
};
use std::time::Duration;

pub(super) struct Lock {
    owner: ExtSessionLockV1,
    /// Held until the viewer shows a frame without any desktop content.
    confirmation: Option<SessionLocker>,
    /// Whether the viewer has been sent such a frame.
    presented: bool,
    surface: Option<LockSurface>,
    background: Id,
}

impl Lock {
    fn surface(&self) -> Option<&WlSurface> {
        self.surface
            .as_ref()
            .filter(|surface| surface.alive())
            .map(LockSurface::wl_surface)
    }
}

impl SessionLockHandler for State {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        // Dropping the confirmation tells a second locker that it lost.
        if self.lock.as_ref().is_some_and(|lock| lock.owner.is_alive()) {
            return;
        }
        self.lock = Some(Lock {
            owner: confirmation.ext_session_lock().clone(),
            confirmation: Some(confirmation),
            presented: false,
            surface: None,
            background: Id::new(),
        });
        self.selecting = None;
        self.shell_key_repeat = None;
        self.reset_gestures();
        self.release_popup_grab(None);
        if let Some(pointer) = self.seat.get_pointer()
            && pointer.is_grabbed()
        {
            let time = self.start_time.elapsed().as_millis() as u32;
            pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), time);
        }
        self.focus_keyboard(None);
        self.refresh_lock_pointer();
        self.refresh_idle_inhibit();
        if self.detached() {
            self.confirm_lock();
        } else {
            self.request_redraw();
        }
    }

    fn unlock(&mut self) {
        self.lock = None;
        self.set_app_focus(self.app_focus.clone());
        if let Some((x, y)) = self.pointer_location {
            let time = self.start_time.elapsed().as_millis() as u32;
            self.send_pointer_motion((x, y).into(), time);
        }
        self.refresh_idle_inhibit();
        self.queue_terminal_redraw();
        self.request_redraw();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let owner = surface.wl_surface().client();
        let Some(lock) = self
            .lock
            .as_mut()
            .filter(|lock| lock.owner.client() == owner)
        else {
            return;
        };
        if let Some(output) = Output::from_resource(&output) {
            output.enter(surface.wl_surface());
        }
        lock.surface = Some(surface);
        // Smithay sends the first configure after this returns.
        self.resize_lock();
        self.focus_keyboard(None);
    }
}

impl State {
    pub(crate) fn locked(&self) -> bool {
        self.lock.is_some()
    }

    fn lock_surface(&self) -> Option<&WlSurface> {
        self.lock.as_ref()?.surface()
    }

    /// Focus a surface, unless the session is locked. Then only the locker
    /// can have the keyboard, whatever the desktop behind it is doing.
    pub(super) fn focus_keyboard(&mut self, surface: Option<WlSurface>) {
        let surface = if self.locked() {
            self.lock_surface().cloned()
        } else {
            surface
        };
        let keyboard = self.seat.get_keyboard().expect("keyboard was created");
        keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
    }

    pub(super) fn configure_lock(&mut self) {
        self.resize_lock();
        if let Some(surface) = self.lock.as_ref().and_then(|lock| lock.surface.as_ref())
            && surface.alive()
        {
            surface.send_configure();
        }
    }

    fn resize_lock(&self) {
        let Some(surface) = self.lock.as_ref().and_then(|lock| lock.surface.as_ref()) else {
            return;
        };
        let size = self
            .output
            .as_ref()
            .and_then(|output| self.output_geometry_size(output));
        if let Some(size) = size
            && surface.alive()
        {
            surface.with_pending_state(|state| {
                state.size = Some((size.w.max(1) as u32, size.h.max(1) as u32).into());
            });
        }
    }

    /// Record a frame rendered while locking. An unchanged frame means that
    /// the viewer already shows nothing but the lock.
    pub(super) fn lock_presented(&mut self, sent: bool) {
        let Some(lock) = self.lock.as_mut().filter(|l| l.confirmation.is_some()) else {
            return;
        };
        if sent {
            lock.presented = true;
        } else if !lock.presented {
            self.confirm_lock();
        }
    }

    /// The viewer has copied the frame, but may still need to scan it out.
    pub(super) fn lock_acknowledged(&mut self) {
        let Some(lock) = &self.lock else { return };
        if !lock.presented || lock.confirmation.is_none() {
            return;
        }
        let owner = lock.owner.clone();
        let refresh = Duration::from_nanos(1_000_000_000_000 / u64::from(self.frame_rate_mhz()));
        let timer = Timer::from_duration(refresh * 3);
        let armed = self.loop_handle.insert_source(timer, move |_, _, state| {
            if state.lock.as_ref().is_some_and(|lock| lock.owner == owner) {
                state.confirm_lock();
            }
            TimeoutAction::Drop
        });
        if armed.is_err() {
            self.confirm_lock();
        }
    }

    pub(super) fn confirm_lock(&mut self) {
        let Some(confirmation) = self.lock.as_mut().and_then(|l| l.confirmation.take()) else {
            return;
        };
        if confirmation.ext_session_lock().is_alive() {
            confirmation.lock();
        } else {
            // It exited before the session counted as locked, for example
            // because of a bad option. Don't leave a screen nobody can unlock.
            self.unlock();
        }
        let _ = self.flush_clients();
    }

    /// Everything goes to the locker. No shortcut may act on the desktop.
    pub(super) fn lock_key(&mut self, code: Keycode, key_state: KeyState, time: u32) {
        self.focus_keyboard(None);
        let keyboard = self.seat.get_keyboard().expect("keyboard was created");
        keyboard.input::<(), _>(
            self,
            code,
            key_state,
            SERIAL_COUNTER.next_serial(),
            time,
            |state, _, _| {
                if key_state == KeyState::Pressed {
                    state.forwarded_keys.insert(code);
                } else if !state.forwarded_keys.remove(&code) {
                    // The shortcut that locked the session was pressed before it.
                    state.sync_client_modifiers();
                    return FilterResult::Intercept(());
                }
                FilterResult::Forward
            },
        );
    }

    pub(super) fn lock_pointer<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::PointerMotionAbsolute { event } => {
                let size = self
                    .output
                    .as_ref()
                    .and_then(|output| self.output_geometry_size(output));
                if let Some(size) = size {
                    let point = event.position_transformed(size);
                    self.set_pointer_location((point.x, point.y));
                    self.lock_pointer_motion(Event::time(&event) as u32);
                }
            }
            InputEvent::PointerButton { event } => {
                let time = Event::time(&event) as u32;
                self.lock_pointer_motion(time);
                let pointer = self.seat.get_pointer().expect("pointer was created");
                pointer.button(
                    self,
                    &ButtonEvent {
                        button: event.button_code(),
                        state: event.state(),
                        serial: SERIAL_COUNTER.next_serial(),
                        time,
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerAxis { event } => {
                self.lock_pointer_motion(Event::time(&event) as u32);
                self.forward_scroll::<I>(&event);
            }
            _ => {}
        }
    }

    fn lock_pointer_motion(&mut self, time: u32) {
        let location = Point::<f64, Logical>::from(self.pointer_location.unwrap_or_default());
        let focus = self.lock_surface().and_then(|surface| {
            under_from_surface_tree(surface, location, (0, 0), WindowSurfaceType::ALL)
        });
        let pointer = self.seat.get_pointer().expect("pointer was created");
        pointer.motion(
            self,
            focus.map(|(surface, origin)| (surface, origin.to_f64())),
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
    }

    /// A resting pointer must also leave the app and enter the locker.
    pub(super) fn refresh_lock_pointer(&mut self) {
        if !self.locked() {
            return;
        }
        let focus = self.seat.get_pointer().and_then(|p| p.current_focus());
        if focus.is_none() || focus.as_ref() != self.lock_surface() {
            self.lock_pointer_motion(self.start_time.elapsed().as_millis() as u32);
        }
    }

    pub(super) fn lock_cursor(&self) -> CursorImageStatus {
        let focused = self
            .seat
            .get_pointer()
            .is_some_and(|pointer| pointer.current_focus().is_some());
        if focused {
            self.cursor_image.clone()
        } else {
            CursorImageStatus::default_named()
        }
    }

    pub(super) fn send_lock_frames(&self, output: &Output) {
        if let Some(surface) = self.lock_surface() {
            send_frames_surface_tree(
                surface,
                output,
                self.start_time.elapsed(),
                Some(Duration::ZERO),
                |_, _| Some(output.clone()),
            );
        }
    }

    /// The locker's surfaces and an opaque background below them, if locked.
    pub(crate) fn render_lock<R>(
        &self,
        renderer: &mut R,
        scale: f64,
    ) -> Option<(Vec<WaylandSurfaceRenderElement<R>>, SolidColorRenderElement)>
    where
        R: Renderer + ImportAll,
        R::TextureId: Clone + 'static,
    {
        let lock = self.lock.as_ref()?;
        let surfaces = lock.surface().map_or_else(Vec::new, |surface| {
            render_elements_from_surface_tree(
                renderer,
                surface,
                (0, 0),
                scale,
                1.0,
                Kind::Unspecified,
            )
        });
        let background = SolidColorRenderElement::new(
            lock.background.clone(),
            Rectangle::from_size(self.output_size.into()),
            CommitCounter::default(),
            [0., 0., 0., 1.],
            Kind::Unspecified,
        );
        Some((surfaces, background))
    }
}

/// Smithay reports an unlock without saying who asked, even when it rejects the
/// request. Only let the client holding the lock get that far.
impl Dispatch<ExtSessionLockV1, SessionLockState> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ExtSessionLockV1,
        request: ext_session_lock_v1::Request,
        data: &SessionLockState,
        display: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if matches!(request, ext_session_lock_v1::Request::UnlockAndDestroy)
            && state
                .lock
                .as_ref()
                .is_none_or(|lock| lock.owner != *resource || lock.confirmation.is_some())
        {
            resource.post_error(
                ext_session_lock_v1::Error::InvalidUnlock,
                "This client has not locked the session.",
            );
            return;
        }
        <SessionLockManagerState as Dispatch<ExtSessionLockV1, SessionLockState, Self>>::request(
            state, client, resource, request, data, display, init,
        );
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ExtSessionLockV1, _: &SessionLockState) {
        // Blank the screen if the locker crashed.
        if state.lock.as_ref().is_some_and(|l| l.owner == *resource) {
            state.request_redraw();
        }
    }
}

delegate_global_dispatch!(State: [ExtSessionLockManagerV1: SessionLockManagerGlobalData] => SessionLockManagerState);
delegate_dispatch!(State: [ExtSessionLockManagerV1: ()] => SessionLockManagerState);
delegate_dispatch!(State: [ExtSessionLockSurfaceV1: ExtLockSurfaceUserData] => SessionLockManagerState);
