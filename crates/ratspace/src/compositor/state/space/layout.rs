//! Space object placement and synchronization with multiplexer tabs.

use anyhow::{Context, Result};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;

use super::super::State;
use super::{HEIGHT, SpaceItem, Target, WIDTH, spaced_tabs, tab_grid_position};
use crate::multiplexer::{Pane, PaneId, SplitAxis};

impl State {
    /// Reflect a space pane drop in its tab's multiplexer split tree.
    pub(in crate::compositor::state) fn reorder_space_pane(&mut self, target: &Target) {
        let source = match target {
            Target::Terminal(id) => Some(*id),
            Target::App(surface) => self.window_pane_id(surface),
        };
        let Some(source) = source else { return };
        let (cw, ch) = self.space_cell_size().unwrap_or((1.0, 1.0));
        let destination = self
            .space
            .item(&Target::Terminal(source))
            .and_then(|source_item| {
                let mux = self.multiplexer.as_ref()?;
                let source_tab = mux.tab_for_pane(source)?;
                let nearest = self
                    .space
                    .items
                    .iter()
                    .filter_map(|item| {
                        let Target::Terminal(id) = item.target else {
                            return None;
                        };
                        if id == source {
                            return None;
                        }
                        let dx = (source_item.x - item.x - f64::from(item.width))
                            .max(item.x - source_item.x - f64::from(source_item.width))
                            .max(0.0)
                            * cw;
                        let dy = (source_item.y - item.y - f64::from(item.height))
                            .max(item.y - source_item.y - f64::from(source_item.height))
                            .max(0.0)
                            * ch;
                        Some((id, dx.hypot(dy)))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))?;
                let threshold = (f64::from(source_item.width) * cw)
                    .min(f64::from(source_item.height) * ch)
                    * 0.75;
                (nearest.1 <= threshold && mux.tab_for_pane(nearest.0) != Some(source_tab))
                    .then_some(nearest.0)
            });
        let positions: Vec<_> = self
            .space
            .items
            .iter()
            .filter_map(|item| {
                let Target::Terminal(id) = item.target else {
                    return None;
                };
                Some((
                    id,
                    (item.x + f64::from(item.width) / 2.0) * cw,
                    (item.y + f64::from(item.height) / 2.0) * ch,
                ))
            })
            .collect();
        if let Some(mux) = &mut self.multiplexer {
            mux.reorder_space(source, destination, &positions);
            mux.select_pane_anywhere(source);
        }
    }

    pub(in crate::compositor::state) fn space_create_terminal(
        &mut self,
        x: f64,
        y: f64,
    ) -> Result<()> {
        let (cw, ch) = self.space_cell_size().unwrap_or((1.0, 1.0));
        let nearest = self
            .space
            .items
            .iter()
            .filter_map(|item| {
                let Target::Terminal(id) = item.target else {
                    return None;
                };
                let dx = (item.x - x)
                    .max(x - item.x - f64::from(item.width))
                    .max(0.0);
                let dy = (item.y - y)
                    .max(y - item.y - f64::from(item.height))
                    .max(0.0);
                Some((id, (dx * cw).powi(2) + (dy * ch).powi(2)))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id);
        let pane = Pane::new(
            WIDTH,
            HEIGHT,
            &self.socket_name,
            &self.environment,
            self.multiplexer
                .as_ref()
                .context("multiplexer unavailable")?
                .next_pane_id(),
        )?;
        let mux = self
            .multiplexer
            .as_mut()
            .context("multiplexer unavailable")?;
        if let Some(nearest) = nearest {
            mux.select_pane_anywhere(nearest);
        }
        let id = mux
            .split_active(pane, SplitAxis::LeftRight)
            .context("split terminal")?;
        let target = Target::Terminal(id);
        for item in &mut self.space.items {
            item.moved = true;
        }
        self.sync_space_layout();
        let (side, _, _, _) = self.pane_style.space_content(WIDTH, HEIGHT);
        if let Some(item) = self
            .space
            .items
            .iter_mut()
            .find(|item| item.target == target)
        {
            item.x = x;
            item.y = y;
            item.width = WIDTH + side * 2;
            item.height = HEIGHT + 1 + side;
            item.moved = true;
        }
        self.reorder_space_pane(&target);
        self.space.selected = Some(target.clone());
        self.space_focus(Some(target));
        self.update_space_placements(true)?;
        self.request_redraw();
        Ok(())
    }

    /// Refresh the overview after the multiplexer changes its tabs or splits.
    pub(in crate::compositor::state) fn sync_space_layout(&mut self) {
        if !self.space.visible {
            return;
        }
        if self.space.transition.is_some() {
            self.space.layout_dirty = true;
            return;
        }
        self.space.layout_dirty = false;
        let Some(mux) = &self.multiplexer else { return };
        let (cols, rows) = self.space.layout_size;
        let tabs = spaced_tabs(mux.space_tabs(ratatui::layout::Rect::new(0, 0, cols, rows)));
        let group_width = tabs
            .iter()
            .flat_map(|(_, panes)| panes.iter())
            .map(|(_, rect)| rect.x.saturating_add(rect.width))
            .max()
            .unwrap_or(cols)
            .max(cols);
        let group_height = tabs
            .iter()
            .flat_map(|(_, panes)| panes.iter())
            .map(|(_, rect)| rect.y.saturating_add(rect.height))
            .max()
            .unwrap_or(rows)
            .max(rows);
        let tab_count = tabs.len().max(1);
        let grid_columns = (tab_count as f64).sqrt().ceil() as usize;
        let stride_x = f64::from(group_width) + 16.0;
        let stride_y = f64::from(group_height) + 8.0;
        // Keep the stacking order established by space clicks across layout refreshes.
        let order: rustc_hash::FxHashMap<_, _> = self
            .space
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| (item.target.clone(), index))
            .collect();
        // A close must not expand the remaining splits over the outgoing
        // frames, especially when an entire component tree closes at once.
        let closing = !self.space.exits.is_empty()
            && tabs
                .iter()
                .flat_map(|(_, panes)| panes)
                .all(|(id, _)| order.contains_key(&Target::Terminal(*id)));
        let mut items = Vec::new();
        for (tab, panes) in tabs {
            let (base, base_y) =
                tab_grid_position(tab, tab_count, grid_columns, stride_x, stride_y);
            for (id, rect) in panes {
                let x = base + f64::from(rect.x);
                let y = base_y + f64::from(rect.y);
                let width = rect.width.max(1);
                let height = rect.height.max(1);
                let from = (x, y, width, height);
                for (surface, pane) in &self.window_panes {
                    if *pane == id {
                        items.push(SpaceItem {
                            target: Target::App(surface.clone()),
                            x,
                            y,
                            width,
                            height,
                            from,
                            moved: false,
                        });
                    }
                }
                items.push(SpaceItem {
                    target: Target::Terminal(id),
                    x,
                    y,
                    width,
                    height,
                    from,
                    moved: false,
                });
            }
        }
        for item in &mut items {
            if let Target::Terminal(_) = item.target
                && let Some(&index) = order.get(&item.target)
                && (self.space.items[index].moved || closing)
            {
                let old = &self.space.items[index];
                (item.x, item.y, item.width, item.height) = (old.x, old.y, old.width, old.height);
                item.moved = old.moved;
            }
        }
        for (surface, pane) in &self.window_panes {
            let geometry = items
                .iter()
                .find(|item| item.target == Target::Terminal(*pane))
                .map(|item| (item.x, item.y, item.width, item.height));
            if let Some((x, y, width, height)) = geometry
                && let Some(app) = items
                    .iter_mut()
                    .find(|item| item.target == Target::App(surface.clone()))
            {
                (app.x, app.y, app.width, app.height) = (x, y, width, height);
            }
        }
        let now = std::time::Instant::now();
        for item in &items {
            if let Target::Terminal(id) = item.target
                && !order.contains_key(&item.target)
            {
                self.space.terminal_entrances.insert(id, now);
            }
        }
        items.sort_by_key(|item| order.get(&item.target).copied().unwrap_or(usize::MAX));
        self.space.items = items;
        let items = &self.space.items;
        self.space.terminal_entrances.retain(|id, _| {
            items
                .iter()
                .any(|item| item.target == Target::Terminal(*id))
        });
    }

    pub(in crate::compositor::state) fn space_register_app(
        &mut self,
        surface: WlSurface,
        pane: PaneId,
    ) {
        let geometry = self
            .space
            .item(&Target::Terminal(pane))
            .map(|item| ((item.x, item.y, item.width, item.height), item.from));
        let (geometry, from) = geometry.unwrap_or_else(|| {
            let (side, _, _, _) = self.pane_style.space_content(WIDTH, HEIGHT);
            let geometry = (
                self.space.x + 4.0,
                self.space.y + 3.0,
                WIDTH + side * 2,
                HEIGHT + 1 + side,
            );
            (geometry, geometry)
        });
        self.space.items.push(SpaceItem {
            target: Target::App(surface.clone()),
            x: geometry.0,
            y: geometry.1,
            width: geometry.2,
            height: geometry.3,
            from,
            moved: true,
        });
        self.space.selected = Some(Target::App(surface));
    }
}
