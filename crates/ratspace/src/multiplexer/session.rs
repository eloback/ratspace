//! Sessions: desks, tabs and layouts written to a file, so the next start
//! can put them back. Each pane keeps the host terminal it ran in, its
//! directory and an optional restore command.
use std::{collections::BTreeMap, path::PathBuf};

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use super::{
    DeskInfo, LayoutMode, Multiplexer, Pane, PaneId, Tab,
    desk::Stashed,
    layout::{PaneLayout, SavedNode},
};

pub(crate) const VERSION: u32 = 1;
/// Pane slots a saved session may use.
const MAX_PANES: usize = 4096;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Session {
    pub version: u32,
    /// Index of the active desk in `desks`.
    pub active: usize,
    pub desks: Vec<SavedDesk>,
    pub panes: Vec<SavedPane>,
    /// Graphical apps that were open, for the apps the config starts again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<SavedApp>,
}

/// A graphical app's window and the pane it belonged to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedApp {
    pub app_id: String,
    pub pane: usize,
    /// It ran here, though its desk is on another machine.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SavedDesk {
    /// Kept across restores, so data tied to a desk's ID stays valid.
    #[serde(default)]
    pub id: u64,
    pub name: String,
    pub home: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meta: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "super::LayoutDefaults::is_empty")]
    pub layout: super::LayoutDefaults,
    pub active_tab: usize,
    pub tabs: Vec<SavedTab>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SavedTab {
    pub id: usize,
    pub name: String,
    pub mode: String,
    pub layout: SavedNode,
    pub active_pane: usize,
    #[serde(default)]
    pub floating: Vec<usize>,
    pub scrolling_width: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub zoomed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SavedPane {
    pub id: usize,
    /// The host daemon's terminal, to attach again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term: Option<u64>,
    /// The machine of that daemon; none for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The daemon's run the terminal belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    /// The directory on that machine, for a terminal on another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// What to run when the terminal is gone, in place of a shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore: Option<Vec<String>>,
    pub font_scale: f32,
}

impl SavedDesk {
    pub(crate) fn info(&self) -> DeskInfo {
        DeskInfo {
            id: self.id,
            name: self.name.clone(),
            home: self.home,
            project: self.project.clone(),
            machine: self.machine.clone(),
            cwd: self.cwd.clone(),
            meta: self.meta.clone(),
            layout: self.layout.clone(),
        }
    }
}

impl LayoutMode {
    fn from_name(name: &str) -> Self {
        match name {
            "master-stack" => Self::MasterStack,
            "grid" => Self::Grid,
            "scrolling" => Self::Scrolling,
            "scrolling-vertical" => Self::ScrollingVertical,
            _ => Self::Bsp,
        }
    }
}

/// A desk put away with its layout, metadata and restore commands, to be
/// opened again later: its terminals end when it is archived.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ArchivedDesk {
    pub version: u32,
    /// Seconds since the Unix epoch.
    pub archived_at: u64,
    pub desk: SavedDesk,
    pub panes: Vec<SavedPane>,
}

fn renumber(node: &SavedNode, map: &FxHashMap<usize, usize>) -> SavedNode {
    match node {
        SavedNode::Pane(id) => SavedNode::Pane(map.get(id).copied().unwrap_or(usize::MAX)),
        SavedNode::Split {
            vertical,
            ratio,
            first,
            second,
        } => SavedNode::Split {
            vertical: *vertical,
            ratio: *ratio,
            first: Box::new(renumber(first, map)),
            second: Box::new(renumber(second, map)),
        },
    }
}

fn save_desk(info: &DeskInfo, tabs: &[Tab], active_tab: usize) -> SavedDesk {
    SavedDesk {
        id: info.id,
        name: info.name.clone(),
        home: info.home,
        project: info.project.clone(),
        machine: info.machine.clone(),
        cwd: info.cwd.clone(),
        meta: info.meta.clone(),
        layout: info.layout.clone(),
        active_tab,
        tabs: tabs
            .iter()
            .filter_map(|tab| {
                Some(SavedTab {
                    id: tab.id.0,
                    name: tab.name.clone(),
                    mode: tab.mode.name().into(),
                    layout: tab.layout.save()?,
                    active_pane: tab.active_pane.0,
                    floating: tab.floating.iter().map(|id| id.0).collect(),
                    scrolling_width: tab.scrolling_width,
                    zoomed: tab.zoomed,
                })
            })
            .collect(),
    }
}

impl Multiplexer {
    /// The session to write, components left out: they start again from
    /// their own state.
    pub(crate) fn save(&self) -> Session {
        let mut desks = vec![save_desk(&self.desk, &self.tabs, self.active_tab)];
        let mut stash: Vec<_> = self.stash.iter().collect();
        stash.sort_by_key(|d| std::cmp::Reverse(d.used));
        desks.extend(
            stash
                .into_iter()
                .map(|d| save_desk(&d.info, &d.tabs, d.active_tab)),
        );
        let panes = self
            .panes
            .iter()
            .enumerate()
            .filter_map(|(id, pane)| {
                let pane = pane.as_ref()?;
                (pane.is_open() && pane.component_name().is_none()).then(|| SavedPane {
                    id,
                    term: pane.host_term().map(|(term, ..)| term),
                    machine: pane
                        .host_term()
                        .and_then(|(_, machine, _)| machine.map(str::to_owned)),
                    instance: pane
                        .host_term()
                        .and_then(|(.., instance)| instance.map(str::to_owned)),
                    remote_cwd: pane.remote_directory().map(str::to_owned),
                    label: pane.label.clone(),
                    cwd: pane.working_directory(),
                    restore: pane.restore.clone(),
                    font_scale: pane.font_scale,
                })
            })
            .collect();
        Session {
            version: VERSION,
            active: 0,
            desks,
            panes,
            apps: Vec::new(),
        }
    }

    /// What archiving desk `id` keeps; none for an unknown desk.
    pub(crate) fn archive(&self, id: u64, archived_at: u64) -> Option<ArchivedDesk> {
        let session = self.save();
        let desk = session.desks.into_iter().find(|desk| desk.id == id)?;
        let mut ids = Vec::new();
        for tab in &desk.tabs {
            collect(&tab.layout, &mut ids);
        }
        let panes = session
            .panes
            .into_iter()
            .filter(|pane| ids.contains(&pane.id))
            .map(|mut pane| {
                // Its terminals end with the archive.
                pane.term = None;
                pane.instance = None;
                pane
            })
            .collect();
        Some(ArchivedDesk {
            version: VERSION,
            archived_at,
            desk,
            panes,
        })
    }

    /// Opens an archived desk again, its panes started by `spawn`, without
    /// selecting it. Its panes and tabs get new IDs. None if no pane could
    /// be started.
    pub(crate) fn unarchive(
        &mut self,
        archived: &ArchivedDesk,
        spawn: impl FnMut(&SavedPane, &DeskInfo) -> Option<Pane>,
    ) -> Option<(u64, usize)> {
        let mut desk = archived.desk.clone();
        desk.home = false;
        // The slots it needs: its panes', and tabs' of their own.
        let mut wanted = Vec::new();
        for tab in &desk.tabs {
            collect(&tab.layout, &mut wanted);
        }
        wanted.sort_unstable();
        wanted.dedup();
        let own_tabs = desk
            .tabs
            .iter()
            .filter(|tab| wanted.binary_search(&tab.id).is_err())
            .count();
        // Slots past every one in use: a freed slot may still be named by
        // an app, a script or a finished command, so none is reused.
        let base = self.panes.len();
        let needed = wanted.len() + own_tabs;
        if base + needed > MAX_PANES {
            return None;
        }
        let allocated: FxHashSet<usize> = (base..base + needed).collect();
        let mut slots = base..base + needed;
        let mut map: FxHashMap<usize, usize> = FxHashMap::default();
        for id in &wanted {
            map.insert(*id, slots.next()?);
        }
        for tab in &mut desk.tabs {
            tab.layout = renumber(&tab.layout, &map);
            tab.active_pane = map.get(&tab.active_pane).copied().unwrap_or(usize::MAX);
            tab.floating = tab
                .floating
                .iter()
                .filter_map(|id| map.get(id).copied())
                .collect();
            // A tab's ID is its founding pane's slot, or a slot of its own.
            tab.id = match map.get(&tab.id) {
                Some(id) => *id,
                None => slots.next()?,
            };
        }
        let panes = archived
            .panes
            .iter()
            .filter_map(|pane| {
                let mut pane = pane.clone();
                pane.id = *map.get(&pane.id)?;
                Some(pane)
            })
            .collect();
        let session = Session {
            version: archived.version,
            active: 0,
            desks: vec![desk],
            panes,
            apps: Vec::new(),
        };
        let restored = Self::restore(&session, spawn)?;
        // Only the slots handed out above.
        if restored
            .tabs
            .iter()
            .any(|tab| !allocated.contains(&tab.id.0))
            || restored
                .panes
                .iter()
                .enumerate()
                .any(|(id, pane)| pane.is_some() && !allocated.contains(&id))
        {
            return None;
        }
        let missing = wanted.len() - restored.panes.iter().filter(|p| p.is_some()).count();
        if self.panes.len() < restored.panes.len() {
            self.panes.resize_with(restored.panes.len(), || None);
        }
        for (id, pane) in restored.panes.into_iter().enumerate() {
            if pane.is_some() {
                self.panes[id] = pane;
            }
        }
        self.next_desk += 1;
        let mut info = restored.desk;
        info.id = self.next_desk;
        self.clock += 1;
        self.stash.push(Stashed {
            info,
            tabs: restored.tabs,
            active_tab: restored.active_tab,
            used: self.clock,
        });
        Some((self.next_desk, missing))
    }

    /// A multiplexer laid out as `session` was, with the panes `spawn`
    /// starts; none if no pane could be started. Pane IDs stay the same,
    /// so programs that kept theirs still find their pane.
    pub(crate) fn restore(
        session: &Session,
        mut spawn: impl FnMut(&SavedPane, &DeskInfo) -> Option<Pane>,
    ) -> Option<Self> {
        if session.version != VERSION {
            return None;
        }
        let saved: FxHashMap<usize, &SavedPane> = session
            .panes
            .iter()
            .filter(|p| p.id < MAX_PANES)
            .map(|p| (p.id, p))
            .collect();
        let mut panes: Vec<Option<Pane>> = Vec::new();
        let mut desks: Vec<(DeskInfo, Vec<Tab>, usize)> = Vec::new();
        // A hostile or corrupt file can repeat panes, terminals and tabs.
        let mut claimed = FxHashSet::default();
        let mut terms = FxHashSet::default();
        let mut tab_ids = FxHashSet::default();
        let mut home = false;
        for desk in &session.desks {
            let mut info = desk.info();
            // One home desk at most: the first.
            if info.home {
                info.home = !home;
                home = true;
            }
            let mut tabs = Vec::new();
            let mut active_tab = 0;
            for (index, tab) in desk.tabs.iter().enumerate() {
                let mut started = FxHashSet::default();
                let mut ids = Vec::new();
                collect(&tab.layout, &mut ids);
                for id in ids {
                    if !claimed.insert(id) {
                        continue;
                    }
                    let Some(saved) = saved.get(&id) else {
                        continue;
                    };
                    let mut saved = (*saved).clone();
                    if let Some(term) = saved.term
                        && !terms.insert((saved.machine.clone(), term))
                    {
                        saved.term = None;
                    }
                    let Some(pane) = spawn(&saved, &info) else {
                        continue;
                    };
                    if panes.len() <= id {
                        panes.resize_with(id + 1, || None);
                    }
                    if panes[id].is_none() {
                        panes[id] = Some(pane);
                        started.insert(id);
                    }
                }
                let Some(layout) =
                    PaneLayout::restore(&tab.layout, &mut |id| started.remove(&id.0))
                else {
                    continue;
                };
                let ids = layout.pane_ids();
                // A tab's ID is the slot of its founding pane: unique, and
                // reserved in `panes` so no new pane takes it.
                // A saved ID that is another tab's pane would take that
                // pane's slot: only the tab's own panes, or free slots.
                let usable = |id: &usize| {
                    ids.iter().any(|pane| pane.0 == *id)
                        || (!claimed.contains(id) && !saved.contains_key(id))
                };
                let tab_id = [tab.id, ids[0].0]
                    .into_iter()
                    .find(|id| *id < MAX_PANES && !tab_ids.contains(id) && usable(id))
                    .unwrap_or_else(|| {
                        (0..)
                            .find(|id| !tab_ids.contains(id) && !claimed.contains(id))
                            .unwrap()
                    });
                tab_ids.insert(tab_id);
                claimed.insert(tab_id);
                if panes.len() <= tab_id {
                    panes.resize_with(tab_id + 1, || None);
                }
                if index == desk.active_tab {
                    active_tab = tabs.len();
                }
                let active_pane = PaneId(tab.active_pane);
                tabs.push(Tab {
                    id: PaneId(tab_id),
                    name: tab.name.clone(),
                    active_pane: if ids.contains(&active_pane) {
                        active_pane
                    } else {
                        ids[0]
                    },
                    layout,
                    resized_layout: None,
                    scrolling_width: tab.scrolling_width.clamp(0.1, 1.0),
                    mode: LayoutMode::from_name(&tab.mode),
                    floating: tab
                        .floating
                        .iter()
                        .map(|id| PaneId(*id))
                        .filter(|id| ids.contains(id))
                        .collect(),
                    floating_positions: FxHashMap::default(),
                    floating_sizes: FxHashMap::default(),
                    zoomed: tab.zoomed,
                });
            }
            if !tabs.is_empty() {
                desks.push((info, tabs, active_tab));
            }
        }
        if desks.is_empty() {
            return None;
        }
        // Saved IDs are kept; a missing or repeated one gets a new ID.
        let mut next_desk = desks.iter().map(|(info, ..)| info.id).max().unwrap_or(0);
        let mut seen = FxHashSet::default();
        for (info, ..) in &mut desks {
            if info.id == 0 || !seen.insert(info.id) {
                next_desk += 1;
                info.id = next_desk;
                seen.insert(info.id);
            }
        }
        let active = session.active.min(desks.len() - 1);
        let (desk, tabs, active_tab) = desks.remove(active);
        let count = desks.len() as u64;
        let stash = desks
            .into_iter()
            .enumerate()
            // The first saved after the active desk was used most recently.
            .map(|(index, (info, tabs, active_tab))| {
                let used = count - index as u64;
                Stashed {
                    info,
                    tabs,
                    active_tab,
                    used,
                }
            })
            .collect::<Vec<_>>();
        Some(Self {
            panes,
            tabs,
            active_tab,
            desk,
            clock: stash.len() as u64 + 1,
            stash,
            next_desk,
            layouts: super::LayoutDefaults::default(),
        })
    }
}

fn collect(node: &SavedNode, ids: &mut Vec<usize>) {
    match node {
        SavedNode::Pane(id) => ids.push(*id),
        SavedNode::Split { first, second, .. } => {
            collect(first, ids);
            collect(second, ids);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{multiplexer::SplitAxis, terminal::pty::CommandSpec};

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
    fn sessions_round_trip_desks_tabs_and_pane_ids() {
        let mut mux = Multiplexer::new(pane());
        let right = mux.split_active(pane(), SplitAxis::LeftRight).unwrap();
        mux.add_tab(pane());
        let project = DeskInfo {
            name: "work".into(),
            project: Some("work".into()),
            cwd: Some("/tmp".into()),
            ..DeskInfo::default()
        };
        let (_, work) = mux.create_desk(project, pane());
        let session = mux.save();
        let text = serde_json::to_string(&session).unwrap();
        let session: Session = serde_json::from_str(&text).unwrap();
        assert_eq!(session.desks.len(), 2);
        assert_eq!(session.desks[0].name, "work", "the active desk comes first");

        let mut restored = Multiplexer::restore(&session, |_, _| Some(pane())).unwrap();
        assert_eq!(restored.active_desk().name, "work");
        assert_eq!(
            restored.active_desk().id,
            mux.active_desk().id,
            "desk IDs are kept"
        );
        assert_eq!(restored.previous_desk(), Some(1));
        assert_eq!(restored.active_pane_id(), work);
        assert_eq!(restored.desks().len(), 2);
        assert!(restored.switch_desk(restored.home_desk().unwrap()));
        assert_eq!(restored.tabs().count(), 2);
        assert!(restored.pane(right).is_some(), "pane IDs are kept");
        assert_eq!(restored.save().panes.len(), 4);
    }

    #[test]
    fn sessions_keep_a_zoomed_tab() {
        let area = ratatui::layout::Rect::new(0, 0, 80, 24);
        let mut mux = Multiplexer::new(pane());
        let right = mux.split_active(pane(), SplitAxis::LeftRight).unwrap();
        mux.toggle_zoom();
        let text = serde_json::to_string(&mux.save()).unwrap();
        let session: Session = serde_json::from_str(&text).unwrap();
        let restored = Multiplexer::restore(&session, |_, _| Some(pane())).unwrap();
        assert_eq!(restored.arrange(area), vec![(right, area)]);
    }

    #[test]
    fn new_tabs_take_configured_layouts() {
        let mut mux = Multiplexer::new(pane());
        let layouts: crate::multiplexer::LayoutDefaults = toml::from_str(
            "default = \"grid\"\ntabs = { \"2\" = \"scrolling\", \"1\" = \"split\" }",
        )
        .unwrap();
        mux.set_layouts(layouts);
        assert_eq!(mux.tabs[0].mode, LayoutMode::Bsp, "tab 1 is split");
        mux.add_tab(pane());
        assert_eq!(mux.tabs[1].mode, LayoutMode::Scrolling);
        mux.add_tab(pane());
        assert_eq!(mux.tabs[2].mode, LayoutMode::Grid, "the default");
        let project = DeskInfo {
            name: "p".into(),
            layout: toml::from_str("default = \"master-stack\"").unwrap(),
            ..DeskInfo::default()
        };
        mux.create_desk(project, pane());
        assert_eq!(mux.tabs[0].mode, LayoutMode::MasterStack, "the desk's own");
        assert!(
            toml::from_str::<crate::multiplexer::LayoutDefaults>("default = \"spiral\"").is_err()
        );
    }

    #[test]
    fn archived_desks_open_again_with_new_ids() {
        let mut mux = Multiplexer::new(pane());
        let work = DeskInfo {
            name: "work".into(),
            meta: [("task".to_owned(), serde_json::json!(42))].into(),
            ..DeskInfo::default()
        };
        let (desk, _) = mux.create_desk(work, pane());
        mux.split_active(pane(), SplitAxis::LeftRight).unwrap();
        mux.add_tab(pane());
        let archived = mux.archive(desk, 7).unwrap();
        assert_eq!(archived.panes.len(), 3);
        assert!(archived.panes.iter().all(|p| p.term.is_none()));
        let text = serde_json::to_string(&archived).unwrap();
        let archived: ArchivedDesk = serde_json::from_str(&text).unwrap();

        // Elsewhere, with panes of its own in the archived IDs' slots.
        let mut other = Multiplexer::new(pane());
        other.add_tab(pane());
        other.add_tab(pane());
        let before: Vec<_> = other.pane_ids().collect();
        let base = other.panes.len();
        let (id, missing) = other.unarchive(&archived, |_, _| Some(pane())).unwrap();
        assert_eq!(missing, 0);
        assert_eq!(
            other.pane_ids().filter(|id| before.contains(id)).count(),
            before.len()
        );
        assert!(other.switch_desk(id));
        assert_eq!(other.active_desk().name, "work");
        assert!(!other.active_desk().home);
        assert_eq!(other.active_desk().meta["task"], 42);
        assert_eq!(other.tabs().count(), 2);
        assert!(other.tabs.iter().all(|tab| tab.id.0 >= base));
        assert!(
            other
                .tabs
                .iter()
                .flat_map(|tab| tab.layout.pane_ids())
                .all(|p| p.0 >= base)
        );
        assert_eq!(other.save().panes.len(), before.len() + 3);

        // Past the slot limit nothing starts, rather than some panes.
        other.panes.resize_with(MAX_PANES - 2, || None);
        let mut spawned = 0;
        assert!(
            other
                .unarchive(&archived, |_, _| {
                    spawned += 1;
                    Some(pane())
                })
                .is_none()
        );
        assert_eq!(spawned, 0);
    }

    #[test]
    fn repeated_panes_and_terminals_are_started_once() {
        let mut mux = Multiplexer::new(pane());
        mux.add_tab(pane());
        let mut session = mux.save();
        // Both tabs claim pane 0, twice in the first; both panes claim term 7.
        session.desks[0].tabs[1].layout = SavedNode::Split {
            vertical: false,
            ratio: 0.5,
            first: Box::new(SavedNode::Pane(0)),
            second: Box::new(SavedNode::Pane(0)),
        };
        session.desks[0].tabs[0].layout = SavedNode::Pane(0);
        for saved in &mut session.panes {
            saved.term = Some(7);
        }
        session.desks.push(SavedDesk {
            id: 1,
            name: "home again".into(),
            home: true,
            project: None,
            machine: None,
            cwd: None,
            meta: Default::default(),
            layout: Default::default(),
            active_tab: 0,
            tabs: vec![SavedTab {
                id: 1,
                name: "1".into(),
                mode: "split".into(),
                layout: SavedNode::Pane(1),
                active_pane: 1,
                floating: vec![],
                scrolling_width: 0.5,
                zoomed: false,
            }],
        });
        let mut started = Vec::new();
        let restored = Multiplexer::restore(&session, |saved, _| {
            started.push((saved.id, saved.term));
            Some(pane())
        })
        .unwrap();
        assert_eq!(started, [(0, Some(7)), (1, None)]);
        assert_eq!(restored.desks().len(), 2);
        assert_eq!(restored.desks().iter().filter(|d| d.info.home).count(), 1);
        let ids: Vec<_> = restored.all_tabs().map(|t| t.id.clone()).collect();
        let unique: FxHashSet<_> = ids.iter().collect();
        assert_eq!(ids.len(), unique.len(), "tab IDs are unique");
    }

    #[test]
    fn panes_that_fail_to_start_leave_the_layout() {
        let mut mux = Multiplexer::new(pane());
        let right = mux.split_active(pane(), SplitAxis::LeftRight).unwrap();
        let session = mux.save();
        let restored =
            Multiplexer::restore(&session, |saved, _| (saved.id != right.0).then(pane)).unwrap();
        assert!(restored.pane(right).is_none());
        assert_eq!(restored.active_tab().layout.pane_ids(), [PaneId::first()]);
        assert!(Multiplexer::restore(&session, |_, _| None).is_none());
    }
}
