//! Pane arrangement and transitions between layouts.

use anyhow::Result;
use ratatui::layout::Rect;

use super::{PaneTransition, State};
use crate::multiplexer::PaneId;

impl State {
    /// Captures current pane rectangles before a split, tab, or layout change.
    pub(super) fn begin_pane_animation(&mut self) {
        self.pending_pane_geometry = Some(self.pane_arrangement().into_iter().collect());
    }

    /// Builds short eased rectangle transitions from the captured to target layout.
    pub(super) fn finish_pane_animation(&mut self) {
        if self.multiplexer.is_none() {
            return;
        }
        if self.space.visible {
            self.pending_pane_geometry = None;
            self.pane_animations.clear();
            return;
        }
        let (cols, rows) = self.terminal_size();
        let target = self.target_pane_arrangement();
        let old = self.pending_pane_geometry.take().unwrap_or_default();
        let center = Rect::new(cols / 2, rows / 2, 0, 0);
        let now = std::time::Instant::now();
        if self.last_pane_animation_frame.is_none() {
            self.last_pane_animation_frame = Some(now);
        }
        self.pane_animations = target
            .into_iter()
            .map(|(id, to)| {
                (
                    id,
                    PaneTransition {
                        from: old.get(&id).copied().unwrap_or(center),
                        to,
                        started: now,
                    },
                )
            })
            .collect();
    }

    /// Advances pane animation frames and redraws while a transition is active.
    pub(in crate::compositor) fn animate_panes(&mut self) -> Result<()> {
        if self.pane_animations.is_empty() {
            self.last_pane_animation_frame = None;
            return Ok(());
        }
        let now = std::time::Instant::now();
        let frame_interval = std::time::Duration::from_millis(16);
        if self
            .last_pane_animation_frame
            .is_some_and(|last| now.duration_since(last) < frame_interval)
        {
            return Ok(());
        }
        self.last_pane_animation_frame = Some(now);
        if self.pane_animations.values().all(|animation| {
            now.duration_since(animation.started) >= std::time::Duration::from_millis(220)
        }) {
            self.pane_animations.clear();
            self.last_pane_animation_frame = None;
        }
        self.redraw_terminal()?;
        self.request_redraw();
        Ok(())
    }

    pub(super) fn pane_arrangement(&self) -> Vec<(PaneId, Rect)> {
        if self.multiplexer.is_none() {
            return Vec::new();
        }
        self.target_pane_arrangement()
            .into_iter()
            .map(|(id, target)| {
                let Some(animation) = self.pane_animations.get(&id) else {
                    return (id, target);
                };
                let t = (animation.started.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - t).powi(3);
                let lerp = |from: u16, to: u16| {
                    (f32::from(from) + (f32::from(to) - f32::from(from)) * eased)
                        .round()
                        .max(0.0) as u16
                };
                (
                    id,
                    Rect::new(
                        lerp(animation.from.x, animation.to.x),
                        lerp(animation.from.y, animation.to.y),
                        lerp(animation.from.width, animation.to.width),
                        lerp(animation.from.height, animation.to.height),
                    ),
                )
            })
            .collect()
    }

    fn target_pane_arrangement(&self) -> Vec<(PaneId, Rect)> {
        let Some(multiplexer) = &self.multiplexer else {
            return Vec::new();
        };
        let (cols, rows) = self.terminal_size();
        let mut arrangement = multiplexer.arrange(Rect::new(0, 0, cols, rows));
        if let Some(source) = self.dragged_pane {
            if multiplexer.pane_is_floating(source) {
                if let Some(preview) = self.drag_preview_area
                    && let Some((_, area)) =
                        arrangement.iter_mut().find(|(pane, _)| *pane == source)
                {
                    area.x = preview.x;
                    area.y = preview.y;
                }
            } else if let Some(target) = self.drag_target_pane
                && source != target
            {
                let source_area = arrangement
                    .iter()
                    .find(|(pane, _)| *pane == source)
                    .map(|(_, area)| *area);
                let target_area = arrangement
                    .iter()
                    .find(|(pane, _)| *pane == target)
                    .map(|(_, area)| *area);
                if let (Some(source_area), Some(target_area)) = (source_area, target_area) {
                    if let Some((_, area)) =
                        arrangement.iter_mut().find(|(pane, _)| *pane == source)
                    {
                        *area = target_area;
                    }
                    if let Some((_, area)) =
                        arrangement.iter_mut().find(|(pane, _)| *pane == target)
                    {
                        *area = source_area;
                    }
                }
            }
        }
        arrangement
    }
}
