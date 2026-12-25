//! Desktop notifications when a program's status needs attention: an
//! agent that waits for input, is done or failed.
use std::{
    io::{BufRead, BufReader},
    os::unix::net::UnixStream,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use rustc_hash::FxHashMap;
use serde_json::json;

use super::State;
use crate::{config::NotificationsConfig, multiplexer::PaneId, terminal::status::State as Status};

/// Repeats of the same status within this window don't notify again.
const QUIET: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Notifier {
    pub(super) config: NotificationsConfig,
    last: FxHashMap<PaneId, (Status, Instant)>,
    /// The command failed to start: stop trying until the config changes.
    broken: bool,
}

impl Notifier {
    pub(super) fn new(config: &NotificationsConfig) -> Self {
        Self {
            config: config.clone(),
            ..Self::default()
        }
    }

    pub(super) fn configure(&mut self, config: &NotificationsConfig) {
        self.config = config.clone();
        self.broken = false;
    }
}

impl State {
    /// Called whenever a pane's status changed.
    pub(super) fn notify_status(&mut self, pane: PaneId, status: Status, detail: &str) {
        let notifier = &mut self.notifier;
        if !notifier.config.enabled
            || notifier.broken
            || notifier.config.command.is_empty()
            || !notifier.config.states.contains(&status)
        {
            notifier.last.remove(&pane);
            return;
        }
        if notifier
            .last
            .get(&pane)
            .is_some_and(|(last, at)| *last == status && at.elapsed() < QUIET)
        {
            return;
        }
        notifier.last.insert(pane, (status, Instant::now()));
        let Some(mux) = self.multiplexer.as_ref() else {
            return;
        };
        let watching = mux.active_pane_id() == pane
            && mux.pane_is_visible(pane)
            && self.app_focus.is_none()
            && self.pane_mode.is_none();
        if watching && !self.notifier.config.focused {
            return;
        }
        let Some(owner) = mux.pane(pane) else {
            return;
        };
        let app = owner
            .statuses()
            .records()
            .find(|(report, _)| report.state == status)
            .and_then(|(report, inherited)| report.app.as_deref().or(inherited))
            .map(str::to_owned);
        let name = app.unwrap_or_else(|| owner.title().to_owned());
        let title = match status {
            Status::Blocked => format!("{name} needs you"),
            Status::Done => format!("{name} is done"),
            Status::Error => format!("{name} failed"),
            Status::Working => format!("{name} is working"),
            Status::Idle | Status::Clear => format!("{name} is idle"),
        };
        let desk = mux
            .desk_for_pane(pane)
            .and_then(|id| mux.desk(id))
            .map(|desk| desk.name.clone())
            .unwrap_or_default();
        let body = if detail.is_empty() {
            desk
        } else if desk.is_empty() {
            detail.to_owned()
        } else {
            format!("{detail}\n{desk}")
        };
        let socket = self.environment.get("RATSPACE_SOCKET").cloned();
        let command = self.notifier.config.command.clone();
        let mut child = match Command::new(&command[0])
            .args(&command[1..])
            .args([title, body])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                eprintln!("ratspace: notifications: run {}: {error}", command[0]);
                self.notifier.broken = true;
                return;
            }
        };
        let id = pane.external();
        // The command waits for the notification to close: its answer
        // focuses the pane, through the API like any client.
        thread::spawn(move || {
            let picked = child.stdout.take().is_some_and(|stdout| {
                BufReader::new(stdout)
                    .lines()
                    .map_while(Result::ok)
                    .any(|line| line.trim() == "focus")
            });
            let _ = child.wait();
            if picked
                && let Some(socket) = socket
                && let Ok(stream) = UnixStream::connect(socket)
            {
                let _ = ratspace_component::workspace::request(
                    stream,
                    "pane.focus",
                    &json!({"id": id}),
                );
            }
        });
    }
}
