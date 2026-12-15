use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RawPaneId {
    Terminal(u32),
    Plugin(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedGeometry {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StashedPane {
    pub id: RawPaneId,
    pub geom: SavedGeometry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneLocation {
    pub tab_id: usize,
    pub is_floating: bool,
    pub is_suppressed: bool,
    pub exited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToggleAction {
    Hide {
        pane_id: u32,
        restore_stashed: Vec<StashedPane>,
    },
    Show {
        pane_id: u32,
        stash_on_target: Vec<RawPaneId>,
        hide_others: Vec<u32>,
        move_to_tab: Option<usize>,
        unsuppress_before_move: bool,
        refloat_before_move: bool,
        restore_on_source: Vec<StashedPane>,
    },
    Spawn {
        cwd: PathBuf,
        stash_on_target: Vec<RawPaneId>,
        hide_others: Vec<u32>,
    },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SnapshotActions {
    pub exited_to_close: Vec<u32>,
    pub restore_stashed: Vec<StashedPane>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct TabSyncAction {
    pub suppress_lazygit: Vec<u32>,
    pub restore_stashed: Vec<StashedPane>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RegularAction {
    NativeToggle,
    NewFloat,
    Focus(RawPaneId),
    Restore(Vec<StashedPane>, RawPaneId),
    Hide(Vec<RawPaneId>, u32),
}

#[derive(Debug, Default)]
pub struct Tracker {
    by_cwd: HashMap<PathBuf, u32>,
    by_pane: HashMap<u32, PathBuf>,
    snapshot: HashMap<u32, PaneLocation>,
    /// Visible-layer (non-suppressed) selectable floating panes per tab, excluding lazygit panes
    /// and panes we have stashed.
    floating_by_tab: HashMap<usize, Vec<StashedPane>>,
    last_regular: HashMap<usize, RawPaneId>,
    tab_floating_visible: HashMap<usize, bool>,
    /// Other floating panes we temporarily suppressed so they don't pop up with lazygit.
    stashed_by_tab: HashMap<usize, Vec<StashedPane>>,
}

impl Tracker {
    pub fn is_tracked(&self, pane_id: u32) -> bool {
        self.by_pane.contains_key(&pane_id)
    }

    pub fn tab_of(&self, pane_id: u32) -> Option<usize> {
        self.snapshot.get(&pane_id).map(|loc| loc.tab_id)
    }

    pub fn tab_for_cwd(&self, cwd: &Path) -> Option<usize> {
        self.by_cwd.get(cwd).and_then(|id| self.tab_of(*id))
    }

    pub fn register(&mut self, cwd: PathBuf, pane_id: u32, tab_id: usize) {
        if let Some(old_pane) = self.by_cwd.insert(cwd.clone(), pane_id) {
            if old_pane != pane_id {
                self.by_pane.remove(&old_pane);
                self.snapshot.remove(&old_pane);
            }
        }
        if let Some(old_cwd) = self.by_pane.insert(pane_id, cwd) {
            if self.by_cwd.get(&old_cwd).copied() == Some(pane_id) {
                self.by_cwd.remove(&old_cwd);
            }
        }
        self.snapshot.insert(
            pane_id,
            PaneLocation {
                tab_id,
                is_floating: true,
                is_suppressed: false,
                exited: false,
            },
        );
    }

    pub fn remove_pane(&mut self, pane_id: u32) -> Option<PathBuf> {
        self.snapshot.remove(&pane_id);
        let cwd = self.by_pane.remove(&pane_id)?;
        if self.by_cwd.get(&cwd).copied() == Some(pane_id) {
            self.by_cwd.remove(&cwd);
        }
        Some(cwd)
    }

    pub fn mark_hidden(&mut self, pane_id: u32) {
        if let Some(loc) = self.snapshot.get_mut(&pane_id) {
            loc.is_suppressed = true;
        }
    }

    pub fn mark_shown(&mut self, pane_id: u32, tab_id: usize) {
        self.snapshot.insert(
            pane_id,
            PaneLocation {
                tab_id,
                is_floating: true,
                is_suppressed: false,
                exited: false,
            },
        );
    }

    /// Removes the stashed panes of a tab and returns them so they can be put back (hidden) in
    /// the floating layer.
    pub fn take_stashed(&mut self, tab_id: usize) -> Vec<StashedPane> {
        let stashed = self.stashed_by_tab.remove(&tab_id).unwrap_or_default();
        if !stashed.is_empty() {
            let entry = self.floating_by_tab.entry(tab_id).or_default();
            for pane in &stashed {
                if !entry.iter().any(|p| p.id == pane.id) {
                    entry.push(*pane);
                }
            }
            self.tab_floating_visible.insert(tab_id, false);
        }
        stashed
    }

    /// Stashes (to be suppressed by the caller) the other floating panes of a tab, but only if
    /// the floating layer of that tab is currently hidden.
    pub fn stash_floating_on_tab(&mut self, tab_id: usize) -> Vec<RawPaneId> {
        if self
            .tab_floating_visible
            .get(&tab_id)
            .copied()
            .unwrap_or(false)
        {
            return vec![];
        }
        self.stash_regular(tab_id)
    }

    fn stash_regular(&mut self, tab_id: usize) -> Vec<RawPaneId> {
        let candidates = self.floating_by_tab.remove(&tab_id).unwrap_or_default();
        let already_stashed: HashSet<RawPaneId> = self
            .stashed_by_tab
            .get(&tab_id)
            .map(|v| v.iter().map(|p| p.id).collect())
            .unwrap_or_default();
        let mut newly_stashed: Vec<StashedPane> = candidates
            .into_iter()
            .filter(|p| {
                !already_stashed.contains(&p.id)
                    && !matches!(p.id, RawPaneId::Terminal(id) if self.by_pane.contains_key(&id))
            })
            .collect();
        newly_stashed.sort_by_key(|p| p.id);
        let ids: Vec<RawPaneId> = newly_stashed.iter().map(|p| p.id).collect();
        if !newly_stashed.is_empty() {
            self.stashed_by_tab
                .entry(tab_id)
                .or_default()
                .extend(newly_stashed);
        }
        ids
    }

    pub fn remember_focus(&mut self, tab: usize, id: RawPaneId) {
        if !matches!(id, RawPaneId::Terminal(n) if self.is_tracked(n)) {
            self.last_regular.insert(tab, id);
        }
    }

    pub fn visible_lazygit(&self, tab: usize) -> Option<u32> {
        self.by_pane.keys().copied().find(|id| {
            self.snapshot
                .get(id)
                .is_some_and(|p| p.tab_id == tab && p.is_floating && !p.is_suppressed && !p.exited)
        })
    }

    pub fn regular_action(&mut self, tab: usize, focused: RawPaneId) -> RegularAction {
        let Some(git) = self.visible_lazygit(tab) else {
            // With only regular floats, Zellij already remembers their focus and geometry.
            return RegularAction::NativeToggle;
        };
        let preferred = self.last_regular.get(&tab).copied();
        let target = |panes: &[StashedPane]| {
            panes
                .iter()
                .find(|p| Some(p.id) == preferred)
                .or_else(|| panes.first())
                .map(|p| p.id)
        };
        let panes = self
            .floating_by_tab
            .get(&tab)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if panes.iter().any(|p| p.id == focused) {
            self.remember_focus(tab, focused);
            return RegularAction::Hide(self.stash_regular(tab), git);
        }
        let visible = target(panes);
        let hidden = self.take_stashed(tab);
        if let Some(id) = target(&hidden) {
            // Unlike restoring after lazygit exits, the layer stays visible here.
            self.tab_floating_visible.insert(tab, true);
            return RegularAction::Restore(hidden, id);
        }
        visible
            .map(RegularAction::Focus)
            .unwrap_or(RegularAction::NewFloat)
    }

    pub fn has_visible_tracked_on_tab(&self, tab_id: usize, excluding: Option<u32>) -> bool {
        self.by_pane.keys().any(|&id| {
            Some(id) != excluding
                && self
                    .snapshot
                    .get(&id)
                    .map(|loc| loc.tab_id == tab_id && !loc.is_suppressed && !loc.exited)
                    .unwrap_or(false)
        })
    }

    pub fn sync_tabs(&mut self, tabs: &[(usize, bool)]) -> Vec<TabSyncAction> {
        let live_tabs: HashSet<usize> = tabs.iter().map(|(t, _)| *t).collect();
        self.tab_floating_visible
            .retain(|t, _| live_tabs.contains(t));
        self.last_regular.retain(|t, _| live_tabs.contains(t));
        self.floating_by_tab.retain(|t, _| live_tabs.contains(t));
        self.stashed_by_tab.retain(|t, _| live_tabs.contains(t));

        let mut actions = vec![];
        for &(tab_id, now_visible) in tabs {
            let was_visible = self
                .tab_floating_visible
                .insert(tab_id, now_visible)
                .unwrap_or(false);
            if was_visible && !now_visible {
                let mut suppress_lazygit: Vec<u32> = self
                    .by_pane
                    .keys()
                    .copied()
                    .filter(|id| {
                        self.snapshot
                            .get(id)
                            .map(|loc| loc.tab_id == tab_id && !loc.is_suppressed && !loc.exited)
                            .unwrap_or(false)
                    })
                    .collect();
                suppress_lazygit.sort_unstable();
                for id in &suppress_lazygit {
                    self.mark_hidden(*id);
                }
                let restore_stashed = self.take_stashed(tab_id);
                if !suppress_lazygit.is_empty() || !restore_stashed.is_empty() {
                    actions.push(TabSyncAction {
                        suppress_lazygit,
                        restore_stashed,
                    });
                }
            }
        }
        actions
    }

    pub fn on_command_pane_exited(&mut self, pane_id: u32) -> Option<Vec<StashedPane>> {
        if !self.is_tracked(pane_id) {
            return None;
        }
        let tab = self.tab_of(pane_id);
        self.remove_pane(pane_id);
        let restore = match tab {
            Some(t) if !self.has_visible_tracked_on_tab(t, None) => self.take_stashed(t),
            _ => vec![],
        };
        Some(restore)
    }

    pub fn sync_snapshot(
        &mut self,
        mut live_terminals: HashMap<u32, PaneLocation>,
        live_floating: HashMap<usize, Vec<StashedPane>>,
        all_live_ids: &HashSet<RawPaneId>,
        lookup_missing: impl Fn(u32, usize) -> Option<PaneLocation>,
    ) -> SnapshotActions {
        let previous_tabs: HashMap<u32, usize> = self
            .by_pane
            .keys()
            .filter_map(|id| self.snapshot.get(id).map(|loc| (*id, loc.tab_id)))
            .collect();
        // Hiding other floats can enqueue a manifest from before the synchronous
        // spawn returned. Confirm absence before forgetting ownership or restoring floats.
        for (&id, &tab_id) in &previous_tabs {
            if let std::collections::hash_map::Entry::Vacant(slot) = live_terminals.entry(id) {
                if let Some(location) = lookup_missing(id, tab_id) {
                    slot.insert(location);
                }
            }
        }
        self.snapshot = live_terminals;

        for stashed in self.stashed_by_tab.values_mut() {
            stashed.retain(|p| all_live_ids.contains(&p.id));
        }
        self.stashed_by_tab.retain(|_, v| !v.is_empty());

        let stashed_ids: HashSet<RawPaneId> = self
            .stashed_by_tab
            .values()
            .flat_map(|v| v.iter().map(|p| p.id))
            .collect();
        self.floating_by_tab = live_floating
            .into_iter()
            .map(|(tab, panes)| {
                let filtered: Vec<StashedPane> = panes
                    .into_iter()
                    .filter(|p| {
                        !stashed_ids.contains(&p.id)
                            && !matches!(p.id, RawPaneId::Terminal(id) if self.by_pane.contains_key(&id))
                    })
                    .collect();
                (tab, filtered)
            })
            .collect();

        let tracked_ids: Vec<u32> = self.by_pane.keys().copied().collect();
        let mut exited_to_close = Vec::new();
        let mut affected_tabs: Vec<usize> = Vec::new();
        for pane_id in tracked_ids {
            let (gone, exited) = match self.snapshot.get(&pane_id) {
                None => (true, false),
                Some(loc) if loc.exited => (true, true),
                Some(_) => (false, false),
            };
            if gone {
                if let Some(tab) = previous_tabs.get(&pane_id) {
                    if !affected_tabs.contains(tab) {
                        affected_tabs.push(*tab);
                    }
                }
                self.remove_pane(pane_id);
                if exited {
                    exited_to_close.push(pane_id);
                }
            }
        }
        affected_tabs.sort_unstable();
        let mut restore_stashed = Vec::new();
        for tab in affected_tabs {
            if !self.has_visible_tracked_on_tab(tab, None) {
                restore_stashed.extend(self.take_stashed(tab));
            }
        }
        exited_to_close.sort_unstable();
        SnapshotActions {
            exited_to_close,
            restore_stashed,
        }
    }

    pub fn decide_toggle(
        &mut self,
        focused_tab: usize,
        focused_pane_id: u32,
        focused_cwd: Option<PathBuf>,
        live_lookup: impl Fn(u32) -> Option<PaneLocation>,
    ) -> Option<ToggleAction> {
        if self.is_tracked(focused_pane_id) {
            let restore_stashed =
                if !self.has_visible_tracked_on_tab(focused_tab, Some(focused_pane_id)) {
                    self.take_stashed(focused_tab)
                } else {
                    vec![]
                };
            return Some(ToggleAction::Hide {
                pane_id: focused_pane_id,
                restore_stashed,
            });
        }

        let cwd = focused_cwd?;

        let existing = if let Some(existing_id) = self.by_cwd.get(&cwd).copied() {
            match live_lookup(existing_id) {
                Some(loc) if !loc.exited => Some((existing_id, loc)),
                _ => {
                    self.remove_pane(existing_id);
                    None
                }
            }
        } else {
            None
        };

        let existing_id = existing.as_ref().map(|(eid, _)| *eid);
        let mut hide_others: Vec<u32> = self
            .by_pane
            .keys()
            .copied()
            .filter(|&id| {
                Some(id) != existing_id
                    && self
                        .snapshot
                        .get(&id)
                        .map(|loc| loc.tab_id == focused_tab && !loc.is_suppressed && !loc.exited)
                        .unwrap_or(false)
            })
            .collect();
        hide_others.sort_unstable();

        let stash_on_target = self.stash_floating_on_tab(focused_tab);

        if let Some((pane_id, loc)) = existing {
            if loc.tab_id == focused_tab {
                Some(ToggleAction::Show {
                    pane_id,
                    stash_on_target,
                    hide_others,
                    move_to_tab: None,
                    unsuppress_before_move: false,
                    refloat_before_move: false,
                    restore_on_source: vec![],
                })
            } else {
                let from_tab = loc.tab_id;
                let restore_on_source = if !self.has_visible_tracked_on_tab(from_tab, Some(pane_id))
                {
                    self.take_stashed(from_tab)
                } else {
                    vec![]
                };
                Some(ToggleAction::Show {
                    pane_id,
                    stash_on_target,
                    hide_others,
                    move_to_tab: Some(focused_tab),
                    unsuppress_before_move: loc.is_suppressed,
                    refloat_before_move: !loc.is_suppressed && !loc.is_floating,
                    restore_on_source,
                })
            }
        } else {
            Some(ToggleAction::Spawn {
                cwd,
                stash_on_target,
                hide_others,
            })
        }
    }
}

pub fn pane_title_for_cwd(cwd: &Path) -> String {
    match cwd.file_name().and_then(|s| s.to_str()) {
        Some(name) if !name.is_empty() => format!("lazygit ({name})"),
        _ => format!("lazygit ({})", cwd.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc(tab_id: usize, is_floating: bool, is_suppressed: bool, exited: bool) -> PaneLocation {
        PaneLocation {
            tab_id,
            is_floating,
            is_suppressed,
            exited,
        }
    }

    fn sp(id: u32) -> StashedPane {
        StashedPane {
            id: RawPaneId::Terminal(id),
            geom: SavedGeometry {
                x: id as usize,
                y: 2,
                width: 30,
                height: 10,
            },
        }
    }

    fn tracker_with_hidden_floating(tab: usize, panes: Vec<StashedPane>) -> Tracker {
        let mut t = Tracker::default();
        t.floating_by_tab.insert(tab, panes);
        t.tab_floating_visible.insert(tab, false);
        t
    }

    fn spawn_stash(action: Option<ToggleAction>) -> Vec<RawPaneId> {
        match action {
            Some(ToggleAction::Spawn {
                stash_on_target, ..
            }) => stash_on_target,
            Some(ToggleAction::Show {
                stash_on_target, ..
            }) => stash_on_target,
            other => panic!("unexpected action {other:?}"),
        }
    }

    #[test]
    fn regular_shortcut_focuses_then_hides_and_restores_the_group() {
        let git = RawPaneId::Terminal(10);
        let last = RawPaneId::Terminal(21);
        let mut t = tracker_with_hidden_floating(7, vec![sp(20), sp(21)]);
        t.register("/repo".into(), 10, 7);
        t.sync_tabs(&[(7, true)]);
        t.remember_focus(7, last);
        assert_eq!(t.regular_action(7, git), RegularAction::Focus(last));
        assert_eq!(
            t.regular_action(7, last),
            RegularAction::Hide(vec![sp(20).id, last], 10)
        );
        assert_eq!(t.visible_lazygit(7), Some(10));
        assert_eq!(
            t.regular_action(7, git),
            RegularAction::Restore(vec![sp(20), sp(21)], last)
        );
        assert_eq!(
            t.decide_toggle(7, 10, None, |_| None),
            Some(ToggleAction::Hide {
                pane_id: 10,
                restore_stashed: vec![]
            })
        );
    }

    #[test]
    fn only_a_visible_local_lazygit_changes_regular_toggle() {
        let mut t = Tracker::default();
        t.register("/repo".into(), 10, 7);
        let git = RawPaneId::Terminal(10);
        assert_eq!(t.regular_action(7, git), RegularAction::NewFloat);
        assert_eq!(t.regular_action(8, sp(1).id), RegularAction::NativeToggle);
        t.mark_hidden(10);
        assert_eq!(t.regular_action(7, sp(1).id), RegularAction::NativeToggle);
    }

    #[test]
    fn regular_shortcut_restores_previously_hidden_plugin_with_same_numeric_id() {
        let plugin = StashedPane {
            id: RawPaneId::Plugin(10),
            ..sp(10)
        };
        let mut t = tracker_with_hidden_floating(7, vec![plugin]);
        t.stash_floating_on_tab(7);
        t.register("/repo".into(), 10, 7);
        t.sync_tabs(&[(7, true)]);
        assert_eq!(
            t.regular_action(7, RawPaneId::Terminal(10)),
            RegularAction::Restore(vec![plugin], plugin.id)
        );
        assert_eq!(
            t.regular_action(7, plugin.id),
            RegularAction::Hide(vec![plugin.id], 10)
        );
    }

    #[test]
    fn spawn_on_first_toggle_for_pwd() {
        let mut tracker = Tracker::default();
        let cwd = PathBuf::from("/tmp/repo-a");
        let action = tracker.decide_toggle(0, 1, Some(cwd.clone()), |_| None);
        assert_eq!(
            action,
            Some(ToggleAction::Spawn {
                cwd,
                stash_on_target: vec![],
                hide_others: vec![],
            })
        );
    }

    #[test]
    fn hide_when_focused_on_tracked_lazygit_pane() {
        let mut tracker = Tracker::default();
        tracker.register(PathBuf::from("/tmp/repo-a"), 10, 0);

        let action = tracker.decide_toggle(0, 10, None, |_| None);
        assert_eq!(
            action,
            Some(ToggleAction::Hide {
                pane_id: 10,
                restore_stashed: vec![],
            })
        );
    }

    #[test]
    fn reuse_same_lazygit_pane_from_different_terminal_in_same_pwd() {
        let mut tracker = Tracker::default();
        let cwd = PathBuf::from("/tmp/repo-a");
        tracker.register(cwd.clone(), 10, 0);
        tracker.mark_hidden(10);

        let action = tracker.decide_toggle(0, 2, Some(cwd), |id| {
            assert_eq!(id, 10);
            Some(loc(0, true, true, false))
        });
        assert_eq!(
            action,
            Some(ToggleAction::Show {
                pane_id: 10,
                stash_on_target: vec![],
                hide_others: vec![],
                move_to_tab: None,
                unsuppress_before_move: false,
                refloat_before_move: false,
                restore_on_source: vec![],
            })
        );
    }

    #[test]
    fn isolate_pwd_b_from_pwd_a_hides_visible_a_on_same_tab() {
        let mut tracker = Tracker::default();
        let cwd_a = PathBuf::from("/tmp/repo-a");
        let cwd_b = PathBuf::from("/tmp/repo-b");
        tracker.register(cwd_a, 10, 0);

        let action = tracker.decide_toggle(0, 3, Some(cwd_b.clone()), |_| None);
        assert_eq!(
            action,
            Some(ToggleAction::Spawn {
                cwd: cwd_b,
                stash_on_target: vec![],
                hide_others: vec![10],
            })
        );
    }

    #[test]
    fn cross_tab_reuse_when_suppressed() {
        let mut tracker = Tracker::default();
        let cwd = PathBuf::from("/tmp/repo-a");
        tracker.register(cwd.clone(), 10, 0);
        tracker.mark_hidden(10);

        let action = tracker.decide_toggle(2, 5, Some(cwd), |_| Some(loc(0, true, true, false)));
        assert_eq!(
            action,
            Some(ToggleAction::Show {
                pane_id: 10,
                stash_on_target: vec![],
                hide_others: vec![],
                move_to_tab: Some(2),
                unsuppress_before_move: true,
                refloat_before_move: false,
                restore_on_source: vec![],
            })
        );
    }

    #[test]
    fn cross_tab_reuse_when_floating() {
        let mut tracker = Tracker::default();
        let cwd = PathBuf::from("/tmp/repo-a");
        tracker.register(cwd.clone(), 10, 0);

        let action = tracker.decide_toggle(1, 5, Some(cwd), |_| Some(loc(0, true, false, false)));
        assert_eq!(
            action,
            Some(ToggleAction::Show {
                pane_id: 10,
                stash_on_target: vec![],
                hide_others: vec![],
                move_to_tab: Some(1),
                unsuppress_before_move: false,
                refloat_before_move: false,
                restore_on_source: vec![],
            })
        );
    }

    #[test]
    fn cross_tab_reuse_when_tiled() {
        let mut tracker = Tracker::default();
        let cwd = PathBuf::from("/tmp/repo-a");
        tracker.register(cwd.clone(), 10, 0);

        let action = tracker.decide_toggle(1, 5, Some(cwd), |_| Some(loc(0, false, false, false)));
        assert_eq!(
            action,
            Some(ToggleAction::Show {
                pane_id: 10,
                stash_on_target: vec![],
                hide_others: vec![],
                move_to_tab: Some(1),
                unsuppress_before_move: false,
                refloat_before_move: true,
                restore_on_source: vec![],
            })
        );
    }

    #[test]
    fn stale_or_exited_pane_falls_back_to_spawn() {
        let mut tracker = Tracker::default();
        let cwd = PathBuf::from("/tmp/repo-a");
        tracker.register(cwd.clone(), 10, 0);

        let action_missing = tracker.decide_toggle(0, 2, Some(cwd.clone()), |_| None);
        assert_eq!(
            action_missing,
            Some(ToggleAction::Spawn {
                cwd: cwd.clone(),
                stash_on_target: vec![],
                hide_others: vec![],
            })
        );
        assert!(!tracker.is_tracked(10));

        tracker.register(cwd.clone(), 11, 0);
        let action_exited =
            tracker.decide_toggle(0, 2, Some(cwd.clone()), |_| Some(loc(0, true, false, true)));
        assert_eq!(
            action_exited,
            Some(ToggleAction::Spawn {
                cwd,
                stash_on_target: vec![],
                hide_others: vec![],
            })
        );
        assert!(!tracker.is_tracked(11));
    }

    #[test]
    fn sync_snapshot_prunes_closed_and_returns_exited() {
        let mut tracker = Tracker::default();
        tracker.register(PathBuf::from("/tmp/repo-a"), 10, 0);
        tracker.register(PathBuf::from("/tmp/repo-b"), 11, 0);
        tracker.register(PathBuf::from("/tmp/repo-c"), 12, 1);

        let mut live = HashMap::new();
        live.insert(11, loc(0, true, false, true));
        live.insert(12, loc(1, true, false, false));

        let actions = tracker.sync_snapshot(live, HashMap::new(), &HashSet::new(), |_, _| None);
        assert_eq!(actions.exited_to_close, vec![11]);
        assert!(!tracker.is_tracked(10));
        assert!(!tracker.is_tracked(11));
        assert!(tracker.is_tracked(12));
    }

    #[test]
    fn pane_title_uses_dir_name_or_full_path_fallback() {
        assert_eq!(
            pane_title_for_cwd(Path::new("/Users/idrissa/code/portfolio")),
            "lazygit (portfolio)"
        );
        assert_eq!(pane_title_for_cwd(Path::new("/")), "lazygit (/)");
    }

    #[test]
    fn hidden_floating_panes_are_stashed_on_spawn_and_restored_on_hide() {
        let mut tracker = tracker_with_hidden_floating(0, vec![sp(21), sp(20)]);
        let cwd = PathBuf::from("/tmp/repo-a");

        let stash = spawn_stash(tracker.decide_toggle(0, 1, Some(cwd.clone()), |_| None));
        assert_eq!(
            stash,
            vec![RawPaneId::Terminal(20), RawPaneId::Terminal(21)]
        );

        tracker.register(cwd.clone(), 10, 0);
        let action = tracker.decide_toggle(0, 10, None, |_| None);
        assert_eq!(
            action,
            Some(ToggleAction::Hide {
                pane_id: 10,
                restore_stashed: vec![sp(20), sp(21)],
            })
        );
        tracker.mark_hidden(10);

        // The next toggle stashes them again.
        let stash = spawn_stash(
            tracker.decide_toggle(0, 1, Some(cwd), |_| Some(loc(0, true, true, false))),
        );
        assert_eq!(
            stash,
            vec![RawPaneId::Terminal(20), RawPaneId::Terminal(21)]
        );
    }

    #[test]
    fn visible_floating_panes_are_left_alone() {
        let mut tracker = tracker_with_hidden_floating(0, vec![sp(20)]);
        tracker.tab_floating_visible.insert(0, true);
        let cwd = PathBuf::from("/tmp/repo-a");

        let stash = spawn_stash(tracker.decide_toggle(0, 1, Some(cwd.clone()), |_| None));
        assert!(stash.is_empty());

        tracker.register(cwd, 10, 0);
        let action = tracker.decide_toggle(0, 10, None, |_| None);
        assert_eq!(
            action,
            Some(ToggleAction::Hide {
                pane_id: 10,
                restore_stashed: vec![],
            })
        );
    }

    #[test]
    fn command_pane_exit_restores_stashed_panes() {
        let mut tracker = tracker_with_hidden_floating(0, vec![sp(20)]);
        let cwd = PathBuf::from("/tmp/repo-a");
        spawn_stash(tracker.decide_toggle(0, 1, Some(cwd.clone()), |_| None));
        tracker.register(cwd, 10, 0);

        assert_eq!(tracker.on_command_pane_exited(99), None);
        assert_eq!(tracker.on_command_pane_exited(10), Some(vec![sp(20)]));
        assert!(!tracker.is_tracked(10));
    }

    #[test]
    fn pre_spawn_manifest_does_not_detach_lazygit_or_restore_hidden_floats() {
        let mut tracker = tracker_with_hidden_floating(7, vec![sp(20)]);
        let cwd = PathBuf::from("/tmp/repo");
        assert_eq!(
            spawn_stash(tracker.decide_toggle(7, 1, Some(cwd.clone()), |_| None)),
            vec![RawPaneId::Terminal(20)]
        );
        tracker.register(cwd, 10, 7);
        let ids = HashSet::from([RawPaneId::Terminal(20)]);
        let actions = tracker.sync_snapshot(HashMap::new(), HashMap::new(), &ids, |id, tab| {
            assert_eq!((id, tab), (10, 7));
            Some(loc(tab, true, false, false))
        });
        assert_eq!(actions, SnapshotActions::default());
        let live = HashMap::from([(10, loc(7, true, false, false))]);
        tracker.sync_snapshot(
            live,
            HashMap::from([(7, vec![sp(10)])]),
            &ids,
            |_, _| unreachable!(),
        );
        assert_eq!(
            tracker.decide_toggle(7, 10, None, |_| None),
            Some(ToggleAction::Hide {
                pane_id: 10,
                restore_stashed: vec![sp(20)]
            })
        );
    }

    #[test]
    fn closing_lazygit_pane_restores_stashed_panes_via_snapshot() {
        let mut tracker = tracker_with_hidden_floating(0, vec![sp(20)]);
        let cwd = PathBuf::from("/tmp/repo-a");
        spawn_stash(tracker.decide_toggle(0, 1, Some(cwd.clone()), |_| None));
        tracker.register(cwd, 10, 0);

        let mut live_ids = HashSet::new();
        live_ids.insert(RawPaneId::Terminal(20));
        let actions = tracker.sync_snapshot(HashMap::new(), HashMap::new(), &live_ids, |_, _| None);
        assert_eq!(actions.restore_stashed, vec![sp(20)]);
        assert!(actions.exited_to_close.is_empty());
    }

    #[test]
    fn dead_stashed_panes_are_not_restored() {
        let mut tracker = tracker_with_hidden_floating(0, vec![sp(20)]);
        let cwd = PathBuf::from("/tmp/repo-a");
        spawn_stash(tracker.decide_toggle(0, 1, Some(cwd.clone()), |_| None));
        tracker.register(cwd, 10, 0);

        let actions =
            tracker.sync_snapshot(HashMap::new(), HashMap::new(), &HashSet::new(), |_, _| None);
        assert!(actions.restore_stashed.is_empty());
    }

    #[test]
    fn floating_layer_hidden_suppresses_lazygit_and_restores_stashed() {
        let mut tracker = tracker_with_hidden_floating(0, vec![sp(20)]);
        let cwd = PathBuf::from("/tmp/repo-a");
        spawn_stash(tracker.decide_toggle(0, 1, Some(cwd.clone()), |_| None));
        tracker.register(cwd, 10, 0);

        // stashing emits a hidden -> hidden update: nothing must be restored yet
        assert!(tracker.sync_tabs(&[(0, false)]).is_empty());
        // opening lazygit shows the layer
        assert!(tracker.sync_tabs(&[(0, true)]).is_empty());
        // the user toggles the floating layer off (Alt+f)
        let actions = tracker.sync_tabs(&[(0, false)]);
        assert_eq!(
            actions,
            vec![TabSyncAction {
                suppress_lazygit: vec![10],
                restore_stashed: vec![sp(20)],
            }]
        );
    }

    #[test]
    fn cross_tab_move_restores_source_and_stashes_target() {
        let mut tracker = tracker_with_hidden_floating(1, vec![sp(30)]);
        tracker.stashed_by_tab.insert(0, vec![sp(20)]);
        let cwd = PathBuf::from("/tmp/repo-a");
        tracker.register(cwd.clone(), 10, 0);

        let action = tracker.decide_toggle(1, 5, Some(cwd), |_| Some(loc(0, true, false, false)));
        assert_eq!(
            action,
            Some(ToggleAction::Show {
                pane_id: 10,
                stash_on_target: vec![RawPaneId::Terminal(30)],
                hide_others: vec![],
                move_to_tab: Some(1),
                unsuppress_before_move: false,
                refloat_before_move: false,
                restore_on_source: vec![sp(20)],
            })
        );
    }
}
