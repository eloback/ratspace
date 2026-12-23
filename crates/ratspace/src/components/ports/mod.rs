//! Map live sockets to the app or shell that owns them, without probing any ports.
mod linux;

use super::monitor::{BLUE, GREEN, Row, Snapshot};
use ratspace_component::workspace::Scope;
use rustc_hash::FxHashMap;

#[derive(Clone, Copy)]
struct Owner<'a> {
    pane: &'a str,
    app: Option<&'a str>,
    name: Option<&'a str>,
}

/// An app's client and its workers take precedence over the launching shell.
/// In pane scope never broaden a visible app to its parent shell, even if its
/// client credentials are unavailable.
fn roots(snapshot: &Snapshot, scope: Scope) -> Vec<(u32, Owner<'_>)> {
    let mut roots = vec![];
    for app in &snapshot.apps {
        if (scope == Scope::Workspace || app.frontmost)
            && let (Some(pid), Some(pane)) = (app.pid, app.pane.as_deref())
        {
            roots.push((
                pid,
                Owner {
                    pane,
                    app: Some(&app.id),
                    name: app.app_id.as_deref(),
                },
            ));
        }
    }
    for pane in &snapshot.panes {
        if (scope == Scope::Workspace || snapshot.app(pane).is_none())
            && let Some(pid) = pane.pid
        {
            roots.push((
                pid,
                Owner {
                    pane: &pane.id,
                    app: None,
                    name: None,
                },
            ));
        }
    }
    roots
}

pub(super) fn rows(snapshot: &Snapshot, scope: Scope) -> anyhow::Result<Vec<Row>> {
    let roots = roots(snapshot, scope);
    if roots.is_empty() && scope == Scope::Pane {
        anyhow::bail!("Source process unavailable");
    }
    let owners = linux::socket_owners(roots)?;
    let sockets = linux::sockets(&owners)?;
    let mut processes = FxHashMap::default();
    let mut rows = vec![];
    for socket in sockets {
        let (pid, owner) = owners[&socket.inode];
        let name = owner
            .name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                processes
                    .entry(pid)
                    .or_insert_with(|| linux::process_name(pid))
            })
            .replace(char::is_control, "");
        let (state, color, mut detail) = if socket.peer.port() != 0 {
            ("connected", BLUE, format!("→ {}", socket.peer))
        } else {
            let state = if socket.protocol == "TCP" {
                "listen"
            } else {
                "bound"
            };
            (state, GREEN, socket.local.to_string())
        };
        if scope == Scope::Workspace {
            detail = format!("{}  {detail}", owner.pane);
        }
        rows.push(Row {
            key: socket.inode.to_string(),
            target: owner.app.unwrap_or(owner.pane).to_owned(),
            label: format!(":{:<5}  {name}", socket.local.port()),
            value: format!("{} {state}", socket.protocol),
            color,
            detail,
        });
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn visible_app_excludes_sibling_jobs_and_hidden_windows() {
        let mut snapshot: Snapshot = serde_json::from_value(json!({
            "panes":[{"id":"pane-1","pid":10,"statuses":[]}],
            "apps":[
                {"id":"app-1","pane":"pane-1","pid":11,"frontmost":false},
                {"id":"app-2","pane":"pane-1","pid":12,"frontmost":true}
            ]
        }))
        .unwrap();
        let scoped = roots(&snapshot, Scope::Pane);
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].0, 12);
        assert_eq!(scoped[0].1.app, Some("app-2"));
        assert_eq!(roots(&snapshot, Scope::Workspace).len(), 3);
        snapshot.apps[1].pid = None;
        assert!(roots(&snapshot, Scope::Pane).is_empty());
        snapshot.apps[1].frontmost = false;
        assert_eq!(roots(&snapshot, Scope::Pane)[0].0, 10);
    }
}
