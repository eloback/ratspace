//! The active desk's directory and name: pick a directory on the desk's
//! machine (Git checkouts first), then a name, by default the directory's.
//! New terminals of the desk start there.
use super::fuzzy;
use super::monitor::{BLUE, GREEN, MUTED, PANEL, SELECTED, TEXT};
use ratspace_component::prelude::*;
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::mpsc,
};

/// Lists the home directory ("H"), Git checkouts ("G") and directories
/// ("D") five levels down, skipping hidden and build directories, each
/// record ended by a NUL (names can hold newlines). Sent to `sh -s` on
/// stdin, so the login shell never parses it; what a shell startup file
/// prints comes before the first NUL.
const LIST: &str = r#"cd "$HOME" 2>/dev/null || exit 1
printf "\0H %s\0" "$HOME"
find "$HOME" -mindepth 1 -maxdepth 5 \( -name .git -printf "G %h\0" -prune \) -o \( -name ".*" -o -name node_modules -o -name target -o -name result -o -name __pycache__ \) -prune -o -type d -printf "D %p\0" 2>/dev/null | head -z -n 50000
"#;

/// The home directory and listing lines, or why there are none.
type Listing = Result<(String, Vec<String>), String>;

struct Entry {
    path: String,
    shown: String,
    git: bool,
}

enum Stage {
    Directory,
    Name { path: String, name: String },
}

struct DeskDirectory {
    desk: String,
    name: String,
    machine: Option<String>,
    current: Option<String>,
    loading: Option<mpsc::Receiver<Listing>>,
    home: String,
    entries: Vec<Entry>,
    query: String,
    matches: Vec<usize>,
    selected: usize,
    offset: usize,
    visible: usize,
    stage: Stage,
    error: Option<String>,
}

pub(super) fn run() -> anyhow::Result<()> {
    let desk = workspace::call("desk.get", &json!({}))?;
    let machine = desk["machine"].as_str().map(str::to_owned);
    let mut picker = DeskDirectory {
        desk: desk["id"].as_str().unwrap_or_default().to_owned(),
        name: desk["name"].as_str().unwrap_or_default().to_owned(),
        machine: machine.clone(),
        current: desk["cwd"].as_str().map(str::to_owned),
        loading: None,
        home: String::new(),
        entries: Vec::new(),
        query: String::new(),
        matches: Vec::new(),
        selected: 0,
        offset: 0,
        visible: 0,
        stage: Stage::Directory,
        error: None,
    };
    if desk["home"] == true {
        picker.error = Some(" The home desk has no directory: open a desk for that".into());
    } else {
        let ssh = match &machine {
            Some(name) => {
                let machines = workspace::call("desk.machines", &json!({}))?;
                let found = machines
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|m| m["name"].as_str() == Some(name))
                    .cloned();
                Some(found.ok_or_else(|| anyhow::anyhow!("no machine {name} in the config"))?)
            }
            None => None,
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(list(ssh.as_ref()));
        });
        picker.loading = Some(rx);
    }
    picker.filter();
    ratspace_component::run(picker)?;
    Ok(())
}

/// The home directory and listing lines, here or on a machine over ssh.
fn list(machine: Option<&Value>) -> Listing {
    let mut command = match machine {
        Some(machine) => {
            let mut command = Command::new("ssh");
            for arg in machine["ssh_args"].as_array().into_iter().flatten() {
                if let Some(arg) = arg.as_str() {
                    command.arg(arg);
                }
            }
            command.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-T"]);
            command.arg(machine["ssh"].as_str().unwrap_or_default());
            command.args(["--", "sh", "-s"]);
            command
        }
        None => {
            let mut command = Command::new("sh");
            command.arg("-s");
            command
        }
    };
    // Ends with the picker (Esc), not after a slow listing.
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM))?;
            Ok(())
        });
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(LIST.as_bytes());
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut records = text
        .split('\0')
        .skip_while(|record| !record.starts_with("H "));
    let home = records
        .next()
        .and_then(|record| record.strip_prefix("H "))
        .map(str::to_owned);
    match home {
        Some(home) => Ok((home, records.map(str::to_owned).collect())),
        None => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let reason = stderr
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("no answer");
            Err(reason.trim().to_owned())
        }
    }
}

/// "~/x" for a path in `home`.
fn shorten(home: &str, path: &str) -> String {
    match path.strip_prefix(home) {
        Some("") => "~".into(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// The last part of a path, for the desk's name.
fn base_name(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    let name = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let name = if name.is_empty() || name == "~" {
        "home"
    } else {
        name
    };
    let mut end = name.len().min(64);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].to_owned()
}

impl DeskDirectory {
    fn load(&mut self, home: String, lines: Vec<String>) {
        // Paths a desk can't take: names with line breaks, and on another
        // machine quotes and backslashes (see desk.set).
        let remote = self.machine.is_some();
        let usable = |path: &str| {
            !path.contains(char::is_control) && !(remote && path.contains(['\'', '\\']))
        };
        let mut git = Vec::new();
        let mut dirs = Vec::new();
        for line in lines {
            if let Some(path) = line.strip_prefix("G ") {
                if usable(path) && path != home {
                    git.push(path.to_owned());
                }
            } else if let Some(path) = line.strip_prefix("D ")
                && usable(path)
            {
                dirs.push(path.to_owned());
            }
        }
        let kept = self.selected_path();
        git.sort();
        git.dedup();
        dirs.sort_by_key(|d| (d.matches('/').count(), d.clone()));
        let mut entries: Vec<Entry> = Vec::new();
        for path in &git {
            entries.push(Entry {
                shown: shorten(&home, path),
                path: path.clone(),
                git: true,
            });
        }
        for path in dirs {
            if git.binary_search(&path).is_ok() {
                continue;
            }
            entries.push(Entry {
                shown: shorten(&home, &path),
                path,
                git: false,
            });
        }
        entries.insert(
            0,
            Entry {
                shown: "~".into(),
                path: home.clone(),
                git: false,
            },
        );
        self.home = home;
        self.entries = entries;
        self.filter();
        // Keep the row someone moved to while the list was loading.
        if let Some(kept) = kept {
            let offset = usize::from(self.typed().is_some());
            if let Some(row) = self
                .matches
                .iter()
                .position(|i| self.entries[*i].path == kept)
            {
                self.selected = row + offset;
            }
        }
    }

    fn selected_path(&self) -> Option<String> {
        let index = self
            .selected
            .checked_sub(usize::from(self.typed().is_some()))?;
        self.matches
            .get(index)
            .map(|i| self.entries[*i].path.clone())
    }

    /// A typed path ("/x", "~/x") is offered too, for one the list misses.
    fn typed(&self) -> Option<String> {
        let query = self.query.trim();
        (query.starts_with('/') || query.starts_with('~')).then(|| query.to_owned())
    }

    fn filter(&mut self) {
        let mut scored: Vec<(i64, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| Some((fuzzy::score(&self.query, &entry.shown)?, index)))
            .collect();
        if !self.query.is_empty() {
            scored.sort_by_key(|(score, index)| (std::cmp::Reverse(*score), *index));
        }
        self.matches = scored.into_iter().map(|(_, index)| index).collect();
        self.selected = 0;
        self.offset = 0;
    }

    fn rows(&self) -> usize {
        self.matches.len() + usize::from(self.typed().is_some())
    }

    fn pick(&mut self) {
        let typed = self.typed();
        let path = match (&typed, self.selected) {
            (Some(path), 0) => match path.strip_prefix("~/") {
                Some(rest) if !self.home.is_empty() => format!("{}/{rest}", self.home),
                _ if path == "~" && !self.home.is_empty() => self.home.clone(),
                _ => path.clone(),
            },
            _ => {
                let index = self.selected - usize::from(typed.is_some());
                let Some(entry) = self.matches.get(index).map(|i| &self.entries[*i]) else {
                    return;
                };
                entry.path.clone()
            }
        };
        // Home is no project: keep the desk's name.
        let name = if path == self.home || path == "~" {
            self.name.clone()
        } else {
            base_name(&path)
        };
        self.error = None;
        self.stage = Stage::Name { path, name };
    }

    fn apply(&mut self) {
        let Stage::Name { path, name } = &self.stage else {
            return;
        };
        let name = name.trim();
        let params = json!({"id": self.desk, "cwd": path, "name": name});
        match workspace::call("desk.set", &params) {
            Ok(_) => std::process::exit(0),
            Err(error) => self.error = Some(format!(" {error}")),
        }
    }
}

impl Component for DeskDirectory {
    fn tick(&mut self) -> bool {
        let Some(rx) = &self.loading else {
            return false;
        };
        match rx.try_recv() {
            Ok(Ok((home, lines))) => {
                self.loading = None;
                self.load(home, lines);
                true
            }
            Ok(Err(error)) => {
                self.loading = None;
                let place = self.machine.as_deref().unwrap_or("this machine");
                self.error = Some(format!(
                    " Couldn't list directories on {place}: {error}. Type a path instead"
                ));
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.loading = None;
                true
            }
        }
    }

    fn render(&mut self, buf: &mut Buffer) {
        let area = buf.area;
        if area.is_empty() {
            return;
        }
        buf.set_style(area, Style::default().bg(PANEL).fg(TEXT));
        let mut lines = area.rows();
        let footer = area.rows().next_back().unwrap();
        if let Stage::Name { path, name } = &self.stage {
            Line::from(vec![" Name ".fg(MUTED), format!("{name}▏").fg(BLUE)])
                .render(lines.next().unwrap(), buf);
            if let Some(line) = lines.next() {
                Line::from(format!(" for {}", shorten(&self.home, path)).fg(MUTED))
                    .render(line, buf);
            }
            Line::from(
                self.error
                    .as_deref()
                    .unwrap_or(" Type the desk's name   ↵ Done   Esc Back"),
            )
            .fg(MUTED)
            .render(footer, buf);
            return;
        }
        let place = self
            .machine
            .as_deref()
            .map_or(String::new(), |m| format!(" @{m}"));
        Line::from(vec![
            format!(" Directory{place} ").fg(MUTED),
            format!("{}▏", self.query).fg(BLUE),
        ])
        .render(lines.next().unwrap(), buf);
        self.visible = usize::from(area.height.saturating_sub(2));
        if self.visible == 0 {
            return;
        }
        self.offset = self
            .offset
            .min(self.selected)
            .max((self.selected + 1).saturating_sub(self.visible));
        let typed = self.typed();
        let mut rows: Vec<(String, bool, bool)> = Vec::new();
        if let Some(path) = &typed {
            rows.push((format!("{path}  (as typed)"), false, true));
        }
        for index in &self.matches {
            let entry = &self.entries[*index];
            let current = self
                .current
                .as_deref()
                .is_some_and(|c| c == entry.path || c == entry.shown);
            rows.push((entry.shown.clone(), entry.git, current));
        }
        for (row, (text, git, current)) in
            rows.iter().enumerate().skip(self.offset).take(self.visible)
        {
            let Some(line) = lines.next() else { break };
            let selected = row == self.selected;
            if selected {
                buf.set_style(line, Style::default().bg(SELECTED));
            }
            let color = if selected { BLUE } else { TEXT };
            Line::from(vec![
                if *git {
                    " ● ".fg(GREEN)
                } else {
                    "   ".into()
                },
                text.clone().fg(color),
                if *current {
                    "  (now)".fg(MUTED)
                } else {
                    "".into()
                },
            ])
            .render(line, buf);
        }
        if rows.is_empty()
            && let Some(line) = lines.next()
        {
            let text = if self.loading.is_some() {
                let place = self.machine.as_deref().unwrap_or("this machine");
                format!(" Listing directories on {place}…")
            } else {
                " No matches: type a path (/… or ~/…)".into()
            };
            Line::from(text.fg(MUTED)).render(line, buf);
        }
        Line::from(
            self.error
                .as_deref()
                .unwrap_or(" Type to filter   ● Git   ↵ Choose   Esc Cancel"),
        )
        .fg(MUTED)
        .render(footer, buf);
    }

    fn event(&mut self, event: Event) -> bool {
        if let Stage::Name { name, .. } = &mut self.stage {
            let Event::Key(key) = event else {
                return false;
            };
            match key.code {
                KeyCode::Esc => {
                    self.stage = Stage::Directory;
                    self.error = None;
                }
                KeyCode::Enter => self.apply(),
                KeyCode::Backspace => {
                    name.pop();
                    self.error = None;
                }
                KeyCode::Char(c)
                    if name.len() + c.len_utf8() <= 64
                        && !c.is_control()
                        && !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    name.push(c);
                    self.error = None;
                }
                _ => return false,
            }
            return true;
        }
        let last = self.rows().saturating_sub(1);
        match event {
            Event::Key(key) => match key.code {
                KeyCode::Esc => std::process::exit(0),
                KeyCode::Up => self.selected = self.selected.saturating_sub(1),
                KeyCode::Down | KeyCode::Tab => self.selected = (self.selected + 1).min(last),
                KeyCode::Enter => {
                    if self.rows() > 0 {
                        self.pick();
                    }
                }
                KeyCode::Backspace => {
                    self.query.pop();
                    self.filter();
                }
                KeyCode::Char(c)
                    if self.query.len() < 256
                        && !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.query.push(c);
                    self.filter();
                }
                _ => return false,
            },
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left)
                    if (1..=self.visible).contains(&usize::from(mouse.row)) =>
                {
                    let row = self.offset + usize::from(mouse.row) - 1;
                    if row <= last && self.rows() > 0 {
                        self.selected = row;
                        self.pick();
                    }
                }
                MouseEventKind::ScrollUp => self.selected = self.selected.saturating_sub(1),
                MouseEventKind::ScrollDown => self.selected = (self.selected + 1).min(last),
                _ => return false,
            },
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_paths() {
        assert_eq!(base_name("/home/me/nixconf"), "nixconf");
        assert_eq!(base_name("/home/me/nixconf/"), "nixconf");
        assert_eq!(base_name("~"), "home");
        assert_eq!(base_name("/"), "home");
        assert_eq!(shorten("/home/me", "/home/me/src/x"), "~/src/x");
        assert_eq!(shorten("/home/me", "/home/me"), "~");
        assert_eq!(shorten("/home/me", "/home/meow"), "/home/meow");
    }

    #[test]
    fn listing_puts_checkouts_first() {
        let mut picker = DeskDirectory {
            desk: "desk-2".into(),
            name: "violet".into(),
            machine: None,
            current: None,
            loading: None,
            home: String::new(),
            entries: Vec::new(),
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            offset: 0,
            visible: 0,
            stage: Stage::Directory,
            error: None,
        };
        picker.load(
            "/home/me".into(),
            [
                "D /home/me/src",
                "D /home/me/src/app",
                "G /home/me/src/app",
                "D /home/me/docs",
            ]
            .map(String::from)
            .to_vec(),
        );
        let shown: Vec<_> = picker.entries.iter().map(|e| e.shown.as_str()).collect();
        assert_eq!(shown, ["~", "~/src/app", "~/docs", "~/src"]);
        picker.selected = 0;
        picker.pick();
        assert!(matches!(&picker.stage, Stage::Name { name, .. } if name == "violet"));
        picker.stage = Stage::Directory;
        picker.query = "~/new".into();
        picker.filter();
        picker.selected = 0;
        picker.pick();
        assert!(
            matches!(&picker.stage, Stage::Name { path, name } if path == "/home/me/new" && name == "new")
        );
    }
}
