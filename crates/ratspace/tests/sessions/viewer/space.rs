use super::{Home, UnixStream, Viewer, client, until};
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

#[test]
fn space_picture_shows_apps_and_panes_outside_the_view_without_a_display() {
    let home = Home::new();
    let info = home.run(&["open", "work", "--size", "1280x720"]);
    let socket = UnixStream::connect(info["wayland_display"].as_str().unwrap()).unwrap();
    client::exercise(socket, || {
        home.run(&["run", "--tab", "1", "--label", "job", "--", "sleep", "60"]);
        home.fails(&["screenshot", "space"]);
        home.run(&["mode", "space"]);
        let app = home.run(&["app", "list"])[0]["pane"].clone();
        let app = app.as_str().unwrap();
        home.run(&["place", app, "--x", "0", "--y", "0"]);
        // Below the view, on a canvas small enough to keep its scale.
        let grid = home.run(&["workspace", "snapshot"])["space_grid"]["height"].clone();
        let below = (grid.as_u64().unwrap() + 2).to_string();
        home.run(&[
            "place", "job", "--x", "0", "--y", &below, "--width", "20", "--height", "8",
        ]);
        let view = home.run(&["workspace", "snapshot"]);
        let shot = home.run(&["screenshot", "space", "--no-copy"]);
        assert_eq!(home.run(&["workspace", "snapshot"]), view);

        let image = image::open(shot["path"].as_str().unwrap())
            .unwrap()
            .into_rgba8();
        assert_eq!(shot["width"], image.width());
        assert!(image.width() <= 2560 && image.height() <= 2560);
        let panes = shot["panes"].as_array().unwrap();
        assert_eq!(panes.len(), 2);
        let area = |id: &Value| {
            let pane = panes.iter().find(|p| p["id"] == *id).unwrap();
            assert_eq!(pane["captured"], true, "{shot}");
            ["x", "y", "width", "height"].map(|key| pane[key].as_u64().unwrap() as u32)
        };
        let [x, y, w, h] = area(&json!(app));
        let red = |p: &image::Rgba<u8>| p.0[0] > 150 && p.0[1] < 60 && p.0[2] < 60;
        let found: Vec<_> = image.enumerate_pixels().filter(|(.., p)| red(p)).collect();
        assert!(!found.is_empty());
        assert!(
            found
                .iter()
                .all(|(u, v, _)| (x..x + w).contains(u) && (y..y + h).contains(v))
        );
        let job = home.run(&["pane", "inspect", "job"])["id"].clone();
        assert!(area(&job)[1] >= y + h);
        home.run(&["close", app]);
    });
}

#[test]
fn undo_steps_back_through_placements_and_skips_closed_panes() {
    let home = Home::new();
    home.run(&["open", "work"]);
    home.run(&["spawn"]);
    home.run(&["spawn"]);
    home.run(&["mode", "space", "--fit"]);
    home.fails(&["place", "--undo"]);
    let all = || -> Vec<_> {
        let panes = home.run(&["pane", "list"]);
        panes.as_array().unwrap().iter().map(at).collect()
    };
    let start = all();
    let both =
        json!({"panes": [{"id": "pane-1", "x": -200}, {"id": "pane-2", "y": 90, "height": 12}]});
    assert!(place(&home, &both).status.success());
    let first = all();
    home.run(&["place", "pane-1", "--x", "500", "--width", "70"]);
    // A call that changes nothing isn't a step.
    home.run(&["place", "pane-1", "--x", "500"]);

    let undone = home.run(&["place", "--undo"]);
    assert_eq!(undone["panes"].as_array().unwrap().len(), 1);
    assert_eq!(undone["panes"][0]["x"], -200.);
    assert_eq!(all(), first);
    home.run(&["place", "--undo"]);
    assert_eq!(all(), start);
    home.fails(&["place", "--undo"]);

    // Undo takes nothing else.
    let mixed = json!({"undo": true, "panes": [{"id": "pane-1", "x": 1}]});
    assert!(!place(&home, &mixed).status.success());

    // The step for a closed pane is gone, but earlier ones still work.
    home.run(&["place", "pane-1", "--x", "-50"]);
    home.run(&["place", "pane-3", "--x", "300"]);
    home.run(&["close", "pane-3"]);
    until(|| all().len() == 2);
    let undone = home.run(&["place", "--undo"]);
    assert_eq!(undone["panes"][0]["id"], "pane-1");
    assert_eq!(all()[0][0], start[0][0]);
}
