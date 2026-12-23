//! Candidate outputs, ordered by modification time. Git reports changes, not authorship.
use super::{
    explorer::project::Project,
    monitor::{BLUE, GREEN, Row},
};
use std::{fs, path::Path};

pub(super) fn rows(cwd: &Path) -> anyhow::Result<Vec<Row>> {
    let mut project = Project::new(cwd);
    let mut files = vec![];
    let mut add = |path: std::path::PathBuf, status: &str| {
        let Ok(meta) = path.symlink_metadata() else {
            return;
        };
        if !meta.is_file() {
            return;
        }
        let Some(target) = path.to_str() else { return };
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .replace(char::is_control, "");
        let parent = path
            .parent()
            .and_then(|p| p.strip_prefix(&project.root).ok())
            .unwrap_or(Path::new(""))
            .to_string_lossy()
            .replace(char::is_control, "");
        let size = meta.len();
        files.push((
            meta.modified().ok(),
            Row {
                key: target.into(),
                target: target.into(),
                label: name,
                detail: format!("{status}  {parent}"),
                color: if status == "New" { GREEN } else { BLUE },
                value: if size < 1024 {
                    format!("{size} B")
                } else {
                    format!("{:.1} KiB", size as f64 / 1024.)
                },
            },
        ));
    };
    if project.git {
        anyhow::ensure!(project.status_available, "Git status unavailable");
        project.changed_only = true;
        for entry in project.entries().into_iter().take(4096) {
            add(
                project.root.join(entry.path),
                match entry.status {
                    '?' | 'A' => "New",
                    _ => "Changed",
                },
            );
        }
    } else {
        for entry in fs::read_dir(cwd)?.flatten().take(4096) {
            if !entry.file_name().as_encoded_bytes().starts_with(b".") {
                add(entry.path(), "File")
            }
        }
    }
    files.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    Ok(files.into_iter().take(256).map(|(_, row)| row).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_regular_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.md");
        std::fs::write(&file, "Hello").unwrap();
        std::os::unix::fs::symlink(&file, dir.path().join("alias")).unwrap();
        let rows = super::rows(dir.path()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "notes.md");
    }
}
