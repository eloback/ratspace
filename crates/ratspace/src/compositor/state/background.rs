//! Open panes for an API client without moving the user. The active tab, the
//! focused pane or app, a fullscreen window and the Space camera all stay.

use super::State;
use crate::{
    components::Launch,
    multiplexer::{Pane, PaneId, SplitAxis},
    terminal::pty::CommandSpec,
};
use anyhow::{Context, Result, ensure};
use ratatui::layout::Rect;

impl State {
    /// Group a terminal with a tab, creating the tab if needed.
    pub(super) fn launch_in_background(
        &mut self,
        number: usize,
        spec: Option<&CommandSpec>,
        explicit_tab: bool,
    ) -> Result<PaneId> {
        let mux = self.multiplexer.as_ref().context("missing workspace")?;
        let id = mux.next_pane_id();
        let beside = mux.numbered_tab(number).and_then(|i| mux.newest_tile(i));
        let (area, axis) = self.background_area(beside)?;
        let mut pane = Pane::spawn(area.width, area.height, &self.host, id, spec)?;
        pane.explicit_tab = explicit_tab;
        let name = spec
            .and_then(|s| {
                s.label
                    .as_deref()
                    .or_else(|| s.argv.first().map(String::as_str))
            })
            .unwrap_or("New pane");
        self.api.record(id, "Terminal opened", name);
        self.add_background_pane(pane, id, |mux, pane| match beside {
            Some(target) => mux.split_in_background(pane, target, axis),
            None => mux.add_background_tab(pane, number),
        })?;
        Ok(id)
    }

    /// Open a component beside its source, wherever that is.
    pub(super) fn open_component_in_background(
        &mut self,
        launch: Launch<'_>,
        source: PaneId,
    ) -> Result<PaneId> {
        let name = launch.name;
        let (area, axis) = self.background_area(Some(source))?;
        let mux = self.multiplexer.as_ref().context("missing workspace")?;
        let id = mux.next_pane_id();
        let cwd = launch.directory(mux.pane(source).and_then(|pane| {
            // Never use a remote path as the local process cwd.
            if pane.remote().is_some() {
                dirs::home_dir()
            } else {
                pane.working_directory()
            }
        }))?;
        let mut pane = Pane::component(launch, &cwd, &self.host, id, Some(source))?;
        pane.resize(area.width, area.height)?;
        self.add_background_pane(pane, id, |mux, pane| {
            mux.split_in_background(pane, source, axis)
        })?;
        crate::components::remember(name);
        self.api.record(source, "Component opened", name);
        Ok(id)
    }

    /// The content area a new pane gets and the side it opens on.
    fn background_area(&self, beside: Option<PaneId>) -> Result<(Rect, SplitAxis)> {
        let (cols, rows) = self.terminal_size();
        let whole = if self.space.visible {
            Rect::new(0, 0, cols, rows)
        } else {
            self.work_area()
        };
        let mux = self.multiplexer.as_ref().context("missing workspace")?;
        let current = beside
            .and_then(|id| mux.arrange_tab_of(id, whole))
            .unwrap_or(whole);
        let axis = SplitAxis::for_pane(current, self.output_size, (cols, rows));
        let (kept, new) = match beside {
            Some(_) => axis.divide(current),
            None => (whole, whole),
        };
        let [kept, new] = [kept, new].map(|area| self.pane_style.inner_area(area));
        // Space gives the pane its own size and leaves its neighbors alone.
        ensure!(
            self.space.visible || (!kept.is_empty() && !new.is_empty()),
            "pane is too small to split"
        );
        let size = Rect::new(0, 0, new.width.max(1), new.height.max(1));
        Ok((size, axis))
    }

    fn add_background_pane(
        &mut self,
        pane: Pane,
        id: PaneId,
        add: impl FnOnce(&mut crate::multiplexer::Multiplexer, Pane) -> bool,
    ) -> Result<()> {
        self.begin_pane_animation();
        let mux = self.multiplexer.as_mut().context("missing workspace")?;
        ensure!(add(mux, pane), "cannot split pane");
        self.finish_pane_animation();
        if self.space.visible {
            // A new tab changes the automatic grid. Pin what is already there.
            for item in &mut self.space.items {
                item.moved = true;
            }
            self.relocate_space_pane(id);
        }
        self.resize_terminal()?;
        self.schedule_save();
        self.request_redraw();
        Ok(())
    }
}
