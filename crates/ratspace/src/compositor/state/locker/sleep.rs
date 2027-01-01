//! Lock before the machine sleeps, whoever asked for it: a closed lid, the
//! power button or `systemctl suspend`. A logind delay inhibitor holds sleep
//! back until the lock is on the display, so waking never shows the desktop.
//! Logind limits that wait (5 seconds by default), so nothing here can block it.
use super::State;
use anyhow::{Result, anyhow};
use smithay::reexports::calloop::{EventLoop, channel};
use std::thread;
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::OwnedFd,
};

const NAME: &str = "org.freedesktop.login1";

fn inhibit(manager: &Proxy) -> zbus::Result<OwnedFd> {
    manager.call(
        "Inhibit",
        &("sleep", "Ratspace", "Lock the screen", "delay"),
    )
}

/// Send the inhibitor before each sleep. Dropping it lets the machine sleep.
fn watch(conn: &Connection, sender: &channel::Sender<OwnedFd>) -> zbus::Result<()> {
    let manager = Proxy::new(
        conn,
        NAME,
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let signals = manager.receive_signal("PrepareForSleep")?;
    let mut held = Some(inhibit(&manager)?);
    for signal in signals {
        if signal.body().deserialize::<bool>()? {
            if let Some(fd) = held.take()
                && sender.send(fd).is_err()
            {
                break;
            }
        } else if held.is_none() {
            held = Some(inhibit(&manager)?);
        }
    }
    Ok(())
}

impl super::Screen {
    fn delay_sleep(&mut self, inhibitor: OwnedFd) {
        if !self.shown {
            self.sleep = Some(inhibitor);
        }
    }
}

impl State {
    /// For a display that Ratspace owns. In a window, locking is up to the
    /// desktop around it.
    pub(in crate::compositor) fn lock_before_sleep(
        &mut self,
        event_loop: &EventLoop<'static, Self>,
    ) -> Result<()> {
        let (sender, receiver) = channel::channel();
        event_loop
            .handle()
            .insert_source(receiver, |event, _, state| {
                if let channel::Event::Msg(inhibitor) = event {
                    state.prepare_for_sleep(inhibitor);
                }
            })
            .map_err(|e| anyhow!("register sleep events: {e:?}"))?;
        thread::Builder::new()
            .name("ratspace-sleep".into())
            .spawn(move || {
                if let Err(e) = Connection::system().and_then(|conn| watch(&conn, &sender)) {
                    eprintln!("spacelock: cannot lock before sleep: {e}");
                }
            })?;
        Ok(())
    }

    fn prepare_for_sleep(&mut self, inhibitor: OwnedFd) {
        if !self.locker.config.lock_on_sleep {
            return;
        }
        self.lock_screen(None);
        if let Some(screen) = &mut self.locker.screen {
            screen.delay_sleep(inhibitor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{ErrorKind, Read},
        os::unix::net::UnixStream,
        sync::mpsc,
        time::Duration,
    };
    use zbus::{blocking::connection::Builder, object_server::SignalEmitter};

    /// Hands out one end of a socket, which reports when the other is dropped.
    struct Login(mpsc::Sender<UnixStream>);

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Login {
        fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> OwnedFd {
            assert_eq!((what, mode), ("sleep", "delay"));
            let (ours, theirs) = UnixStream::pair().unwrap();
            ours.set_read_timeout(Some(Duration::from_millis(50)))
                .unwrap();
            self.0.send(ours).unwrap();
            std::os::fd::OwnedFd::from(theirs).into()
        }

        #[zbus(signal)]
        async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
    }

    fn held(mut inhibitor: &UnixStream) -> bool {
        match inhibitor.read(&mut [0]) {
            Ok(n) => n != 0,
            Err(e) => {
                assert_eq!(e.kind(), ErrorKind::WouldBlock);
                true
            }
        }
    }

    #[test]
    fn each_sleep_waits_until_its_inhibitor_is_dropped() {
        let (a, b) = UnixStream::pair().unwrap();
        let (taken, inhibitors) = mpsc::channel();
        let login = thread::spawn(move || {
            Builder::async_io_unix_stream(a)
                .server(zbus::Guid::generate())
                .unwrap()
                .p2p()
                .serve_at("/org/freedesktop/login1", Login(taken))
                .unwrap()
                .build()
                .unwrap()
        });
        let conn = Builder::async_io_unix_stream(b).p2p().build().unwrap();
        let login = login.join().unwrap();
        let (sender, receiver) = channel::channel();
        thread::spawn(move || watch(&conn, &sender));
        let sleeping = |start: bool| {
            login
                .emit_signal(
                    None::<&str>,
                    "/org/freedesktop/login1",
                    "org.freedesktop.login1.Manager",
                    "PrepareForSleep",
                    &start,
                )
                .unwrap()
        };
        let wait = Duration::from_secs(5);
        for _ in 0..2 {
            let inhibitor = inhibitors.recv_timeout(wait).unwrap();
            assert!(held(&inhibitor));
            sleeping(true);
            let locking = receiver.recv().unwrap();
            assert!(held(&inhibitor), "slept before the lock was shown");
            drop(locking);
            assert!(!held(&inhibitor));
            // Take the next one only after waking.
            assert!(inhibitors.try_recv().is_err());
            sleeping(false);
        }
    }

    #[test]
    fn sleep_waits_for_the_first_lock_frame_only() {
        let inhibitor = || {
            let (ours, theirs) = UnixStream::pair().unwrap();
            ours.set_read_timeout(Some(Duration::from_millis(50)))
                .unwrap();
            (ours, OwnedFd::from(std::os::fd::OwnedFd::from(theirs)))
        };
        let mut screen = super::super::Screen::new(&Default::default(), (800, 600));
        let (ours, theirs) = inhibitor();
        screen.delay_sleep(theirs);
        assert!(held(&ours));
        screen.presented();
        assert!(!held(&ours));
        // Already locked when the lid closes.
        let (ours, theirs) = inhibitor();
        screen.delay_sleep(theirs);
        assert!(!held(&ours));
    }
}
