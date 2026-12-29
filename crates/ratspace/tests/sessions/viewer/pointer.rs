//! A game captures the mouse through the session and its viewer.
use super::{Home, Viewer, until};
use serde_json::{Value, json};
use std::os::{fd::AsFd, unix::net::UnixStream};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::{
    wp::{
        pointer_constraints::zv1::client::{
            zwp_confined_pointer_v1::{self as confined, ZwpConfinedPointerV1 as Confined},
            zwp_locked_pointer_v1::{self as locked, ZwpLockedPointerV1 as Locked},
            zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1 as Constraints},
        },
        relative_pointer::zv1::client::{
            zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1 as Relatives,
            zwp_relative_pointer_v1::{self as relative, ZwpRelativePointerV1 as Relative},
        },
    },
    xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

#[derive(Default)]
struct Game {
    entered: bool,
    motions: usize,
    locked: bool,
    confined: bool,
    moved: Vec<(f64, f64)>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Game {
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

macro_rules! events {
    ($object:ty, $event:ty, |$state:ident, $proxy:ident, $e:ident| $body:expr) => {
        impl Dispatch<$object, ()> for Game {
            fn event(
                $state: &mut Self,
                $proxy: &$object,
                $e: $event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                $body
            }
        }
    };
}

events!(wl_pointer::WlPointer, wl_pointer::Event, |state, _p, e| {
    match e {
        wl_pointer::Event::Enter { .. } => state.entered = true,
        wl_pointer::Event::Motion { .. } => state.motions += 1,
        _ => {}
    }
});
events!(Relative, relative::Event, |state, _p, e| {
    if let relative::Event::RelativeMotion { dx, dy, .. } = e {
        state.moved.push((dx, dy));
    }
});
events!(Locked, locked::Event, |state, _p, e| {
    state.locked = matches!(e, locked::Event::Locked)
});
events!(Confined, confined::Event, |state, _p, e| {
    state.confined = matches!(e, confined::Event::Confined)
});
events!(
    xdg_surface::XdgSurface,
    xdg_surface::Event,
    |_state, xdg, e| {
        if let xdg_surface::Event::Configure { serial } = e {
            xdg.ack_configure(serial);
        }
    }
);

delegate_noop!(Game: ignore wl_compositor::WlCompositor);
delegate_noop!(Game: ignore wl_surface::WlSurface);
delegate_noop!(Game: ignore wl_shm::WlShm);
delegate_noop!(Game: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Game: ignore wl_buffer::WlBuffer);
delegate_noop!(Game: ignore wl_seat::WlSeat);
delegate_noop!(Game: ignore xdg_wm_base::XdgWmBase);
delegate_noop!(Game: ignore xdg_toplevel::XdgToplevel);
delegate_noop!(Game: ignore Constraints);
delegate_noop!(Game: ignore Relatives);

#[test]
fn a_game_locks_and_confines_the_pointer() {
    let home = Home::new();
    home.config("compositor.animations.enabled = false\nbar.command = []");
    let info = home.run(&["open", "work", "--size", "800x480"]);
    let viewer = Viewer::attach(&info);
    let display = info["wayland_display"].as_str().unwrap();
    let conn = Connection::from_socket(UnixStream::connect(display).unwrap()).unwrap();
    let (globals, mut queue) = registry_queue_init::<Game>(&conn).unwrap();
    let q = queue.handle();
    let mut game = Game::default();
    let compositor: wl_compositor::WlCompositor = globals.bind(&q, 1..=1, ()).unwrap();
    let wm: xdg_wm_base::XdgWmBase = globals.bind(&q, 1..=1, ()).unwrap();
    let shm: wl_shm::WlShm = globals.bind(&q, 1..=1, ()).unwrap();
    let seat: wl_seat::WlSeat = globals.bind(&q, 1..=1, ()).unwrap();
    let relatives: Relatives = globals.bind(&q, 1..=1, ()).unwrap();
    let constraints: Constraints = globals.bind(&q, 1..=1, ()).unwrap();
    let pointer = seat.get_pointer(&q, ());
    let _relative = relatives.get_relative_pointer(&pointer, &q, ());

    let surface = compositor.create_surface(&q, ());
    let xdg = wm.get_xdg_surface(&surface, &q, ());
    let window = xdg.get_toplevel(&q, ());
    window.set_fullscreen(None);
    surface.commit();
    queue.roundtrip(&mut game).unwrap();
    let file = tempfile::tempfile().unwrap();
    let bytes = 800 * 480 * 4;
    file.set_len(bytes).unwrap();
    let pool = shm.create_pool(file.as_fd(), bytes as i32, &q, ());
    let buffer = pool.create_buffer(0, 800, 480, 3200, wl_shm::Format::Xrgb8888, &q, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    queue.roundtrip(&mut game).unwrap();

    let motion = |x: f64, delta: Value| {
        viewer.send(json!({"Pointer":{"Motion":{"time":1,"data":[x,0.5],"delta":delta}}}));
    };
    let confine = || loop {
        let (msg, _) = viewer.receive();
        if let Some(area) = msg.get("Confine") {
            return area.clone();
        }
        if msg["Frame"].is_object() {
            viewer.send(json!("Ready"));
        }
    };
    // Viewers without relative motion keep working.
    motion(0.5, Value::Null);
    until(|| {
        queue.roundtrip(&mut game).unwrap();
        game.entered
    });
    let lock = constraints.lock_pointer(&surface, &pointer, None, Lifetime::Persistent, &q, ());
    queue.roundtrip(&mut game).unwrap();
    game.motions = 0;
    // The cursor holds its place while the game follows the mouse.
    motion(0.6, json!([80.0, 0.0, 40.0, 0.0]));
    assert_eq!(confine(), json!([0.5, 0.5, 0.5, 0.5]));
    motion(0.5, json!([12.0, -3.0, 12.0, -3.0]));
    until(|| {
        queue.roundtrip(&mut game).unwrap();
        game.moved.len() == 2
    });
    assert!(game.locked);
    assert_eq!(game.moved, [(80.0, 0.0), (12.0, -3.0)]);
    assert_eq!(game.motions, 0);

    lock.destroy();
    queue.roundtrip(&mut game).unwrap();
    motion(0.6, json!([80.0, 0.0, 80.0, 0.0]));
    assert_eq!(confine(), Value::Null);
    let _confined =
        constraints.confine_pointer(&surface, &pointer, None, Lifetime::Persistent, &q, ());
    queue.roundtrip(&mut game).unwrap();
    motion(0.7, json!([80.0, 0.0, 80.0, 0.0]));
    let area = confine();
    let edge = |i: usize, size: f64| (area[i].as_f64().unwrap() * size).round();
    assert_eq!(
        [
            edge(0, 800.0),
            edge(1, 480.0),
            edge(2, 800.0),
            edge(3, 480.0)
        ],
        [0.0, 0.0, 799.0, 479.0]
    );
    // While you type in a pane next to the game, it can't take the mouse.
    viewer.shortcut(57, false); // N
    motion(0.2, json!([1.0, 0.0, 1.0, 0.0]));
    assert_eq!(confine(), Value::Null);
    game.moved.clear();
    until(|| {
        motion(0.2, json!([1.0, 0.0, 1.0, 0.0]));
        queue.roundtrip(&mut game).unwrap();
        !game.moved.is_empty()
    });
    assert!(!game.confined);
    viewer.shortcut(43, false); // H, back to the game
    motion(0.2, json!([1.0, 0.0, 1.0, 0.0]));
    assert!(confine().is_array());
    // The desktop takes the pointer back even without a constraint change.
    viewer.shortcut(11, false); // 2
    motion(0.7, json!([1.0, 0.0, 1.0, 0.0]));
    assert_eq!(confine(), Value::Null);
}
