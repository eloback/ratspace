//! Smithay forwards winit's physical keys but drops the host's locked modifiers.
//! Listen on the same display so we also see locks set outside the window.
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use super::State;
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use smithay::backend::{renderer::gles::GlesRenderer, winit::WinitGraphicsBackend};
use smithay::utils::SERIAL_COUNTER;
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum,
    backend::Backend,
    protocol::{wl_keyboard, wl_registry, wl_seat},
};

impl State {
    pub(crate) fn install_host_keyboard(
        &mut self,
        backend: Rc<RefCell<WinitGraphicsBackend<GlesRenderer>>>,
    ) {
        self.host_locks = HostLocks::new(backend);
    }

    /// Apply a host lock change before resolving the next key for either client.
    pub(super) fn sync_host_caps_lock(&mut self) {
        use smithay::input::keyboard::KeyboardTarget;
        let Some(caps) = self.host_locks.as_mut().and_then(HostLocks::before_press) else {
            return;
        };
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let mut mods = keyboard.modifier_state();
        if mods.caps_lock == caps {
            return;
        }
        mods.caps_lock = caps;
        keyboard.set_modifier_state(mods);
        if let Some(surface) = keyboard.current_focus() {
            surface.modifiers(
                &self.seat.clone(),
                self,
                keyboard.modifier_state(),
                SERIAL_COUNTER.next_serial(),
            );
        }
    }
}

pub(super) struct HostLocks {
    queue: EventQueue<Locks>,
    locks: Locks,
    // Drop the guest Wayland connection before the window owning the display.
    _owner: Rc<RefCell<WinitGraphicsBackend<GlesRenderer>>>,
}

impl HostLocks {
    fn new(owner: Rc<RefCell<WinitGraphicsBackend<GlesRenderer>>>) -> Option<Self> {
        let backend = owner.borrow();
        let RawDisplayHandle::Wayland(display) = backend.window().display_handle().ok()?.as_raw()
        else {
            return None;
        };
        // SAFETY: _owner retains the window and State drops this queue before
        // the compositor drops the event loop owning winit's Wayland connection.
        let guest = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(guest);
        let mut queue = conn.new_event_queue();
        let mut locks = Locks::default();
        conn.display().get_registry(&queue.handle(), ());
        // Discover the seat and its capabilities before the first keystroke.
        queue.roundtrip(&mut locks).ok()?;
        queue.roundtrip(&mut locks).ok()?;
        queue.flush().ok()?;
        drop(backend);
        Some(Self {
            queue,
            locks,
            _owner: owner,
        })
    }

    fn before_press(&mut self) -> Option<bool> {
        // Winit reads the socket. Never block or read a second time during input.
        if self.locks.presses.is_empty() {
            self.queue.dispatch_pending(&mut self.locks).ok()?;
        }
        self.locks.presses.pop_front().flatten()
    }
}

#[derive(Default)]
struct Locks {
    keyboard: Option<(u32, wl_keyboard::WlKeyboard)>,
    caps: Option<bool>,
    pending: Option<bool>,
    // One dispatch may include multiple presses separated by lock changes.
    presses: VecDeque<Option<bool>>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Locks {
    fn event(
        this: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_seat" && version >= 3 => {
                registry.bind::<wl_seat::WlSeat, _, _>(name, 3, qh, name);
            }
            wl_registry::Event::GlobalRemove { name } => this.remove_keyboard(name),
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, u32> for Locks {
    fn event(
        this: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        name: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if !caps.contains(wl_seat::Capability::Keyboard) {
                this.remove_keyboard(*name);
            } else if this.keyboard.is_none() {
                this.keyboard = Some((*name, seat.get_keyboard(qh, ())));
            }
        }
    }
}

impl Locks {
    fn remove_keyboard(&mut self, name: u32) {
        if let Some((_, keyboard)) = self.keyboard.take_if(|(id, _)| *id == name) {
            keyboard.release();
            self.caps = None;
            self.pending = None;
        }
    }

    fn set_locked(&mut self, mask: u32) {
        // Lock is the second core XKB modifier, between Shift and Control.
        let caps = mask & (1 << 1) != 0;
        if self.caps.replace(caps) != Some(caps) {
            self.pending = Some(caps);
        }
    }

    fn press(&mut self) {
        self.presses.push_back(self.pending.take());
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Locks {
    fn event(
        this: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { .. } | wl_keyboard::Event::Leave { .. } => {
                this.caps = None;
                this.pending = None;
            }
            wl_keyboard::Event::Modifiers { mods_locked, .. } => this.set_locked(mods_locked),
            wl_keyboard::Event::Key {
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => this.press(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Locks;

    #[test]
    fn host_lock_changes_apply_to_the_next_press_in_event_order() {
        let mut locks = Locks::default();
        locks.set_locked(2);
        locks.press();
        locks.set_locked(2 | 16); // Only Num Lock changed.
        locks.press();
        locks.set_locked(16);
        locks.press();
        locks.press();
        assert_eq!(locks.presses, [Some(true), None, Some(false), None]);
    }
}
