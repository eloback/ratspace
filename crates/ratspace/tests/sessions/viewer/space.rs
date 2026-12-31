use super::{Home, Viewer, until};
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Output, Stdio},
};

fn place(home: &Home, params: &Value) -> Output {
    let mut child = home
        .command(&["place", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(params.to_string().as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

/// Position and size without the stacking order and selection.
fn at(pane: &Value) -> [f64; 4] {
    ["x", "y", "width", "height"].map(|key| pane["space"][key].as_f64().unwrap())
}

#[test]
fn placing_panes_applies_together_and_leaves_the_tiles_alone() {
    let home = Home::new();
    home.run(&["open", "work"]);
    home.run(&["run", "--tab", "1", "--label", "job", "--", "sleep", "60"]);
    home.run(&["spawn"]);
    home.fails(&["place", "pane-1", "--x", "5"]);
    let tiles = |panes: &Value| [0, 1, 2].map(|i| panes[i]["geometry"].clone());
    let panes = || home.run(&["pane", "list"]);
    let tiled = tiles(&panes());
    assert!(home.run(&["workspace", "snapshot"])["space_grid"].is_null());

    home.run(&["mode", "space", "--fit"]);
    let before = panes();
    let grid = home.run(&["workspace", "snapshot"])["space_grid"].clone();
    assert!(grid["width"].as_u64().unwrap() > 0 && grid["height"].as_u64().unwrap() > 0);
    let splits = tiles(&before);

    // Labels work, and omitted fields keep their value.
    home.run(&["place", "job", "--x", "-300.5", "--width", "90"]);
    let [_, y, _, height] = at(&before[1]);
    assert_eq!(at(&panes()[1]), [-300.5, y, 90., height]);

    let output = place(
        &home,
        &json!({"panes": [
            {"id": "pane-1", "x": 0, "y": 0, "width": 120, "height": 50},
            {"id": "pane-3", "x": 126, "y": 0, "height": 10},
        ], "reveal": "pane-1"}),
    );
    assert!(output.status.success(), "{output:?}");
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["panes"][0]["width"], 120);
    assert_eq!(result["panes"][1]["id"], "pane-3");
    let after = panes();
    assert_eq!(at(&after[0]), [0., 0., 120., 50.]);
    assert_eq!(at(&after[2]), [126., 0., at(&before[2])[2], 10.]);
    assert_eq!(tiles(&after), splits);

    // The shell gets the new size, not just the frame around it.
    home.run(&["send", "-b", "pane-1", "--submit", "stty size"]);
    until(|| {
        let text = home.run(&["capture", "-b", "pane-1"])["text"].clone();
        text.as_str().unwrap().lines().any(|line| {
            let size: Vec<_> = line.split(' ').filter_map(|n| n.parse().ok()).collect();
            matches!(size[..], [40..=50, 110..=120])
        })
    });

    // Nothing moves if any change is wrong.
    for (panes, reveal) in [
        (json!([]), None),
        (
            json!([{"id": "pane-1", "x": 9}, {"id": "pane-9", "x": 9}]),
            None,
        ),
        (
            json!([{"id": "pane-1", "x": 9}, {"id": "pane-1", "y": 9}]),
            None,
        ),
        (json!([{"id": "pane-1", "x": 9}, {"id": "pane-3"}]), None),
        (
            json!([{"id": "pane-1", "x": 9}, {"id": "pane-3", "width": 7}]),
            None,
        ),
        (
            json!([{"id": "pane-1", "x": 9}, {"id": "pane-3", "height": 3}]),
            None,
        ),
        (json!([{"id": "pane-1", "x": 9, "w": 90}]), None),
        (json!([{"id": "pane-1", "x": 1e9}]), None),
        (
            json!([{"id": "pane-1", "width": 4096, "height": 2048}]),
            None,
        ),
        (json!([{"id": "pane-1", "x": 9}]), Some("pane-9")),
    ] {
        let params = json!({"panes": panes, "reveal": reveal});
        assert!(!place(&home, &params).status.success(), "{params}");
    }
    let same = panes();
    for i in 0..3 {
        assert_eq!(at(&same[i]), at(&after[i]));
    }

    home.run(&["mode", "multiplexer"]);
    assert_eq!(tiles(&panes()), tiled);
    home.run(&["session", "stop", "work"]);
    home.run(&["open", "work"]);
    home.run(&["mode", "space"]);
    assert_eq!(at(&panes()[0]), [0., 0., 120., 50.]);
}

#[test]
fn placing_again_during_the_animation_replaces_it() {
    let home = Home::new();
    home.config("compositor.animations.space_ms = 1000");
    let _viewer = Viewer::attach(&home.run(&["open", "work"]));
    home.run(&["spawn"]);
    home.run(&["mode", "space"]);
    let pane = || home.run(&["pane", "inspect", "pane-1"]);
    for x in ["40", "80"] {
        home.run(&["place", "pane-1", "--x", x, "--reveal"]);
        assert_eq!(at(&pane())[0].to_string(), x);
    }
    // Commands that change focus still wait for it to end.
    home.fails(&["pane", "focus", "pane-2"]);
    until(|| {
        home.command(&["pane", "focus", "pane-2"])
            .output()
            .unwrap()
            .status
            .success()
    });
    assert_eq!(at(&pane())[0], 80.);
}

#[test]
fn a_folded_pane_keeps_its_full_height_when_moved() {
    let home = Home::new();
    home.config("compositor.animations.enabled = false");
    let viewer = Viewer::attach(&home.run(&["open", "work"]));
    home.run(&["component", "run", "window-capture", "--pane", "pane-1"]);
    home.run(&["mode", "space"]);
    let pane = || home.run(&["pane", "inspect", "pane-2"]);
    until(|| pane()["component_ready"] == true);
    let press = |key| {
        viewer.key(key, true);
        viewer.key(key, false);
    };
    let [_, y, width, height] = at(&pane());
    press(54); // c
    until(|| pane()["collapsed"] == true);
    home.run(&["place", "pane-2", "--x", "200"]);
    assert_eq!(at(&pane()), [200., y, width, 1.]);
    press(26); // e
    until(|| pane()["collapsed"] != true);
    assert_eq!(at(&pane()), [200., y, width, height]);
}
