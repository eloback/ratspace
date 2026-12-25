//! Saving the session and restoring it at startup.
use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use ratatui::layout::Rect;

use super::State;
use crate::{
    multiplexer::{
        DeskInfo, Multiplexer, Pane, PaneId,
        session::{SavedApp, SavedPane, Session},
    },
    terminal::pty::CommandSpec,
};

#[derive(Default)]
pub(super) struct SessionState {
    pub(super) restore: bool,
    /// Apps to start again on restore.
    pub(super) apps: Vec<crate::config::AppRule>,
    /// The session last written, to skip writing it again.
    last: Option<String>,
    /// Apps a restored session starts once Ratspace runs.
    pending: Vec<(PaneId, Vec<String>, bool)>,
}

pub(super) fn session_path() -> Option<PathBuf> {
    Some(dirs::state_dir()?.join("ratspace").join("session.json"))
}

impl SessionState {
    pub(super) fn new(config: &crate::config::Config) -> Self {
        Self {
            restore: config.session.restore,
            apps: config.session.apps.clone(),
            last: None,
            pending: Vec::new(),
        }
    }
}

impl State {
    /// Writes the session when it changed.
    pub(in crate::compositor) fn save_session(&mut self) -> Result<()> {
        if !self.session.restore {
            return Ok(());
        }
        let Some(mux) = self.multiplexer.as_ref() else {
            return Ok(());
        };
        let mut session = mux.save();
        session.apps = self.saved_apps();
        let text = serde_json::to_string_pretty(&session)?;
        if self.session.last.as_deref() == Some(text.as_str()) {
            return Ok(());
        }
        let path = session_path().context("no state directory")?;
        write_atomic(&path, &text)?;
        self.session.last = Some(text);
        Ok(())
    }

    /// The saved session's desks and tabs, their terminals attached again
    /// or started over; none if there is nothing to restore.
    pub(in crate::compositor) fn restore_session(&mut self) -> Option<Multiplexer> {
        if !self.session.restore {
            return None;
        }
        let path = session_path()?;
        let text = fs::read_to_string(&path).ok()?;
        let session: Session = match serde_json::from_str(&text) {
            Ok(session) => session,
            Err(error) => {
                eprintln!("ratspace: ignoring {}: {error}", path.display());
                return None;
            }
        };
        let (cols, rows) = self.terminal_size();
        let content = self.pane_style.inner_area(Rect::new(0, 0, cols, rows));
        let (cols, rows) = (content.width.max(1), content.height.max(1));
        let mux = Multiplexer::restore(&session, |saved, desk| {
            let mut pane = self.restore_pane(saved, desk, cols, rows)?;
            pane.restore = saved.restore.clone();
            pane.font_scale = saved.font_scale.clamp(0.25, 4.0);
            Some(pane)
        });
        self.session.last = Some(text);
        if crate::host::enabled() {
            // Terminals of an earlier run that the session doesn't know
            // (started after its last save, before a crash) would run
            // forever, detached: hang them up.
            crate::host::client::kill_detached_local();
        }
        // Apps the config starts again, for panes that came back.
        if let Some(mux) = &mux {
            let mut seen = std::collections::HashSet::new();
            for app in &session.apps {
                let pane = PaneId::from_index(app.pane);
                if let Some(rule) = self
                    .session
                    .apps
                    .iter()
                    .find(|rule| rule.app_id == app.app_id)
                    && !rule.command.is_empty()
                    && mux.pane(pane).is_some()
                    && seen.insert(app.app_id.clone())
                {
                    let local = app.local
                        && mux
                            .desk_for_pane(pane)
                            .and_then(|id| mux.desk(id))
                            .is_some_and(|desk| desk.machine.is_some());
                    self.session
                        .pending
                        .push((pane, rule.command.clone(), local));
                }
            }
        }
        mux
    }

    /// Windows of apps the config starts again, with their panes.
    fn saved_apps(&self) -> Vec<SavedApp> {
        use smithay::wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData};
        if self.session.apps.is_empty() {
            return Vec::new();
        }
        let mut apps: Vec<SavedApp> = self
            .window_panes
            .iter()
            .filter_map(|(surface, pane)| {
                let app_id = with_states(surface, |states| {
                    states
                        .data_map
                        .get::<XdgToplevelSurfaceData>()
                        .and_then(|data| data.lock().ok())
                        .and_then(|data| data.app_id.clone())
                })?;
                self.session
                    .apps
                    .iter()
                    .any(|rule| rule.app_id == app_id)
                    .then(|| SavedApp {
                        app_id,
                        pane: pane.index(),
                        local: !super::launch::remote_surface(&self.display_handle, surface),
                    })
            })
            .collect();
        // One per app: a second start would only add a window to the
        // first (single-instance apps), or fail.
        apps.sort_by(|a, b| (&a.app_id, a.pane).cmp(&(&b.app_id, b.pane)));
        apps.dedup_by(|a, b| a.app_id == b.app_id);
        apps
    }

    /// Starts the apps a restored session had open.
    pub(in crate::compositor) fn start_saved_apps(&mut self) {
        for (pane, argv, local) in std::mem::take(&mut self.session.pending) {
            if let Err(error) = self.launch_app(pane, &argv, None, local) {
                eprintln!("ratspace: start {} again: {error:#}", argv[0]);
            }
        }
    }

    pub(super) fn restore_pane(
        &self,
        saved: &SavedPane,
        desk: &DeskInfo,
        cols: u16,
        rows: u16,
    ) -> Option<Pane> {
        if let Some(term) = saved.term
            && saved.machine.is_none()
            && crate::host::enabled()
        {
            match Pane::attach(
                cols,
                rows,
                term,
                saved.instance.as_deref(),
                saved.label.clone(),
            ) {
                Ok(pane) => return Some(pane),
                Err(error) => eprintln!("ratspace: terminal {term}: {error:#}; starting over"),
            }
        }
        let spec = if desk.is_remote() {
            let mut spec = self.shell_spec_for(desk, saved.remote_cwd.as_ref().map(PathBuf::from));
            // A restore command runs through the machine's daemon; plain
            // SSH falls back to a shell.
            if let Some(remote) = spec.as_mut().and_then(|s| s.remote.as_mut()) {
                // Attach again when the machine answers; start over if the
                // terminal is gone.
                if saved.machine.as_deref() == desk.machine.as_deref() {
                    remote.term = saved.term;
                    remote.instance = saved.instance.clone();
                }
                if let Some(argv) = saved.restore.as_ref().filter(|argv| !argv.is_empty()) {
                    remote.argv = argv.clone();
                }
            }
            spec
        } else {
            let cwd = saved.cwd.clone().filter(|dir| dir.is_dir());
            match &saved.restore {
                Some(argv) if !argv.is_empty() => Some(CommandSpec {
                    argv: argv.clone(),
                    cwd: cwd
                        .or_else(|| self.shell_spec_for(desk, None).map(|s| s.cwd))
                        .or_else(dirs::home_dir)?,
                    label: saved.label.clone(),
                    remote: None,
                }),
                _ => self.shell_spec_for(desk, cwd),
            }
        };
        Pane::spawn(
            cols,
            rows,
            &self.socket_name,
            &self.environment,
            PaneId::from_index(saved.id),
            spec.as_ref(),
        )
        .inspect_err(|error| eprintln!("ratspace: restore a pane: {error:#}"))
        .ok()
    }
}

fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let directory = path.parent().context("session path has no directory")?;
    fs::create_dir_all(directory)?;
    // It names commands and directories: keep it private.
    let temporary = directory.join(format!(".session.json.{}", std::process::id()));
    {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(text.as_bytes())?;
    }
    fs::rename(&temporary, path)?;
    Ok(())
}
