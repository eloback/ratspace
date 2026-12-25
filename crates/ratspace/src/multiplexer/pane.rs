mod title;

use anyhow::Result;
use crossterm::event::Event;
use ratatui::buffer::Buffer;
use std::{collections::HashMap, ffi::OsStr, path::Path, thread};

use super::{PaneId, component::Component};
use crate::terminal::{
    Terminal,
    pty::{OutputPoll, PtySession},
    status::Statuses,
};

/// A layout leaf owns either a shell session or a native component.
pub(crate) struct Pane {
    /// Text scale relative to the workspace grid, independent of the Space camera.
    pub font_scale: f32,
    pub label: Option<String>,
    pub command: Option<String>,
    pub sources: Vec<PaneId>,
    pub output: serde_json::Value,
    /// What a restored session runs here when the terminal is gone.
    pub restore: Option<Vec<String>>,
    title: String,
    content: Content,
    open: bool,
}

enum Content {
    Shell {
        terminal: Box<Terminal>,
        pty: PtySession,
        reaped: bool,
    },
    Component(Box<Component>),
}

impl Pane {
    pub(crate) fn process_id(&self) -> Option<u32> {
        match &self.content {
            Content::Shell { pty, .. } => pty.process_id(),
            Content::Component(c) => Some(c.pid()),
        }
    }

    pub(crate) fn new(
        cols: u16,
        rows: u16,
        wayland_display: &OsStr,
        environment: &HashMap<String, String>,
        id: PaneId,
    ) -> Result<Self> {
        Self::spawn(cols, rows, wayland_display, environment, id, None)
    }

    pub(crate) fn spawn(
        cols: u16,
        rows: u16,
        wayland_display: &OsStr,
        environment: &HashMap<String, String>,
        id: PaneId,
        spec: Option<&crate::terminal::pty::CommandSpec>,
    ) -> Result<Self> {
        Ok(Self {
            font_scale: 1.0,
            title: match spec {
                Some(spec) => spec.label.clone().unwrap_or_else(|| {
                    title::shell(spec.argv.first().map(String::as_str), &spec.cwd)
                }),
                None => std::env::current_dir()
                    .map(|cwd| title::shell(None, &cwd))
                    .unwrap_or_default(),
            },
            label: spec.and_then(|s| s.label.clone()),
            sources: vec![],
            output: serde_json::Value::Null,
            restore: None,
            // A terminal on another machine runs its remote argv, not ssh.
            command: spec.and_then(|s| match &s.remote {
                Some(remote) => remote.argv.first().cloned(),
                None => s.argv.first().cloned(),
            }),
            content: Content::Shell {
                terminal: Box::new(Terminal::new(cols, rows)?),
                pty: PtySession::new(
                    cols,
                    rows,
                    wayland_display,
                    environment,
                    &id.external(),
                    spec,
                )?,
                reaped: false,
            },
            open: true,
        })
    }

    /// A pane for a terminal the host daemon already runs.
    /// A pane for a terminal the local host daemon already runs.
    pub(crate) fn attach(
        cols: u16,
        rows: u16,
        term: u64,
        instance: Option<&str>,
        label: Option<String>,
    ) -> Result<Self> {
        let pty = PtySession::attach_local(term, instance, cols, rows)?;
        Ok(Self {
            font_scale: 1.0,
            title: label.clone().unwrap_or_default(),
            label,
            sources: vec![],
            output: serde_json::Value::Null,
            restore: None,
            command: None,
            content: Content::Shell {
                terminal: Box::new(Terminal::new(cols, rows)?),
                pty,
                reaped: false,
            },
            open: true,
        })
    }

    /// Graphical apps programs in the pane's terminal asked for.
    pub(crate) fn take_launches(&mut self) -> Vec<(Vec<String>, String)> {
        match &mut self.content {
            Content::Shell { pty, .. } => pty.take_launches(),
            Content::Component(_) => Vec::new(),
        }
    }

    /// Whether the last output was a host daemon's repaint of the screen.
    pub(crate) fn output_replayed(&self) -> bool {
        match &self.content {
            Content::Shell { pty, .. } => pty.replayed(),
            Content::Component(_) => false,
        }
    }

    /// The host daemon's terminal behind the pane, if it runs one: its ID,
    /// the machine of that daemon (`None` for this one) and the daemon's run.
    pub(crate) fn host_term(&self) -> Option<(u64, Option<&str>, Option<&str>)> {
        match &self.content {
            Content::Shell { pty, .. } => pty
                .hosted()
                .and_then(|h| Some((h.term()?, h.machine(), h.instance()))),
            Content::Component(_) => None,
        }
    }

    /// The directory of a terminal on another machine, there.
    pub(crate) fn remote_directory(&self) -> Option<&str> {
        match &self.content {
            Content::Shell { pty, .. } => pty
                .hosted()
                .filter(|h| h.machine().is_some())
                .and_then(|h| h.info().cwd.as_deref()),
            Content::Component(_) => None,
        }
    }

    pub(crate) fn component(
        launch: crate::components::Launch<'_>,
        cwd: &Path,
        display: &OsStr,
        env: &HashMap<String, String>,
        id: PaneId,
        source: Option<PaneId>,
    ) -> Result<Self> {
        let component = Component::spawn(launch, cwd, display, env, id, source)?;
        Ok(Self {
            font_scale: 1.0,
            title: title::component(launch.name),
            label: None,
            command: None,
            sources: source.into_iter().collect(),
            output: serde_json::Value::Null,
            restore: None,
            content: Content::Component(Box::new(component)),
            open: true,
        })
    }

    pub(crate) fn working_directory(&self) -> Option<std::path::PathBuf> {
        let cwd = |pid| {
            std::fs::read_link(format!("/proc/{pid}/cwd"))
                .ok()
                .filter(|path| path.is_dir())
        };
        if let Content::Shell { pty, .. } = &self.content
            && let Some(path) = pty.foreground_pid().and_then(cwd)
        {
            return Some(path);
        }
        self.process_id().and_then(cwd)
    }

    pub(crate) fn source(&self) -> Option<PaneId> {
        self.sources.first().copied()
    }

    pub(crate) fn scope(&self) -> Option<ratspace_component::workspace::Scope> {
        match &self.content {
            Content::Component(c) => Some(c.scope),
            _ => None,
        }
    }

    pub(crate) fn set_scope(&mut self, scope: ratspace_component::workspace::Scope) -> Result<()> {
        let Content::Component(c) = &mut self.content else {
            anyhow::bail!("not a component")
        };
        anyhow::ensure!(
            !self.sources.is_empty() || scope == ratspace_component::workspace::Scope::Workspace,
            "Source pane closed"
        );
        c.scope = scope;
        Ok(())
    }

    pub(crate) fn invalidate(&mut self) {
        if let Content::Component(c) = &mut self.content {
            c.invalidate();
        }
    }

    pub(crate) fn component_name(&self) -> Option<&str> {
        match &self.content {
            Content::Component(c) => Some(&c.name),
            _ => None,
        }
    }

    pub(crate) fn component_frame(&self) -> Option<&Buffer> {
        match &self.content {
            Content::Component(c) => c
                .frame
                .as_ref()
                .filter(|b| (b.area.width, b.area.height) == c.size),
            _ => None,
        }
    }

    pub(crate) fn component_event(&self, event: Event) -> bool {
        if let Content::Component(c) = &self.content {
            c.send(event)
        } else {
            false
        }
    }

    pub(crate) fn terminal(&self) -> Option<&Terminal> {
        match &self.content {
            Content::Shell { terminal, .. } => Some(terminal),
            _ => None,
        }
    }

    pub(crate) fn terminal_mut(&mut self) -> Option<&mut Terminal> {
        match &mut self.content {
            Content::Shell { terminal, .. } => Some(terminal),
            _ => None,
        }
    }

    pub(crate) fn statuses(&self) -> &Statuses {
        match &self.content {
            Content::Shell { terminal, .. } => &terminal.statuses,
            Content::Component(c) => &c.statuses,
        }
    }

    pub(crate) fn statuses_mut(&mut self) -> &mut Statuses {
        match &mut self.content {
            Content::Shell { terminal, .. } => &mut terminal.statuses,
            Content::Component(c) => &mut c.statuses,
        }
    }

    pub(crate) fn process_output(&mut self, bytes: &[u8]) -> Result<()> {
        if let Content::Shell { terminal, pty, .. } = &mut self.content {
            let replies = terminal.process_output(bytes)?;
            if !replies.is_empty() {
                pty.write(&replies)?;
            }
        }
        Ok(())
    }

    pub(crate) fn poll_output(&mut self, visible: bool, focused: bool) -> OutputPoll {
        if !self.open {
            return OutputPoll::Closed;
        }
        let output = match &mut self.content {
            Content::Shell { pty, .. } => pty.poll_output(),
            Content::Component(c) => c.poll(visible, focused),
        };
        if matches!(output, OutputPoll::Closed) {
            self.open = false;
        }
        output
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn has_input_capacity(&self, len: usize) -> bool {
        matches!(&self.content,Content::Shell {pty,..} if pty.has_input_capacity(len))
    }

    pub(crate) fn write_to_shell(&mut self, bytes: &[u8]) -> Result<()> {
        if let Content::Shell { pty, .. } = &mut self.content {
            pty.write(bytes)?;
        }
        Ok(())
    }

    pub(crate) fn size(&self) -> (u16, u16) {
        match &self.content {
            Content::Component(c) => c.size,
            Content::Shell { terminal, .. } => {
                let window = terminal.screen().window();
                (window.cols(), window.rows())
            }
        }
    }

    /// Fit the pane's own grid inside its allocated workspace cells.
    pub(crate) fn fit(&mut self, width: u16, height: u16, global_scale: f32) -> Result<()> {
        let (cols, rows) = grid_size(width, height, self.font_scale * global_scale);
        if self.size() != (cols, rows) {
            self.resize(cols, rows)?;
        }
        Ok(())
    }

    pub(crate) fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        match &mut self.content {
            Content::Shell { terminal, pty, .. } => {
                let report = terminal.resize(cols, rows)?;
                if self.open {
                    if let Some(report) = report {
                        pty.write(&report)?;
                    }
                    pty.resize(cols, rows)?;
                }
            }
            Content::Component(c) => c.resize(cols, rows),
        }
        Ok(())
    }

    pub(crate) fn wait(&mut self) -> Result<u32> {
        if let Content::Shell { pty, reaped, .. } = &mut self.content
            && !*reaped
        {
            let code = pty.wait()?;
            *reaped = true;
            return Ok(code);
        }
        Ok(0)
    }

    pub(crate) fn close(self) -> thread::JoinHandle<()> {
        match self.content {
            Content::Shell { pty, .. } => pty.close(),
            Content::Component(c) => thread::spawn(move || drop(c)),
        }
    }
}

fn grid_size(width: u16, height: u16, scale: f32) -> (u16, u16) {
    let cells = |n| (f32::from(n) / scale).round().max(1.0) as u16;
    (cells(width), cells(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_grid_fits_its_allocation_and_never_becomes_empty() {
        assert_eq!(grid_size(80, 24, 1.0), (80, 24));
        assert_eq!(grid_size(80, 24, 1.25), (64, 19));
        assert_eq!(grid_size(80, 24, 0.5), (160, 48));
        assert_eq!(grid_size(1, 0, 3.0), (1, 1));
    }
}
