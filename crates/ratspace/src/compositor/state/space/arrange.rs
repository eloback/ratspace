//! Move and resize several panes in one step, without touching the split trees.
use super::{Animation, PaneId, State, Target};
use crate::api::RpcError;
use ratspace_component::protocol::MAX_CELLS;
use rustc_hash::FxHashMap;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Instant;

/// A partial geometry in Space cells. Omitted fields keep their value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    id: String,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<u16>,
    height: Option<u16>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    #[serde(default)]
    panes: Vec<Change>,
    reveal: Option<String>,
    #[serde(default)]
    undo: bool,
}

type Geometry = (f64, f64, u16, u16);

/// Where panes were before a call, and whether they had been moved by then.
pub(in crate::compositor) type Undo = Vec<(PaneId, Geometry, bool)>;

const MAX_UNDO: usize = 32;

impl Change {
    fn apply(&self, (x, y, width, height): Geometry) -> Result<Geometry, RpcError> {
        let invalid = |reason: &str| Err(RpcError::invalid(&format!("{}: {reason}", self.id)));
        if self.x.is_none() && self.y.is_none() && self.width.is_none() && self.height.is_none() {
            return invalid("set x, y, width or height");
        }
        // The same minimum as resizing by hand. A pane that is already
        // smaller can still move.
        if self.width.is_some_and(|w| !(8..=4096).contains(&w))
            || self.height.is_some_and(|h| !(4..=2048).contains(&h))
        {
            return invalid("width must be 8 to 4096 cells and height 4 to 2048");
        }
        let next = (
            self.x.unwrap_or(x),
            self.y.unwrap_or(y),
            self.width.unwrap_or(width),
            self.height.unwrap_or(height),
        );
        if next.0.abs() >= 1e9 || next.1.abs() >= 1e9 {
            return invalid("position out of range");
        }
        if u32::from(next.2) * u32::from(next.3) > MAX_CELLS {
            return invalid("pane too large");
        }
        Ok(next)
    }
}

impl State {
    fn space_pane(&self, name: &str) -> Result<PaneId, RpcError> {
        match name.strip_prefix("pane-") {
            Some(number) => number.parse().ok().and_then(PaneId::from_external),
            None => self.pane_by_label(name),
        }
        .filter(|id| {
            self.space.item(&Target::Terminal(*id)).is_some() && !self.closing_panes.contains(id)
        })
        .ok_or_else(|| RpcError::not_found(name))
    }

    /// Check every change before applying any. Positions are taken as given:
    /// no snapping and no collision handling, so callers decide the layout.
    pub(in crate::compositor::state) fn place_panes(
        &mut self,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let params: Params = serde_json::from_value(params.clone())
            .map_err(|e| RpcError::invalid(&e.to_string()))?;
        if params.undo && (!params.panes.is_empty() || params.reveal.is_some()) {
            return Err(RpcError::invalid("undo takes no panes or reveal"));
        }
        if params.panes.is_empty() && !params.undo {
            return Err(RpcError::invalid("no panes to place"));
        }
        // Let a repeated key press replace the running animation, but never
        // interrupt the way out of Space.
        if self.space.visible
            && self.space.drag.is_none()
            && matches!(self.space.transition, Some((_, false)))
        {
            self.finish_space_animations()?;
        }
        if !self.space.visible || matches!(self.space.transition, Some((_, true))) {
            return Err(RpcError::invalid("switch to Space before placing panes"));
        }
        if self.fullscreen.is_some() || self.workspace_focus_blocked() {
            return Err(RpcError::new(-32000, "workspace is busy, try again"));
        }
        if params.undo {
            return self.undo_place();
        }

        let mut order = Vec::with_capacity(params.panes.len());
        let mut placed = FxHashMap::default();
        for change in &params.panes {
            let id = self.space_pane(&change.id)?;
            let item = self
                .space
                .item(&Target::Terminal(id))
                .ok_or_else(|| RpcError::not_found("pane"))?;
            let next = change.apply((item.x, item.y, item.width, item.height))?;
            if placed.insert(id, (next, true)).is_some() {
                return Err(RpcError::invalid(&format!("{} is listed twice", change.id)));
            }
            order.push(id);
        }
        let reveal = params
            .reveal
            .as_deref()
            .map(|name| self.space_pane(name))
            .transpose()?;

        let before = self.apply_places(&placed, reveal)?;
        if !before.is_empty() {
            if self.space.undo.len() == MAX_UNDO {
                self.space.undo.remove(0);
            }
            self.space.undo.push(before);
        }
        Ok(places(&order, &placed))
    }

    /// Take back the last call that changed something. Panes closed since then
    /// are skipped.
    fn undo_place(&mut self) -> Result<Value, RpcError> {
        while let Some(mut before) = self.space.undo.pop() {
            before.retain(|(id, ..)| {
                self.space.item(&Target::Terminal(*id)).is_some()
                    && !self.closing_panes.contains(id)
            });
            let order: Vec<_> = before.iter().map(|(id, ..)| *id).collect();
            let placed = before
                .into_iter()
                .map(|(id, geometry, moved)| (id, (geometry, moved)))
                .collect();
            if !self.apply_places(&placed, None)?.is_empty() {
                return Ok(places(&order, &placed));
            }
        }
        Err(RpcError::invalid("nothing to undo"))
    }

    /// Returns the previous state of each pane that changed.
    fn apply_places(
        &mut self,
        placed: &FxHashMap<PaneId, (Geometry, bool)>,
        reveal: Option<PaneId>,
    ) -> Result<Undo, RpcError> {
        let mut before = Undo::new();
        for item in &mut self.space.items {
            // The transition interpolates every item, including those that stay.
            let old = (item.x, item.y, item.width, item.height);
            item.from = old;
            let id = match &item.target {
                Target::Terminal(id) => Some(*id),
                Target::App(surface) => self
                    .window_panes
                    .iter()
                    .find_map(|(s, id)| (s == surface).then_some(*id)),
            };
            if let Some(&(next, moved)) = id.and_then(|id| placed.get(&id)) {
                if old != next
                    && let Target::Terminal(id) = item.target
                {
                    before.push((id, old, item.moved));
                }
                (item.x, item.y, item.width, item.height) = next;
                item.moved = moved;
            }
        }
        let changed = !before.is_empty();
        if changed {
            self.cancel_link();
            self.space.guides = Default::default();
            self.space.resize_anchor = None;
        }
        if let Some(id) = reveal
            && let Some(item) = self.space.item(&Target::Terminal(id))
        {
            let (x, y, width, height) = (item.x, item.y, item.width, item.height);
            self.space.temporary_view = None;
            self.reveal_placement(x, y, width, height);
        }
        if changed {
            let clock = Animation::new(Instant::now(), self.animations.space);
            if let Some(camera) = &mut self.space.camera_animation {
                camera.clock = clock;
            }
            // Terminals and apps get their new size when it ends.
            self.space.transition = Some((clock, false));
            self.schedule_save();
        }
        self.animate_space()?;
        self.request_redraw();
        Ok(before)
    }
}

fn places(order: &[PaneId], placed: &FxHashMap<PaneId, (Geometry, bool)>) -> Value {
    let panes: Vec<_> = order
        .iter()
        .map(|id| {
            let ((x, y, width, height), _) = placed[id];
            json!({"id": id.external(), "x": x, "y": y, "width": width, "height": height})
        })
        .collect();
    json!({"panes": panes})
}
