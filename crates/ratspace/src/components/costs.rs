use super::monitor::{BLUE, GREEN, Row, Snapshot};
use ratspace_component::prelude::*;
use serde_json::{Value, json};

fn usd(value: &Value) -> String {
    let n = value.as_u64().unwrap_or_default();
    let mut amount = format!("${}.{:06}", n / 1_000_000, n % 1_000_000);
    while amount.ends_with('0') && amount.len() - amount.find('.').unwrap() > 3 {
        amount.pop();
    }
    amount
}

pub(super) fn rows(snapshot: &Snapshot, scope: Scope) -> anyhow::Result<Vec<Row>> {
    let id = if scope == Scope::Pane {
        Some(&snapshot.panes[0].id)
    } else {
        None
    };
    let ledger = workspace::call("cost.list", &json!({"id":id}))?;
    let Some(sessions) = ledger["sessions"].as_array().filter(|s| !s.is_empty()) else {
        return Ok(vec![]);
    };
    let mut rows = vec![Row {
        key: "total".into(),
        target: String::new(),
        color: GREEN,
        label: "Total".into(),
        value: usd(&ledger["usd_micros"]),
        detail: format!(
            "{} reported session{}",
            sessions.len(),
            if sessions.len() == 1 { "" } else { "s" }
        ),
    }];
    for s in sessions {
        let pane = s["pane"].as_str().unwrap_or_default();
        let name = s["session"].as_str().unwrap_or_default();
        let model = s["model"].as_str().unwrap_or(pane);
        rows.push(Row {
            key: format!("{pane}/{name}"),
            target: pane.into(),
            color: BLUE,
            label: name.into(),
            value: usd(&s["usd_micros"]),
            detail: format!("{model}  ↑ {}  ↓ {}", s["input_tokens"], s["output_tokens"]),
        });
    }
    Ok(rows)
}
