//! Panes opened with --no-focus must not move the user.
use super::{Viewer, notifications, until};
use crate::Home;
use serde_json::{Value, json};

fn focused(home: &Home) -> [Value; 2] {
    let tabs = home.run(&["tab", "list"]);
    let tab = tabs
        .as_array()
        .unwrap()
        .iter()
        .find(|tab| tab["focused"] == true)
        .unwrap();
    [
        home.run(&["pane", "inspect"])["id"].clone(),
        tab["number"].clone(),
    ]
}

#[test]
fn background_panes_keep_the_focused_pane_and_tab() {
    let home = Home::new();
    home.config("compositor.animations.enabled = false\nbar.command = []");
    home.run(&["open", "work", "--size", "1280x720"]);
    let pane = |id: &str| home.run(&["pane", "inspect", id]);
    let stays = || assert_eq!(focused(&home), [json!("pane-1"), json!("1")]);

    let job = ["run", "--no-focus", "--label", "job", "--", "sleep", "60"];
    assert_eq!(home.run(&job)["id"], "pane-2");
    stays();
    assert_ne!(pane("pane-2")["tab"], pane("pane-1")["tab"]);

    // Each one splits the newest, so the pane in use is halved only once.
    let whole = pane("pane-1")["geometry"].clone();
    home.run(&["spawn", "--no-focus"]);
    let half = pane("pane-1")["geometry"].clone();
    assert_ne!(half, whole);
    home.run(&["spawn", "--no-focus"]);
    stays();
    assert_eq!(pane("pane-1")["geometry"], half);
    assert_eq!(pane("pane-4")["tab"], pane("pane-1")["tab"]);

    // Work on another tab doesn't change which pane it would return to.
    home.run(&["spawn", "--no-focus", "--tab", "2"]);
    let diff = [
        "component",
        "run",
        "explorer",
        "--pane",
        "pane-2",
        "--no-focus",
    ];
    let opened = home.run(&diff);
    assert_eq!(opened["source_pane"], "pane-2");
    let id = opened["id"].as_str().unwrap();
    assert_eq!(pane(id)["tab"], pane("pane-2")["tab"]);
    until(|| pane(id)["component_ready"] == true);
    assert_eq!(home.run(&diff)["reloaded"], true);
    stays();
    home.run(&["tab", "focus", "2"]);
    assert_eq!(focused(&home), [json!("pane-2"), json!("2")]);

    home.fails(&["component", "run", "costs", "--popup", "--no-focus"]);
    // Without the option, the new pane is focused as before.
    let id = home.run(&["spawn", "--tab", "7"])["id"].clone();
    assert_eq!(focused(&home), [id, json!("7")]);
}

#[test]
fn background_panes_leave_fullscreen_alone() {
    let home = Home::new();
    home.config("compositor.animations.enabled = false\nbar.command = []");
    let viewer = Viewer::attach(&home.run(&["open", "work", "--size", "800x480"]));
    home.run(&["spawn"]);
    let path = home.0.path().join("size");
    let size = || {
        let command = format!("stty size > {}", path.display());
        home.run(&["send", "-b", "pane-2", "--submit", &command]);
        until(|| std::fs::read_to_string(&path).is_ok_and(|s| s.contains('\n')));
        let size = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        size
    };
    let tiled = size();
    viewer.shortcut(52, false); // Super+M
    until(|| size() != tiled);
    let full = size();
    home.run(&["spawn", "--no-focus"]);
    home.run(&["run", "--no-focus", "--", "sleep", "60"]);
    assert_eq!(size(), full);
    assert_eq!(home.run(&["pane", "inspect"])["id"], "pane-2");
}

#[test]
fn background_panes_in_space_move_neither_the_view_nor_other_panes() {
    let home = Home::new();
    home.config("compositor.animations.enabled = false");
    let info = home.run(&["open", "work"]);
    let viewer = Viewer::attach(&info);
    home.run(&["mode", "space", "--fit"]);
    // A picture of the focused pane shows only the part on screen.
    let size = || {
        let latest = || notifications::list(&info)[0]["body"].clone();
        let before = latest();
        viewer.shortcut(107, false);
        viewer.send(json!("Ready"));
        until(|| latest() != before);
        image::image_dimensions(super::screenshot::capture(&info, &viewer)).unwrap()
    };
    let whole = size();
    for _ in 0..3 {
        viewer.shortcut(114, false); // Pan right until pane-1 is cut off.
    }
    until(|| size().0 < whole.0);
    let part = size();
    let at = |id: &str| {
        let space = home.run(&["pane", "inspect", id])["space"].clone();
        ["x", "y", "width", "height"].map(|key| space[key].as_f64().unwrap())
    };
    let first = at("pane-1");

    let command = ["run", "--no-focus", "--", "sleep", "60"];
    home.run(&command);
    home.run(&["spawn", "--no-focus"]);
    home.run(&command);
    home.run(&["component", "run", "explorer", "--no-focus"]);
    assert_eq!(size(), part);
    assert_eq!(at("pane-1"), first);
    assert_eq!(focused(&home), [json!("pane-1"), json!("1")]);
    let all: Vec<_> = ["pane-1", "pane-2", "pane-3", "pane-4", "pane-5"]
        .map(at)
        .into();
    for (i, a) in all.iter().enumerate() {
        assert!(a[2] >= 20. && a[3] >= 5., "{all:?}");
        for b in &all[..i] {
            let apart = |k: usize| a[k] + a[k + 2] <= b[k] || b[k] + b[k + 2] <= a[k];
            assert!(apart(0) || apart(1), "overlap: {all:?}");
        }
    }
}
