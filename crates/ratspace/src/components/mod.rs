//! Native components bundled with Ratspace.
mod activity;
mod explorer;
mod monitor;
mod ports;

use clap::ValueEnum;
use ratspace_component::workspace::Scope;

#[derive(Clone, Copy)]
pub(crate) struct Launch<'a> {
    pub name: &'a str,
    pub scope: Scope,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Builtin {
    Explorer,
    Activity,
    Ports,
}

impl Builtin {
    pub fn recognizes(name: &str) -> bool {
        Self::from_str(name, false).is_ok()
    }

    pub fn run(self) -> anyhow::Result<()> {
        match self {
            Self::Explorer => explorer::run(),
            Self::Activity => monitor::run("Activity", "No reported activity", activity::rows),
            Self::Ports => monitor::run("Ports", "No open TCP or UDP sockets", ports::rows),
        }
    }
}
