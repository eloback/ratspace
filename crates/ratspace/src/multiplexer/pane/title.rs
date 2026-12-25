//! Keep process inspection off the render path, including during Space animations.
use std::{fs, path::Path};

use super::{Content, Pane};

impl Pane {
    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn set_component_title(&mut self, caption: &str) -> bool {
        let Some(name) = self.component_name() else {
            return false;
        };
        let mut next = component(name);
        if !caption.is_empty() {
            next.push_str(" · ");
            next.push_str(caption);
        }
        if self.title == next {
            return false;
        }
        self.title = next;
        true
    }

    /// Foreground jobs and directory changes don't always produce PTY output.
    pub(crate) fn refresh_title(&mut self) -> bool {
        let Content::Shell { pty, .. } = &self.content else {
            return false;
        };
        if self.label.is_some() {
            return false;
        }
        if let Some(hosted) = pty.hosted().filter(|h| h.machine().is_some()) {
            // A terminal on another machine: what its daemon reports.
            let info = hosted.info();
            let Some(cwd) = &info.cwd else {
                return false;
            };
            let job = info.command.as_deref().or(self.command.as_deref());
            let next = shell_in(job, Path::new(cwd), hosted.home().map(Path::new));
            if next == self.title {
                return false;
            }
            self.title = next;
            return true;
        }
        let root = pty.process_id();
        let Some(pid) = pty.foreground_pid().or(root) else {
            return false;
        };
        // A foreground process group can disappear between the ioctl and readlink.
        let Ok(cwd) = fs::read_link(format!("/proc/{pid}/cwd")) else {
            return false;
        };
        let job = (Some(pid) != root)
            .then(|| fs::read_to_string(format!("/proc/{pid}/comm")).ok())
            .flatten();
        let next = shell(job.as_deref().or(self.command.as_deref()), &cwd);
        if next == self.title {
            return false;
        }
        self.title = next;
        true
    }
}

fn basename(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

pub(super) fn component(name: &str) -> String {
    if name == "picker" {
        return "Components".into();
    }
    let mut title = basename(name).replace(char::is_control, "");
    if crate::components::Builtin::recognizes(name) {
        title[..1].make_ascii_uppercase();
    }
    title
}

pub(super) fn shell(job: Option<&str>, cwd: &Path) -> String {
    shell_in(job, cwd, dirs::home_dir().as_deref())
}

/// A shell's title, with `home` shown as "~".
pub(super) fn shell_in(job: Option<&str>, cwd: &Path, home: Option<&Path>) -> String {
    let mut title = String::new();
    if let Some(job) = job.map(str::trim).filter(|s| !s.is_empty()) {
        title.push_str(basename(job));
        title.push_str(" · ");
    }
    if let Some(home) = home
        && let Ok(relative) = cwd.strip_prefix(home)
    {
        title.push('~');
        if !relative.as_os_str().is_empty() {
            title.push('/');
            title.push_str(&relative.to_string_lossy());
        }
    } else {
        title.push_str(&cwd.to_string_lossy());
    }
    title.retain(|c| !c.is_control());
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_single_line_and_keep_the_program_and_project() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(shell(None, &home), "~");
        assert_eq!(shell(None, &home.join("orbit")), "~/orbit");
        assert_eq!(
            shell(Some("/bin/nvim\n"), &home.join("orbit")),
            "nvim · ~/orbit"
        );
        assert_eq!(component("explorer"), "Explorer");
        assert_eq!(component("/opt/bin/my-view"), "my-view");
    }
}
