//! Graphical apps where a desk lives: on a remote desk's machine, shown
//! here through waypipe, or on this one. Windows belong to the pane the app
//! was started for, like windows of programs started in a pane's shell.
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
};

use anyhow::{Context, Result, bail};
use rustc_hash::FxHashMap;
use smithay::reexports::wayland_server::{Client, DisplayHandle};

use super::State;
use crate::multiplexer::PaneId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;

/// Apps that run on another machine and show here through waypipe. They
/// don't get the globals that control this session (virtual keyboards and
/// the clipboard in the background): another machine's programs can start
/// them.
fn remote_apps() -> &'static Mutex<FxHashMap<u32, u64>> {
    static APPS: OnceLock<Mutex<FxHashMap<u32, u64>>> = OnceLock::new();
    APPS.get_or_init(Mutex::default)
}

/// Numbers each launch: a PID can be reused once its app ended.
static LAUNCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Whether `pid` or one of its parents is such an app.
fn is_remote_app(mut pid: u32) -> bool {
    let apps = remote_apps().lock().unwrap_or_else(|p| p.into_inner());
    if apps.is_empty() {
        return false;
    }
    for _ in 0..32 {
        if apps.contains_key(&pid) {
            return true;
        }
        let Some(parent) = std::fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|line| line.strip_prefix("PPid:")?.trim().parse::<u32>().ok())
            })
        else {
            return false;
        };
        if parent <= 1 || parent == pid {
            return false;
        }
        pid = parent;
    }
    false
}

/// A global filter for the globals that control this session: not for
/// apps of other machines.
pub(super) fn local_clients_only(
    display: &DisplayHandle,
) -> impl Fn(&Client) -> bool + Send + Sync + 'static {
    let display = display.clone();
    move |client| {
        client
            .get_credentials(&display)
            .ok()
            .and_then(|credentials| u32::try_from(credentials.pid).ok())
            .is_none_or(|pid| !is_remote_app(pid))
    }
}

/// Whether the window's app runs on another machine.
pub(super) fn remote_surface(display: &DisplayHandle, surface: &WlSurface) -> bool {
    use smithay::reexports::wayland_server::Resource;
    surface
        .client()
        .and_then(|client| client.get_credentials(display).ok())
        .and_then(|credentials| u32::try_from(credentials.pid).ok())
        .is_some_and(is_remote_app)
}

/// An app that ended, and why it failed if it did.
pub(super) struct Ended {
    pid: u32,
    launch: u64,
    owner: PaneId,
    failure: Option<String>,
}

fn ended() -> &'static Mutex<Vec<Ended>> {
    static ENDED: OnceLock<Mutex<Vec<Ended>>> = OnceLock::new();
    ENDED.get_or_init(Mutex::default)
}

/// Quotes a word for a POSIX shell.
pub(crate) fn shell_quote(word: &str) -> String {
    if !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./=:,@%+".contains(&b))
    {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// The remote command line: change to `cwd` there ("~" is home), then run
/// `argv`.
fn remote_command(cwd: &str, argv: &[String]) -> String {
    let cd = match cwd {
        "" | "~" => "cd".to_owned(),
        _ => match cwd.strip_prefix("~/") {
            Some(rest) => format!("cd \"$HOME\"/{}", shell_quote(rest)),
            None => format!("cd {}", shell_quote(cwd)),
        },
    };
    let argv: Vec<String> = argv.iter().map(|word| shell_quote(word)).collect();
    format!("{cd} 2>/dev/null; exec {}", argv.join(" "))
}

/// What `waypipe ssh` runs there. ssh joins its arguments into one line
/// for the remote shell, which must hand waypipe a program: `sh -c` and
/// the script as one quoted word.
fn remote_argv(cwd: &str, argv: &[String]) -> [String; 3] {
    [
        "sh".into(),
        "-c".into(),
        shell_quote(&remote_command(cwd, argv)),
    ]
}

impl State {
    /// Launches what programs in `pane`'s terminal asked for; failures
    /// show in the terminal.
    pub(super) fn launch_requested(&mut self, pane: PaneId, launches: Vec<(Vec<String>, String)>) {
        // Borrowing ends before launching: `self` is free again.
        for (argv, cwd) in launches {
            if let Err(error) = self.launch_app(pane, &argv, Some(&cwd), false) {
                let notice = format!("\r\n\x1b[0;2m[ratspace] {error:#}\x1b[0m\r\n");
                if let Some(pane) = self.multiplexer.as_mut().and_then(|m| m.pane_mut(pane)) {
                    let _ = pane.process_output(notice.as_bytes());
                }
            }
        }
    }

    /// Starts `argv` for `owner`'s desk: on its machine when the desk is
    /// remote (unless `local`), else here. Returns the process ID here.
    pub(super) fn launch_app(
        &mut self,
        owner: PaneId,
        argv: &[String],
        cwd: Option<&str>,
        local: bool,
    ) -> Result<u32> {
        if argv.is_empty() || argv[0].is_empty() {
            bail!("no command to launch");
        }
        let mux = self.multiplexer.as_ref().context("no workspace")?;
        let pane = mux.pane(owner).context("no such pane")?;
        let desk = mux.desk_for_pane(owner).and_then(|id| mux.desk(id));
        let machine = desk
            .and_then(|desk| desk.machine.as_deref())
            .filter(|_| !local);
        let mut command = match machine {
            Some(name) => {
                let machine = self
                    .desks
                    .machine(name)
                    .with_context(|| format!("no machine {name} in the config"))?;
                if !machine.gui {
                    bail!(
                        "graphical apps of {name} are off: set gui = true for it (it needs waypipe on both machines), or launch with --local"
                    );
                }
                let cwd = cwd
                    .map(str::to_owned)
                    .filter(|cwd| !cwd.is_empty())
                    .or_else(|| pane.remote_directory().map(str::to_owned))
                    .or_else(|| {
                        desk.and_then(|d| d.cwd.as_ref())
                            .map(|d| d.to_string_lossy().into_owned())
                    })
                    .filter(|cwd| super::desks::remote_path_ok(cwd))
                    .unwrap_or_else(|| "~".into());
                // The command goes through the login shell there, which
                // may read quotes and backslashes differently (fish).
                if argv.iter().any(|word| word.contains(['\'', '\\'])) {
                    bail!(
                        "on another machine, launched commands can't contain ' or \\ (its login shell may not be POSIX)"
                    );
                }
                let mut command = Command::new("waypipe");
                command
                    .arg("ssh")
                    .args(&machine.ssh_args)
                    .args(["-o", "BatchMode=yes"])
                    .arg(machine.destination())
                    .args(remote_argv(&cwd, argv));
                command
            }
            None => {
                let mut command = Command::new(&argv[0]);
                command.args(&argv[1..]);
                let dir = cwd
                    .filter(|cwd| !cwd.is_empty())
                    .map(std::path::PathBuf::from)
                    .or_else(|| pane.working_directory())
                    .or_else(|| {
                        desk.and_then(|d| d.cwd.clone())
                            .filter(|_| desk.is_some_and(|d| d.machine.is_none()))
                    })
                    .filter(|dir| dir.is_dir());
                if let Some(dir) = dir {
                    command.current_dir(dir);
                }
                command
            }
        };
        command
            .envs(&self.environment)
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env("RATSPACE_SOURCE_PANE", owner.external())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = command.spawn().with_context(|| {
            format!(
                "start {}",
                if machine.is_some() {
                    "waypipe"
                } else {
                    &argv[0]
                }
            )
        })?;
        let pid = child.id();
        let launch = LAUNCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.launched.insert(pid, (owner, launch));
        if machine.is_some() {
            remote_apps()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(pid, launch);
        }
        let name = argv[0].clone();
        // The end of what it said, for a failure. Read apart from waiting:
        // something it started may keep the pipe open.
        let (said_tx, said_rx) = std::sync::mpsc::channel();
        if let Some(mut stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut said = Vec::new();
                let mut chunk = [0u8; 4096];
                while let Ok(read) = stderr.read(&mut chunk) {
                    if read == 0 {
                        break;
                    }
                    said.extend_from_slice(&chunk[..read]);
                    if said.len() > 2048 {
                        said.drain(..said.len() - 2048);
                    }
                }
                let _ = said_tx.send(said);
            });
        }
        std::thread::spawn(move || {
            let status = child.wait();
            let said = said_rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap_or_default();
            let failure = match status {
                Ok(status) if status.success() => None,
                // Closed by its user, or by Ratspace.
                Ok(status) if std::os::unix::process::ExitStatusExt::signal(&status).is_some() => {
                    None
                }
                Ok(status) => {
                    let said = String::from_utf8_lossy(&said);
                    let said = said
                        .trim()
                        .lines()
                        .last()
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    Some(if said.is_empty() {
                        format!("{name} ended with {status}")
                    } else {
                        format!("{name} ended with {status}: {said}")
                    })
                }
                Err(error) => Some(format!("{name}: {error}")),
            };
            ended()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(Ended {
                    pid,
                    launch,
                    owner,
                    failure,
                });
        });
        Ok(pid)
    }

    /// Forgets apps that ended, and shows failures in their pane.
    pub(in crate::compositor) fn reap_launches(&mut self) {
        let ended = std::mem::take(&mut *ended().lock().unwrap_or_else(|p| p.into_inner()));
        if ended.is_empty() {
            return;
        }
        // Only the entries of the launch that ended: its PID may be another
        // app's by now.
        let mut remote = remote_apps().lock().unwrap_or_else(|p| p.into_inner());
        for app in &ended {
            if remote.get(&app.pid) == Some(&app.launch) {
                remote.remove(&app.pid);
            }
        }
        drop(remote);
        for app in ended {
            if self
                .launched
                .get(&app.pid)
                .is_some_and(|(_, launch)| *launch == app.launch)
            {
                self.launched.remove(&app.pid);
            }
            let Some(failure) = app.failure else {
                continue;
            };
            let notice = format!(
                "\r\n\x1b[0;2m[ratspace] {}\x1b[0m\r\n",
                failure.replace(|c: char| c.is_control(), " ")
            );
            if let Some(pane) = self
                .multiplexer
                .as_mut()
                .and_then(|m| m.pane_mut(app.owner))
            {
                let _ = pane.process_output(notice.as_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_commands_are_quoted() {
        assert_eq!(shell_quote("firefox"), "firefox");
        assert_eq!(shell_quote("it's here"), "'it'\\''s here'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(
            remote_command("~/src/my app", &["code".into(), ".".into()]),
            "cd \"$HOME\"/'src/my app' 2>/dev/null; exec code ."
        );
        assert_eq!(
            remote_command(
                "/srv",
                &["sh".into(), "-c".into(), "echo $HOME; rm x".into()]
            ),
            "cd /srv 2>/dev/null; exec sh -c 'echo $HOME; rm x'"
        );
        assert_eq!(
            remote_command("~", &["xterm".into()]),
            "cd 2>/dev/null; exec xterm"
        );
        // One word for the remote shell, which runs it under waypipe.
        assert_eq!(
            remote_argv("/srv", &["xterm".into()])[2],
            "'cd /srv 2>/dev/null; exec xterm'"
        );
    }
}
