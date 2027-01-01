use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use mt_core::settings::Language;
use nsh_core::prelude::*;

use super::view_model;
use crate::{
    i18n::{self, Key},
    state::{AppState, Entry, Tab},
    ui::{
        motion,
        rail::{self, Motion, PaletteInput, S},
        shell,
        tokens::{self, RAIL_W, SIDEBAR_W},
    },
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Sidebar>();
    registry.register::<PaletteInput>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct SidebarModel {
    pub open: bool,
    pub narrow: bool,
    pub fullscreen: bool,
    pub palette_open: bool,
    pub panel_shown: bool,
    pub strip_shown: bool,
    pub clip_width: f32,
    pub panel_x: f32,
    pub panel_opacity: f32,
    pub strip_opacity: f32,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct SidebarStrings {
    pub close: String,
    pub outside_folder: String,
    pub unlisted_files: String,
    pub truncated: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct SidebarTab {
    pub id: u32,
    pub title: String,
    pub dirty: bool,
    pub active: bool,
    /// The folder line of a tab listed outside the tree.
    pub folder: Option<String>,
    /// The tree path this tab marks as open.
    pub path: Option<String>,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct SidebarTabs {
    pub all: Vec<SidebarTab>,
    pub outside: Vec<SidebarTab>,
    pub unlisted: Vec<SidebarTab>,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct TreeRow {
    pub path: String,
    pub name: String,
    pub depth: u32,
    pub is_dir: bool,
    pub expanded: bool,
}

/// The visible tree's shape: its rows stay in Rust and are read one at a
/// time, with the splice that turns the previous snapshot into this one.
#[derive(Clone, PartialEq, JsObject)]
pub struct TreeInfo {
    pub version: u32,
    pub length: u32,
    pub at: u32,
    pub removed: u32,
    pub inserted: u32,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct PaletteRow {
    pub key: String,
    pub label: String,
    pub detail: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct PaletteRows {
    pub rows: Vec<PaletteRow>,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct PaletteModel {
    pub scrim_left: f32,
    pub scrim_width: f32,
    pub left: f32,
    pub width: f32,
    pub highlighted: Option<String>,
    pub notice: Option<String>,
    pub truncated: bool,
    pub scroll_count: u32,
    pub scroll_row: Option<u32>,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct SidebarSizes {
    pub sidebar_w: f32,
    pub mark_w: f32,
    pub row_h: f32,
    pub tick_w: f32,
    pub tick_h: f32,
    pub tick_inset: f32,
    pub tick_label_x: f32,
    pub tick_label_shift: f32,
    pub caption: f32,
    pub dot: f32,
    pub widen_ms: f32,
    pub space5: f32,
}

thread_local! {
    static TREE: RefCell<Vec<TreeRow>> = const { RefCell::new(Vec::new()) };
}

#[module]
pub struct Sidebar;

#[module]
impl Sidebar {
    pub fn model(_cx: &mut ModuleCx) -> Memo<SidebarModel> {
        let state = crate::host::state();
        let motion = rail::sidebar(&state);
        view_model(move || model(&state, motion))
    }

    pub fn strings(_cx: &mut ModuleCx) -> Memo<SidebarStrings> {
        let state = crate::host::state();
        view_model(move || {
            let language = state.settings.get().language;
            SidebarStrings {
                close: rail::s(S::Close, language).to_owned(),
                outside_folder: rail::s(S::OutsideFolder, language).to_owned(),
                unlisted_files: rail::s(S::UnlistedFiles, language).to_owned(),
                truncated: i18n::t(language, Key::ShowingFirstResults).to_owned(),
            }
        })
    }

    pub fn tabs(_cx: &mut ModuleCx) -> Memo<SidebarTabs> {
        let state = crate::host::state();
        view_model(move || tabs(&state))
    }

    pub fn tree(_cx: &mut ModuleCx) -> Memo<TreeInfo> {
        let state = crate::host::state();
        let collapsed = rail::sidebar(&state).collapsed;
        let version = Cell::new(0);
        view_model(move || {
            version.set(version.get() + 1);
            let next = visible(&state, collapsed);
            TREE.with_borrow_mut(|rows| {
                let same = |a: &TreeRow, b: &TreeRow| a.path == b.path && a.is_dir == b.is_dir;
                let head = rows
                    .iter()
                    .zip(&next)
                    .take_while(|(a, b)| same(a, b))
                    .count();
                let tail = rows[head..]
                    .iter()
                    .rev()
                    .zip(next[head..].iter().rev())
                    .take_while(|(a, b)| same(a, b))
                    .count();
                let info = TreeInfo {
                    version: version.get(),
                    length: next.len() as u32,
                    at: head as u32,
                    removed: (rows.len() - head - tail) as u32,
                    inserted: (next.len() - head - tail) as u32,
                };
                *rows = next;
                info
            })
        })
    }

    pub fn tree_row(index: u32) -> Option<TreeRow> {
        TREE.with_borrow(|rows| rows.get(index as usize).cloned())
    }

    pub fn palette(cx: &mut ModuleCx) -> Memo<PaletteModel> {
        let state = crate::host::state();
        let palette = shell::palette(&state);
        let rows = Self::palette_rows(cx);
        view_model(move || {
            let language = state.settings.get().language;
            let open = palette.open.get();
            let frame = rail::palette_frame(&state);
            let (scroll_count, scroll_row) = palette.scroll.get();
            PaletteModel {
                scrim_left: frame.scrim_left,
                scrim_width: frame.scrim_width,
                left: frame.left,
                width: frame.width,
                highlighted: palette.highlighted.get(),
                notice: open
                    .then(|| {
                        let no_rows = rows.with(|rows| rows.rows.is_empty());
                        rail::notice(&state, &palette, language, no_rows)
                    })
                    .flatten()
                    .map(|notice| notice.to_string()),
                truncated: state.search_truncated.get(),
                scroll_count,
                scroll_row,
            }
        })
    }

    pub fn palette_rows(_cx: &mut ModuleCx) -> Memo<PaletteRows> {
        let state = crate::host::state();
        let palette = shell::palette(&state);
        view_model(move || {
            let language: Language = state.settings.get().language;
            let rows = if palette.open.get() {
                palette.rows(&state, language)
            } else {
                Vec::new()
            };
            PaletteRows {
                rows: rows
                    .into_iter()
                    .map(|row| PaletteRow {
                        key: row.key,
                        label: row.label.to_string(),
                        detail: row.detail.to_string(),
                    })
                    .collect(),
            }
        })
    }

    pub fn sizes() -> SidebarSizes {
        SidebarSizes {
            sidebar_w: SIDEBAR_W,
            mark_w: tokens::SIDEBAR_MARK_W,
            row_h: tokens::SIDEBAR_ROW_H,
            tick_w: tokens::SIDEBAR_TICK_W,
            tick_h: tokens::SIDEBAR_TICK_H,
            tick_inset: tokens::SIDEBAR_TICK_INSET,
            tick_label_x: tokens::SIDEBAR_TICK_LABEL_X,
            tick_label_shift: tokens::SIDEBAR_TICK_LABEL_SHIFT,
            caption: tokens::SIDEBAR_CAPTION,
            dot: tokens::RAIL_DOT,
            widen_ms: motion::RAIL_WIDEN_MS,
            space5: tokens::SPACE_5,
        }
    }

    /// Shows an open tab; `from_panel` also closes the narrow overlay.
    pub fn activate(id: u32, from_panel: bool, _cx: &mut ModuleCx) {
        activate(&crate::host::state(), id.into(), from_panel);
    }

    pub fn close_tab(id: u32, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        state.request_close_tab(id.into());
        state.focus_editor();
    }

    pub fn open_entry(path: String, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        let Some(entry) = entry(&state, &path) else {
            return;
        };
        let narrow = rail::layout_now().field_overlays();
        if let Some(id) = open_files(&state).get(&entry) {
            activate(&state, *id, narrow);
            return;
        }
        if narrow {
            state.sidebar_overlay.set(false);
        }
        if state.palette_open.get() {
            state.close_palette();
        }
        state.open_file(entry);
    }

    pub fn toggle_folder(path: String, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        let Some(folder) = entry(&state, &path) else {
            return;
        };
        rail::sidebar(&state).collapsed.update(|folders| {
            if !folders.remove(&folder) {
                folders.insert(folder);
            }
        });
    }

    pub fn open_row(key: String, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        let language = state.settings.get().language;
        let rows = shell::palette(&state).rows(&state, language);
        if let Some(row) = rows.into_iter().find(|row| row.key == key) {
            state.close_palette();
            state.open_file(row.path);
        }
    }

    pub fn close_palette(_cx: &mut ModuleCx) {
        crate::host::state().close_palette();
    }
}

fn activate(state: &AppState, id: u64, from_panel: bool) {
    state.set_active(id);
    if from_panel && rail::layout_now().field_overlays() {
        state.sidebar_overlay.set(false);
    }
    if state.palette_open.get() {
        state.close_palette();
    } else {
        state.focus_editor();
    }
}

fn entry(state: &AppState, path: &str) -> Option<PathBuf> {
    state.entries.with(|entries| {
        entries
            .iter()
            .find(|entry| entry.path.to_string_lossy() == path)
            .map(|entry| entry.path.clone())
    })
}

/// The first tab of each path is the one the tree activates.
fn open_files(state: &AppState) -> HashMap<PathBuf, u64> {
    state.tabs.with(|tabs| {
        let mut open = HashMap::new();
        for tab in tabs.iter().filter(|tab| in_tree(tab)) {
            open.entry(tab.path.clone()).or_insert(tab.id);
        }
        open
    })
}

fn in_tree(tab: &Tab) -> bool {
    !tab.untitled && !tab.disk_missing.get()
}

fn model(state: &AppState, motion: Motion) -> SidebarModel {
    let layout = rail::layout_now();
    let narrow = layout.field_overlays();
    let open = rail::open_signal(state, layout).get();
    let travel = motion.travel.get();
    let visibility = motion.visibility.get();
    let reduced = motion::reduced_motion();
    SidebarModel {
        open,
        narrow,
        fullscreen: state.fullscreen_reading.get(),
        palette_open: state.palette_open.get(),
        panel_shown: open || visibility > 0.0,
        strip_shown: !open || visibility < 1.0,
        clip_width: if reduced {
            SIDEBAR_W
        } else if narrow {
            SIDEBAR_W * travel
        } else {
            motion.width.get()
        },
        panel_x: if reduced {
            0.0
        } else {
            -(SIDEBAR_W - RAIL_W) * (1.0 - travel)
        },
        // The surface stays opaque while sliding; reduced motion replaces the
        // slide with a crossfade.
        panel_opacity: if reduced { visibility } else { 1.0 },
        strip_opacity: 1.0 - visibility,
    }
}

fn tabs(state: &AppState) -> SidebarTabs {
    let active = state.active.get();
    let row = |tab: &Tab| SidebarTab {
        id: tab.id as u32,
        title: tab.title.to_string(),
        dirty: tab.dirty.get(),
        active: active == Some(tab.id),
        folder: (!tab.untitled)
            .then(|| tab.path.parent())
            .flatten()
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| path.to_string_lossy().into_owned()),
        path: in_tree(tab).then(|| tab.path.to_string_lossy().into_owned()),
    };
    state.entries.with(|entries| {
        let files: HashSet<_> = entries
            .iter()
            .filter(|entry| !entry.is_dir)
            .map(|entry| &entry.path)
            .collect();
        state.tabs.with(|tabs| {
            let mut model = SidebarTabs {
                all: Vec::new(),
                outside: Vec::new(),
                unlisted: Vec::new(),
            };
            for tab in tabs {
                model.all.push(row(tab));
                if state.outside_folder(tab) || tab.disk_missing.get() {
                    model.outside.push(row(tab));
                } else if !files.contains(&tab.path) {
                    model.unlisted.push(row(tab));
                }
            }
            model
        })
    })
}

fn visible(state: &AppState, collapsed: Signal<HashSet<PathBuf>>) -> Vec<TreeRow> {
    collapsed.with(|collapsed| {
        let open = if collapsed.is_empty() {
            HashMap::new()
        } else {
            open_files(state)
        };
        let row = |entry: &Entry| TreeRow {
            path: entry.path.to_string_lossy().into_owned(),
            name: entry.name.clone(),
            depth: entry.depth as u32,
            is_dir: entry.is_dir,
            expanded: entry.is_dir && !collapsed.contains(&entry.path),
        };
        state.entries.with(|entries| {
            let mut hidden_below = None;
            entries
                .iter()
                .filter(|entry| {
                    if hidden_below.is_some_and(|depth| entry.depth > depth) {
                        // Folded folders keep their open tabs one click away.
                        return !entry.is_dir && open.contains_key(&entry.path);
                    }
                    hidden_below =
                        (entry.is_dir && collapsed.contains(&entry.path)).then_some(entry.depth);
                    true
                })
                .map(row)
                .collect()
        })
    })
}
