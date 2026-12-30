//! Drive the session like swaylock, swayidle and wlopm would.
use super::{Home, SUPER_L, Viewer, until};
use serde_json::{Value, json};
use std::{
    fs::File,
    io,
    os::{
        fd::AsFd,
        unix::{fs::FileExt, net::UnixStream},
    },
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::ext::{
    idle_notify::v1::client::{
        ext_idle_notification_v1::{self as idle, ExtIdleNotificationV1 as Notification},
        ext_idle_notifier_v1::ExtIdleNotifierV1 as Notifier,
    },
    session_lock::v1::client::{
        ext_session_lock_manager_v1::ExtSessionLockManagerV1 as LockManager,
        ext_session_lock_surface_v1::{self as lock_surface, ExtSessionLockSurfaceV1},
        ext_session_lock_v1::{self as lock, ExtSessionLockV1 as Lock},
    },
};
use wayland_protocols::{
    wp::idle_inhibit::zv1::client::{
        zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1 as InhibitManager,
        zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1 as Inhibitor,
    },
    xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};
use wayland_protocols_wlr::output_power_management::v1::client::{
    zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1 as PowerManager,
    zwlr_output_power_v1::{self as power, Mode, ZwlrOutputPowerV1 as Power},
};

const TOUCH_A: [u32; 8] = [28, 32, 30, 54, 43, 65, 38, 36]; // touch a<Enter>
const COLOR: [u8; 4] = [10, 20, 30, 255];

#[derive(Default)]
struct Seen {
    locked: bool,
    finished: bool,
    size: Option<(u32, u32)>,
    keys: Vec<u32>,
    idle: Option<bool>,
    power: Vec<Mode>,
    power_failed: bool,
}

struct Client {
    connection: Connection,
    globals: GlobalList,
    queue: EventQueue<Seen>,
    seen: Seen,
}

impl Client {
    fn new(info: &Value) -> Self {
        let socket = UnixStream::connect(info["wayland_display"].as_str().unwrap()).unwrap();
        let connection = Connection::from_socket(socket).unwrap();
        let (globals, queue) = registry_queue_init::<Seen>(&connection).unwrap();
        Self {
            connection,
            globals,
            queue,
            seen: Seen::default(),
        }
    }

    fn sync(&mut self) -> &Seen {
        self.queue.roundtrip(&mut self.seen).unwrap();
        &self.seen
    }

    fn lock(&mut self) -> Lock {
        let q = self.queue.handle();
        let manager: LockManager = self.globals.bind(&q, 1..=1, ()).unwrap();
        let lock = manager.lock(&q, ());
        self.sync();
        lock
    }

    /// Cover the output with one color and take keyboard input.
    fn cover(&mut self, lock: &Lock) {
        let q = self.queue.handle();
        let compositor: wl_compositor::WlCompositor = self.globals.bind(&q, 1..=1, ()).unwrap();
        let output: wl_output::WlOutput = self.globals.bind(&q, 1..=1, ()).unwrap();
        let seat: wl_seat::WlSeat = self.globals.bind(&q, 1..=1, ()).unwrap();
        let shm: wl_shm::WlShm = self.globals.bind(&q, 1..=1, ()).unwrap();
        seat.get_keyboard(&q, ());
        let surface = compositor.create_surface(&q, ());
        lock.get_lock_surface(&surface, &output, &q, ());
        assert_eq!(self.sync().size, Some((800, 480)));
        let file = tempfile::tempfile().unwrap();
        file.write_all_at(&COLOR.repeat(800 * 480), 0).unwrap();
        let pool = shm.create_pool(file.as_fd(), 800 * 480 * 4, &q, ());
        let format = wl_shm::Format::Abgr8888;
        let buffer = pool.create_buffer(0, 800, 480, 800 * 4, format, &q, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage(0, 0, 800, 480);
        surface.commit();
        self.sync();
    }
}

/// Acknowledge frames until the condition holds. Return the other messages.
fn pump(peer: &Viewer, mut done: impl FnMut() -> bool) -> Vec<Value> {
    peer.0
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    let mut other = Vec::new();
    while !done() {
        assert!(Instant::now() < end, "timed out, received {other:?}");
        match peer.try_receive() {
            Ok((msg, _)) if msg["Frame"].is_object() => peer.send(json!("Ready")),
            Ok((msg, _)) => other.push(msg),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => panic!("{e}"),
        }
    }
    other
}

fn attach(info: &Value, output_power: bool) -> (Viewer, File) {
    let peer = Viewer::connect(info);
    assert_eq!(peer.receive().0, json!({"Hello":1}));
    peer.send(json!({"Resize":{
        "width":800, "height":480, "scale":1.0, "output_power":output_power,
    }}));
    let (msg, file) = peer.receive();
    assert!(msg["Frame"].is_object());
    peer.send(json!("Ready"));
    (peer, file.unwrap())
}

fn only_color(frame: &File, color: [u8; 4]) -> bool {
    let mut bytes = vec![0; 800 * 480 * 4];
    frame.read_exact_at(&mut bytes, 0).unwrap();
    bytes.as_chunks::<4>().0.iter().all(|pixel| *pixel == color)
}

fn type_keys(peer: &Viewer, keys: &[u32]) {
    for key in keys {
        peer.key(*key, true);
        peer.key(*key, false);
    }
}

fn start(home: &Home) -> Value {
    home.config("compositor.animations.enabled = false");
    home.run(&["open", "work"])
}

#[test]
fn a_lock_hides_the_desktop_and_takes_all_input_until_its_owner_unlocks() {
    let home = Home::new();
    let info = start(&home);
    let (peer, frame) = attach(&info, false);
    let created = home.0.path().join("a");
    let mut locker = Client::new(&info);
    let lock = locker.lock();
    // The old frame may still be on screen until the viewer has the new one.
    loop {
        let (msg, _) = peer.receive();
        if msg["Frame"].is_object() {
            if only_color(&frame, [0, 0, 0, 255]) {
                break;
            }
            peer.send(json!("Ready"));
        }
    }
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        !locker.sync().locked,
        "locked before the desktop was hidden"
    );
    peer.send(json!("Ready"));
    pump(&peer, || locker.sync().locked);

    locker.cover(&lock);
    pump(&peer, || only_color(&frame, COLOR));
    type_keys(&peer, &TOUCH_A);
    peer.shortcut(40, false); // Super+D would detach.
    until(|| locker.sync().keys.len() >= TOUCH_A.len() + 2);
    assert_eq!(locker.seen.keys[..TOUCH_A.len()], TOUCH_A.map(|k| k - 8));
    assert_eq!(home.run(&["session", "inspect", "work"])["attached"], true);

    // A second locker loses, and can't unlock what it doesn't hold.
    let mut other = Client::new(&info);
    let rejected = other.lock();
    assert!(other.sync().finished && !other.seen.locked);
    rejected.unlock_and_destroy();
    assert!(other.queue.roundtrip(&mut other.seen).is_err());
    pump(&peer, || {
        locker.sync();
        only_color(&frame, COLOR)
    });

    // Losing the locker or the viewer keeps the desktop hidden.
    drop(lock);
    drop(locker.queue);
    drop(locker.globals);
    drop(locker.connection);
    pump(&peer, || only_color(&frame, [0, 0, 0, 255]));
    type_keys(&peer, &TOUCH_A);
    drop(peer);
    until(|| home.run(&["session", "inspect", "work"])["attached"] == false);
    let (peer, frame) = attach(&info, false);
    assert!(only_color(&frame, [0, 0, 0, 255]));
    type_keys(&peer, &TOUCH_A);

    // A new locker can take over and unlock.
    let mut locker = Client::new(&info);
    let lock = locker.lock();
    pump(&peer, || locker.sync().locked);
    assert!(!created.exists(), "typed into the hidden desktop");
    lock.unlock_and_destroy();
    locker.sync();
    pump(&peer, || !only_color(&frame, [0, 0, 0, 255]));
    type_keys(&peer, &TOUCH_A);
    pump(&peer, || created.exists());
}

#[test]
fn a_locker_that_exits_before_locking_leaves_the_session_usable() {
    let home = Home::new();
    let info = start(&home);
    let (peer, frame) = attach(&info, false);
    let mut locker = Client::new(&info);
    locker.lock();
    drop(locker);
    pump(&peer, || {
        !only_color(&frame, [0, 0, 0, 255]) && {
            type_keys(&peer, &TOUCH_A);
            home.0.path().join("a").exists()
        }
    });
}

#[test]
fn a_detached_session_locks_immediately() {
    let home = Home::new();
    let info = start(&home);
    let mut locker = Client::new(&info);
    let lock = locker.lock();
    assert!(locker.sync().locked);
    let (_peer, frame) = attach(&info, false);
    assert!(only_color(&frame, [0, 0, 0, 255]));
    lock.unlock_and_destroy();
    locker.sync();
}

#[test]
fn idle_clients_follow_input_on_the_attached_display_only() {
    let home = Home::new();
    let info = start(&home);
    let mut client = Client::new(&info);
    let q = client.queue.handle();
    let seat: wl_seat::WlSeat = client.globals.bind(&q, 1..=1, ()).unwrap();
    let notifier: Notifier = client.globals.bind(&q, 1..=1, ()).unwrap();
    notifier.get_idle_notification(100, &seat, &q, ());
    client.sync();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(client.sync().idle, None, "a detached session became idle");

    let (peer, _frame) = attach(&info, false);
    pump(&peer, || client.sync().idle == Some(true));
    peer.key(SUPER_L, true);
    pump(&peer, || client.sync().idle == Some(false));
    peer.key(SUPER_L, false);
    pump(&peer, || client.sync().idle == Some(true));
    drop(peer);
    until(|| client.sync().idle == Some(false));
}

#[test]
fn a_video_keeps_the_session_awake_only_while_it_is_visible() {
    let home = Home::new();
    let info = start(&home);
    let (peer, _frame) = attach(&info, false);
    let mut client = Client::new(&info);
    let q = client.queue.handle();
    let compositor: wl_compositor::WlCompositor = client.globals.bind(&q, 1..=1, ()).unwrap();
    let wm: xdg_wm_base::XdgWmBase = client.globals.bind(&q, 1..=1, ()).unwrap();
    let seat: wl_seat::WlSeat = client.globals.bind(&q, 1..=1, ()).unwrap();
    let inhibit: InhibitManager = client.globals.bind(&q, 1..=1, ()).unwrap();
    let notifier: Notifier = client.globals.bind(&q, 1..=1, ()).unwrap();
    let surface = compositor.create_surface(&q, ());
    wm.get_xdg_surface(&surface, &q, ()).get_toplevel(&q, ());
    surface.commit();
    client.sync();
    inhibit.create_inhibitor(&surface, &q, ());
    notifier.get_idle_notification(100, &seat, &q, ());
    client.sync();
    let end = Instant::now() + Duration::from_millis(400);
    pump(&peer, || Instant::now() > end);
    assert_eq!(client.sync().idle, None, "idle during a visible video");
    peer.shortcut(11, false); // Super+2
    pump(&peer, || client.sync().idle == Some(true));
    peer.shortcut(10, false);
    pump(&peer, || client.sync().idle == Some(false));
}

#[test]
fn input_wakes_a_display_that_a_client_turned_off() {
    let home = Home::new();
    let info = start(&home);
    let mut client = Client::new(&info);
    let q = client.queue.handle();
    let output: wl_output::WlOutput = client.globals.bind(&q, 1..=1, ()).unwrap();
    let manager: PowerManager = client.globals.bind(&q, 1..=1, ()).unwrap();
    manager.get_output_power(&output, &q, ());
    assert!(client.sync().power_failed, "no display to turn off");

    let (peer, _frame) = attach(&info, true);
    client.seen = Seen::default();
    let control = manager.get_output_power(&output, &q, ());
    assert_eq!(client.sync().power, [Mode::On]);
    let powered = |on: bool| {
        let mut found = false;
        while !found {
            let (msg, _) = peer.receive();
            if msg["Frame"].is_object() {
                peer.send(json!("Ready"));
            }
            found = msg == json!({"OutputPower":on});
        }
    };
    peer.key(SUPER_L, true);
    control.set_mode(Mode::Off);
    assert_eq!(client.sync().power, [Mode::On, Mode::Off]);
    powered(false);
    // Releasing the shortcut that turned it off must not turn it on again.
    peer.key(SUPER_L, false);
    let other = {
        let end = Instant::now() + Duration::from_millis(200);
        pump(&peer, || Instant::now() > end)
    };
    assert!(!other.contains(&json!({"OutputPower":true})), "{other:?}");
    peer.key(SUPER_L, true);
    powered(true);
    assert_eq!(client.sync().power, [Mode::On, Mode::Off, Mode::On]);
    drop(peer);
    until(|| client.sync().power_failed);
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Seen {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Seen: ignore wl_compositor::WlCompositor);
delegate_noop!(Seen: ignore wl_surface::WlSurface);
delegate_noop!(Seen: ignore wl_output::WlOutput);
delegate_noop!(Seen: ignore wl_seat::WlSeat);
delegate_noop!(Seen: ignore wl_shm::WlShm);
delegate_noop!(Seen: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Seen: ignore wl_buffer::WlBuffer);
delegate_noop!(Seen: ignore LockManager);
delegate_noop!(Seen: ignore Notifier);
delegate_noop!(Seen: ignore PowerManager);
delegate_noop!(Seen: ignore InhibitManager);
delegate_noop!(Seen: ignore Inhibitor);
delegate_noop!(Seen: ignore xdg_wm_base::XdgWmBase);
delegate_noop!(Seen: ignore xdg_surface::XdgSurface);
delegate_noop!(Seen: ignore xdg_toplevel::XdgToplevel);

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Seen {
    fn event(
        seen: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Key { key, state, .. } = event
            && state == WEnum::Value(wl_keyboard::KeyState::Pressed)
        {
            seen.keys.push(key);
        }
    }
}

impl Dispatch<Lock, ()> for Seen {
    fn event(
        seen: &mut Self,
        _: &Lock,
        event: lock::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            lock::Event::Locked => seen.locked = true,
            lock::Event::Finished => seen.finished = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, ()> for Seen {
    fn event(
        seen: &mut Self,
        surface: &ExtSessionLockSurfaceV1,
        event: lock_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let lock_surface::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            surface.ack_configure(serial);
            seen.size = Some((width, height));
        }
    }
}

impl Dispatch<Notification, ()> for Seen {
    fn event(
        seen: &mut Self,
        _: &Notification,
        event: idle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            idle::Event::Idled => seen.idle = Some(true),
            idle::Event::Resumed => seen.idle = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<Power, ()> for Seen {
    fn event(
        seen: &mut Self,
        _: &Power,
        event: power::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            power::Event::Mode {
                mode: WEnum::Value(mode),
            } => seen.power.push(mode),
            power::Event::Failed => seen.power_failed = true,
            _ => {}
        }
    }
}
