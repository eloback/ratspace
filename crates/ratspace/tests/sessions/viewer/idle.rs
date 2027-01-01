//! The viewer owns the idle lock. The session tells it about playing videos.
use super::{Viewer, client, until};
use crate::Home;
use serde_json::{Value, json};
use std::os::unix::net::UnixStream;

impl Viewer {
    /// Skip frames until the session reports a change.
    fn inhibited(&self) -> bool {
        loop {
            let (packet, _) = self.receive();
            if let Some(state) = packet["IdleInhibit"].as_bool() {
                return state;
            }
            if packet.get("Frame").is_some() {
                self.send(json!("Ready"));
            }
        }
    }

    /// Nothing was reported before a reply that we cause ourselves.
    fn unchanged(&self, resize: &Value) {
        let mut resize = resize.clone();
        resize["Resize"]["touch"] = json!(true);
        self.send(resize);
        loop {
            let (packet, _) = self.receive();
            assert!(packet.get("IdleInhibit").is_none(), "{packet}");
            if packet == "TouchReady" {
                return;
            }
            if packet.get("Frame").is_some() {
                self.send(json!("Ready"));
            }
        }
    }
}

#[test]
fn only_a_visible_playing_video_holds_off_the_lock() {
    let home = Home::new();
    home.config("compositor.animations.enabled = false\nbar.command = []");
    let info = home.run(&["open", "work", "--size", "800x480"]);
    let socket = || UnixStream::connect(info["wayland_display"].as_str().unwrap()).unwrap();
    let viewer = Viewer::attach(&info);
    viewer.send(json!("Ready"));
    let resize = json!({"Resize":{"width":800,"height":480,"scale":1.0,"idle_inhibit":true}});
    client::exercise_video(socket(), |play| {
        until(|| home.run(&["app", "list"]).as_array().unwrap().len() == 1);
        play(true);
        // Viewers that don't ask are never told.
        viewer.send(resize.clone());
        assert!(viewer.inhibited());
        play(false);
        assert!(!viewer.inhibited());
        play(true);
        assert!(viewer.inhibited());

        home.run(&["spawn", "--tab", "2"]);
        assert!(!viewer.inhibited(), "hidden on another tab");
        play(false);
        play(true);
        viewer.unchanged(&resize);
        home.run(&["tab", "focus", "1"]);
        assert!(viewer.inhibited());
    });
    assert!(!viewer.inhibited(), "the player crashed");
}
