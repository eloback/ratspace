//! Native components bundled with Ratspace.
mod activity;
mod agents;
mod artifacts;
mod costs;
mod desk_directory;
mod desks;
mod explorer;
mod fuzzy;
mod monitor;
mod new_desk;
mod picker;
mod ports;
mod preview;
mod processes;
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
    /// Switch desks, or open one for a project
    Desks,
    /// Find agents on every desk, by name or status, and go to one
    Agents,
    /// Open a desk on a machine, with one terminal
    NewDesk,
    /// Set this desk's directory and name
    DeskDirectory,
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
            Self::Processes => monitor::run("No live processes", processes::rows),
            Self::Preview => preview::run(),
            Self::Artifacts => monitor::project("No recent files", artifacts::rows, preview::open),
            Self::Worktrees => monitor::project("No worktrees", worktrees::rows, worktrees::open),
            Self::Costs => monitor::costs(),
            Self::Picker => picker::run(),
            Self::Desks => desks::run(),
            Self::Agents => agents::run(),
            Self::NewDesk => new_desk::run(),
            Self::DeskDirectory => desk_directory::run(),
            Self::Explorer => explorer::run(),
            Self::Activity => monitor::run("No reported activity", activity::rows),
            Self::Ports => monitor::run("No open TCP or UDP sockets", ports::rows),
        }
    }
}
