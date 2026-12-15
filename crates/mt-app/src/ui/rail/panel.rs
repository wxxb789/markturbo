//! Shoji sidebar unfolded panel: outside/unlisted tab groups, workspace tree,
//! and shared row styling primitives.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use mt_core::settings::Language;
use nsh_core::{AccessibilityState, Color, prelude::*};

use crate::{
    state::{AppState, Entry, Tab},
    ui::{
        artifacts, motion, prims,
        tokens::{
            self, FONT_UI, HAIRLINE, RAIL_DOT, RAIL_W, SIDEBAR_CAPTION, SIDEBAR_MARK_W,
            SIDEBAR_ROW_H, SIDEBAR_W, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_UI, TYPE_UI_LINE,
        },
    },
};

use super::{
    activate,
    copy::{S, s},
    palette::Palette,
};

#[derive(Clone)]
pub(super) struct PanelContext {
    pub(super) state: AppState,
    pub(super) language: Language,
    pub(super) palette: Palette,
    pub(super) open: Signal<bool>,
    pub(super) narrow: bool,
}

pub(super) fn panel(
    ctx: PanelContext,
    travel: Signal<f32>,
    visibility: Memo<f32>,
    collapsed: Signal<HashSet<PathBuf>>,
) -> impl IntoElement {
    let groups = tab_groups(ctx.state.clone());
    let open = ctx.open;
    view()
        .test_id("sidebar-panel")
        .role(AccessibilityRole::Group)
        .w(px(SIDEBAR_W))
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .left(px(0.0))
        .translate_x(move || {
            px(if motion::reduced_motion() {
                0.0
            } else {
                -(SIDEBAR_W - RAIL_W) * (1.0 - travel.get())
            })
        })
        // Goal 22's Shoji surface stays opaque while sliding (amendment 6);
        // reduced motion replaces slide with crossfade.
        .opacity(move || {
            if motion::reduced_motion() {
                visibility.get()
            } else {
                1.0
            }
        })
        .pointer_events(move || {
            if open.get() {
                PointerEvents::Auto
            } else {
                PointerEvents::None
            }
        })
        .bg(move || tokens::palette().room)
        .child(
            scroll()
                .w_full()
                .h(relative(1.0))
                .flex_col()
                .bg(move || tokens::palette().afterimage_plate)
                .child(
                    view()
                        .w_full()
                        .flex_col()
                        .pt(px(SPACE_4))
                        .px(px(SPACE_3))
                        .pb(px(SPACE_3))
                        .gap(px(SPACE_3))
                        .child(tab_group(&ctx, groups, TabGroup::Outside))
                        .child(tab_group(&ctx, groups, TabGroup::Unlisted))
                        .child(artifacts::sidebar_section(ctx.state.clone(), ctx.language))
                        .child(tree(ctx, collapsed)),
                ),
        )
}

#[derive(Clone, Copy)]
enum TabGroup {
    Outside,
    Unlisted,
}

impl TabGroup {
    fn rows(self, groups: &(Vec<Tab>, Vec<Tab>)) -> &Vec<Tab> {
        match self {
            Self::Outside => &groups.0,
            Self::Unlisted => &groups.1,
        }
    }
}

fn tab_groups(state: AppState) -> Memo<(Vec<Tab>, Vec<Tab>)> {
    computed(move || {
        state.entries.with(|entries| {
            let files: HashSet<_> = entries
                .iter()
                .filter(|entry| !entry.is_dir)
                .map(|entry| &entry.path)
                .collect();
            state.tabs.with(|tabs| {
                let mut outside = Vec::new();
                let mut unlisted = Vec::new();
                for tab in tabs {
                    if state.outside_folder(tab) || tab.disk_missing.get() {
                        outside.push(tab.clone());
                    } else if !files.contains(&tab.path) {
                        unlisted.push(tab.clone());
                    }
                }
                (outside, unlisted)
            })
        })
    })
}

fn tab_group(
    ctx: &PanelContext,
    groups: Memo<(Vec<Tab>, Vec<Tab>)>,
    group: TabGroup,
) -> impl IntoElement {
    let ctx = ctx.clone();
    let (id, heading) = match group {
        TabGroup::Outside => ("sidebar-outside", S::OutsideFolder),
        TabGroup::Unlisted => ("sidebar-unlisted", S::UnlistedFiles),
    };
    when(
        move || groups.with(|groups| !group.rows(groups).is_empty()),
        move || {
            let ctx = ctx.clone();
            view()
                .test_id(id)
                .w_full()
                .flex_col()
                .child(
                    prims::faint(s(heading, ctx.language))
                        .px(px(SPACE_2))
                        .pb(px(SPACE_1)),
                )
                .child(each(
                    move || groups.with(|groups| group.rows(groups).clone()),
                    |tab| tab.id,
                    move |row: ReadSignal<Tab>, _| {
                        let tab = row.get_untracked();
                        let id = tab.id;
                        let title = move || row.get().title;
                        let folder = (!tab.untitled)
                            .then(|| tab.path.parent())
                            .flatten()
                            .filter(|path| !path.as_os_str().is_empty())
                            .map(|path| SharedString::from(path.to_string_lossy().into_owned()));
                        let press_state = ctx.state.clone();
                        let palette = ctx.palette;
                        let narrow = ctx.narrow;
                        file_line(
                            &ctx,
                            "sidebar-outside-row",
                            || 0,
                            move || Some(id),
                            title,
                            folder,
                            move || activate(&press_state, palette, id, narrow),
                        )
                    },
                ))
        },
    )
}

fn tree(ctx: PanelContext, collapsed: Signal<HashSet<PathBuf>>) -> impl IntoElement {
    let entries = ctx.state.entries;
    let tabs = ctx.state.tabs;
    let open_files = computed(move || {
        tabs.with(|tabs| {
            let mut open = HashMap::new();
            for tab in tabs
                .iter()
                .filter(|tab| !tab.untitled && !tab.disk_missing.get())
            {
                // First tab of a path is the activation target.
                open.entry(tab.path.clone()).or_insert(tab.id);
            }
            open
        })
    });
    let rows = computed(move || {
        collapsed.with(|collapsed| {
            entries.with(|entries| {
                if collapsed.is_empty() {
                    return entries.clone();
                }
                open_files.with(|open_files| {
                    let mut hidden_below = None;
                    entries
                        .iter()
                        .filter(|entry| {
                            if hidden_below.is_some_and(|depth| entry.depth > depth) {
                                // Folded folders keep their open tabs one click away.
                                return !entry.is_dir && open_files.contains_key(&entry.path);
                            }
                            hidden_below = (entry.is_dir && collapsed.contains(&entry.path))
                                .then_some(entry.depth);
                            true
                        })
                        .cloned()
                        .collect()
                })
            })
        })
    });
    view().test_id("sidebar-tree").w_full().flex_col().child(
        // A vault of thousands keeps only the rows near the viewport
        // mounted: the panel's own scroll view is the list's viewport.
        list(move || rows.with(Vec::len), {
            let ctx = ctx.clone();
            move |at: Position| tree_row(ctx.clone(), at, rows, open_files, collapsed)
        })
        .key_at(move |index| {
            rows.with(|rows| {
                rows.get(index)
                    .map(|entry| (entry.path.clone(), entry.is_dir))
            })
        })
        .estimated_item_size(px(SIDEBAR_ROW_H))
        .row_gap(px(HAIRLINE))
        .viewport(ListViewport::Parent),
    )
}

/// One tree row, reused by whichever entry the list binds to it: a folder
/// toggles folded state, a file activates its document or opens the file.
fn tree_row(
    ctx: PanelContext,
    at: Position,
    rows: Memo<Vec<Entry>>,
    open_files: Memo<HashMap<PathBuf, u64>>,
    collapsed: Signal<HashSet<PathBuf>>,
) -> impl IntoElement {
    let entry = computed(move || rows.with(|rows| rows.get(at.index()).cloned()));
    let folder = computed(move || entry.get().is_some_and(|entry| entry.is_dir));
    let open = ctx.open;
    dynamic(move || match folder.get() {
        true => folder_row(entry, collapsed, open).into_element(),
        false => file_row(&ctx, entry, open_files).into_element(),
    })
}

fn folder_row(
    entry: Memo<Option<Entry>>,
    collapsed: Signal<HashSet<PathBuf>>,
    open: Signal<bool>,
) -> impl IntoElement {
    let duration = prims::press_color_duration();
    let expanded = computed(move || {
        entry
            .get()
            .is_some_and(|entry| collapsed.with(|folders| !folders.contains(&entry.path)))
    });
    let title = move || {
        entry
            .get()
            .map(|entry| SharedString::from(entry.name))
            .unwrap_or_default()
    };
    press_row_with_duration("sidebar-folder", title, move || open.get(), duration)
        .w_full()
        .h(px(SIDEBAR_ROW_H))
        .pl(move || px(indentation(entry.get().map_or(0, |entry| entry.depth))))
        .gap(px(SPACE_2))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(expanded.get()),
            ..Default::default()
        })
        .on_press(move || {
            let Some(entry) = entry.get() else {
                return;
            };
            collapsed.update(|folders| {
                if !folders.remove(&entry.path) {
                    folders.insert(entry.path);
                }
            });
        })
        .child(mark_slot().child(prims::faint(move || if expanded.get() { "▾" } else { "▸" })))
        .child(row_name(title, || false, duration))
        .into_element()
}

fn file_row(
    ctx: &PanelContext,
    entry: Memo<Option<Entry>>,
    open_files: Memo<HashMap<PathBuf, u64>>,
) -> impl IntoElement {
    let tab = move || {
        let path = entry.get()?.path;
        open_files.with(|open| open.get(&path).copied())
    };
    let title = move || {
        entry
            .get()
            .map(|entry| SharedString::from(entry.name))
            .unwrap_or_default()
    };
    let press_state = ctx.state.clone();
    let palette = ctx.palette;
    let narrow = ctx.narrow;
    file_line(
        ctx,
        "sidebar-file",
        move || entry.get().map_or(0, |entry| entry.depth),
        tab,
        title,
        None,
        move || {
            if let Some(id) = tab() {
                activate(&press_state, palette, id, narrow);
                return;
            }
            if narrow {
                press_state.sidebar_overlay.set(false);
            }
            if palette.open.get() {
                palette.close(&press_state);
            }
            if let Some(entry) = entry.get() {
                press_state.open_file(entry.path);
            }
        },
    )
    .into_element()
}

fn indentation(depth: usize) -> f32 {
    SPACE_2 + depth as f32 * SIDEBAR_MARK_W
}

pub(super) fn press_row(
    id: &str,
    label: impl IntoReactive<SharedString>,
    enabled: impl Fn() -> bool + Clone + 'static,
) -> View {
    press_row_with_duration(id, label, enabled, prims::press_color_duration())
}

/// A row whose control and labels share one colour-transition timing, so ink,
/// plate and border move together and a theme switch lands all of them at once.
fn press_row_with_duration(
    id: &str,
    label: impl IntoReactive<SharedString>,
    enabled: impl Fn() -> bool + Clone + 'static,
    duration: Signal<f32>,
) -> View {
    prims::press_feedback_with_duration(view(), duration)
        .test_id(id)
        .role(AccessibilityRole::Button)
        .label(label)
        .flex_row()
        .items_center()
        .group()
        .cursor_pointer()
        .focusable(enabled.clone())
        .disabled(move || !enabled())
        .border(px(HAIRLINE))
        .border_color(Color::TRANSPARENT)
        .focus_visible(|s| s.border_color(|| tokens::palette().ink))
}

fn mark_slot() -> View {
    view()
        .w(px(SIDEBAR_MARK_W))
        .h(px(SIDEBAR_MARK_W))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .justify_center()
}

fn row_name(
    title: impl IntoReactive<SharedString>,
    selected: impl Fn() -> bool + 'static,
    duration: Signal<f32>,
) -> impl IntoElement {
    // Hover ink belongs on the text itself; selection and theme switches snap
    // via `duration` (`prims::hover_duration`).
    motion::ease_out(
        text(title)
            .font_family(FONT_UI)
            .text_size(px(TYPE_UI))
            .line_height(px(TYPE_UI_LINE))
            .text_color(move || {
                if selected() {
                    tokens::palette().ink
                } else {
                    tokens::palette().ink_rest
                }
            })
            .transition_colors()
            .duration(move || duration.get())
            .group_hover(|s| s.text_color(|| tokens::palette().ink))
            .group_focus_visible(|s| s.text_color(|| tokens::palette().ink))
            .truncate(),
    )
}

fn file_line(
    ctx: &PanelContext,
    id: &str,
    depth: impl Fn() -> usize + Copy + 'static,
    tab: impl Fn() -> Option<u64> + Copy + 'static,
    title: impl Fn() -> SharedString + Clone + 'static,
    folder: Option<SharedString>,
    on_press: impl Fn() + 'static,
) -> View {
    let state = ctx.state.clone();
    let language = ctx.language;
    let open = ctx.open;
    let active = state.active;
    let selected = move || tab().is_some_and(|id| active.get() == Some(id));
    let tabs = state.tabs;
    let dirty = move || {
        tab().is_some_and(|id| {
            tabs.with(|tabs| tabs.iter().any(|tab| tab.id == id && tab.dirty.get()))
        })
    };
    let duration = prims::hover_duration(selected);
    let min_height = if folder.is_some() {
        SIDEBAR_ROW_H + TYPE_UI_LINE
    } else {
        SIDEBAR_ROW_H
    };
    let close_title = title.clone();
    view()
        .w_full()
        .min_h(px(min_height))
        .flex_row()
        .items_center()
        .pr(px(SPACE_2))
        .group()
        .child(
            press_row_with_duration(id, title.clone(), move || open.get(), duration)
                .accessibility_state(move || AccessibilityState {
                    selected: selected(),
                    ..Default::default()
                })
                .min_h(px(min_height))
                .flex_1()
                .min_w(px(0.0))
                .pl(move || px(indentation(depth())))
                .gap(px(SPACE_2))
                .on_press(on_press)
                .child(mark_slot().child(when(
                    move || tab().is_some(),
                    move || {
                        view()
                            .test_id("sidebar-tree-open")
                            .w(px(RAIL_DOT))
                            .h(px(RAIL_DOT))
                            .rounded(px(RAIL_DOT / 2.0))
                            .bg(move || {
                                if selected() {
                                    tokens::palette().ink
                                } else {
                                    tokens::palette().ink_at(0.45)
                                }
                            })
                    },
                )))
                .child(
                    view()
                        .min_w(px(0.0))
                        .flex_1()
                        .flex_col()
                        .child(row_name(title, selected, duration))
                        .children(folder.map(|folder| {
                            text(folder)
                                .font_family(FONT_UI)
                                .text_size(px(SIDEBAR_CAPTION))
                                .text_color(move || tokens::palette().ink_caption)
                                .truncate()
                                .into_element()
                        })),
                ),
        )
        .child(when(dirty, move || {
            // The same ink dot the collapsed rail shows: the expanded
            // panel must mark an unsaved tab too.
            view()
                .test_id("rail-dirty")
                .w(px(RAIL_DOT))
                .h(px(RAIL_DOT))
                .mr(px(SPACE_2))
                .rounded(px(RAIL_DOT / 2.0))
                .bg(move || tokens::palette().ink)
        }))
        .child(when(
            move || tab().is_some(),
            move || {
                let state = state.clone();
                let title = close_title.clone();
                // Fades in with the row's hover, so it shares `duration`:
                // pointer enter restores it after a theme switch zeroes it.
                press_row_with_duration(
                    "rail-close",
                    move || SharedString::from(format!("{} {}", s(S::Close, language), title())),
                    move || open.get(),
                    duration,
                )
                .w(px(SPACE_3))
                .h(px(SPACE_3))
                .flex_shrink_0()
                .justify_center()
                .opacity(0.0)
                .group_hover(|s| s.opacity(1.0))
                .focus_visible(|s| s.opacity(1.0).border_color(|| tokens::palette().ink))
                .transition_all()
                .duration(move || duration.get())
                .on_press(move || {
                    if let Some(id) = tab() {
                        state.request_close_tab(id);
                        state.focus_editor();
                    }
                })
                .child(motion::ease_out(
                    prims::faint("×")
                        .transition_colors()
                        .duration(move || duration.get())
                        .group_hover(|s| s.text_color(|| tokens::palette().ink))
                        .group_focus_visible(|s| s.text_color(|| tokens::palette().ink)),
                ))
            },
        ))
}
