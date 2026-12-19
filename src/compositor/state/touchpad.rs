//! Recognize horizontal two-finger scroll gestures for workspace navigation.

use super::{State, canvas::Target};
use smithay::backend::input::AxisSource;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct TabSwipe {
    last: Option<Instant>,
    horizontal: f64,
    vertical: f64,
    vertical_gesture: bool,
    fired: bool,
}

impl State {
    /// Consume a horizontal touchpad swipe once it is distinct from vertical scrolling.
    pub(super) fn handle_tab_swipe(
        &mut self,
        source: AxisSource,
        horizontal: Option<f64>,
        vertical: Option<f64>,
        eligible: bool,
    ) -> bool {
        if !matches!(source, AxisSource::Finger | AxisSource::Continuous) {
            self.tab_swipe = TabSwipe::default();
            return false;
        }
        let now = Instant::now();
        if self
            .tab_swipe
            .last
            .is_some_and(|last| now.duration_since(last) > Duration::from_millis(250))
        {
            self.tab_swipe = TabSwipe::default();
        }
        if horizontal == Some(0.0) && vertical.unwrap_or(0.0) == 0.0 {
            self.tab_swipe = TabSwipe::default();
            return false;
        }
        if self.tab_swipe.fired {
            self.tab_swipe.last = Some(now);
            return true;
        }
        if !eligible {
            self.tab_swipe = TabSwipe::default();
            return false;
        }
        self.tab_swipe.last = Some(now);
        self.tab_swipe.horizontal += horizontal.unwrap_or(0.0);
        self.tab_swipe.vertical += vertical.unwrap_or(0.0).abs();
        let distance = self.tab_swipe.horizontal.abs();
        if self.tab_swipe.vertical > 12.0 && self.tab_swipe.vertical > distance * 1.5 {
            self.tab_swipe.vertical_gesture = true;
        }
        if self.tab_swipe.vertical_gesture {
            return false;
        }
        if distance >= 70.0 && distance > self.tab_swipe.vertical * 1.5 {
            let direction = if self.tab_swipe.horizontal > 0.0 {
                1
            } else {
                -1
            };
            self.tab_swipe.fired = true;
            if let Err(error) = self.switch_tab_from_swipe(direction) {
                self.stop_with_error(error.context("switch tab with touchpad"));
            }
            return true;
        }
        horizontal.is_some_and(|x| x != 0.0) && distance > self.tab_swipe.vertical * 1.5
    }

    fn switch_tab_from_swipe(&mut self, direction: isize) -> anyhow::Result<()> {
        let before = self.multiplexer.as_ref().map(|mux| mux.active_tab_index());
        self.switch_tab(direction)?;
        if before == self.multiplexer.as_ref().map(|mux| mux.active_tab_index()) {
            return Ok(());
        }
        let now = Instant::now();
        let visible = self.tab_overlay().map_or(0.0, |(_, _, opacity)| opacity);
        self.tab_notice = Some(now - Duration::from_secs_f32(0.16 * visible));
        if self.canvas.visible {
            let target = self.app_focus.clone().map(Target::App).or_else(|| {
                self.multiplexer
                    .as_ref()
                    .map(|mux| Target::Terminal(mux.active_pane_id()))
            });
            self.canvas.selected = target.clone();
            self.canvas_focus(target);
            self.pan_canvas_tab();
        }
        self.redraw_terminal()?;
        self.request_redraw();
        Ok(())
    }
}
