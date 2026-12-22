use super::*;
use crossterm::event::{KeyEvent, KeyModifiers, MouseEvent};
use ratatui::layout::Rect;
use std::{fs, process::Command};

fn press(key: KeyCode) -> Event {
    Event::Key(KeyEvent::new(key, KeyModifiers::NONE))
}

#[test]
fn tree_click_and_keyboard_preview_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/note.txt"), "hello\nworld").unwrap();
    let mut app = Explorer::new(Project::new(dir.path()));
    let mut buffer = Buffer::empty(Rect::new(0, 0, 45, 12));
    app.render(&mut buffer);
    app.event(press(KeyCode::Enter));
    app.render(&mut buffer);
    assert_eq!(app.tree.entries.len(), 2);
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.event(Event::Mouse(MouseEvent {
            kind,
            column: 8,
            row: 2,
            modifiers: KeyModifiers::NONE,
        }));
    }
    assert_eq!(app.preview.as_ref().unwrap().lines, ["hello", "world"]);
    app.event(press(KeyCode::Esc));
    assert!(app.preview.is_none());
    assert_eq!(app.tree.cursor, 1);
    app.render(&mut Buffer::empty(Rect::new(0, 0, 1, 1)));
}

#[test]
fn nested_git_project_reports_staged_unstaged_deleted_and_new_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(root)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null"
                ])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/file with spaces"), "before\n").unwrap();
    fs::write(root.join("removed"), "gone\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "initial"]);
    fs::write(root.join("src/file with spaces"), "after\n").unwrap();
    fs::write(root.join("staged"), "added\n").unwrap();
    git(&["add", "staged"]);
    fs::remove_file(root.join("removed")).unwrap();
    let mut app = Explorer::new(Project::new(&root.join("src")));
    assert_eq!(app.project.root, root);
    app.event(press(KeyCode::Char('c')));
    assert_eq!(app.tree.entries.len(), 3);
    fs::write(root.join("new"), "untracked\n").unwrap();
    assert!(app.tick());
    assert!(!app.tick());
    for (name, expected) in [
        ("src/file with spaces", "+after"),
        ("staged", "+added"),
        ("removed", "-gone"),
        ("new", "+untracked"),
    ] {
        let entry = app
            .tree
            .entries
            .iter()
            .find(|e| e.path == std::path::Path::new(name))
            .unwrap();
        assert!(app.project.preview(entry, true).contains(expected));
    }
}

#[test]
fn preview_handles_tiny_panes_and_horizontal_scrolling() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("file"),
        format!("abcd界{}", "x".repeat(100_000)),
    )
    .unwrap();
    let mut app = Explorer::new(Project::new(dir.path()));
    app.render(&mut Buffer::empty(Rect::new(0, 0, 20, 6)));
    app.event(press(KeyCode::Enter));
    assert!(app.preview.is_some());
    app.render(&mut Buffer::empty(Rect::new(0, 0, 1, 1)));
    app.event(press(KeyCode::Right));
    let mut buffer = Buffer::empty(Rect::new(0, 0, 20, 6));
    app.render(&mut buffer);
    assert_eq!(buffer[(5, 1)].symbol(), "界");
}
