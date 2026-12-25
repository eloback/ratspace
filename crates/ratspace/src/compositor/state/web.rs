//! The web app's server: a `ratspace web serve` child process while
//! `[web]` is enabled, talking to this compositor over its API socket.
use std::process::{Child, Command, Stdio};

use super::State;
use crate::config::WebConfig;

#[derive(Default)]
pub(super) struct Web {
    pub(super) config: WebConfig,
    server: Option<(WebConfig, Child)>,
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
        let child = Command::new(exe)
            .args(["web", "serve", "--listen", &web.config.listen.to_string()])
            .envs(&self.environment)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn();
        match child {
            Ok(child) => web.server = Some((web.config.clone(), child)),
            Err(error) => eprintln!("ratspace: start the web app: {error}"),
        }
    }
}
