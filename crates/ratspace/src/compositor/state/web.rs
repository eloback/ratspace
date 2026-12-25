//! The web app's server: a `ratspace web serve` child process while
//! `[web]` is enabled, talking to this compositor over its API socket.
use std::{
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use super::State;
use crate::config::WebConfig;

#[derive(Default)]
pub(super) struct Web {
    pub(super) config: WebConfig,
    server: Option<(WebConfig, Child)>,
    /// When it was last started or checked: a server that keeps failing
    /// (its address taken, say) is started again only now and then.
    started: Option<Instant>,
    checked: Option<Instant>,
}

impl Drop for Web {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Web {
    pub(super) fn new(config: &WebConfig) -> Self {
        Self {
            config: config.clone(),
            server: None,
            started: None,
            checked: None,
        }
    }

    fn stop(&mut self) {
        if let Some((_, mut child)) = self.server.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl State {
    /// Restarts the web app's server if it ended, now and then.
    pub(in crate::compositor) fn check_web(&mut self) {
        if !self.web.config.enabled
            || self
                .web
                .checked
                .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.web.checked = Some(Instant::now());
        if self
            .web
            .started
            .is_some_and(|at| at.elapsed() < Duration::from_secs(10))
        {
            return;
        }
        self.update_web();
    }

    /// Starts, restarts or stops the web app's server for the config.
    pub(super) fn update_web(&mut self) {
        let web = &mut self.web;
        let running = web.server.as_mut().is_some_and(|(config, child)| {
            *config == web.config && matches!(child.try_wait(), Ok(None))
        });
        if running || !self.environment.contains_key("RATSPACE_SOCKET") {
            return;
        }
        web.stop();
        if !web.config.enabled {
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        web.started = Some(Instant::now());
        let parent = rustix::process::getpid();
        let mut command = Command::new(exe);
        command
            .args(["web", "serve", "--listen", &web.config.listen.to_string()])
            .envs(&self.environment)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        // It ends with Ratspace, however Ratspace ends.
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            command.pre_exec(move || {
                rustix::process::set_parent_process_death_signal(Some(
                    rustix::process::Signal::TERM,
                ))?;
                if rustix::process::getppid() != Some(parent) {
                    // No allocation between fork and exec.
                    return Err(rustix::io::Errno::SRCH.into());
                }
                Ok(())
            });
        }
        let child = command.spawn();
        match child {
            Ok(child) => web.server = Some((web.config.clone(), child)),
            Err(error) => eprintln!("ratspace: start the web app: {error}"),
        }
    }
}
