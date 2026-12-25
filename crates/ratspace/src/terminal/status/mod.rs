//! Program status records belong to the PTY, independent of screen, tab and focus.
mod osc;
pub(super) use osc::REPLY;

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

const MAX_RECORDS: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub(crate) enum State {
    Idle,
    Working,
    Blocked,
    Done,
    Error,
    Clear,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Permission,
    Question,
    Auth,
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize, clap::Args)]
#[serde(deny_unknown_fields)]
pub(crate) struct Report {
    pub state: State,
    /// Single-line description of the current status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Record path within the pane, e.g. build/tests. Defaults to the root.
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Progress percentage for working or blocked programs.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    /// What a blocked program is waiting for.
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    /// Program identifier.
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// Short display label.
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

fn valid_id(id: &str) -> bool {
    id.len() <= 128
        && id
            .split('/')
            .enumerate()
            .all(|(i, part)| i < 8 && segment(part))
}

fn segment(value: &str) -> bool {
    (1..=32).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
}

impl Report {
    fn new(state: State) -> Self {
        Self {
            state,
            id: None,
            kind: None,
            progress: None,
            app: None,
            title: None,
            message: None,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.id.as_deref().is_some_and(|id| !valid_id(id)) {
            return Err("invalid status record id");
        }
        if self.app.as_deref().is_some_and(|app| !segment(app)) {
            return Err("invalid status app");
        }
        if let Some(progress) = self.progress
            && (progress > 100 || !matches!(self.state, State::Working | State::Blocked))
        {
            return Err("progress must be 0..100 and requires working or blocked");
        }
        if self.kind.is_some() && self.state != State::Blocked {
            return Err("kind requires blocked");
        }
        for (text, limit) in [(&self.title, 192), (&self.message, 2048)] {
            if let Some(text) = text
                && (text.len() > limit || text.contains(char::is_control))
            {
                return Err("status text exceeds its limit or contains control characters");
            }
        }
        Ok(())
    }

    /// The report as an OSC 7501 sequence, as a program would write it.
    pub fn to_osc(&self) -> Vec<u8> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let state = match self.state {
            State::Idle => "idle",
            State::Working => "working",
            State::Blocked => "blocked",
            State::Done => "done",
            State::Error => "error",
            State::Clear => "clear",
        };
        let mut out = format!("\x1b]7501;state={state}");
        if let Some(id) = &self.id {
            out.push_str(&format!(":id={id}"));
        }
        if let Some(app) = &self.app {
            out.push_str(&format!(":app={app}"));
        }
        if let Some(kind) = self.kind {
            let kind = match kind {
                Kind::Permission => "permission",
                Kind::Question => "question",
                Kind::Auth => "auth",
            };
            out.push_str(&format!(":kind={kind}"));
        }
        if let Some(progress) = self.progress {
            out.push_str(&format!(":progress={progress}"));
        }
        if let Some(message) = &self.message {
            out.push_str(&format!(":msg={}", STANDARD.encode(message)));
        }
        if let Some(title) = &self.title {
            out.push_str(&format!(":title={}", STANDARD.encode(title)));
        }
        out.push('\x07');
        out.into_bytes()
    }

    pub fn priority(&self) -> u8 {
        match self.state {
            State::Blocked => 4,
            State::Error => 3,
            State::Working => 2,
            State::Done => 1,
            State::Idle | State::Clear => 0,
        }
    }
}

#[derive(Default)]
pub(crate) struct Statuses {
    // Update order also supplies a stable tie break and bounded eviction.
    records: Vec<Report>,
    // Recompute only when records change, never during rendering or ordinary PTY output.
    indicator: Option<usize>,
    // Pending journal entry, true for a removal, false for the newest record.
    change: Option<bool>,
    rich: bool,
    scanner: osc::Scanner,
}

impl Statuses {
    /// Resolve inherited app names once per snapshot, without copying report text.
    pub fn records(&self) -> impl Iterator<Item = (&Report, Option<&str>)> {
        let mut apps = None;
        self.records.iter().map(move |report| {
            if report.app.is_some() || report.id.is_none() {
                return (report, None);
            }
            // Only panes with child records need a parent lookup table.
            let apps = apps.get_or_insert_with(|| {
                self.records
                    .iter()
                    .filter_map(|r| Some((r.id.as_deref(), r.app.as_deref()?)))
                    .collect::<FxHashMap<_, _>>()
            });
            let mut path = report.id.as_deref();
            while let Some(id) = path {
                path = id.rsplit_once('/').map(|(prefix, _)| prefix);
                if let Some(&app) = apps.get(&path) {
                    return (report, Some(app));
                }
            }
            (report, None)
        })
    }

    pub fn indicator(&self) -> Option<&Report> {
        self.indicator.map(|index| &self.records[index])
    }

    /// Coalesce bursts of OSC progress updates within a single PTY read.
    pub fn take_change(&mut self) -> Option<(State, &str)> {
        if self.change.take()? {
            return Some((State::Clear, ""));
        }
        let r = self.records.last()?;
        Some((
            r.state,
            r.message
                .as_deref()
                .or(r.title.as_deref())
                .or(r.id.as_deref())
                .unwrap_or_default(),
        ))
    }

    fn update_indicator(&mut self) {
        self.indicator = self
            .records
            .iter()
            .enumerate()
            .filter(|(_, report)| report.priority() > 0)
            .max_by_key(|(_, report)| report.priority())
            .map(|(index, _)| index);
    }

    fn retain(&mut self, keep: impl FnMut(&Report) -> bool) -> bool {
        let before = self.records.len();
        self.records.retain(keep);
        if self.records.len() == before {
            return false;
        }
        self.change = Some(true);
        self.update_indicator();
        true
    }

    pub fn report(&mut self, report: Report) -> bool {
        // Explicitly clearing the entire pane also restores legacy progress
        // for the next command. OSC 7501 itself takes precedence until RIS.
        if report.state != State::Clear {
            self.rich = true;
        } else if report.id.is_none() {
            self.rich = false;
        }
        self.apply(report)
    }

    fn apply(&mut self, report: Report) -> bool {
        if report.state == State::Clear {
            let Some(id) = report.id else {
                return self.retain(|_| false);
            };
            return self.retain(|r| {
                !r.id
                    .as_deref()
                    .and_then(|path| path.strip_prefix(&id))
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            });
        }
        if self.records.last() == Some(&report) {
            return false;
        }
        if let Some(index) = self.records.iter().position(|r| r.id == report.id) {
            self.records.remove(index);
        } else if self.records.len() == MAX_RECORDS {
            self.records.remove(0);
        }
        self.records.push(report);
        self.change = Some(false);
        self.update_indicator();
        true
    }
}

#[cfg(test)]
mod tests;
