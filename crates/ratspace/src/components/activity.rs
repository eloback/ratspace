//! Program reports across the source pane or the whole workspace.
use super::monitor::{BLUE, GREEN, MUTED, Row, Snapshot};
use crate::terminal::status::State;
use ratspace_component::prelude::*;

pub(super) fn rows(snapshot: &Snapshot, scope: Scope) -> anyhow::Result<Vec<Row>> {
    let mut reports = Vec::new();
    for pane in &snapshot.panes {
        let app = snapshot.app(pane);
        for report in &pane.statuses {
            reports.push((pane, app, report));
        }
    }
    reports.sort_by_key(|(_, _, report)| std::cmp::Reverse(report.priority()));
    let mut rows = Vec::with_capacity(reports.len());
    for (pane, app, report) in reports {
        let (state, color) = match report.state {
            State::Blocked => ("Blocked", Color::Rgb(229, 190, 114)),
            State::Error => ("Error", Color::Rgb(234, 148, 151)),
            State::Working => ("Working", BLUE),
            State::Done => ("Done", GREEN),
            State::Idle => ("Idle", MUTED),
            State::Clear => continue,
        };
        let name = report
            .app
            .as_deref()
            .or_else(|| app.and_then(|a| a.app_id.as_deref()));
        let task = report.title.as_deref().or(report.id.as_deref());
        let label = match (name, task) {
            (Some(app), Some(task)) => format!("{app} · {task}"),
            (Some(s), _) | (_, Some(s)) => s.to_owned(),
            _ => pane.id.clone(),
        }
        .replace(char::is_control, "");
        let mut detail = report.message.clone().unwrap_or_default();
        if scope == Scope::Workspace && label != pane.id {
            detail = format!("{}  {detail}", pane.id);
        }
        rows.push(Row {
            key: format!("{}:{}", pane.id, report.id.as_deref().unwrap_or_default()),
            target: app.map_or(&pane.id, |a| &a.id).clone(),
            color,
            label,
            detail,
            value: report
                .progress
                .map_or_else(|| state.to_owned(), |p| format!("{state} {p}%")),
        });
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn prioritizes_attention_and_keeps_each_task_linked_to_its_owner() {
        let snapshot = serde_json::from_value(json!({
            "panes":[
                {"id":"pane-1","statuses":[{"state":"done"},{"state":"working","app":"ci","id":"build/test","progress":68}]},
                {"id":"pane-2","statuses":[{"state":"error"},{"state":"blocked","message":"Approve?"}]}
            ],
            "apps":[{"id":"app-3","pane":"pane-2","frontmost":true,"app_id":"Firefox"}]
        })).unwrap();
        let rows = rows(&snapshot, Scope::Workspace).unwrap();
        assert_eq!(rows[0].target, "app-3");
        assert_eq!(rows[0].label, "Firefox");
        assert!(rows[0].detail.contains("Approve?"));
        assert_eq!(rows[1].value, "Error");
        assert_eq!(rows[2].value, "Working 68%");
        assert_eq!(rows[2].label, "ci · build/test");
        assert_eq!(rows[2].target, "pane-1");
        assert_eq!(rows[3].value, "Done");
    }
}
