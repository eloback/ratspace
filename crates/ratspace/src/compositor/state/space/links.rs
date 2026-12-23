//! Interactive connections. Use world cells so zoom and pan preserve the endpoints.
use super::{PaneId, State, Target};

#[derive(Clone, Copy, PartialEq)]
pub(in crate::compositor) struct Handle {
    pub(in crate::compositor) pane: PaneId,
    pub(in crate::compositor) point: (i64, i64),
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::compositor) struct Wire {
    pub(in crate::compositor) from: Handle,
    pub(in crate::compositor) to: (i64, i64),
    pub(in crate::compositor) target: Option<PaneId>,
    armed: bool,
}

impl State {
    fn link_handle(&self, x: f64, y: f64) -> Option<Handle> {
        let mut nearest = None;
        let mut distance = 5.0;
        for item in self.space.items.iter().rev() {
            let pane = match &item.target {
                Target::Terminal(id) => *id,
                Target::App(surface) => {
                    let Some((_, id)) = self.window_panes.iter().find(|(s, _)| s == surface) else {
                        continue;
                    };
                    *id
                }
            };
            let (left, top, w, h) = self.space.geometry(item);
            let (l, t) = (left.floor() as i64, top.floor() as i64);
            let (r, b) = (l + i64::from(w), t + i64::from(h));
            let (cx, cy) = ((l + r - 1).div_euclid(2), (t + b - 1).div_euclid(2));
            for point in [(l - 1, cy), (r, cy), (cx, t - 1), (cx, b)] {
                let d = (point.0 as f64 + 0.5 - x)
                    .abs()
                    .max(2.0 * (point.1 as f64 + 0.5 - y).abs());
                if d < distance {
                    nearest = Some(Handle { pane, point });
                    distance = d;
                }
            }
        }
        nearest
    }

    fn repaint_link(&mut self) {
        if let Err(error) = self.redraw_terminal() {
            self.stop_with_error(error);
        }
        self.request_redraw();
    }

    pub(in crate::compositor::state) fn link_motion(&mut self, location: (f64, f64)) -> bool {
        let (x, y) = self.space_point(location);
        if let Some(mut wire) = self.space.wire {
            wire.to = (x.floor() as i64, y.floor() as i64);
            wire.target =
                match self
                    .space
                    .at(x, y, &self.window_panes, &self.terminal_visible_panes)
                {
                    Some(Target::Terminal(id))
                        if id != wire.from.pane
                            && self
                                .multiplexer
                                .as_ref()
                                .and_then(|m| m.pane(id))
                                .is_some_and(|p| p.scope().is_some()) =>
                    {
                        Some(id)
                    }
                    _ => None,
                };
            if self.space.wire != Some(wire) {
                self.space.wire = Some(wire);
                self.repaint_link();
            }
            return true;
        }
        let next = self.link_handle(x, y);
        if self.space.handle != next {
            self.space.handle = next;
            self.repaint_link();
        }
        false
    }

    pub(in crate::compositor::state) fn link_button(
        &mut self,
        location: (f64, f64),
        left: bool,
        pressed: bool,
    ) -> bool {
        let (x, y) = self.space_point(location);
        if self.space.wire.is_some() {
            self.link_motion(location);
            let mut wire = self.space.wire.take().unwrap();
            if left {
                if let Some(id) = wire.target {
                    let connected = self
                        .multiplexer
                        .as_ref()
                        .and_then(|m| m.pane(id))
                        .is_some_and(|p| p.sources.contains(&wire.from.pane));
                    if self.set_link(wire.from.pane, id, !connected).is_err() {
                        self.notice = Some((
                            std::time::Instant::now(),
                            if connected {
                                "Last source required"
                            } else {
                                "Invalid connection"
                            },
                        ));
                    }
                } else if !pressed
                    && !wire.armed
                    && wire.from.point.0.abs_diff(wire.to.0) <= 2
                    && wire.from.point.1.abs_diff(wire.to.1) <= 1
                {
                    wire.armed = true;
                    self.space.wire = Some(wire);
                }
            }
            self.repaint_link();
            return true;
        }
        if !left || !pressed {
            return false;
        }
        let Some(from) = self.link_handle(x, y) else {
            return false;
        };
        // Handles sit outside pane bounds. Never steal clicks from a client or resize grip.
        if (from.point.0 as f64 + 0.5 - x).abs() > 1.5
            || (from.point.1 as f64 + 0.5 - y).abs() > 0.95
            || self
                .space
                .at(x, y, &self.window_panes, &self.terminal_visible_panes)
                .is_some()
        {
            return false;
        }
        self.cancel_space_camera();
        self.space.handle = None;
        self.space.last_blank_click = None;
        self.space.wire = Some(Wire {
            from,
            to: from.point,
            target: None,
            armed: false,
        });
        self.repaint_link();
        true
    }

    pub(in crate::compositor::state) fn cancel_link(&mut self) -> bool {
        self.space.handle = None;
        if self.space.wire.take().is_none() {
            return false;
        }
        self.repaint_link();
        true
    }
}
