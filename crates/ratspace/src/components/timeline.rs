use super::monitor::{BLUE, Row, Snapshot};
use ratspace_component::prelude::*;
use serde_json::json;

pub(super) fn rows(snapshot: &Snapshot, scope: Scope) -> anyhow::Result<Vec<Row>> {
    let id = if scope == Scope::Pane {
        Some(&snapshot.panes[0].id)
    } else {
        None
    };
    let events = workspace::call("timeline.list", &json!({"id":id}))?;
    Ok(events
        .as_array()
        .into_iter()
        .flatten()
        .map(|event| {
            let text = |field: &str| event[field].as_str().unwrap_or_default();
            let secs = event["time"].as_u64().unwrap_or(0) % 86400;
            let pane = text("pane");
            Row {
                key: event["sequence"].to_string(),
                label: text("label").into(),
                value: format!("{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60),
                color: BLUE,
                detail: if scope == Scope::Workspace {
                    format!("{pane}  {}", text("detail"))
                } else {
                    text("detail").into()
                },
                target: pane.into(),
            }
        })
        .collect())
}
