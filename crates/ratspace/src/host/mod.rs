//! The host daemon (`ratspace host`) keeps terminals running when the
//! compositor stops, so a session can be restored, and serves terminals of
//! other machines over `ssh machine ratspace host bridge`.
pub(crate) mod client;
pub(crate) mod protocol;
mod repaint;
pub(crate) mod server;

use std::{
    os::unix::{net::UnixStream, process::CommandExt},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use clap::Subcommand;

static ENABLED: AtomicBool = AtomicBool::new(false);
static KEEP: AtomicBool = AtomicBool::new(true);

/// Whether this compositor's local terminals outlive it: only when a
/// restored session can attach them again.
pub(crate) fn keep() -> bool {
    KEEP.load(Ordering::Relaxed)
}

pub(crate) fn set_keep(keep: bool) {
    if KEEP.swap(keep, Ordering::Relaxed) != keep {
        client::update_keep(keep);
    }
}

/// Whether new terminals run in the host daemon.
pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub(crate) fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Points the stable compositor socket path at `socket`; shells the
/// daemon keeps use it to reach whichever compositor runs now.
pub(crate) fn link_api_socket(socket: &std::path::Path) -> Result<std::path::PathBuf> {
    let directory = server::directory();
    std::fs::create_dir_all(&directory)?;
    std::fs::set_permissions(
        &directory,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    let link = directory.join("compositor.sock");
    let temporary = directory.join(".compositor.sock.tmp");
    let _ = std::fs::remove_file(&temporary);
    std::os::unix::fs::symlink(socket, &temporary)?;
    std::fs::rename(&temporary, &link)?;
    Ok(link)
}

/// Connects to the local daemon, starting it if none runs.
pub(crate) fn connect_or_start() -> Result<UnixStream> {
    let path = server::socket_path();
    if let Ok(stream) = UnixStream::connect(&path) {
        return Ok(stream);
    }
    let exe = std::env::current_exe().context("find the Ratspace executable")?;
    let mut command = Command::new(exe);
    command
        .args(["host", "serve"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove("RATSPACE_PANE")
        .env_remove("RATSPACE_SOCKET");
    // The daemon outlives the compositor: give it a session of its own.
    unsafe {
        command.pre_exec(|| {
            smithay::reexports::rustix::process::setsid()?;
            Ok(())
        });
    }
    let mut child = command.spawn().context("start the host daemon")?;
    thread::spawn(move || child.wait());
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match UnixStream::connect(&path) {
            Ok(stream) => return Ok(stream),
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(error).context("connect to the host daemon"),
        }
    }
}

#[derive(Subcommand)]
pub(crate) enum HostCommand {
    /// Run the host daemon in the foreground (it starts on demand).
    Serve,
    /// Relay stdin and stdout to the host daemon, starting it if needed.
    Bridge,
    /// List the terminals the host daemon runs.
    List,
    /// Stop the host daemon and every terminal it runs.
    Stop,
}

impl HostCommand {
    pub(crate) fn run(self, json: bool) -> Result<()> {
        match self {
            Self::Serve => server::serve(),
            Self::Bridge => server::bridge(),
            Self::List => {
                let Ok(stream) = UnixStream::connect(server::socket_path()) else {
                    if json {
                        println!("[]");
                    }
                    return Ok(());
                };
                let reader = stream.try_clone()?;
                let terms =
                    client::Connection::open(Box::new(reader), Box::new(stream), None, true)?
                        .list()?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&terms)?);
                    return Ok(());
                }
                for term in terms {
                    let state = match (term.exited, term.attached) {
                        (true, _) => "exited",
                        (false, true) => "attached",
                        (false, false) => "detached",
                    };
                    println!(
                        "{:>4}  {:<8}  {:>7}  {}  {}",
                        term.term,
                        state,
                        term.pid.map(|p| p.to_string()).unwrap_or_default(),
                        term.command.unwrap_or_default(),
                        term.cwd.unwrap_or_default(),
                    );
                }
                Ok(())
            }
            Self::Stop => {
                // The lock is free when no daemon runs: never trust a stale pid.
                let directory = server::directory();
                let Ok(lock) = std::fs::File::open(directory.join("host.lock")) else {
                    return Ok(());
                };
                use smithay::reexports::rustix::fs::{FlockOperation, flock};
                if flock(&lock, FlockOperation::NonBlockingLockShared).is_ok() {
                    let _ = std::fs::remove_file(directory.join("host.pid"));
                    return Ok(());
                }
                let Ok(pid) = std::fs::read_to_string(directory.join("host.pid")) else {
                    return Ok(());
                };
                let pid: i32 = pid.trim().parse().context("read the daemon's pid")?;
                // Signal only a host daemon, whatever the file says.
                let command = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
                let args: Vec<&[u8]> = command.split(|b| *b == 0).collect();
                if !args
                    .windows(2)
                    .any(|w| w == [b"host".as_slice(), b"serve".as_slice()])
                {
                    anyhow::bail!("process {pid} is not a host daemon");
                }
                if let Some(pid) = smithay::reexports::rustix::process::Pid::from_raw(pid) {
                    let _ = smithay::reexports::rustix::process::kill_process(
                        pid,
                        smithay::reexports::rustix::process::Signal::TERM,
                    );
                }
                Ok(())
            }
        }
    }
}
