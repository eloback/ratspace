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

/// Writes `text` to a new file `directory/{id}.json`, private and on disk
/// before it shows; `id` gets a suffix while the name is taken.
fn write_new(directory: &std::path::Path, base: &str, text: &[u8]) -> Result<String> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    fs::create_dir_all(directory)?;
    let temporary = directory.join(format!(".{base}.{}", std::process::id()));
    let written = (|| -> Result<String> {
        // A leftover of a run that crashed; a new file, not one opened.
        let _ = fs::remove_file(&temporary);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(text)?;
        file.sync_all()?;
        for n in 1..1000 {
            let id = if n == 1 {
                base.to_owned()
            } else {
                format!("{base}-{n}")
            };
            // A link fails if the name is taken: no archive is replaced.
            match fs::hard_link(&temporary, directory.join(format!("{id}.json"))) {
                Ok(()) => {
                    if let Ok(directory) = fs::File::open(directory) {
                        let _ = directory.sync_all();
                    }
                    return Ok(id);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        bail!("too many archives named {base}")
    })();
    let _ = fs::remove_file(&temporary);
    written.context("write the archive")
}

/// A name from a file that may have been edited: one line of 1 to 56
/// bytes, leaving room for a " 2" when the name is taken.
fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let mut end = name.len().min(56);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = name[..end].trim();
    if name.is_empty() {
        "desk".into()
    } else {
        name.to_owned()
    }
}

impl State {
    /// Archives desk `id` and closes its panes. Returns the archive ID, and
    /// how many panes are still closing (a window that asks to save its
    /// changes keeps its pane, and the desk, open for now).
    pub(super) fn archive_desk(&mut self, id: u64) -> Result<(String, usize)> {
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
        let base = format!("{now}-{}", slug(&archived.desk.name));
        let archive = write_new(&directory, &base, &serde_json::to_vec_pretty(&archived)?)?;
        self.api.announce(
            "desk.archived",
            json!({"desk": crate::multiplexer::desk_external(id), "archive": archive, "name": archived.desk.name}),
        );
        // The archive exists now: closing trouble doesn't undo it.
        if let Err(error) = self.close_desk(id) {
            eprintln!("ratspace: close archived desk {id}: {error:#}");
        }
        let closing = self
            .multiplexer
            .as_ref()
            .and_then(|mux| {
                mux.desks()
                    .into_iter()
                    .find(|d| d.info.id == id)
                    .map(|d| d.panes.len())
            })
            .unwrap_or(0);
        Ok((archive, closing))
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
            // Plain files only: a FIFO would block.
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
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
    /// restore commands (resuming agents) or a shell. Returns the desk and
    /// how many panes couldn't start. The archive is deleted only if every
    /// pane started and `keep` is false.
    pub(super) fn unarchive_desk(&mut self, archive: &str, keep: bool) -> Result<(u64, usize)> {
        let mut archived = read(archive)?;
        archived.desk.name = clean_name(&archived.desk.name);
        if let Some(machine) = &archived.desk.machine
            && self.desks.machine(machine).is_none()
        {
            bail!("no machine {machine} in the config");
        }
        let (cols, rows) = self.terminal_size();
        let content = self.pane_style.inner_area(Rect::new(0, 0, cols, rows));
        let (cols, rows) = (content.width.max(1), content.height.max(1));
        let mut mux = self.multiplexer.take().context("multiplexer unavailable")?;
        let opened = mux.unarchive(&archived, |saved, desk| {
            let mut pane = self.restore_pane(saved, desk, cols, rows)?;
            pane.restore = saved.restore.clone();
            pane.font_scale = saved.font_scale.clamp(0.25, 4.0);
            Some(pane)
        });
        self.multiplexer = Some(mux);
        let (id, missing) =
            opened.context("none of its panes could start, or this session has no pane slots left for them (restart Ratspace without restoring the session)")?;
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
        self.switch_desk(id)?;
        if !keep && missing == 0 {
            let _ = fs::remove_file(path(archive)?);
        }
        // Subscribers see the desk before they hear it was restored.
        self.flush_api_events();
        self.api.announce(
            "desk.restored",
            json!({"desk": crate::multiplexer::desk_external(id), "archive": archive, "name": archived.desk.name}),
        );
        Ok((id, missing))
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
        assert_eq!(clean_name("a\nb"), "ab");
        assert_eq!(clean_name("  "), "desk");
        assert!(clean_name(&"é".repeat(100)).len() <= 56);
    }
}
