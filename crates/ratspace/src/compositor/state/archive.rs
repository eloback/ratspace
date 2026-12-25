//! Archived desks: a desk put away with its layout, metadata and the
//! commands that resume its agents, its terminals ended, to be opened
//! again later. Each is a file in `$XDG_STATE_HOME/ratspace/desks`.
use std::{fs, path::PathBuf};

use anyhow::{Context, Result, bail};
use ratatui::layout::Rect;
use serde_json::{Value, json};

use super::State;
use crate::multiplexer::session::ArchivedDesk;

/// Archives larger than this are not read.
const MAX_ARCHIVE: u64 = 4 * 1024 * 1024;

fn directory() -> Option<PathBuf> {
    Some(dirs::state_dir()?.join("ratspace").join("desks"))
}

/// An archive ID names a file there: letters, digits, "-", "_" and ".",
/// not starting with ".".
fn valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn path(id: &str) -> Result<PathBuf> {
    if !valid(id) {
        bail!("invalid archive ID");
    }
    Ok(directory()
        .context("find the state directory")?
        .join(format!("{id}.json")))
}

fn read(id: &str) -> Result<ArchivedDesk> {
    let path = path(id)?;
    let file = fs::File::open(&path).context("no such archived desk")?;
    if file.metadata()?.len() > MAX_ARCHIVE {
        bail!("{} is too large", path.display());
    }
    serde_json::from_reader(file).with_context(|| format!("read {}", path.display()))
}

fn slug(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "desk" } else { slug };
    slug.chars().take(48).collect()
}

/// What lists an archived desk.
fn summary(id: &str, archived: &ArchivedDesk) -> Value {
    json!({
        "id": id,
        "name": archived.desk.name,
        "project": archived.desk.project,
        "machine": archived.desk.machine,
        "cwd": archived.desk.cwd,
        "meta": archived.desk.meta,
        "archived_at": archived.archived_at,
        "tabs": archived.desk.tabs.len(),
        "panes": archived.panes.len(),
        "resumes": archived.panes.iter().filter(|p| p.restore.as_ref().is_some_and(|argv| !argv.is_empty())).count(),
    })
}

impl State {
    /// Archives desk `id` and closes its panes; returns the archive ID.
    pub(super) fn archive_desk(&mut self, id: u64) -> Result<String> {
        let mux = self
            .multiplexer
            .as_ref()
            .context("multiplexer unavailable")?;
        let info = mux.desk(id).context("no such desk")?;
        if info.home {
            bail!("the home desk can't be archived");
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let archived = mux.archive(id, now).context("no such desk")?;
        let directory = directory().context("find the state directory")?;
        fs::create_dir_all(&directory)?;
        let base = format!("{now}-{}", slug(&archived.desk.name));
        let archive = (1..)
            .map(|n| {
                if n == 1 {
                    base.clone()
                } else {
                    format!("{base}-{n}")
                }
            })
            .find(|id| !directory.join(format!("{id}.json")).exists())
            .unwrap_or(base);
        let text = serde_json::to_vec_pretty(&archived)?;
        let temporary = directory.join(format!(".{archive}.{}", std::process::id()));
        fs::write(&temporary, text).context("write the archive")?;
        fs::rename(&temporary, path(&archive)?).context("write the archive")?;
        self.api.announce(
            "desk.archived",
            json!({"desk": crate::multiplexer::desk_external(id), "archive": archive, "name": archived.desk.name}),
        );
        self.close_desk(id)?;
        Ok(archive)
    }

    /// Archived desks, the most recent first.
    pub(super) fn archived_desks(&self) -> Vec<Value> {
        let Some(directory) = directory() else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(directory) else {
            return Vec::new();
        };
        let mut desks: Vec<_> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let id = name.strip_suffix(".json")?;
                let archived = read(id).ok()?;
                Some((archived.archived_at, summary(id, &archived)))
            })
            .collect();
        desks.sort_by_key(|desk| std::cmp::Reverse(desk.0));
        desks.into_iter().map(|(_, desk)| desk).collect()
    }

    /// Opens an archived desk again and switches to it: its panes run their
    /// restore commands (resuming agents) or a shell. The archive is kept
    /// unless `keep` is false.
    pub(super) fn unarchive_desk(&mut self, archive: &str, keep: bool) -> Result<u64> {
        let archived = read(archive)?;
        let (cols, rows) = self.terminal_size();
        let content = self.pane_style.inner_area(Rect::new(0, 0, cols, rows));
        let (cols, rows) = (content.width.max(1), content.height.max(1));
        let mut mux = self.multiplexer.take().context("multiplexer unavailable")?;
        let id = mux.unarchive(&archived, |saved, desk| {
            let mut pane = self.restore_pane(saved, desk, cols, rows)?;
            pane.restore = saved.restore.clone();
            pane.font_scale = saved.font_scale.clamp(0.25, 4.0);
            Some(pane)
        });
        self.multiplexer = Some(mux);
        let id = id.context("none of its panes could start")?;
        // A desk took its name meanwhile: tell them apart.
        if let Some(mux) = self.multiplexer.as_mut() {
            let name = archived.desk.name.clone();
            let taken = |name: &str| {
                mux.desks()
                    .iter()
                    .any(|d| d.info.name == name && d.info.id != id)
            };
            if taken(&name)
                && let Some(unique) = (2..).map(|n| format!("{name} {n}")).find(|n| !taken(n))
                && let Some(desk) = mux.desk_mut(id)
            {
                desk.name = unique;
            }
        }
        if !keep {
            let _ = fs::remove_file(path(archive)?);
        }
        self.api.announce(
            "desk.restored",
            json!({"desk": crate::multiplexer::desk_external(id), "archive": archive, "name": archived.desk.name}),
        );
        self.switch_desk(id)?;
        Ok(id)
    }

    /// Deletes an archived desk.
    pub(super) fn discard_archive(&mut self, archive: &str) -> Result<()> {
        fs::remove_file(path(archive)?).context("no such archived desk")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_ids_name_files_there() {
        assert!(valid("1700000000-my-desk"));
        assert!(valid("1700000000-my-desk-2"));
        assert!(!valid("../session"));
        assert!(!valid(".hidden"));
        assert!(!valid("a/b"));
        assert!(!valid(""));
        assert_eq!(slug("My Web App!"), "my-web-app");
        assert_eq!(slug("ü"), "desk");
    }
}
