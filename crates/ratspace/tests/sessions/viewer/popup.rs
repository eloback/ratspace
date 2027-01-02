//! Commands floated with `run --popup` leave the panes below as they are.
use super::{Viewer, until};
use crate::Home;
use serde_json::{Value, json};

#[test]
fn commands_float_over_the_current_or_a_chosen_tab() {
    for mode in ["multiplexer", "space"] {
        let home = Home::new();
        home.config("compositor.animations.enabled = false\nbar.command = []");
        let _viewer = Viewer::attach(&home.run(&["open", "work"]));
        home.run(&["mode", mode]);
        let pane = |id: &str| home.run(&["pane", "inspect", id]);
        let count = || home.run(&["pane", "list"]).as_array().unwrap().len();
        let geometry = if mode == "space" { "space" } else { "geometry" };
        let bounds =
            |pane: &Value| ["x", "y", "width", "height"].map(|key| pane[geometry][key].clone());
        let below = bounds(&pane("pane-1"));

        let job = ["--label", "job", "--", "sleep", "60"];
        let run = |args: &[&str]| home.run(&[&["run", "--popup"], args, &job[..]].concat());
        let opened = run(&["--width", "50", "--height", "30"]);
        assert_eq!(opened, json!({"id": "pane-2", "label": "job"}));
        let popup = pane("pane-2");
        assert_eq!(popup["floating"], true);
        assert_eq!(popup["focused"], true);
        assert_eq!(popup["tab"], pane("pane-1")["tab"]);
        assert_eq!(bounds(&pane("pane-1")), below);
        let size = |pane: &Value| ["width", "height"].map(|k| pane[geometry][k].as_f64().unwrap());
        let small = size(&popup);
        home.run(&["close", "job"]);
        until(|| count() == 1);
        until(|| pane("pane-1")["focused"] == true);

        // Without a size it's 80%, on the tab it was sent to.
        let id = run(&["--tab", "3"])["id"].clone();
        let popup = pane(id.as_str().unwrap());
        assert_eq!(popup["floating"], true);
        assert_ne!(popup["tab"], pane("pane-1")["tab"]);
        assert_eq!(home.run(&["tab", "list"])[1]["number"], "3");
        let large = size(&popup);
        assert!(small[0] < large[0] && small[1] < large[1]);

        // It closes with its command.
        home.run(&["run", "--popup", "--", "true"]);
        until(|| count() == 2);
    }
}

#[test]
fn popup_sizes_need_a_popup_and_stay_in_range() {
    let home = Home::new();
    home.run(&["open", "work"]);
    home.fails(&["run", "--width", "50", "--", "true"]);
    home.fails(&["run", "--popup", "--width", "5", "--", "true"]);
    home.fails(&["run", "--popup", "--height", "101", "--", "true"]);
    home.fails(&["run", "--popup", "--no-focus", "--", "true"]);
}
