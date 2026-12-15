use std::collections::{BTreeMap, HashMap, HashSet};
use zellij_tile::prelude::*;

use crate::tracker::{
    pane_title_for_cwd, PaneLocation, RawPaneId, RegularAction, SavedGeometry, StashedPane,
    ToggleAction, Tracker,
};

const DEFAULT_COMMAND: &str = "lazygit";
const DEFAULT_X: &str = "5%";
const DEFAULT_Y: &str = "5%";
const DEFAULT_WIDTH: &str = "90%";
const DEFAULT_HEIGHT: &str = "90%";

pub struct State {
    tracker: Tracker,
    tab_ids_by_position: HashMap<usize, usize>,
    command: String,
    x: String,
    y: String,
    width: String,
    height: String,
    permissions_granted: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            tracker: Tracker::default(),
            tab_ids_by_position: HashMap::new(),
            command: DEFAULT_COMMAND.to_string(),
            x: DEFAULT_X.to_string(),
            y: DEFAULT_Y.to_string(),
            width: DEFAULT_WIDTH.to_string(),
            height: DEFAULT_HEIGHT.to_string(),
            permissions_granted: false,
        }
    }
}

fn lookup_terminal(id: u32, tab_id: usize) -> Option<PaneLocation> {
    let info = get_pane_info(PaneId::Terminal(id))?;
    Some(PaneLocation {
        tab_id,
        is_floating: info.is_floating,
        is_suppressed: info.is_suppressed,
        exited: info.exited,
    })
}

fn to_pane_id(raw: RawPaneId) -> PaneId {
    match raw {
        RawPaneId::Terminal(id) => PaneId::Terminal(id),
        RawPaneId::Plugin(id) => PaneId::Plugin(id),
    }
}

fn saved_coords(geom: SavedGeometry) -> Option<FloatingPaneCoordinates> {
    FloatingPaneCoordinates::new(
        Some(geom.x.to_string()),
        Some(geom.y.to_string()),
        Some(geom.width.to_string()),
        Some(geom.height.to_string()),
        None,
        None,
    )
}

fn geometry(pane: &PaneInfo) -> SavedGeometry {
    SavedGeometry {
        x: pane.pane_x,
        y: pane.pane_y,
        width: pane.pane_columns,
        height: pane.pane_rows,
    }
}

/// Puts previously stashed (suppressed) floating panes back into the floating layer, at their
/// original position and size, without making the floating layer visible.
fn restore_stashed_panes(stashed: Vec<StashedPane>) {
    if stashed.is_empty() {
        return;
    }
    let mut pairs = Vec::new();
    for pane in stashed {
        let coords = saved_coords(pane.geom);
        match coords {
            Some(coords) => pairs.push((to_pane_id(pane.id), coords)),
            None => show_pane_with_id(to_pane_id(pane.id), true, false),
        }
    }
    if !pairs.is_empty() {
        change_floating_panes_coordinates(pairs);
    }
}

impl State {
    fn floating_coords(&self) -> FloatingPaneCoordinates {
        FloatingPaneCoordinates::new(
            Some(self.x.clone()),
            Some(self.y.clone()),
            Some(self.width.clone()),
            Some(self.height.clone()),
            None,
            None,
        )
        .unwrap_or_default()
    }

    fn hide_panes(&mut self, pane_ids: &[u32]) {
        for &id in pane_ids {
            hide_pane_with_id(PaneId::Terminal(id));
            self.tracker.mark_hidden(id);
        }
    }
}

impl ZellijPlugin for State {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        let get_str = |key: &str, default: &str| {
            configuration
                .get(key)
                .map(|v| v.trim())
                .filter(|v| !v.is_empty())
                .unwrap_or(default)
                .to_string()
        };

        self.command = get_str("command", DEFAULT_COMMAND);
        self.x = get_str("x", DEFAULT_X);
        self.y = get_str("y", DEFAULT_Y);
        self.width = get_str("width", DEFAULT_WIDTH);
        self.height = get_str("height", DEFAULT_HEIGHT);

        request_permission(&[
            PermissionType::ReadApplicationState,
            PermissionType::ChangeApplicationState,
            PermissionType::RunCommands,
        ]);
        subscribe(&[
            EventType::PermissionRequestResult,
            EventType::PaneUpdate,
            EventType::TabUpdate,
            EventType::CommandPaneExited,
        ]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::PermissionRequestResult(status) => {
                self.permissions_granted = status == PermissionStatus::Granted;
                true
            }
            Event::TabUpdate(tabs) => {
                // Focus queries return stable IDs, but PaneUpdate uses positions.
                self.tab_ids_by_position = tabs.iter().map(|t| (t.position, t.tab_id)).collect();
                let states: Vec<(usize, bool)> = tabs
                    .iter()
                    .map(|t| (t.tab_id, t.are_floating_panes_visible))
                    .collect();
                for action in self.tracker.sync_tabs(&states) {
                    for id in action.suppress_lazygit {
                        hide_pane_with_id(PaneId::Terminal(id));
                    }
                    restore_stashed_panes(action.restore_stashed);
                }
                false
            }
            Event::PaneUpdate(manifest) => {
                let mut live_terminals = HashMap::new();
                let mut live_floating: HashMap<usize, Vec<StashedPane>> = HashMap::new();
                let mut all_live_ids = HashSet::new();
                for (position, panes) in manifest.panes {
                    let Some(&tab_id) = self.tab_ids_by_position.get(&position) else {
                        // Wait for a matching tab update instead of pruning a partial snapshot.
                        return false;
                    };
                    for pane in panes {
                        let raw = if pane.is_plugin {
                            RawPaneId::Plugin(pane.id)
                        } else {
                            RawPaneId::Terminal(pane.id)
                        };
                        all_live_ids.insert(raw);
                        if !pane.is_plugin {
                            live_terminals.insert(
                                pane.id,
                                PaneLocation {
                                    tab_id,
                                    is_floating: pane.is_floating,
                                    is_suppressed: pane.is_suppressed,
                                    exited: pane.exited,
                                },
                            );
                        }
                        if pane.is_floating
                            && !pane.is_suppressed
                            && pane.is_selectable
                            && !pane.exited
                        {
                            if pane.is_focused {
                                self.tracker.remember_focus(tab_id, raw);
                            }
                            live_floating.entry(tab_id).or_default().push(StashedPane {
                                id: raw,
                                geom: geometry(&pane),
                            });
                        }
                    }
                }
                let actions = self.tracker.sync_snapshot(
                    live_terminals,
                    live_floating,
                    &all_live_ids,
                    lookup_terminal,
                );
                for id in actions.exited_to_close {
                    close_terminal_pane(id);
                }
                restore_stashed_panes(actions.restore_stashed);
                false
            }
            Event::CommandPaneExited(pane_id, _exit_code, _context) => {
                if let Some(restore) = self.tracker.on_command_pane_exited(pane_id) {
                    close_terminal_pane(pane_id);
                    restore_stashed_panes(restore);
                }
                false
            }
            _ => false,
        }
    }

    fn pipe(&mut self, pipe_message: PipeMessage) -> bool {
        let is_toggle = pipe_message.name == "toggle"
            || pipe_message.payload.as_deref().map(str::trim) == Some("toggle");
        let regular = pipe_message.name == "toggle_regular";
        if !is_toggle && !regular {
            return false;
        }
        let Ok((focused_tab, focused)) = get_focused_pane_info() else {
            return false;
        };
        let raw = match focused {
            PaneId::Terminal(id) => RawPaneId::Terminal(id),
            PaneId::Plugin(id) => RawPaneId::Plugin(id),
        };
        if regular {
            match self.tracker.regular_action(focused_tab, raw) {
                RegularAction::NativeToggle => toggle_floating_panes(None),
                // NewPane uses the current layer, which already contains lazygit.
                RegularAction::NewFloat => new_pane(),
                RegularAction::Focus(id) => focus_pane_with_id(to_pane_id(id), true, false),
                RegularAction::Restore(panes, id) => {
                    restore_stashed_panes(panes);
                    focus_pane_with_id(to_pane_id(id), true, false);
                }
                RegularAction::Hide(ids, git) => {
                    for id in ids {
                        hide_pane_with_id(to_pane_id(id));
                    }
                    focus_pane_with_id(PaneId::Terminal(git), true, false);
                }
            }
            return false;
        }
        // Refocus the visible instance even if the foreground shell changed cwd.
        if let Some(git) = self.tracker.visible_lazygit(focused_tab) {
            if raw != RawPaneId::Terminal(git) {
                focus_pane_with_id(PaneId::Terminal(git), true, false);
                return false;
            }
        }
        let PaneId::Terminal(focused_id) = focused else {
            return false;
        };
        let focused_cwd = if self.tracker.is_tracked(focused_id) {
            None
        } else {
            get_pane_cwd(focused).ok()
        };

        let fallback_tab = focused_cwd
            .as_ref()
            .and_then(|cwd| self.tracker.tab_for_cwd(cwd))
            .unwrap_or(focused_tab);

        let action = self
            .tracker
            .decide_toggle(focused_tab, focused_id, focused_cwd, |id| {
                lookup_terminal(id, fallback_tab)
            });

        let Some(action) = action else {
            return false;
        };

        match action {
            ToggleAction::Hide {
                pane_id,
                restore_stashed,
            } => {
                hide_pane_with_id(PaneId::Terminal(pane_id));
                self.tracker.mark_hidden(pane_id);
                restore_stashed_panes(restore_stashed);
            }
            ToggleAction::Show {
                pane_id,
                stash_on_target,
                hide_others,
                move_to_tab,
                unsuppress_before_move,
                refloat_before_move,
                restore_on_source,
            } => {
                self.hide_panes(&hide_others);
                for id in stash_on_target {
                    hide_pane_with_id(to_pane_id(id));
                }
                // Suppressed panes retain their last geometry, including manual resizes.
                let coords = get_pane_info(PaneId::Terminal(pane_id))
                    .filter(|p| p.is_suppressed && move_to_tab.is_none())
                    .and_then(|p| saved_coords(geometry(&p)))
                    .unwrap_or_else(|| self.floating_coords());
                if let Some(target_tab) = move_to_tab {
                    if refloat_before_move {
                        hide_pane_with_id(PaneId::Terminal(pane_id));
                        show_pane_with_id(PaneId::Terminal(pane_id), true, false);
                    } else if unsuppress_before_move {
                        show_pane_with_id(PaneId::Terminal(pane_id), true, false);
                    }
                    let _ =
                        break_panes_to_tab_with_id(&[PaneId::Terminal(pane_id)], target_tab, false);
                    show_pane_with_id(PaneId::Terminal(pane_id), true, true);
                    change_floating_panes_coordinates(vec![(PaneId::Terminal(pane_id), coords)]);
                    self.tracker.mark_shown(pane_id, target_tab);
                } else {
                    show_pane_with_id(PaneId::Terminal(pane_id), true, true);
                    change_floating_panes_coordinates(vec![(PaneId::Terminal(pane_id), coords)]);
                    self.tracker.mark_shown(pane_id, focused_tab);
                }
                restore_stashed_panes(restore_on_source);
            }
            ToggleAction::Spawn {
                cwd,
                stash_on_target,
                hide_others,
            } => {
                self.hide_panes(&hide_others);
                for id in stash_on_target {
                    hide_pane_with_id(to_pane_id(id));
                }
                let mut cmd = CommandToRun::new(&self.command);
                cmd.cwd = Some(cwd.clone());
                let mut ctx = BTreeMap::new();
                ctx.insert(
                    "zjlazygit_cwd".to_string(),
                    cwd.to_string_lossy().into_owned(),
                );
                let coords = self.floating_coords();
                match open_command_pane_floating(cmd, Some(coords), ctx) {
                    Some(PaneId::Terminal(new_id)) => {
                        self.tracker.register(cwd.clone(), new_id, focused_tab);
                        rename_terminal_pane(new_id, pane_title_for_cwd(&cwd));
                    }
                    _ => {
                        let restore = self.tracker.take_stashed(focused_tab);
                        restore_stashed_panes(restore);
                    }
                }
            }
        }

        false
    }

    fn render(&mut self, _rows: usize, _cols: usize) {
        if self.permissions_granted {
            println!("zjlazygit: permissions granted — you can close this pane");
        } else {
            println!("zjlazygit: waiting for permissions");
        }
    }
}
