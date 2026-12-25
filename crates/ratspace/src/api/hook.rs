//! `ratspace hook`: turn an agent's hook events into pane status, so the
//! bar, notifications and the agents panel know when an agent works, waits
//! for you or is done. The hook never fails the agent: errors are ignored.
use std::io::{Read, Write};

use serde_json::{Value, json};

use crate::terminal::status::{Kind, Report, State};

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum Agent {
    /// Claude Code: add `ratspace hook claude` as the command of its
    /// SessionStart, UserPromptSubmit, PreToolUse, Notification, Stop and
    /// SessionEnd hooks. It reads the event from stdin.
    Claude,
    /// Codex: set `notify = ["ratspace", "hook", "codex"]`. It reads the
    /// event from its last argument.
    Codex,
}

/// What a hook event means for the pane.
#[derive(Debug, PartialEq)]
pub(crate) struct Update {
    pub(crate) report: Option<Report>,
    /// Some(None) clears the restore command.
    pub(crate) restore: Option<Option<Vec<String>>>,
}

fn one_line(text: &str, limit: usize) -> Option<String> {
    let line: String = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let mut end = line.len().min(limit);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    Some(line[..end].to_owned())
}

fn report(state: State, app: &str, message: Option<String>, kind: Option<Kind>) -> Report {
    Report {
        state,
        message,
        id: None,
        progress: None,
        kind,
        app: Some(app.to_owned()),
        title: None,
    }
}

pub(crate) fn claude(event: &Value) -> Update {
    let text = |key: &str| event[key].as_str().and_then(|m| one_line(m, 512));
    let session = event["session_id"].as_str().filter(|id| {
        !id.is_empty()
            && id.len() <= 128
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    });
    let mut update = Update {
        report: None,
        restore: None,
    };
    match event["hook_event_name"].as_str().unwrap_or_default() {
        "SessionStart" => {
            update.report = Some(report(State::Idle, "claude", None, None));
            // A restored session resumes this conversation.
            update.restore =
                session.map(|id| Some(vec!["claude".into(), "--resume".into(), id.into()]));
        }
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" => {
            update.report = Some(report(State::Working, "claude", None, None));
        }
        "Notification" => {
            let kind = event["notification_type"].as_str().unwrap_or_default();
            // "Waiting for your input" after a finished turn: still done.
            if kind != "idle_prompt" {
                let message = text("message");
                let permission = kind == "permission_prompt"
                    || message.as_deref().is_some_and(|m| m.contains("permission"));
                update.report = Some(report(
                    State::Blocked,
                    "claude",
                    message,
                    permission.then_some(Kind::Permission),
                ));
            }
        }
        "Stop" => {
            update.report = Some(report(
                State::Done,
                "claude",
                text("last_assistant_message"),
                None,
            ));
        }
        "SessionEnd" => {
            update.report = Some(report(State::Clear, "claude", None, None));
            update.restore = Some(None);
        }
        _ => {}
    }
    update
}

pub(crate) fn codex(event: &Value) -> Update {
    let report = match event["type"].as_str().unwrap_or_default() {
        "agent-turn-complete" => Some(report(
            State::Done,
            "codex",
            event["last-assistant-message"]
                .as_str()
                .and_then(|m| one_line(m, 512)),
            None,
        )),
        _ => None,
    };
    Update {
        report,
        restore: None,
    }
}

pub(crate) fn run(agent: Agent, args: &[String]) {
    let event = match agent {
        Agent::Claude => {
            let mut input = String::new();
            let _ = std::io::stdin().take(1 << 20).read_to_string(&mut input);
            input
        }
        Agent::Codex => args.last().cloned().unwrap_or_default(),
    };
    let Ok(event) = serde_json::from_str::<Value>(&event) else {
        return;
    };
    let update = match agent {
        Agent::Claude => claude(&event),
        Agent::Codex => codex(&event),
    };
    let report = update.report.filter(|report| report.validate().is_ok());
    // Through the terminal first: the status stays in order with the
    // program's output (a prompt mark clears it), and passes through the host
    // daemon on other machines.
    let written = report.as_ref().is_some_and(|report| {
        std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/tty")
            .and_then(|mut tty| tty.write_all(&report.to_osc()))
            .is_ok()
    });
    let api = std::env::var_os("RATSPACE_SOCKET").zip(std::env::var("RATSPACE_PANE").ok());
    let Some((socket, pane)) = api else {
        return;
    };
    let call = |method: &str, params: Value| {
        let result = std::os::unix::net::UnixStream::connect(&socket)
            .and_then(|stream| ratspace_component::workspace::request(stream, method, &params));
        if let Err(error) = result {
            eprintln!("ratspace hook: {method}: {error}");
        }
    };
    if let Some(report) = report.filter(|_| !written) {
        call("pane.status", json!({"id": pane, "status": report}));
    }
    if let Some(argv) = update.restore {
        call("pane.restore", json!({"id": pane, "argv": argv}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_events_become_statuses() {
        let start = claude(&json!({"hook_event_name": "SessionStart", "session_id": "abc-123"}));
        assert_eq!(start.report.unwrap().state, State::Idle);
        assert_eq!(
            start.restore,
            Some(Some(vec![
                "claude".into(),
                "--resume".into(),
                "abc-123".into()
            ]))
        );
        let bad = claude(&json!({"hook_event_name": "SessionStart", "session_id": "$(rm -rf ~)"}));
        assert_eq!(bad.restore, None);
        let asks = claude(&json!({
            "hook_event_name": "Notification",
            "notification_type": "permission_prompt",
            "message": "Claude needs your permission to use Bash\nmore"
        }))
        .report
        .unwrap();
        assert_eq!(asks.state, State::Blocked);
        assert_eq!(asks.kind, Some(Kind::Permission));
        assert_eq!(
            asks.message.as_deref(),
            Some("Claude needs your permission to use Bash")
        );
        assert!(asks.validate().is_ok());
        let idle =
            claude(&json!({"hook_event_name": "Notification", "notification_type": "idle_prompt"}));
        assert_eq!(idle.report, None);
        assert_eq!(
            claude(&json!({"hook_event_name": "Stop"}))
                .report
                .unwrap()
                .state,
            State::Done
        );
        let end = claude(&json!({"hook_event_name": "SessionEnd"}));
        assert_eq!(end.report.unwrap().state, State::Clear);
        assert_eq!(end.restore, Some(None));
    }

    #[test]
    fn codex_turns_are_done() {
        let done = codex(
            &json!({"type": "agent-turn-complete", "last-assistant-message": "All tests pass."}),
        )
        .report
        .unwrap();
        assert_eq!(done.state, State::Done);
        assert_eq!(done.message.as_deref(), Some("All tests pass."));
        assert_eq!(done.app.as_deref(), Some("codex"));
    }

    #[test]
    fn long_text_is_cut_on_a_character_boundary() {
        let text = "é".repeat(400);
        let line = one_line(&text, 511).unwrap();
        assert!(line.len() <= 511 && line.chars().all(|c| c == 'é'));
    }
}
