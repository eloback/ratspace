//! Desks group tabs: the active desk's tabs live in `Multiplexer::tabs`, and
//! every other desk keeps its tabs stashed until it is selected again. Panes
//! stay in the shared pane list, so pane IDs never change between desks.
use std::{collections::BTreeMap, path::PathBuf};

use serde::Serialize;

use super::{Multiplexer, Pane, PaneId, Tab};

/// What a desk is for: its name, and where its terminals run.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct DeskInfo {
    #[serde(serialize_with = "external_desk_id")]
    pub id: u64,
    pub name: String,
    /// The home desk is local, has no project and can always be reopened.
    pub home: bool,
    /// Project name, when the desk was opened for one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Machine name from the config; `None` is the local machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// Directory new terminals start in, on the desk's machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Free-form data for plugins, kept with the desk.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub meta: BTreeMap<String, serde_json::Value>,
    /// Layouts of its new tabs, from its project.
    #[serde(skip_serializing_if = "super::LayoutDefaults::is_empty")]
    pub layout: super::LayoutDefaults,
}

fn external_desk_id<S: serde::Serializer>(id: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&external(*id))
}

pub(crate) fn external(id: u64) -> String {
    format!("desk-{id}")
}

pub(crate) fn from_external(id: &str) -> Option<u64> {
    id.strip_prefix("desk-")?.parse().ok()
}

impl DeskInfo {
    pub(crate) fn home() -> Self {
        Self {
            name: "home".into(),
            home: true,
            ..Self::default()
        }
    }

    pub(crate) fn is_remote(&self) -> bool {
        self.machine.is_some()
    }
}

pub(super) struct Stashed {
    pub info: DeskInfo,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    pub used: u64,
}

/// One desk as listed for the API and the desk switcher.
pub(crate) struct DeskView<'a> {
    pub info: &'a DeskInfo,
    pub active: bool,
    pub tabs: usize,
    pub panes: Vec<PaneId>,
    /// Higher is more recent.
    pub used: u64,
}

/// A tab of any desk, for the API.
pub(crate) struct DeskTab<'a> {
    pub desk: u64,
    pub id: String,
    pub number: &'a str,
    pub panes: Vec<PaneId>,
    pub layout: super::LayoutMode,
    pub floating: &'a rustc_hash::FxHashSet<PaneId>,
    pub active: bool,
}

impl Multiplexer {
    pub(crate) fn active_desk(&self) -> &DeskInfo {
        &self.desk
    }

    pub(crate) fn desk(&self, id: u64) -> Option<&DeskInfo> {
        if self.desk.id == id {
            return Some(&self.desk);
        }
        self.stash.iter().find(|d| d.info.id == id).map(|d| &d.info)
    }

    pub(crate) fn desk_mut(&mut self, id: u64) -> Option<&mut DeskInfo> {
        if self.desk.id == id {
            return Some(&mut self.desk);
        }
        self.stash
            .iter_mut()
            .find(|d| d.info.id == id)
            .map(|d| &mut d.info)
    }

    /// Every desk in creation order.
    pub(crate) fn desks(&self) -> Vec<DeskView<'_>> {
        let mut desks: Vec<_> = std::iter::once(DeskView {
            info: &self.desk,
            active: true,
            tabs: self.tabs.len(),
            panes: self.tabs.iter().flat_map(|t| t.layout.pane_ids()).collect(),
            used: self.clock,
        })
        .chain(self.stash.iter().map(|d| DeskView {
            info: &d.info,
            active: false,
            tabs: d.tabs.len(),
            panes: d.tabs.iter().flat_map(|t| t.layout.pane_ids()).collect(),
            used: d.used,
        }))
        .collect();
        desks.sort_by_key(|d| d.info.id);
        desks
    }

    /// Tabs of every desk, the active desk's in display order first.
    pub(crate) fn all_tabs(&self) -> impl Iterator<Item = DeskTab<'_>> {
        let active = self.active_tab;
        let current = self
            .tabs
            .iter()
            .enumerate()
            .map(move |(index, tab)| tab.desk_tab(self.desk.id, index == active));
        let stashed = self
            .stash
            .iter()
            .flat_map(|d| d.tabs.iter().map(move |tab| tab.desk_tab(d.info.id, false)));
        current.chain(stashed)
    }

    /// The desk a pane belongs to.
    pub(crate) fn desk_for_pane(&self, pane: PaneId) -> Option<u64> {
        if self.tabs.iter().any(|tab| tab.layout.contains(pane)) {
            return Some(self.desk.id);
        }
        self.stash
            .iter()
            .find(|d| d.tabs.iter().any(|tab| tab.layout.contains(pane)))
            .map(|d| d.info.id)
    }

    /// The most recently used desk other than the active one.
    pub(crate) fn previous_desk(&self) -> Option<u64> {
        self.stash.iter().max_by_key(|d| d.used).map(|d| d.info.id)
    }

    /// The desk after (or before) the active one, in creation order.
    pub(crate) fn adjacent_desk(&self, direction: isize) -> Option<u64> {
        let desks = self.desks();
        if desks.len() < 2 {
            return None;
        }
        let index = desks.iter().position(|d| d.active)? as isize;
        let next = (index + direction).rem_euclid(desks.len() as isize) as usize;
        Some(desks[next].info.id)
    }

    pub(crate) fn home_desk(&self) -> Option<u64> {
        if self.desk.home {
            return Some(self.desk.id);
        }
        self.stash.iter().find(|d| d.info.home).map(|d| d.info.id)
    }

    /// Selects a desk, keeping each desk's own active tab and pane.
    pub(crate) fn switch_desk(&mut self, id: u64) -> bool {
        if self.desk.id == id {
            return false;
        }
        let Some(index) = self.stash.iter().position(|d| d.info.id == id) else {
            return false;
        };
        self.clock += 1;
        let next = self.stash.swap_remove(index);
        let previous = Stashed {
            info: std::mem::replace(&mut self.desk, next.info),
            tabs: std::mem::replace(&mut self.tabs, next.tabs),
            active_tab: std::mem::replace(&mut self.active_tab, next.active_tab),
            used: self.clock,
        };
        self.clock += 1;
        self.stash.push(previous);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len().saturating_sub(1);
        }
        true
    }

    /// Creates a desk whose first tab holds `pane`, and selects it.
    pub(crate) fn create_desk(&mut self, mut info: DeskInfo, pane: Pane) -> (u64, PaneId) {
        self.next_desk += 1;
        info.id = self.next_desk;
        let pane_id = self.next_pane_id();
        self.panes.push(Some(pane));
        let mut tab = Tab::new(pane_id, 1);
        tab.mode = self.tab_mode(&info, 1);
        if self.desk_is_empty() {
            // The splash's leftover desk has nothing to keep.
            self.desk = info;
            self.tabs = vec![tab];
            self.active_tab = 0;
            self.clock += 1;
            return (self.desk.id, pane_id);
        }
        self.clock += 1;
        let previous = Stashed {
            info: std::mem::replace(&mut self.desk, info),
            tabs: std::mem::replace(&mut self.tabs, vec![tab]),
            active_tab: std::mem::replace(&mut self.active_tab, 0),
            used: self.clock,
        };
        self.clock += 1;
        self.stash.push(previous);
        (self.desk.id, pane_id)
    }

    /// Creates a desk whose first tab holds `pane`, behind the active one:
    /// nothing on screen changes, and it's the least recently used desk.
    pub(crate) fn create_desk_behind(&mut self, mut info: DeskInfo, pane: Pane) -> (u64, PaneId) {
        if self.desk_is_empty() {
            return self.create_desk(info, pane);
        }
        self.next_desk += 1;
        info.id = self.next_desk;
        let pane_id = self.next_pane_id();
        self.panes.push(Some(pane));
        let mut tab = Tab::new(pane_id, 1);
        tab.mode = self.tab_mode(&info, 1);
        self.stash.push(Stashed {
            info,
            tabs: vec![tab],
            active_tab: 0,
            used: 0,
        });
        (self.next_desk, pane_id)
    }

    /// Adds a tab holding `pane` to a desk that isn't active, numbered
    /// `number` unless one of its tabs has it. Its active tab stays.
    pub(crate) fn add_tab_behind(
        &mut self,
        desk: u64,
        pane: Pane,
        number: Option<usize>,
    ) -> Option<PaneId> {
        let index = self.stash.iter().position(|d| d.info.id == desk)?;
        let taken = |n: usize, tabs: &[Tab]| tabs.iter().any(|tab| tab.name == n.to_string());
        let tabs = &self.stash[index].tabs;
        let number = number
            .filter(|n| !taken(*n, tabs))
            .unwrap_or_else(|| (1..).find(|n| !taken(*n, tabs)).unwrap());
        let pane_id = self.next_pane_id();
        let mut tab = Tab::new(pane_id, number);
        tab.mode = self.tab_mode(&self.stash[index].info, number);
        self.panes.push(Some(pane));
        let stashed = &mut self.stash[index];
        let position = stashed
            .tabs
            .iter()
            .position(|tab| tab.name.parse::<usize>().is_ok_and(|n| n > number))
            .unwrap_or(stashed.tabs.len());
        stashed.tabs.insert(position, tab);
        if position <= stashed.active_tab && stashed.tabs.len() > 1 {
            stashed.active_tab += 1;
        }
        Some(pane_id)
    }

    /// Removes a pane from a desk that isn't active. Drops the desk once its
    /// last pane is gone.
    pub(super) fn remove_stashed_pane(&mut self, id: PaneId) -> Option<(Pane, Option<PaneId>)> {
        let index = self
            .stash
            .iter()
            .position(|d| d.tabs.iter().any(|tab| tab.layout.contains(id)))?;
        let source = self.pane(id).and_then(Pane::source);
        let desk = &mut self.stash[index];
        let replacement = remove_from_tabs(&mut desk.tabs, &mut desk.active_tab, id, source)?;
        if desk.tabs.iter().all(|tab| tab.layout.pane_ids().is_empty()) {
            self.stash.remove(index);
        }
        let pane = self.panes.get_mut(id.0)?.take()?;
        Some((pane, replacement))
    }

    /// When the active desk lost its last pane and other desks remain, select
    /// the most recently used one and drop the empty desk.
    pub(super) fn leave_empty_desk(&mut self) -> bool {
        if !self.desk_is_empty() {
            return false;
        }
        let Some(index) = self
            .stash
            .iter()
            .enumerate()
            .max_by_key(|(_, d)| d.used)
            .map(|(index, _)| index)
        else {
            return false;
        };
        let next = self.stash.swap_remove(index);
        self.desk = next.info;
        self.tabs = next.tabs;
        self.active_tab = next.active_tab.min(self.tabs.len().saturating_sub(1));
        self.clock += 1;
        true
    }
}

impl Multiplexer {
    /// The status on the desks out of view that most needs attention: a
    /// program waiting for you, then one that failed, then one that is done.
    pub(crate) fn status_elsewhere(&self) -> Option<crate::terminal::status::State> {
        use crate::terminal::status::State;
        let rank = |state: State| match state {
            State::Blocked => 3,
            State::Error => 2,
            State::Done => 1,
            _ => 0,
        };
        let mut best = None;
        for desk in &self.stash {
            for tab in &desk.tabs {
                tab.layout.for_each_pane(|id| {
                    let Some(pane) = self.pane(id) else { return };
                    for (report, _) in pane.statuses().records() {
                        if rank(report.state) > best.map_or(0, rank) {
                            best = Some(report.state);
                        }
                    }
                });
            }
        }
        best
    }

    fn desk_is_empty(&self) -> bool {
        self.tabs.iter().all(|tab| tab.layout.pane_ids().is_empty())
    }

    /// Once every desk is empty, start over on a local home desk, so the
    /// next shell never runs on a machine the last desk was on.
    pub(crate) fn reset_desks(&mut self) {
        if !self.desk_is_empty() || !self.stash.is_empty() {
            return;
        }
        self.next_desk += 1;
        self.desk = DeskInfo {
            id: self.next_desk,
            ..DeskInfo::home()
        };
        self.clock += 1;
    }
}

impl Tab {
    fn desk_tab(&self, desk: u64, active: bool) -> DeskTab<'_> {
        DeskTab {
            desk,
            id: format!("tab-{}", self.id.0 + 1),
            number: &self.name,
            panes: self.layout.pane_ids(),
            layout: self.mode,
            floating: &self.floating,
            active,
        }
    }
}

/// Removes a pane from one desk's tabs. Returns the pane that takes its place
/// in the same tab, if any. A tab left empty is dropped unless it is the last.
pub(super) fn remove_from_tabs(
    tabs: &mut Vec<Tab>,
    active_tab: &mut usize,
    id: PaneId,
    source: Option<PaneId>,
) -> Option<Option<PaneId>> {
    let tab_index = tabs.iter().position(|tab| tab.layout.contains(id))?;
    let tab = &mut tabs[tab_index];
    if !tab.layout.remove(id) {
        return None;
    }
    if let Some(layout) = &mut tab.resized_layout {
        layout.remove(id);
    }
    tab.floating.remove(&id);
    tab.floating_positions.remove(&id);
    tab.floating_sizes.remove(&id);
    let remaining = tab.layout.pane_ids();
    let replacement = source
        .filter(|source| remaining.contains(source))
        .or_else(|| remaining.first().copied());
    if tab.active_pane == id
        && let Some(replacement) = replacement
    {
        tab.active_pane = replacement;
    }
    if replacement.is_none() && tabs.len() > 1 {
        tabs.remove(tab_index);
        if tab_index < *active_tab {
            *active_tab -= 1;
        } else if *active_tab >= tabs.len() {
            *active_tab = tabs.len() - 1;
        }
    }
    Some(replacement)
}

#[cfg(test)]
mod tests {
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

    fn work() -> DeskInfo {
        DeskInfo {
            name: "work".into(),
            ..DeskInfo::default()
        }
    }

    #[test]
    fn desks_keep_their_own_tabs_and_focus() {
        let mut mux = Multiplexer::new(pane());
        mux.add_tab(pane());
        assert_eq!(mux.tabs().count(), 2);
        let (desk, first) = mux.create_desk(work(), pane());
        assert_eq!(mux.active_desk().name, "work");
        assert_eq!(mux.tabs().count(), 1);
        assert_eq!(mux.active_pane_id(), first);
        assert_eq!(mux.previous_desk(), Some(1));

        assert!(mux.switch_desk(1));
        assert_eq!(mux.tabs().count(), 2);
        assert_eq!(mux.active_tab_index(), 1, "home keeps its active tab");
        assert_eq!(mux.desk_for_pane(first), Some(desk));
        assert!(!mux.pane_is_visible(first));
        assert_eq!(mux.adjacent_desk(1), Some(desk));

        assert!(mux.select_pane_anywhere(first));
        assert_eq!(mux.active_desk().id, desk);
        assert_eq!(mux.active_pane_id(), first);
        assert_eq!(mux.desks().len(), 2);
    }

    #[test]
    fn closing_a_desks_last_pane_returns_to_the_previous_desk() {
        let mut mux = Multiplexer::new(pane());
        let (_, first) = mux.create_desk(work(), pane());
        let (_, replacement) = mux.remove_pane(first).unwrap();
        assert_eq!(mux.active_desk().id, 1);
        assert_eq!(replacement, Some(PaneId::first()));
        assert_eq!(mux.desks().len(), 1);
        assert!(!mux.all_panes_closed());
    }

    #[test]
    fn emptied_desks_start_over_at_home() {
        let mut mux = Multiplexer::new(pane());
        mux.remove_pane(PaneId::first()).unwrap();
        let remote = DeskInfo {
            machine: Some("server".into()),
            ..work()
        };
        let (desk, first) = mux.create_desk(remote, pane());
        assert_eq!(mux.desks().len(), 1, "the empty desk is replaced");
        mux.remove_pane(first).unwrap();
        assert_eq!(mux.active_desk().id, desk);
        mux.reset_desks();
        assert!(mux.active_desk().home);
        assert!(!mux.active_desk().is_remote());
        assert_ne!(mux.active_desk().id, desk);
    }

    #[test]
    fn panes_of_other_desks_can_be_removed() {
        let mut mux = Multiplexer::new(pane());
        let (desk, first) = mux.create_desk(work(), pane());
        let second = mux.add_tab(pane());
        assert!(mux.switch_desk(1));
        let (_, replacement) = mux.remove_pane(second).unwrap();
        assert_eq!(replacement, None);
        assert_eq!(mux.active_desk().id, 1);
        assert_eq!(mux.desks().len(), 2);
        assert_eq!(mux.all_tabs().filter(|t| t.desk == desk).count(), 1);
        mux.remove_pane(first).unwrap();
        assert_eq!(mux.desks().len(), 1, "an empty desk is dropped");
        assert_eq!(mux.active_desk().id, 1);
    }

    #[test]
    fn desks_and_tabs_behind_leave_the_screen_alone() {
        let mut mux = Multiplexer::new(pane());
        let (other, _) = mux.create_desk(
            DeskInfo {
                name: "other".into(),
                ..DeskInfo::default()
            },
            pane(),
        );
        assert!(mux.switch_desk(1));
        let (build, first) = mux.create_desk_behind(
            DeskInfo {
                name: "build".into(),
                ..DeskInfo::default()
            },
            pane(),
        );
        assert_eq!(mux.active_desk().id, 1, "the active desk stays");
        assert_eq!(
            mux.previous_desk(),
            Some(other),
            "last desk still goes back to the one used"
        );
        let second = mux.add_tab_behind(build, pane(), None).unwrap();
        let third = mux.add_tab_behind(build, pane(), Some(5)).unwrap();
        assert_eq!(
            mux.add_tab_behind(1, pane(), None),
            None,
            "the active desk isn't behind"
        );
        assert_eq!(mux.active_desk().id, 1);
        let tabs: Vec<_> = mux
            .all_tabs()
            .filter(|t| t.desk == build)
            .map(|t| t.number.to_owned())
            .collect();
        assert_eq!(tabs, ["1", "2", "5"]);
        assert!(mux.switch_desk(build));
        assert_eq!(
            mux.active_pane_id(),
            first,
            "its own active tab stays the first"
        );
        assert!(mux.pane(second).is_some() && mux.pane(third).is_some());
    }

    #[test]
    fn home_desk_can_be_left_and_found() {
        let mut mux = Multiplexer::new(pane());
        let (desk, _) = mux.create_desk(work(), pane());
        assert_eq!(mux.home_desk(), Some(1));
        mux.remove_pane(PaneId::first()).unwrap();
        assert_eq!(mux.home_desk(), None);
        assert_eq!(mux.active_desk().id, desk);
    }
}
