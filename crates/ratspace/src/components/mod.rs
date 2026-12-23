//! Native components bundled with Ratspace.
mod activity;
mod artifacts;
mod costs;
mod explorer;
mod monitor;
mod picker;
mod ports;
mod preview;
mod processes;
mod timeline;
mod worktrees;

use clap::ValueEnum;
use ratspace_component::workspace::Scope;

#[derive(Clone, Copy)]
pub(crate) struct Launch<'a> {
    pub name: &'a str,
    pub scope: Scope,
    pub file: Option<&'a str>,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Builtin {
    /// Browse files and Git changes
    Explorer,
    /// Follow progress, requests and errors
    Activity,
    /// Inspect sockets and local services
    Ports,
    /// Inspect running processes and memory use
    Processes,
    /// Review launches, reports and exits
    Timeline,
    /// Watch a text, Markdown or JSON file
    Preview,
    /// Find recent files and open a preview
    Artifacts,
    /// Open a shell in a Git worktree
    Worktrees,
    /// Track session spend and token usage
    Costs,
    /// Choose a component for this pane
    Picker,
}

impl Builtin {
    pub fn catalog() -> Vec<serde_json::Value> {
        Self::value_variants()
            .iter()
            .filter_map(|v| v.to_possible_value())
            .map(|value| {
                serde_json::json!({
                    "name": value.get_name(),
                    "description": value.get_help().map(ToString::to_string)
                })
            })
            .collect()
    }

    pub fn recognizes(name: &str) -> bool {
        Self::from_str(name, false).is_ok()
    }

    pub fn run(self) -> anyhow::Result<()> {
        match self {
            Self::Processes => monitor::run("Processes", "No live processes", processes::rows),
            Self::Timeline => monitor::run("Timeline", "No events yet", timeline::rows),
            Self::Preview => preview::run(),
            Self::Artifacts => monitor::project(
                "Artifacts",
                "No recent files",
                artifacts::rows,
                preview::open,
            ),
            Self::Worktrees => monitor::project(
                "Worktrees",
                "No worktrees",
                worktrees::rows,
                worktrees::open,
            ),
            Self::Costs => monitor::run("Costs", "No session costs reported", costs::rows),
            Self::Picker => picker::run(),
            Self::Explorer => explorer::run(),
            Self::Activity => monitor::run("Activity", "No reported activity", activity::rows),
            Self::Ports => monitor::run("Ports", "No open TCP or UDP sockets", ports::rows),
        }
    }
}
