//! Graphical apps where a desk lives: on a remote desk's machine, shown
//! here through waypipe, or on this one. Windows belong to the pane the app
//! was started for, like windows of programs started in a pane's shell.
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use super::State;
use crate::multiplexer::PaneId;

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
                    .or_else(|| pane.remote_directory().map(str::to_owned))
                    .or_else(|| {
                        desk.and_then(|d| d.cwd.as_ref())
                            .map(|d| d.to_string_lossy().into_owned())
                    })
                    .unwrap_or_else(|| "~".into());
                let mut command = Command::new("waypipe");
                command
                    .arg("ssh")
                    .args(&machine.ssh_args)
                    .args(["-o", "BatchMode=yes"])
                    .arg(machine.destination())
                    .arg(remote_command(&cwd, argv));
                command
            }
            None => {
                let mut command = Command::new(&argv[0]);
                command.args(&argv[1..]);
                let dir = cwd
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
            .stderr(Stdio::null());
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
        // Forget apps that have exited.
        self.launched
            .retain(|pid, _| std::path::Path::new(&format!("/proc/{pid}")).exists());
        self.launched.insert(pid, owner);
        std::thread::spawn(move || child.wait());
        Ok(pid)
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
    }
}
