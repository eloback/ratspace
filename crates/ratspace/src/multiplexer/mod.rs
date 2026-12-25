//! Manages shell panes, layout and keyboard navigation.
//!
//! Key bindings use key names such as `F2`, `Enter`, or `t`, prefixed by a configured leader modifier.

mod component;
mod desk;
mod layout;
mod movement;
mod pane;
pub(crate) mod session;

use ratatui::layout::Rect;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;

use self::layout::PaneLayout;
use crate::terminal::status::State as ProgramState;

pub(crate) use desk::DeskInfo;
pub(crate) use desk::{external as desk_external, from_external as desk_from_external};
pub(crate) use layout::SplitAxis;
pub(crate) use movement::PaneMove;
pub(crate) use pane::Pane;

/// Actions available to multiplexer key bindings.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub(crate) enum MultiplexerAction {
    ToggleComponent,
    Copy,
    Paste,
    /// Show the status bar while the binding is held.
    ShowBar,
    /// Switch between the multiplexer and the space overview.
    ToggleSpace,
    /// Reset the space camera to the current pane.
    ResetView,
    /// Toggle the full space view.
    ToggleFullscreen,
    /// Zoom the active pane to the whole tab, or back. The zoom follows focus.
    ToggleZoom,
    ResizeMode,
    ExitResize,
    ResizeLeft,
    ResizeRight,
    ResizeUp,
    ResizeDown,
    PanLeft,
    PanRight,
    PanUp,
    PanDown,
    MoveMode,
    ExitMove,
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    ZoomIn,
    ZoomOut,
    Tab1,
    Tab2,
    Tab3,
    Tab4,
    Tab5,
    Tab6,
    Tab7,
    Tab8,
    Tab9,
    /// Open a new shell pane beside the active pane.
    NewPane,
    /// Close the active pane and its applications.
    ClosePane,
    /// Close every pane in the active tab.
    CloseTab,
    /// Ask the focused graphical application to close its window.
    CloseWindow,
    /// Toggle focus between the active pane's app and its shell.
    ToggleTerminalFocus,
    /// Focus the next pane and its app, when available.
    FocusNextPane,
    /// Focus the previous pane and its app, when available.
    FocusPreviousPane,
    /// Increase the terminal font size.
    IncreaseFontSize,
    /// Decrease the terminal font size.
    DecreaseFontSize,
    /// Restore the configured terminal font size.
    ResetFontSize,
    /// Adjust text in a single pane without changing its layout or the Space camera.
    IncreasePaneFontSize,
    DecreasePaneFontSize,
    ResetPaneFontSize,
    /// Create another multiplexer tab.
    NewTab,
    /// Select the next multiplexer tab.
    NextTab,
    /// Select the previous multiplexer tab.
    PreviousTab,
    /// Cycle between BSP, master-stack, grid, and the scrolling layouts.
    CycleLayout,
    /// Toggle the active pane between tiled and floating placement.
    ToggleFloatingPane,
    /// Re-read the config: key bindings and the bar command.
    ReloadConfig,
    /// Select the next desk, in the order they were opened.
    NextDesk,
    /// Select the previous desk, in the order they were opened.
    PreviousDesk,
    /// Go back to the desk used before this one.
    LastDesk,
    /// Select the home desk, opening it again if it was closed.
    HomeDesk,
}

impl MultiplexerAction {
    pub(crate) fn tab_number(self) -> Option<usize> {
        Some(match self {
            Self::Tab1 => 1,
            Self::Tab2 => 2,
            Self::Tab3 => 3,
            Self::Tab4 => 4,
            Self::Tab5 => 5,
            Self::Tab6 => 6,
            Self::Tab7 => 7,
            Self::Tab8 => 8,
            Self::Tab9 => 9,
            _ => return None,
        })
    }
}

/// Identifies a pane independently of its position in the layout tree.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct PaneId(usize);

impl PaneId {
    pub(crate) fn first() -> Self {
        Self(0)
    }
    pub(crate) fn external(self) -> String {
        format!("pane-{}", self.0 + 1)
    }
    pub(crate) fn from_index(index: usize) -> Self {
        Self(index)
    }
    pub(crate) fn index(self) -> usize {
        self.0
    }
    pub(crate) fn from_external(number: u64) -> Option<Self> {
        Some(Self(usize::try_from(number).ok()?.checked_sub(1)?))
    }
}

/// Owns panes and assigns each one a terminal-cell area.
pub(crate) struct Multiplexer {
    /// Shell processes and terminal state indexed by stable pane ID.
    panes: Vec<Option<Pane>>,
    /// Independent pane layout and focus state for each tab.
    tabs: Vec<Tab>,
    /// Tab receiving keyboard input and displayed on the output.
    active_tab: usize,
    /// The desk whose tabs are in `tabs`.
    desk: DeskInfo,
    /// Every other desk, with its tabs set aside.
    stash: Vec<desk::Stashed>,
    next_desk: u64,
    /// Orders desks by when they were last used.
    clock: u64,
    /// Layouts of new tabs, unless their desk says otherwise.
    layouts: LayoutDefaults,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, Deserialize)]
pub(crate) enum LayoutMode {
    #[default]
    #[serde(rename = "split", alias = "bsp")]
    Bsp,
    #[serde(rename = "master-stack")]
    MasterStack,
    #[serde(rename = "grid")]
    Grid,
    #[serde(rename = "scrolling")]
    Scrolling,
    #[serde(rename = "scrolling-vertical")]
    ScrollingVertical,
}

/// The layouts new tabs start with: by tab number, else a default.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct LayoutDefaults {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<LayoutMode>,
    /// Tab numbers, as text ("3"), to layouts.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub tabs: std::collections::BTreeMap<String, LayoutMode>,
}

impl LayoutDefaults {
    pub(crate) fn is_empty(&self) -> bool {
        self.default.is_none() && self.tabs.is_empty()
    }

    fn for_tab(&self, number: usize) -> Option<LayoutMode> {
        self.tabs
            .iter()
            .find(|(key, _)| key.trim().parse::<usize>().ok() == Some(number))
            .map(|(_, mode)| *mode)
            .or(self.default)
    }
}

impl LayoutMode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Bsp => "split",
            Self::MasterStack => "master-stack",
            Self::Grid => "grid",
            Self::Scrolling => "scrolling",
            Self::ScrollingVertical => "scrolling-vertical",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Bsp => "Split",
            Self::MasterStack => "Master stack",
            Self::Grid => "Grid",
            Self::Scrolling => "Scrolling",
            Self::ScrollingVertical => "Vertical scrolling",
        }
    }

    /// The direction a scrolling layout's strip runs in.
    fn scroll_axis(self) -> Option<SplitAxis> {
        match self {
            Self::Scrolling => Some(SplitAxis::LeftRight),
            Self::ScrollingVertical => Some(SplitAxis::TopBottom),
            _ => None,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Bsp => Self::MasterStack,
            Self::MasterStack => Self::Grid,
            Self::Grid => Self::Scrolling,
            Self::Scrolling => Self::ScrollingVertical,
            Self::ScrollingVertical => Self::Bsp,
        }
    }
}

pub(crate) struct TabInfo<'a> {
    pub index: usize,
    pub id: String,
    pub number: &'a str,
}

struct Tab {
    // The founding pane's slot is never reused, even if it moves or closes.
    id: PaneId,
    name: String,
    layout: PaneLayout,
    resized_layout: Option<PaneLayout>,
    /// A pane's share of the tab along a scrolling layout's strip.
    scrolling_width: f64,
    active_pane: PaneId,
    mode: LayoutMode,
    floating: FxHashSet<PaneId>,
    floating_positions: FxHashMap<PaneId, (u16, u16)>,
    floating_sizes: FxHashMap<PaneId, (u16, u16)>,
    /// The active pane fills the tab, whichever pane that is.
    zoomed: bool,
}

impl Multiplexer {
    /// Creates a multiplexer with one pane using the full available area.
    pub(crate) fn new(pane: Pane) -> Self {
        let first_pane = PaneId::first();
        let mut desk = DeskInfo::home();
        desk.id = 1;
        Self {
            panes: vec![Some(pane)],
            tabs: vec![Tab::new(first_pane, 1)],
            active_tab: 0,
            desk,
            stash: Vec::new(),
            next_desk: 1,
            clock: 0,
            layouts: LayoutDefaults::default(),
        }
    }

    /// The layout a new tab numbered `number` on `desk` starts with.
    fn tab_mode(&self, desk: &DeskInfo, number: usize) -> LayoutMode {
        desk.layout
            .for_tab(number)
            .or_else(|| self.layouts.for_tab(number))
            .unwrap_or_default()
    }

    /// Sets the layouts of new tabs. A workspace that was just started
    /// (one tab, one pane, nothing used yet) lays its first tab out anew.
    pub(crate) fn set_layouts(&mut self, layouts: LayoutDefaults) {
        self.layouts = layouts;
        if self.clock == 0 && self.stash.is_empty() && self.tabs.len() == 1 {
            let number = self.tabs[0].name.parse().unwrap_or(1);
            let mode = self.tab_mode(&self.desk, number);
            self.tabs[0].mode = mode;
        }
    }

    /// Returns the pane currently receiving keyboard input.
    pub(crate) fn active_pane(&self) -> Option<&Pane> {
        self.pane(self.active_pane_id())
    }

    /// Returns the active pane mutably.
    pub(crate) fn active_pane_mut(&mut self) -> Option<&mut Pane> {
        self.pane_mut(self.active_pane_id())
    }

    /// Returns the active pane's stable identifier.
    pub(crate) fn active_pane_id(&self) -> PaneId {
        self.active_tab().active_pane
    }

    /// Returns a pane by its stable identifier.
    pub(crate) fn pane(&self, id: PaneId) -> Option<&Pane> {
        self.panes.get(id.0)?.as_ref()
    }

    /// Store only the latest output and wake linked components without cloning their frames.
    pub(crate) fn publish(&mut self, id: PaneId, data: serde_json::Value) {
        let Some(source) = self.pane_mut(id) else {
            return;
        };
        source.output = data;
        for pane in self.panes.iter_mut().flatten() {
            if pane.sources.contains(&id) {
                pane.invalidate();
            }
        }
    }

    /// Returns a pane mutably by its stable identifier.
    pub(crate) fn pane_mut(&mut self, id: PaneId) -> Option<&mut Pane> {
        self.panes.get_mut(id.0)?.as_mut()
    }

    /// Returns live panes with their stable identifiers in creation order.
    pub(crate) fn panes(&self) -> impl Iterator<Item = (PaneId, &Pane)> {
        self.panes
            .iter()
            .enumerate()
            .filter_map(|(index, pane)| Some((PaneId(index), pane.as_ref()?)))
    }

    pub(crate) fn panes_mut(&mut self) -> impl Iterator<Item = &mut Pane> {
        self.panes.iter_mut().flatten()
    }

    pub(crate) fn pane_ids(&self) -> impl Iterator<Item = PaneId> + '_ {
        self.panes().map(|(id, _)| id)
    }

    pub(crate) fn next_pane_id(&self) -> PaneId {
        PaneId(self.panes.len())
    }

    pub(crate) fn tab_info(&self) -> impl Iterator<Item = TabInfo<'_>> {
        self.tabs.iter().enumerate().map(|(index, tab)| TabInfo {
            index,
            id: format!("tab-{}", tab.id.0 + 1),
            number: &tab.name,
        })
    }

    /// Returns every pane identifier with its terminal-cell rectangle.
    pub(crate) fn arrange(&self, area: Rect) -> Vec<(PaneId, Rect)> {
        self.active_tab().arrange(area)
    }

    /// Return the layout of every tab without changing the active tab.
    /// Space shows every pane, so a zoomed tab keeps its layout here.
    pub(crate) fn space_tabs(&self, area: Rect) -> Vec<(usize, Vec<(PaneId, Rect)>)> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| (index, tab.arrange_layout(area)))
            .collect()
    }

    /// Zooms the active tab's active pane, or back; returns whether it is zoomed.
    pub(crate) fn toggle_zoom(&mut self) -> bool {
        let tab = self.active_tab_mut();
        tab.zoomed = !tab.zoomed;
        tab.zoomed
    }

    /// Whether focusing another pane changes the arrangement (it follows focus).
    pub(crate) fn focus_relayouts(&self) -> bool {
        let tab = self.active_tab();
        tab.zoomed || tab.mode.scroll_axis().is_some()
    }

    /// Select a pane in any tab.
    pub(crate) fn select_pane_anywhere(&mut self, pane: PaneId) -> bool {
        if let Some(desk) = self.desk_for_pane(pane)
            && desk != self.desk.id
        {
            self.switch_desk(desk);
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.layout.contains(pane)) else {
            return false;
        };
        if self.pane(pane).is_none() {
            return false;
        }
        self.active_tab = index;
        self.active_tab_mut().active_pane = pane;
        true
    }

    /// Apply space placement to pane ordering, moving a pane between tabs on a drop.
    pub(crate) fn reorder_space(
        &mut self,
        source: PaneId,
        destination: Option<PaneId>,
        positions: &[(PaneId, f64, f64)],
    ) {
        if let Some(target) = destination {
            let source_tab = self.tabs.iter().position(|tab| tab.layout.contains(source));
            let target_tab = self.tabs.iter().position(|tab| tab.layout.contains(target));
            if let (Some(src), Some(dst)) = (source_tab, target_tab)
                && src != dst
            {
                let floating = self.tabs[src].floating.remove(&source);
                self.tabs[src].floating_positions.remove(&source);
                self.tabs[src].floating_sizes.remove(&source);
                self.tabs[src].layout.remove(source);
                self.tabs[src].resized_layout = None;
                if let Some(replacement) = self.tabs[src].layout.pane_ids().first().copied() {
                    if self.tabs[src].active_pane == source {
                        self.tabs[src].active_pane = replacement;
                    }
                } else {
                    self.tabs.remove(src);
                    if self.active_tab > src {
                        self.active_tab -= 1;
                    } else if self.active_tab == src {
                        self.active_tab = dst - usize::from(dst > src);
                    }
                }
                if let Some(dst) = self.tabs.iter_mut().find(|tab| tab.layout.contains(target)) {
                    dst.resized_layout = None;
                    dst.layout.split(target, source, SplitAxis::LeftRight);
                    if floating {
                        dst.floating.insert(source);
                    }
                }
            }
        }
        for tab in &mut self.tabs {
            if !tab.layout.contains(source) {
                continue;
            }
            let ids = tab.layout.pane_ids();
            let points: Vec<_> = positions
                .iter()
                .copied()
                .filter(|(id, _, _)| ids.contains(id))
                .collect();
            if points.len() == ids.len()
                && let Some(layout) = PaneLayout::from_positions(&points)
            {
                tab.layout = layout;
                tab.resized_layout = None;
                tab.mode = LayoutMode::Bsp;
            }
        }
    }

    /// Returns the visible pane IDs and names in tab order.
    pub(crate) fn tabs(&self) -> impl Iterator<Item = (usize, &str)> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| (index, tab.name.as_str()))
    }

    /// Tab labels in display order, with the most urgent pane status.
    pub(crate) fn tab_labels(&self) -> impl Iterator<Item = (&str, Option<ProgramState>)> {
        self.tabs.iter().map(|tab| {
            let mut priority = 0;
            let mut status = None;
            tab.layout.for_each_pane(|id| {
                if let Some(report) = self.pane(id).and_then(|p| p.statuses().indicator())
                    && report.priority() > priority
                {
                    priority = report.priority();
                    status = Some(report.state);
                }
            });
            (tab.name.as_str(), status)
        })
    }

    pub(crate) fn active_tab_index(&self) -> usize {
        self.active_tab
    }

    pub(crate) fn tab_for_pane(&self, pane: PaneId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.layout.contains(pane))
    }

    /// Returns whether a pane is part of the active tab.
    pub(crate) fn pane_is_visible(&self, pane: PaneId) -> bool {
        let tab = self.active_tab();
        tab.layout.contains(pane) && (!tab.zoomed || tab.active_pane == pane)
    }

    /// Returns the selected layout strategy.
    pub(crate) fn layout_mode(&self) -> LayoutMode {
        self.active_tab().mode
    }

    pub(crate) fn floating_pane_ids(&self) -> impl Iterator<Item = PaneId> + '_ {
        self.active_tab().floating.iter().copied()
    }

    /// Cycles the active tab's layout strategy.
    pub(crate) fn cycle_layout(&mut self) {
        let tab = self.active_tab_mut();
        tab.mode = tab.mode.next();
        tab.resized_layout = None;
    }

    pub(crate) fn toggle_active_floating(&mut self) -> bool {
        let tab = self.active_tab_mut();
        tab.resized_layout = None;
        let pane = tab.active_pane;
        if !tab.floating.insert(pane) {
            tab.floating.remove(&pane);
        }
        true
    }

    pub(crate) fn pane_is_floating(&self, pane: PaneId) -> bool {
        self.active_tab().floating.contains(&pane)
    }

    pub(crate) fn move_floating_pane(&mut self, pane: PaneId, x: u16, y: u16) -> bool {
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|tab| tab.floating.contains(&pane))
        else {
            return false;
        };
        tab.floating_positions.insert(pane, (x, y));
        true
    }

    /// Creates a tab containing a newly allocated pane and selects it.
    pub(crate) fn add_tab(&mut self, pane: Pane) -> PaneId {
        if self.tabs.len() == 1 && self.active_pane().is_none() {
            self.tabs.clear();
        }
        let number = (1..)
            .find(|number| !self.tabs.iter().any(|tab| tab.name == number.to_string()))
            .unwrap();
        self.add_named_tab(pane, number)
    }

    pub(crate) fn add_named_tab(&mut self, pane: Pane, number: usize) -> PaneId {
        let pane_id = self.next_pane_id();
        self.panes.push(Some(pane));
        let position = self
            .tabs
            .iter()
            .position(|tab| tab.name.parse::<usize>().is_ok_and(|n| n > number))
            .unwrap_or(self.tabs.len());
        let mut tab = Tab::new(pane_id, number);
        tab.mode = self.tab_mode(&self.desk, number);
        self.tabs.insert(position, tab);
        self.active_tab = position;
        pane_id
    }

    /// Selects the adjacent tab, wrapping around the tab list.
    pub(crate) fn switch_tab(&mut self, direction: isize) -> bool {
        if self.tabs.len() < 2 {
            return false;
        }
        let old = self.active_tab;
        self.active_tab =
            (self.active_tab as isize + direction).rem_euclid(self.tabs.len() as isize) as usize;
        old != self.active_tab
    }

    pub(crate) fn select_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() || index == self.active_tab {
            return false;
        }
        self.active_tab = index;
        true
    }

    /// Swaps two pane positions within the active tab's layout.
    pub(crate) fn swap_panes(&mut self, first: PaneId, second: PaneId) -> bool {
        let tab = self.active_tab_mut();
        if let Some(layout) = &mut tab.resized_layout {
            layout.swap(first, second);
        }
        tab.layout.swap(first, second)
    }

    pub(crate) fn focus_pane(&mut self, pane: PaneId) -> bool {
        if !self.active_tab().layout.contains(pane) || self.pane(pane).is_none() {
            return false;
        }
        let changed = self.active_pane_id() != pane;
        self.active_tab_mut().active_pane = pane;
        changed
    }

    pub(crate) fn resize_pane(
        &mut self,
        pane: PaneId,
        axis: SplitAxis,
        edge: i8,
        delta: i16,
        area: Rect,
    ) -> bool {
        let tab = self.active_tab_mut();
        if tab.zoomed {
            return false;
        }
        if tab.floating.contains(&pane) {
            let Some((_, current)) = tab.arrange(area).into_iter().find(|(id, _)| *id == pane)
            else {
                return false;
            };
            let mut next = current;
            match axis {
                SplitAxis::LeftRight => {
                    let max = if edge < 0 {
                        current
                            .x
                            .saturating_add(current.width)
                            .saturating_sub(area.x)
                    } else {
                        area.x.saturating_add(area.width).saturating_sub(current.x)
                    };
                    let width = (i32::from(current.width) + i32::from(delta) * i32::from(edge))
                        .clamp(i32::from(max.min(8)), i32::from(max))
                        as u16;
                    if edge < 0 {
                        next.x = current
                            .x
                            .saturating_add(current.width)
                            .saturating_sub(width);
                    }
                    next.width = width;
                }
                SplitAxis::TopBottom => {
                    let max = if edge < 0 {
                        current
                            .y
                            .saturating_add(current.height)
                            .saturating_sub(area.y)
                    } else {
                        area.y.saturating_add(area.height).saturating_sub(current.y)
                    };
                    let height = (i32::from(current.height) + i32::from(delta) * i32::from(edge))
                        .clamp(i32::from(max.min(4)), i32::from(max))
                        as u16;
                    if edge < 0 {
                        next.y = current
                            .y
                            .saturating_add(current.height)
                            .saturating_sub(height);
                    }
                    next.height = height;
                }
            }
            if current == next {
                return false;
            }
            tab.floating_positions.insert(pane, (next.x, next.y));
            tab.floating_sizes.insert(pane, (next.width, next.height));
            return true;
        }
        if !tab.layout.contains(pane) {
            return false;
        }
        if let Some(scroll_axis) = tab.mode.scroll_axis() {
            let (length, minimum) = match scroll_axis {
                SplitAxis::LeftRight => (area.width, 8),
                SplitAxis::TopBottom => (area.height, 4),
            };
            if axis != scroll_axis || length < 2 {
                return false;
            }
            // The epsilon keeps a stored ratio from truncating to a cell less.
            let current = (f64::from(length) * tab.scrolling_width + 1e-9) as i32;
            let next = (current + i32::from(delta) * i32::from(edge))
                .clamp(i32::from(length.min(minimum)), i32::from(length));
            if current == next {
                return false;
            }
            tab.scrolling_width = f64::from(next) / f64::from(length);
            return true;
        }
        if tab.mode != LayoutMode::Bsp && tab.resized_layout.is_none() {
            let rectangles: Vec<_> = tab
                .arrange(area)
                .into_iter()
                .filter(|(id, _)| !tab.floating.contains(id))
                .collect();
            let Some(mut layout) = PaneLayout::from_rectangles(&rectangles, area) else {
                return false;
            };
            if !layout.resize(pane, axis, edge, delta, area, &|id| {
                tab.floating.contains(&id)
            }) {
                return false;
            }
            tab.resized_layout = Some(layout);
            return true;
        }
        let layout = if tab.mode == LayoutMode::Bsp {
            &mut tab.layout
        } else if let Some(layout) = &mut tab.resized_layout {
            layout
        } else {
            return false;
        };
        layout.resize(pane, axis, edge, delta, area, &|id| {
            tab.floating.contains(&id)
        })
    }

    /// Adds a pane along the selected axis and focuses it.
    pub(crate) fn split_active(&mut self, pane: Pane, axis: SplitAxis) -> Option<PaneId> {
        let new_id = self.next_pane_id();
        let tab = self.active_tab_mut();
        if !tab.layout.split(tab.active_pane, new_id, axis) {
            return None;
        }
        if let Some(layout) = &mut tab.resized_layout
            && !layout.split(tab.active_pane, new_id, axis)
        {
            // A floating pane is absent from the resized tiled layout.
            // Rebuild from the primary layout so its new sibling is visible.
            tab.resized_layout = None;
        }
        // The strip shows the active pane first and the pane after it below.
        // Opening above keeps the pane this one was opened from in view.
        if tab.mode == LayoutMode::ScrollingVertical {
            tab.layout.swap(tab.active_pane, new_id);
        }
        self.panes.push(Some(pane));
        self.active_tab_mut().active_pane = new_id;
        Some(new_id)
    }

    /// Removes a closed pane from the layout and returns its shell state.
    pub(crate) fn remove_closed_pane(&mut self, id: PaneId) -> Option<(Pane, Option<PaneId>)> {
        if self.pane(id).is_none_or(Pane::is_open) {
            return None;
        }
        self.remove_pane(id)
    }

    /// Removes a pane, whether its shell has exited or is still running.
    /// The pane can be on any desk.
    pub(crate) fn remove_pane(&mut self, id: PaneId) -> Option<(Pane, Option<PaneId>)> {
        if !self.tabs.iter().any(|tab| tab.layout.contains(id)) {
            return self.remove_stashed_pane(id);
        }
        let was_active = self.tab_for_pane(id) == Some(self.active_tab);
        let source = self.pane(id).and_then(Pane::source);
        let replacement = desk::remove_from_tabs(&mut self.tabs, &mut self.active_tab, id, source)?;
        // The desk's last pane: carry on in the most recently used desk.
        let left = replacement.is_none() && self.leave_empty_desk();
        let replacement = replacement.or_else(|| {
            ((was_active || left) && !self.active_tab().layout.pane_ids().is_empty())
                .then(|| self.active_pane_id())
        });
        let pane = self.panes.get_mut(id.0)?.take()?;
        Some((pane, replacement))
    }

    pub(crate) fn active_tab_pane_ids(&self) -> Vec<PaneId> {
        self.active_tab().layout.pane_ids()
    }

    /// Focuses the next live pane in creation order.
    pub(crate) fn focus_next_pane(&mut self) -> bool {
        let active_pane = self.active_pane_id();
        let ids: Vec<_> = self.active_tab().layout.pane_ids();
        if ids.is_empty() {
            return false;
        }
        let index = ids.iter().position(|id| *id == active_pane).unwrap_or(0);
        for offset in 1..=ids.len() {
            let id = ids[(index + offset) % ids.len()];
            if self.pane(id).is_some_and(Pane::is_open) {
                let changed = active_pane != id;
                self.active_tab_mut().active_pane = id;
                return changed;
            }
        }
        false
    }

    /// Focuses the previous live pane in creation order.
    pub(crate) fn focus_previous_pane(&mut self) -> bool {
        let active_pane = self.active_pane_id();
        let ids: Vec<_> = self.active_tab().layout.pane_ids();
        if ids.is_empty() {
            return false;
        }
        let index = ids.iter().position(|id| *id == active_pane).unwrap_or(0);
        for offset in 1..=ids.len() {
            let id = ids[(index + ids.len() - offset) % ids.len()];
            if self.pane(id).is_some_and(Pane::is_open) {
                let changed = active_pane != id;
                self.active_tab_mut().active_pane = id;
                return changed;
            }
        }
        false
    }

    /// Returns whether every pane's shell has exited.
    pub(crate) fn all_panes_closed(&self) -> bool {
        self.panes.iter().flatten().all(|pane| !pane.is_open())
    }

    /// Waits for every shell and joins its PTY reader thread.
    pub(crate) fn wait(&mut self) -> anyhow::Result<()> {
        for pane in self.panes.iter_mut().flatten() {
            pane.wait()?;
        }
        Ok(())
    }

    fn active_tab(&self) -> &Tab {
        &self.tabs[self.active_tab]
    }
    fn active_tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active_tab]
    }
}

impl Tab {
    fn new(id: PaneId, number: usize) -> Self {
        Self {
            id,
            name: number.to_string(),
            layout: PaneLayout::new(id),
            resized_layout: None,
            scrolling_width: 2.0 / 3.0,
            active_pane: id,
            mode: LayoutMode::Bsp,
            floating: FxHashSet::default(),
            floating_positions: FxHashMap::default(),
            floating_sizes: FxHashMap::default(),
            zoomed: false,
        }
    }

    /// The panes on screen: only the active one while zoomed.
    fn arrange(&self, area: Rect) -> Vec<(PaneId, Rect)> {
        if self.zoomed && self.layout.contains(self.active_pane) {
            return vec![(self.active_pane, area)];
        }
        self.arrange_layout(area)
    }

    /// The tab's layout, ignoring the zoom.
    fn arrange_layout(&self, area: Rect) -> Vec<(PaneId, Rect)> {
        let ids = self.layout.pane_ids();
        let tiled: Vec<_> = ids
            .iter()
            .copied()
            .filter(|id| !self.floating.contains(id))
            .collect();
        let mut panes = if let Some(layout) = &self.resized_layout {
            layout.arrange_excluding(area, |id| self.floating.contains(&id))
        } else {
            match self.mode {
                LayoutMode::Bsp => self
                    .layout
                    .arrange_excluding(area, |id| self.floating.contains(&id)),
                LayoutMode::Grid => arrange_grid(&tiled, area),
                LayoutMode::MasterStack => arrange_master_stack(&tiled, area),
                LayoutMode::Scrolling => arrange_scrolling(
                    &tiled,
                    area,
                    self.active_pane,
                    self.scrolling_width,
                    SplitAxis::LeftRight,
                ),
                LayoutMode::ScrollingVertical => arrange_scrolling(
                    &tiled,
                    area,
                    self.active_pane,
                    self.scrolling_width,
                    SplitAxis::TopBottom,
                ),
            }
        };

        let mut floating: Vec<_> = ids
            .into_iter()
            .filter(|id| self.floating.contains(id))
            .collect();
        floating.sort_by_key(|id| *id == self.active_pane);
        for (index, id) in floating.into_iter().enumerate() {
            let (float_width, float_height) = self.floating_sizes.get(&id).copied().unwrap_or((
                (area.width.saturating_mul(3) / 4).max(1),
                (area.height.saturating_mul(3) / 4).max(1),
            ));
            let float_width = float_width.min(area.width).max(1);
            let float_height = float_height.min(area.height).max(1);
            let step = index as u16 * 2;
            let default_x = area
                .x
                .saturating_add((area.width.saturating_sub(float_width)) / 2)
                .saturating_add(step)
                .min(
                    area.x
                        .saturating_add(area.width.saturating_sub(float_width)),
                );
            let default_y = area
                .y
                .saturating_add((area.height.saturating_sub(float_height)) / 2)
                .saturating_add(step)
                .min(
                    area.y
                        .saturating_add(area.height.saturating_sub(float_height)),
                );
            let (x, y) = self
                .floating_positions
                .get(&id)
                .copied()
                .unwrap_or((default_x, default_y));
            let x = x.clamp(
                area.x,
                area.x
                    .saturating_add(area.width.saturating_sub(float_width)),
            );
            let y = y.clamp(
                area.y,
                area.y
                    .saturating_add(area.height.saturating_sub(float_height)),
            );
            panes.push((id, Rect::new(x, y, float_width, float_height)));
        }
        panes
    }
}

fn arrange_scrolling(
    ids: &[PaneId],
    area: Rect,
    active: PaneId,
    ratio: f64,
    axis: SplitAxis,
) -> Vec<(PaneId, Rect)> {
    if ids.is_empty() {
        return Vec::new();
    }
    if ids.len() == 1 {
        return vec![(ids[0], area)];
    }
    let start = ids.iter().position(|id| *id == active).unwrap_or(0);
    let share = |length: u16| ((f64::from(length) * ratio + 1e-9) as u16).max(1);
    ids.iter()
        .cycle()
        .skip(start)
        .take(ids.len())
        .enumerate()
        .map(|(index, id)| {
            let offset = |length: u16| (index as u16).saturating_mul(length);
            let rect = match axis {
                SplitAxis::LeftRight => {
                    let width = share(area.width);
                    let x = area.x.saturating_add(offset(width));
                    Rect::new(x, area.y, width, area.height)
                }
                SplitAxis::TopBottom => {
                    let height = share(area.height);
                    let y = area.y.saturating_add(offset(height));
                    Rect::new(area.x, y, area.width, height)
                }
            };
            (*id, rect)
        })
        .collect()
}

fn arrange_grid(ids: &[PaneId], area: Rect) -> Vec<(PaneId, Rect)> {
    if ids.is_empty() {
        return Vec::new();
    }
    let cols = (ids.len() as f64).sqrt().ceil() as u16;
    let rows = ids.len().div_ceil(usize::from(cols)) as u16;
    ids.iter()
        .enumerate()
        .map(|(index, id)| {
            let col = index as u16 % cols;
            let row = index as u16 / cols;
            let row_cols =
                (ids.len() - usize::from(row) * usize::from(cols)).min(usize::from(cols)) as u16;
            let x0 = u32::from(area.width) * u32::from(col) / u32::from(row_cols);
            let x1 = u32::from(area.width) * u32::from(col + 1) / u32::from(row_cols);
            let y0 = u32::from(area.height) * u32::from(row) / u32::from(rows);
            let y1 = u32::from(area.height) * u32::from((row + 1).min(rows)) / u32::from(rows);
            (
                *id,
                Rect::new(
                    area.x + x0 as u16,
                    area.y + y0 as u16,
                    (x1 - x0) as u16,
                    (y1 - y0) as u16,
                ),
            )
        })
        .collect()
}

fn arrange_master_stack(ids: &[PaneId], area: Rect) -> Vec<(PaneId, Rect)> {
    if ids.len() < 2 {
        return arrange_grid(ids, area);
    }
    let (master, rest) = SplitAxis::LeftRight.divide(area);
    let mut panes = vec![(ids[0], master)];
    let stack_area = Rect::new(rest.x, rest.y, rest.width, rest.height);
    for (index, id) in ids[1..].iter().enumerate() {
        let y0 = u32::from(stack_area.height) * index as u32 / (ids.len() - 1) as u32;
        let y1 = u32::from(stack_area.height) * (index as u32 + 1) / (ids.len() - 1) as u32;
        panes.push((
            *id,
            Rect::new(
                stack_area.x,
                stack_area.y + y0 as u16,
                stack_area.width,
                (y1 - y0) as u16,
            ),
        ));
    }
    panes
}

#[cfg(test)]
mod zoom_tests {
    use super::*;
    use crate::terminal::pty::CommandSpec;

    fn pane() -> Pane {
        let spec = CommandSpec {
            argv: vec!["sleep".into(), "30".into()],
            cwd: "/".into(),
            label: None,
            remote: None,
        };
        Pane::spawn(
            20,
            5,
            std::ffi::OsStr::new("wayland-test"),
            &Default::default(),
            PaneId(0),
            Some(&spec),
        )
        .unwrap()
    }

    #[test]
    fn zoom_fills_the_tab_and_follows_focus() {
        let area = Rect::new(0, 0, 80, 24);
        let mut mux = Multiplexer::new(pane());
        let first = mux.active_pane_id();
        let second = mux.split_active(pane(), SplitAxis::LeftRight).unwrap();
        assert_eq!(mux.arrange(area).len(), 2);

        assert!(mux.toggle_zoom());
        assert!(mux.focus_relayouts());
        assert_eq!(mux.arrange(area), vec![(second, area)]);
        assert!(mux.pane_is_visible(second));
        assert!(!mux.pane_is_visible(first));
        // Space still lays out every pane.
        assert_eq!(mux.space_tabs(area)[0].1.len(), 2);
        // Resizing a zoomed pane changes nothing.
        assert!(!mux.resize_pane(second, SplitAxis::LeftRight, 1, 4, area));

        assert!(mux.focus_next_pane());
        assert_eq!(mux.arrange(area), vec![(first, area)]);
        assert!(mux.pane_is_visible(first));
        assert!(!mux.pane_is_visible(second));

        assert!(!mux.toggle_zoom());
        assert_eq!(mux.arrange(area).len(), 2);
        assert!(mux.pane_is_visible(second));
    }

    #[test]
    fn vertical_scrolling_opens_above_and_keeps_the_source_in_view() {
        let area = Rect::new(0, 0, 80, 24);
        let mut mux = Multiplexer::new(pane());
        let first = mux.active_pane_id();
        mux.active_tab_mut().mode = LayoutMode::ScrollingVertical;
        assert_eq!(mux.arrange(area), vec![(first, area)]);

        let second = mux.split_active(pane(), SplitAxis::LeftRight).unwrap();
        assert_eq!(
            mux.arrange(area),
            vec![
                (second, Rect::new(0, 0, 80, 16)),
                (first, Rect::new(0, 16, 80, 16)),
            ]
        );
        let third = mux.split_active(pane(), SplitAxis::LeftRight).unwrap();
        let order: Vec<_> = mux.arrange(area).into_iter().map(|(id, _)| id).collect();
        assert_eq!(order, vec![third, second, first]);

        // Focus scrolls the strip, and only its own axis resizes.
        assert!(mux.focus_relayouts());
        assert!(mux.focus_next_pane());
        assert_eq!(mux.arrange(area)[0], (second, Rect::new(0, 0, 80, 16)));
        assert!(!mux.resize_pane(second, SplitAxis::LeftRight, 1, 2, area));
        assert!(mux.resize_pane(second, SplitAxis::TopBottom, 1, 2, area));
        assert_eq!(mux.arrange(area)[0], (second, Rect::new(0, 0, 80, 18)));
        assert_eq!(
            mux.pane_move(area, SplitAxis::TopBottom, 1),
            Some(PaneMove::Swap(first))
        );
        assert_eq!(mux.pane_move(area, SplitAxis::LeftRight, 2), None);
    }

    #[test]
    fn zoom_is_per_tab() {
        let area = Rect::new(0, 0, 80, 24);
        let mut mux = Multiplexer::new(pane());
        mux.split_active(pane(), SplitAxis::LeftRight).unwrap();
        mux.toggle_zoom();
        mux.add_tab(pane());
        mux.split_active(pane(), SplitAxis::LeftRight).unwrap();
        assert_eq!(mux.arrange(area).len(), 2, "the new tab is not zoomed");
        mux.switch_tab(-1);
        assert_eq!(mux.arrange(area).len(), 1, "the first tab still is");
    }
}
