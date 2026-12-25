//! Desks: switching, opening and closing them, and where their terminals run.
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use ratatui::layout::Rect;

use super::State;
use crate::{
    config::{DesksConfig, MachineConfig, ProjectConfig},
    multiplexer::{DeskInfo, Pane},
    terminal::pty::{CommandSpec, Remote},
};

/// The desk part of the config, kept for opening desks and listing projects.
#[derive(Clone, Debug, Default)]
pub(in crate::compositor) struct DeskSettings {
    pub config: DesksConfig,
    pub machines: Vec<MachineConfig>,
    pub projects: Vec<ProjectConfig>,
}

impl DeskSettings {
    pub(in crate::compositor) fn from_config(config: &crate::config::Config) -> Self {
        Self {
            config: config.desks.clone(),
            machines: config.machines.clone(),
            projects: config.projects.clone(),
        }
    }

    pub(in crate::compositor) fn machine(&self, name: &str) -> Option<&MachineConfig> {
        self.machines.iter().find(|m| m.name == name)
    }

    /// Configured projects, then local Git checkouts under the project roots.
    pub(in crate::compositor) fn projects(&self) -> Vec<Project> {
        let mut projects: Vec<Project> = self
            .projects
            .iter()
            .map(|p| Project {
                name: p.name.clone(),
                path: p.path.clone(),
                machine: p.machine.clone(),
                layout: p.layout.clone(),
            })
            .collect();
        for root in &self.config.project_roots {
            let Some(dir) = expand_home(root) else {
                continue;
            };
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut found: Vec<_> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.join(".git").exists())
                .collect();
            found.sort();
            for path in found {
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let Some(text) = path.to_str() else {
                    continue;
                };
                if projects
                    .iter()
                    .any(|p| p.machine.is_none() && expand_home(&p.path).as_deref() == Some(&path))
                {
                    continue;
                }
                let name = if projects.iter().any(|p| p.name == name) {
                    text.to_owned()
                } else {
                    name.to_owned()
                };
                projects.push(Project {
                    name,
                    path: text.to_owned(),
                    machine: None,
                    layout: Default::default(),
                });
            }
        }
        projects
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub(in crate::compositor) struct Project {
    pub name: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(skip_serializing_if = "crate::multiplexer::LayoutDefaults::is_empty")]
    pub layout: crate::multiplexer::LayoutDefaults,
}

/// What to open a desk for. Everything is optional: a bare request opens a
/// local desk in the home directory.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::compositor) struct DeskRequest {
    pub name: Option<String>,
    pub project: Option<String>,
    pub machine: Option<String>,
    pub cwd: Option<String>,
    #[serde(default)]
    pub meta: std::collections::BTreeMap<String, serde_json::Value>,
    /// Open the home desk (the only fields used are name and meta).
    #[serde(default)]
    pub home: bool,
    /// Open it behind the active desk, without switching to it.
    #[serde(default)]
    pub background: bool,
}

/// Expands a leading "~" to the local home directory.
pub(in crate::compositor) fn expand_home(path: &str) -> Option<PathBuf> {
    if path == "~" {
        return dirs::home_dir();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return Some(dirs::home_dir()?.join(rest));
    }
    Path::new(path).is_absolute().then(|| PathBuf::from(path))
}

/// Whether a directory can be given to another machine's login shell:
/// absolute or "~/…", without the quote and backslash that shells such as
/// fish read differently inside single quotes.
pub(in crate::compositor) fn remote_path_ok(path: &str) -> bool {
    (path == "~" || path.starts_with("~/") || path.starts_with('/'))
        && !path.contains(['\\', '\''])
        && !path.contains(char::is_control)
        && path.len() <= 4096
}

/// argv for running `argv` on a machine over plain ssh, in `cwd` there.
fn ssh_command(machine: &MachineConfig, cwd: &str, argv: &[String]) -> Vec<String> {
    let mut command = vec!["ssh".to_owned()];
    command.extend(machine.ssh_args.iter().cloned());
    command.extend([
        "-t".to_owned(),
        machine.destination().to_owned(),
        "--".to_owned(),
    ]);
    let words: Vec<String> = argv.iter().map(|word| shell_quote(word)).collect();
    command.push(format!(
        "cd {} && exec {}",
        remote_dir(cwd),
        words.join(" ")
    ));
    command
}

/// Single-quotes a word for a POSIX shell.
fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// A remote directory for `cd`, with "~/" left for the remote shell to expand.
fn remote_dir(path: &str) -> String {
    if path == "~" {
        return "~".into();
    }
    match path.strip_prefix("~/") {
        Some(rest) => format!("~/{}", shell_quote(rest)),
        None => shell_quote(path),
    }
}

/// argv for a login shell on a machine, starting in `cwd` when it exists there.
pub(in crate::compositor) fn ssh_shell(machine: &MachineConfig, cwd: Option<&str>) -> Vec<String> {
    let mut argv = vec!["ssh".to_owned()];
    argv.extend(machine.ssh_args.iter().cloned());
    argv.extend([
        "-t".to_owned(),
        machine.destination().to_owned(),
        "--".to_owned(),
    ]);
    let cd = cwd
        .map(|dir| format!("cd {} 2>/dev/null; ", remote_dir(dir)))
        .unwrap_or_default();
    argv.push(format!("{cd}exec $SHELL -l"));
    argv
}

impl State {
    /// The command a new terminal in the active desk starts with.
    pub(super) fn new_shell_spec(&self) -> Option<CommandSpec> {
        let mux = self.multiplexer.as_ref()?;
        let desk = mux.active_desk();
        let inherited = self
            .desks
            .config
            .inherit_cwd
            .then(|| {
                let pane = mux
                    .active_pane()
                    .filter(|pane| pane.component_name().is_none() && pane.is_open())?;
                if desk.is_remote() {
                    pane.remote_directory().map(PathBuf::from)
                } else {
                    pane.working_directory()
                }
            })
            .flatten()
            // A desk's directory wins over one the pane left it for.
            .filter(|dir| {
                desk.cwd
                    .as_deref()
                    .is_none_or(|cwd| within(dir, cwd, desk.is_remote()))
            });
        self.shell_spec_for(desk, inherited)
    }

    /// Sets a desk's directory (new terminals start there) and name.
    pub(super) fn set_desk(
        &mut self,
        id: u64,
        cwd: Option<String>,
        name: Option<String>,
    ) -> Result<(), crate::api::RpcError> {
        use crate::api::RpcError;
        let mux = self
            .multiplexer
            .as_ref()
            .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
        let desk = mux.desk(id).ok_or_else(|| RpcError::not_found("desk"))?;
        if let Some(cwd) = &cwd {
            if desk.home {
                return Err(RpcError::invalid("the home desk has no directory"));
            }
            if desk.is_remote() {
                if !remote_path_ok(cwd) {
                    return Err(RpcError::invalid(
                        "cwd on another machine is absolute or ~/…, without ' or \\",
                    ));
                }
            } else if !expand_home(cwd).is_some_and(|dir| dir.is_dir())
                || cwd.contains(char::is_control)
            {
                return Err(RpcError::invalid(
                    "cwd must be an existing absolute directory",
                ));
            }
        }
        if let Some(name) = &name {
            if desk.home {
                return Err(RpcError::invalid(
                    "the home desk is named by [desks] home_name",
                ));
            }
            if name.is_empty() || name.len() > 64 || name.contains(char::is_control) {
                return Err(RpcError::invalid(
                    "desk names are 1 to 64 characters, single line",
                ));
            }
            if mux
                .desks()
                .iter()
                .any(|d| &d.info.name == name && d.info.id != id)
            {
                return Err(RpcError::invalid("another desk has that name"));
            }
        }
        let mux = self
            .multiplexer
            .as_mut()
            .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
        let desk = mux
            .desk_mut(id)
            .ok_or_else(|| RpcError::not_found("desk"))?;
        if let Some(cwd) = cwd {
            // Another directory: no longer the project's desk.
            if desk.cwd.as_deref() != Some(Path::new(&cwd)) {
                desk.project = None;
            }
            desk.cwd = Some(cwd.into());
        }
        if let Some(name) = name {
            desk.name = name;
        }
        self.redraw_terminal()?;
        self.request_redraw();
        Ok(())
    }

    /// Names the home desk as the config does.
    pub(in crate::compositor) fn apply_home_name(&mut self) {
        let name = self.desks.config.home_name.clone();
        if name.is_empty() || name.len() > 64 || name.contains(char::is_control) {
            return;
        }
        if let Some(mux) = self.multiplexer.as_mut()
            && let Some(id) = mux.home_desk()
            && !mux
                .desks()
                .iter()
                .any(|d| d.info.name == name && d.info.id != id)
            && let Some(desk) = mux.desk_mut(id)
        {
            desk.name = name;
        }
    }

    pub(super) fn shell_spec_for(
        &self,
        desk: &DeskInfo,
        inherited: Option<PathBuf>,
    ) -> Option<CommandSpec> {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        if let Some(name) = &desk.machine {
            let machine = self.desks.machine(name)?;
            let cwd = inherited
                .as_deref()
                .and_then(Path::to_str)
                .filter(|dir| remote_path_ok(dir))
                .or_else(|| {
                    desk.cwd
                        .as_deref()
                        .and_then(Path::to_str)
                        .filter(|dir| remote_path_ok(dir))
                });
            return Some(CommandSpec {
                argv: ssh_shell(machine, cwd),
                cwd: home,
                label: None,
                remote: Some(Remote {
                    machine: machine.clone(),
                    cwd: cwd.unwrap_or("~").to_owned(),
                    argv: Vec::new(),
                    term: None,
                    instance: None,
                }),
            });
        }
        let cwd = inherited
            .or_else(|| {
                desk.cwd
                    .as_deref()
                    .and_then(|p| p.to_str())
                    .and_then(expand_home)
            })
            .filter(|dir| dir.is_dir())?;
        Some(CommandSpec {
            argv: Vec::new(),
            cwd,
            label: None,
            remote: None,
        })
    }

    /// Selects a desk with its own active tab, pane and windows.
    pub(super) fn switch_desk(&mut self, id: u64) -> Result<bool> {
        let changed = self
            .multiplexer
            .as_mut()
            .is_some_and(|mux| mux.switch_desk(id));
        if !changed {
            return Ok(false);
        }
        self.after_desk_change()?;
        Ok(true)
    }

    fn after_desk_change(&mut self) -> Result<()> {
        self.pending_pane_geometry = None;
        self.tab_transition = None;
        // Show the bar briefly, with the new desk's name and tabs.
        self.tab_notice = Some(std::time::Instant::now());
        if self.space.visible {
            self.sync_space_layout();
            self.sync_space_focus();
        }
        self.set_app_focus(self.focused_window_for_active_pane());
        self.resize_terminal()?;
        self.request_redraw();
        Ok(())
    }

    /// Opens a desk and selects it. A home request selects the home desk,
    /// opening it again if it was closed.
    pub(super) fn open_desk(&mut self, request: DeskRequest) -> Result<u64, crate::api::RpcError> {
        use crate::api::RpcError;
        let mux = self
            .multiplexer
            .as_ref()
            .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
        if request.home
            && (request.project.is_some() || request.machine.is_some() || request.cwd.is_some())
        {
            return Err(RpcError::invalid(
                "a home desk has no project, machine or directory",
            ));
        }
        if request.home
            && let Some(id) = mux.home_desk()
        {
            if !request.background {
                self.switch_desk(id)?;
            }
            return Ok(id);
        }
        let mut info = if request.home {
            let mut home = DeskInfo::home();
            if request.name.is_none() && !self.desks.config.home_name.is_empty() {
                home.name = self.desks.config.home_name.clone();
            }
            home
        } else {
            DeskInfo::default()
        };
        if let Some(name) = &request.project {
            let project = self
                .desks
                .projects()
                .into_iter()
                .find(|p| &p.name == name)
                .ok_or_else(|| RpcError::not_found("project"))?;
            info.project = Some(project.name);
            info.machine = project.machine;
            info.cwd = Some(project.path.into());
            info.layout = project.layout;
        }
        if let Some(machine) = request.machine {
            info.machine = Some(machine);
        }
        if let Some(cwd) = request.cwd {
            info.cwd = Some(cwd.into());
        }
        if let Some(machine) = &info.machine
            && self.desks.machine(machine).is_none()
        {
            return Err(RpcError::not_found("machine"));
        }
        if info.is_remote()
            && let Some(cwd) = info.cwd.as_deref().and_then(Path::to_str)
            && !remote_path_ok(cwd)
        {
            return Err(RpcError::invalid(
                "cwd on another machine is absolute or ~/…, without ' or \\",
            ));
        }
        if !info.is_remote()
            && let Some(cwd) = &info.cwd
            && !cwd
                .to_str()
                .and_then(expand_home)
                .is_some_and(|dir| dir.is_dir())
        {
            return Err(RpcError::invalid(
                "cwd must be an existing absolute directory",
            ));
        }
        info.meta = request.meta;
        let named = request.name.is_some();
        let base = request
            .name
            .or_else(|| info.home.then(|| info.name.clone()))
            .or_else(|| info.project.clone())
            .or_else(|| info.machine.clone())
            .or_else(|| {
                info.cwd
                    .as_deref()
                    .and_then(Path::file_name)
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "desk".into());
        // Names taken from a project, machine or directory are cut to fit.
        let base = if named {
            base
        } else {
            truncate(&base.replace(char::is_control, ""), 60)
        };
        if base.is_empty() || base.len() > 64 || base.contains(char::is_control) {
            return Err(RpcError::invalid(
                "desk names are 1 to 64 characters, single line",
            ));
        }
        info.name = unique_name(mux, &base);
        let spec = self.shell_spec_for(&info, None);
        let (cols, rows) = self.terminal_size();
        let content = self.pane_style.inner_area(Rect::new(0, 0, cols, rows));
        if content.width == 0 || content.height == 0 {
            return Err(RpcError::new(-32000, "not enough space"));
        }
        let pane = Pane::spawn(
            content.width,
            content.height,
            &self.socket_name,
            &self.environment,
            mux.next_pane_id(),
            spec.as_ref(),
        )
        .context("start the desk's first terminal")?;
        if self.idle() {
            self.dismiss_splash();
        }
        let name = info.name.clone();
        let mux = self
            .multiplexer
            .as_mut()
            .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
        if request.background {
            let (id, pane) = mux.create_desk_behind(info, pane);
            self.api.record(pane, "Desk opened", &name);
            self.redraw_terminal()?;
            self.request_redraw();
            return Ok(id);
        }
        let (id, pane) = mux.create_desk(info, pane);
        self.api.record(pane, "Desk opened", &name);
        self.after_desk_change()?;
        Ok(id)
    }

    /// Runs `argv` in a new tab of `desk`, on the desk's machine, in `cwd`
    /// there (the desk's directory by default). A desk that isn't active
    /// stays behind: nothing on screen changes.
    pub(super) fn run_in_desk(
        &mut self,
        desk: u64,
        argv: Vec<String>,
        cwd: Option<String>,
        label: Option<String>,
        tab: Option<usize>,
    ) -> Result<crate::multiplexer::PaneId, crate::api::RpcError> {
        use crate::api::RpcError;
        let mux = self
            .multiplexer
            .as_ref()
            .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
        let info = mux.desk(desk).ok_or_else(|| RpcError::not_found("desk"))?;
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let desk_cwd = info
            .cwd
            .as_deref()
            .and_then(Path::to_str)
            .map(str::to_owned);
        let spec = match &info.machine {
            Some(name) => {
                let machine = self
                    .desks
                    .machine(name)
                    .ok_or_else(|| RpcError::not_found("machine"))?
                    .clone();
                let dir = cwd.or(desk_cwd).unwrap_or_else(|| "~".into());
                if !remote_path_ok(&dir) {
                    return Err(RpcError::invalid(
                        "cwd on another machine is absolute or ~/…, without ' or \\",
                    ));
                }
                // Plain ssh (the fallback) hands it to the login shell there.
                if argv.iter().any(|word| word.contains(['\'', '\\'])) {
                    return Err(RpcError::invalid(
                        "on another machine, commands can't contain ' or \\ (its login shell may not be POSIX)",
                    ));
                }
                CommandSpec {
                    argv: ssh_command(&machine, &dir, &argv),
                    cwd: home,
                    label,
                    remote: Some(Remote {
                        machine,
                        cwd: dir,
                        argv,
                        term: None,
                        instance: None,
                    }),
                }
            }
            None => {
                let dir = match cwd {
                    Some(dir) => expand_home(&dir)
                        .filter(|dir| dir.is_dir())
                        .ok_or_else(|| {
                            RpcError::invalid("cwd must be an existing absolute directory")
                        })?,
                    None => desk_cwd
                        .as_deref()
                        .and_then(expand_home)
                        .filter(|dir| dir.is_dir())
                        .unwrap_or(home),
                };
                CommandSpec {
                    argv,
                    cwd: dir,
                    label,
                    remote: None,
                }
            }
        };
        if mux.active_desk().id == desk {
            let id = mux.next_pane_id();
            self.spawn_tab(tab, Some(&spec))?;
            return Ok(id);
        }
        let (cols, rows) = self.terminal_size();
        let content = self.pane_style.inner_area(Rect::new(0, 0, cols, rows));
        if content.width == 0 || content.height == 0 {
            return Err(RpcError::new(-32000, "not enough space"));
        }
        let pane = Pane::spawn(
            content.width,
            content.height,
            &self.socket_name,
            &self.environment,
            mux.next_pane_id(),
            Some(&spec),
        )
        .context("start the command")?;
        let mux = self
            .multiplexer
            .as_mut()
            .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
        let id = mux
            .add_tab_behind(desk, pane, tab)
            .ok_or_else(|| RpcError::not_found("desk"))?;
        self.redraw_terminal()?;
        self.request_redraw();
        Ok(id)
    }

    /// Desk key bindings.
    pub(super) fn desk_action(
        &mut self,
        action: crate::multiplexer::MultiplexerAction,
    ) -> Result<()> {
        use crate::multiplexer::MultiplexerAction;
        let Some(mux) = self.multiplexer.as_ref() else {
            return Ok(());
        };
        let target = match action {
            MultiplexerAction::NextDesk => mux.adjacent_desk(1),
            MultiplexerAction::PreviousDesk => mux.adjacent_desk(-1),
            MultiplexerAction::LastDesk => mux.previous_desk(),
            MultiplexerAction::HomeDesk => {
                if mux.home_desk().is_none() {
                    self.open_desk(DeskRequest {
                        home: true,
                        ..DeskRequest::default()
                    })
                    .map_err(|e| anyhow::anyhow!(e.message))?;
                    return Ok(());
                }
                mux.home_desk()
            }
            _ => None,
        };
        if let Some(id) = target {
            self.switch_desk(id)?;
        }
        Ok(())
    }

    /// Closes every pane of a desk; the desk goes with its last pane.
    pub(super) fn close_desk(&mut self, id: u64) -> Result<usize> {
        let panes = self
            .multiplexer
            .as_ref()
            .and_then(|mux| {
                mux.desks()
                    .into_iter()
                    .find(|d| d.info.id == id)
                    .map(|d| d.panes)
            })
            .unwrap_or_default();
        for pane in &panes {
            self.request_close_pane(*pane)?;
        }
        Ok(panes.len())
    }
}

/// Whether `dir` is `cwd` or inside it. A remote "~/x" matches any home
/// directory's "x", since the remote home isn't known here.
fn within(dir: &Path, cwd: &Path, remote: bool) -> bool {
    let Some(text) = cwd.to_str() else {
        return false;
    };
    let cwd = if remote {
        match text.strip_prefix("~/") {
            Some(rest) => {
                let rest = Path::new(rest);
                return dir.ancestors().any(|a| {
                    a.ends_with(rest) && a.parent().is_some_and(|p| p.components().count() >= 2)
                });
            }
            None if text == "~" => return true,
            None => cwd.to_path_buf(),
        }
    } else {
        match expand_home(text) {
            // The pane's directory comes resolved, from /proc.
            Some(cwd) => std::fs::canonicalize(&cwd).unwrap_or(cwd),
            None => return false,
        }
    };
    dir.starts_with(cwd)
}

/// "name", or "name 2", "name 3"... when a desk already has the name.
fn truncate(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim_end().to_owned()
}

/// `base`, or `base N` when taken, never past 64 bytes.
fn unique_name(mux: &crate::multiplexer::Multiplexer, base: &str) -> String {
    let taken = |name: &str| mux.desks().iter().any(|d| d.info.name == name);
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| {
            let suffix = format!(" {n}");
            format!("{}{suffix}", truncate(base, 64 - suffix.len()))
        })
        .find(|name| !taken(name))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desk_directory_wins_over_one_the_pane_left_it_for() {
        let home = dirs::home_dir().unwrap();
        let home = std::fs::canonicalize(&home).unwrap_or(home);
        let project = home.join("src/app");
        assert!(within(&project.join("lib"), Path::new("~/src/app"), false));
        assert!(within(&project, Path::new("~/src/app"), false));
        assert!(!within(&home, Path::new("~/src/app"), false));
        assert!(!within(
            &home.join("src/application"),
            Path::new("~/src/app"),
            false
        ));
        let remote = Path::new("/home/me/src/app/lib");
        assert!(within(remote, Path::new("~/src/app"), true));
        assert!(within(remote, Path::new("/home/me/src/app"), true));
        assert!(!within(Path::new("/home/me"), Path::new("~/src/app"), true));
        assert!(!within(
            Path::new("/home/me/src/other"),
            Path::new("~/src/app"),
            true
        ));
        assert!(within(Path::new("/srv"), Path::new("~"), true));
    }

    #[test]
    fn remote_directories_avoid_what_login_shells_disagree_on() {
        assert!(remote_path_ok("~"));
        assert!(remote_path_ok("~/src/my app"));
        assert!(remote_path_ok("/srv/x"));
        assert!(!remote_path_ok("src/x"));
        assert!(!remote_path_ok("/tmp/a\\'; echo hi; #"));
        assert!(!remote_path_ok("/tmp/it's"));
        assert!(!remote_path_ok("/tmp/a\nb"));
    }

    #[test]
    fn ssh_shell_starts_in_the_remote_directory() {
        let machine = MachineConfig {
            name: "box".into(),
            ssh: Some("me@box".into()),
            ssh_args: vec!["-p".into(), "2222".into()],
            transport: Default::default(),
            ratspace: None,
            gui: false,
        };
        assert_eq!(
            ssh_shell(&machine, Some("~/src/it's")),
            [
                "ssh",
                "-p",
                "2222",
                "-t",
                "me@box",
                "--",
                "cd ~/'src/it'\\''s' 2>/dev/null; exec $SHELL -l"
            ]
        );
        assert_eq!(ssh_shell(&machine, None).last().unwrap(), "exec $SHELL -l");
    }
}
