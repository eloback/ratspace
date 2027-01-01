//! Local display security boundary. A session (including a remote session)
//! cannot see password input, set the lock image or authorize an unlock.
#[cfg(feature = "tty")]
mod sleep;

use super::State;
use crate::session::wire::Request;
use anyhow::{Result, anyhow};
use rustix::time::{self, ClockId, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags};
use smithay::input::keyboard::xkb::compose;
use smithay::{
    backend::{
        allocator::Fourcc,
        input::{InputBackend, InputEvent, KeyState, KeyboardKeyEvent, Keycode},
        renderer::element::memory::MemoryRenderBuffer,
    },
    input::keyboard::Keysym,
    reexports::calloop::{EventLoop, Interest, Mode, PostAction, generic::Generic},
    utils::{Rectangle, Transform},
};
use spacelock::{Config, Lock, Scene};
use std::{
    collections::HashSet,
    os::fd::OwnedFd,
    sync::Arc,
    time::{Duration, Instant},
};

struct Screen {
    lock: Lock,
    after_lock: Option<Arc<[String]>>,
    /// Dropped once the lock is on the display, which lets the machine sleep.
    sleep: Option<zbus::zvariant::OwnedFd>,
    shown: bool,
    compose: Option<compose::State>,
    scene: Scene,
    pixels: MemoryRenderBuffer,
    size: (i32, i32),
    next: Instant,
    /// Last input, to turn the display off after a while.
    active: Instant,
    display_off: bool,
    /// The key that turned the display on isn't part of the password.
    skip_key: bool,
}

impl Screen {
    fn new(config: &Config, size: (i32, i32)) -> Self {
        let scene = Scene::new(size.0, size.1);
        let pixels =
            MemoryRenderBuffer::new(Fourcc::Argb8888, scene.size(), 1, Transform::Normal, None);
        let compose = super::compose::Compose::new_state();
        Self {
            compose,
            after_lock: None,
            sleep: None,
            shown: false,
            lock: Lock::from_config(config),
            scene,
            pixels,
            size,
            next: Instant::now(),
            active: Instant::now(),
            display_off: false,
            skip_key: false,
        }
    }

    /// An opaque frame is on the display. Returns what had to wait for it.
    fn presented(&mut self) -> Option<Arc<[String]>> {
        self.shown = true;
        self.sleep = None;
        self.after_lock.take()
    }

    /// Returns whether the display is off. `seconds` is 0 to keep it on.
    fn rest(&mut self, seconds: u32, now: Instant) -> bool {
        let idle = now.saturating_duration_since(self.active);
        if seconds != 0 && !self.lock.busy() && idle >= Duration::from_secs(seconds.into()) {
            self.lock.clear();
            self.display_off = true;
        }
        self.display_off
    }

    /// Returns whether the display was off.
    fn wake(&mut self, pressed: bool) -> bool {
        self.active = Instant::now();
        let off = std::mem::take(&mut self.display_off);
        self.skip_key |= off && pressed;
        if off {
            self.next = self.active;
        }
        off
    }

    fn draw(&mut self, size: (i32, i32)) {
        if self.size != size {
            self.size = size;
            self.scene.resize(size.0, size.1);
            self.pixels.render().resize(self.scene.size());
        }
        self.lock.draw(&mut self.scene);
        self.pixels
            .render()
            .draw::<_, std::convert::Infallible>(|dst| {
                dst.copy_from_slice(self.scene.bytes());
                Ok(vec![Rectangle::from_size(self.scene.size().into())])
            })
            .unwrap();
        self.next = Instant::now() + self.lock.frame_interval();
    }
}

pub(super) struct Locker {
    config: Config,
    screen: Option<Box<Screen>>,
    timer: Option<Arc<OwnedFd>>,
    last: Duration,
    /// CLOCK_MONOTONIC at `last`, to tell time asleep from time idle.
    last_awake: Duration,
    /// A visible app, such as a video, holds off the idle timer.
    inhibited: bool,
    // A held key's release can reveal the last character of a password.
    suppressed: HashSet<Keycode>,
}

// BOOTTIME includes suspend. A timerfd wakes a quiescent display on resume.
fn now() -> Duration {
    time::clock_gettime(ClockId::Boottime).try_into().unwrap()
}

// Stops during suspend.
fn awake() -> Duration {
    time::clock_gettime(ClockId::Monotonic).try_into().unwrap()
}

impl Locker {
    pub(super) fn configure(&mut self, config: Config) -> Result<()> {
        self.config = config;
        self.arm()
    }

    pub(super) fn new(config: Config) -> Self {
        Self {
            config,
            screen: None,
            timer: None,
            last: now(),
            last_awake: awake(),
            inhibited: false,
            suppressed: HashSet::new(),
        }
    }

    fn deadline(&self) -> Option<Duration> {
        (self.config.idle_seconds != 0)
            .then(|| self.last + Duration::from_secs(self.config.idle_seconds.into()))
    }

    fn active(&mut self) {
        (self.last, self.last_awake) = (now(), awake());
    }

    /// Whether to lock now. An inhibitor renews the deadline, but it can't
    /// leave the desktop open to whoever wakes the machine hours later.
    fn expired(&mut self) -> bool {
        self.expired_at(now(), awake())
    }

    fn expired_at(&mut self, now: Duration, awake: Duration) -> bool {
        if self.deadline().is_none_or(|due| now < due) {
            return false;
        }
        let idle = now.saturating_sub(self.last);
        let asleep = idle.saturating_sub(awake.saturating_sub(self.last_awake));
        if self.inhibited && asleep.as_secs() < u64::from(self.config.idle_seconds) {
            (self.last, self.last_awake) = (now, awake);
            return false;
        }
        true
    }

    fn arm(&self) -> Result<()> {
        if let Some(fd) = &self.timer {
            time::timerfd_settime(
                fd,
                TimerfdTimerFlags::ABSTIME,
                &Itimerspec {
                    it_interval: Default::default(),
                    it_value: self.deadline().unwrap_or_default().try_into()?,
                },
            )?;
        }
        Ok(())
    }

    pub(super) fn clear_password(&mut self) {
        if let Some(screen) = &mut self.screen {
            screen.lock.clear();
            if let Some(compose) = &mut screen.compose {
                compose.reset();
            }
        }
    }

    pub(super) fn suppress_release(&mut self, key: Keycode) -> bool {
        self.suppressed.remove(&key)
    }
}

impl State {
    pub(in crate::compositor) fn install_lock_timer(
        &mut self,
        event_loop: &EventLoop<'static, Self>,
    ) -> Result<()> {
        let fd = Arc::new(time::timerfd_create(
            TimerfdClockId::Boottime,
            TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
        )?);
        event_loop
            .handle()
            .insert_source(
                Generic::new(fd.clone(), Interest::READ, Mode::Level),
                |_, fd, state| {
                    let _ = rustix::io::read(&**fd, &mut [0u8; 8]);
                    if !state.locked() {
                        if state.locker.expired() {
                            state.lock_screen(None);
                        } else if let Err(e) = state.locker.arm() {
                            eprintln!("spacelock: idle timer: {e}");
                            state.lock_screen(None);
                        }
                    }
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|e| anyhow!("register lock timer: {e:?}"))?;
        self.locker.timer = Some(fd);
        self.locker.active();
        self.locker.arm()
    }

    /// The session says whether a visible app wants to stay unlocked. Count
    /// the idle time again from when it stops.
    pub(super) fn inhibit_lock(&mut self, inhibited: bool) {
        if self.locker.inhibited == inhibited || self.locked() {
            self.locker.inhibited = inhibited;
            return;
        }
        if self.locker.expired() {
            self.lock_screen(None);
        } else if !inhibited {
            self.locker.active();
            if let Err(e) = self.locker.arm() {
                eprintln!("spacelock: idle timer: {e}");
                self.lock_screen(None);
            }
        }
        self.locker.inhibited = inhibited;
    }

    pub(crate) fn locked(&self) -> bool {
        self.locker.screen.is_some()
    }

    pub(super) fn lock_screen(&mut self, after_lock: Option<Arc<[String]>>) {
        if self.locked() {
            return;
        }
        self.silence_voice();
        self.system_keys.cancel_repeat();
        self.cancel_touches();
        let mut screen = Box::new(Screen::new(&self.locker.config, self.output_size));
        screen.after_lock = after_lock;
        screen.draw(self.output_size);
        self.locker.screen = Some(screen);
        // Release modifiers and pointer grabs in the host, including on an
        // imported machine. The local XKB state still processes key releases.
        self.forward(Request::Focus(false));
        self.request_redraw();
    }

    pub(super) fn lock_key(&mut self, sym: Keysym) {
        let Some(screen) = &mut self.locker.screen else {
            return;
        };
        if std::mem::take(&mut screen.skip_key) {
            return;
        }
        let mut key = sym;
        if let Some(state) = &mut screen.compose {
            if matches!(
                sym,
                Keysym::Escape | Keysym::Return | Keysym::KP_Enter | Keysym::BackSpace
            ) {
                state.reset();
            } else if state.feed(sym) == compose::FeedResult::Accepted {
                match state.status() {
                    compose::Status::Composing => return,
                    compose::Status::Composed => {
                        key = state.keysym().unwrap_or(sym);
                        state.reset();
                    }
                    compose::Status::Cancelled => {
                        state.reset();
                        return;
                    }
                    compose::Status::Nothing => {}
                }
            }
        }
        screen.lock.press(key, None);
    }

    /// Check the deadline before accepting input too. A wake event and the
    /// idle timer can arrive in either order in the same dispatch batch.
    pub(crate) fn intercept_locked_input<B: InputBackend>(
        &mut self,
        event: &InputEvent<B>,
    ) -> bool {
        if matches!(
            event,
            InputEvent::DeviceAdded { .. } | InputEvent::DeviceRemoved { .. }
        ) {
            return false;
        }
        if !self.locked() {
            if self.locker.expired() {
                self.lock_screen(None);
            } else {
                self.locker.active();
            }
        }
        self.wake_display(
            matches!(event, InputEvent::Keyboard { event } if event.state() == KeyState::Pressed),
        );
        self.locked() && !matches!(event, InputEvent::Keyboard { .. })
    }

    pub(crate) fn wake_display(&mut self, pressed: bool) {
        if let Some(screen) = &mut self.locker.screen
            && screen.wake(pressed)
        {
            self.request_redraw();
        }
    }

    #[cfg(feature = "tty")]
    pub(crate) fn display_off(&self) -> bool {
        self.locker.screen.as_ref().is_some_and(|s| s.display_off)
    }

    /// Suspend only after the display has accepted an opaque lock frame.
    pub(crate) fn lock_frame_presented(&mut self) {
        if let Some(args) = self.locker.screen.as_mut().and_then(|s| s.presented()) {
            let mut command = std::process::Command::new(&args[0]);
            command.args(&args[1..]);
            super::PaneHost::launch_background(command);
        }
    }

    pub(crate) fn lock_frame(&self) -> Option<(&MemoryRenderBuffer, (i32, i32))> {
        let screen = self.locker.screen.as_ref()?;
        Some((&screen.pixels, screen.scene.size()))
    }

    /// Called only on a graphical viewer. No animation clock or buffers
    /// exist on the session host or while the display is unlocked.
    pub(in crate::compositor) fn tick_lock(&mut self) -> Option<Duration> {
        let screen = self.locker.screen.as_mut()?;
        // Only a TTY can turn its display off.
        let seconds = match self.tty_pointer {
            Some(_) => self.locker.config.display_off_seconds,
            None => 0,
        };
        let was_off = screen.display_off;
        if screen.rest(seconds, Instant::now()) {
            if !was_off {
                self.request_redraw();
            }
            return None;
        }
        if screen.next <= Instant::now() {
            if screen.lock.poll() {
                self.locker.active();
                if let Err(e) = self.locker.arm() {
                    eprintln!("spacelock: idle timer: {e}");
                    return Some(Duration::from_secs(1));
                }
                self.locker.screen = None;
                if let Some(kb) = self.seat.get_keyboard() {
                    self.locker.suppressed = kb.pressed_keys();
                    self.forward(Request::CapsLock(kb.modifier_state().caps_lock));
                }
                self.resume_view();
                self.forward(Request::Focus(self.host_clipboard_focus().unwrap_or(true)));
                self.request_redraw();
                return None;
            }
            screen.draw(self.output_size);
            let delay = screen.next.saturating_duration_since(Instant::now());
            self.request_redraw();
            return Some(delay);
        }
        Some(screen.next.saturating_duration_since(Instant::now()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compositor::input as compositor_input, multiplexer::MultiplexerAction};

    #[test]
    fn lock_screen_matches_the_desktop_wordmark() {
        assert_eq!(spacelock::LOGO, crate::ui::LOGO);
    }

    #[test]
    fn default_lock_shortcut_is_unambiguous_in_space() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let config = crate::Config::builtin().unwrap();
        let bindings = compositor_input::Bindings::resolve(&config.bindings).unwrap();
        let chord = bindings
            .multiplexer
            .keys
            .iter()
            .chain(&bindings.space.keys)
            .filter(|b| {
                b.key == KeyCode::Char('l')
                    && b.modifiers == KeyModifiers::SUPER | KeyModifiers::SHIFT
            })
            .map(|b| b.action)
            .collect::<Vec<_>>();
        assert_eq!(chord, [MultiplexerAction::LockScreen]);
        assert_eq!(config.spacelock.idle_seconds, 300);
        assert_eq!(config.spacelock.shader, [spacelock::Shader::Random]);
        assert_eq!(config.spacelock.animation, [spacelock::Animation::Random]);
    }

    #[test]
    fn idle_deadline_tracks_activity_and_can_be_disabled() {
        let mut locker = Locker::new(Config::default());
        locker.last = Duration::from_secs(40);
        assert_eq!(locker.deadline(), Some(Duration::from_secs(340)));
        locker.config.idle_seconds = 0;
        assert_eq!(locker.deadline(), None);
    }

    #[test]
    fn inhibitors_hold_off_idle_time_but_not_sleep() {
        let at = Duration::from_secs;
        let mut locker = Locker::new(Config::default());
        (locker.last, locker.last_awake) = (at(1000), at(40));
        assert!(!locker.expired_at(at(1299), at(339)));
        assert!(locker.expired_at(at(1300), at(340)));
        locker.inhibited = true;
        assert!(!locker.expired_at(at(1300), at(340)));
        assert_eq!(locker.deadline(), Some(at(1600)), "checked again later");
        // A short sleep counts as idle, like watching on.
        assert!(!locker.expired_at(at(1700), at(640)));
        // Closing the lid on a video for an hour.
        assert!(locker.expired_at(at(5300), at(640)));
        locker.config.idle_seconds = 0;
        assert!(!locker.expired_at(at(9999), at(640)));
    }

    #[test]
    fn display_turns_off_when_idle_and_the_waking_key_is_not_typed() {
        let mut screen = Screen::new(&Config::default(), (800, 600));
        let after = |s| Instant::now() + Duration::from_secs(s);
        assert!(!screen.rest(0, after(9999)), "disabled");
        assert!(!screen.rest(60, after(50)));
        assert!(screen.rest(60, after(61)));
        assert!(screen.rest(60, after(0)), "stays off until input");
        assert!(screen.wake(true));
        assert!(screen.skip_key);
        assert!(!screen.rest(60, after(50)));
        // Typing while it is on, or moving the mouse while it is off.
        screen.skip_key = false;
        assert!(!screen.wake(true));
        assert!(!screen.skip_key);
        assert!(screen.rest(60, after(61)));
        assert!(screen.wake(false));
        assert!(!screen.skip_key);
    }

    #[test]
    fn lock_image_follows_output_resize() {
        let mut screen = Screen::new(&Config::default(), (1920, 1080));
        screen.draw((1024, 768));
        assert_eq!(screen.scene.size(), (720, 540));
    }
}
