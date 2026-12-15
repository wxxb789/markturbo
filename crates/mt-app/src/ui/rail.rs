//! Owner lane: chrome.
//!
//! The Shoji sidebar pushes the stage above the narrow breakpoint and
//! overlays it below. Its folded edge strip gives every open tab one tick;
//! its unfolded panel shows the workspace tree and tabs outside the folder.
//!
//! Ctrl+P and Ctrl+Shift+F still open the file and content palettes.

mod copy;
mod palette;
mod panel;
#[cfg(test)]
mod tests;

use std::{cell::Cell, collections::HashSet, path::PathBuf};

use mt_core::settings::Language;
use nsh_core::{element::KeyOptions, keymap::When, prelude::*};

use crate::{
    state::{AppState, Tab, TrackCurve, TrackTween},
    ui::{
        motion, prims, room, shell,
        tokens::{
            self, Layout, RAIL_W, SIDEBAR_MARK_W, SIDEBAR_TICK_H, SIDEBAR_TICK_INSET,
            SIDEBAR_TICK_LABEL_SHIFT, SIDEBAR_TICK_LABEL_X, SIDEBAR_TICK_W, SIDEBAR_W, SPACE_1,
            SPACE_2, SPACE_4,
        },
    },
};

pub(super) use palette::{Palette, PaletteMode};

/// The signal the rail's open state reads: the overlay while narrow, the
/// saved push state otherwise. The room's `mod+b` reads it too.
pub(super) fn open_signal(state: &AppState, layout: Layout) -> Signal<bool> {
    if layout.field_overlays() {
        state.sidebar_overlay
    } else {
        state.sidebar_open
    }
}

pub(super) fn rail(
    state: AppState,
    language: Language,
    layout: Layout,
    palette: Palette,
) -> impl IntoElement {
    let narrow = layout.field_overlays();
    if !narrow {
        state.sidebar_overlay.set(false);
    }
    let open = open_signal(&state, layout);
    let fullscreen = state.fullscreen_reading;
    let initial = if open.get_untracked() { 1.0 } else { 0.0 };
    let travel = signal(initial);
    let fade = signal(initial);
    let travel_tween = TrackTween::default();
    let fade_tween = TrackTween::default();
    let owner = Owner::current();
    let before = Cell::new((open.get_untracked(), untracked(motion::reduced_motion)));
    effect(move || {
        let target = open.get();
        let reduced = motion::reduced_motion();
        let (was_open, was_reduced) = before.replace((target, reduced));
        let to = if target { 1.0 } else { 0.0 };
        if reduced {
            if !was_reduced {
                fade_tween.set_now(fade, travel.get_untracked());
            }
            travel_tween.set_now(travel, to);
            if was_open != target || !was_reduced {
                fade_tween.to(owner, fade, to, TrackCurve::Fade);
            }
        } else if was_reduced || was_open != target {
            if was_reduced {
                travel_tween.set_now(travel, fade.get_untracked());
            }
            travel_tween.to(owner, travel, to, TrackCurve::Rail);
        }
    });
    let width = computed(move || {
        if fullscreen.get() {
            0.0
        } else if narrow {
            RAIL_W
        } else {
            RAIL_W + (SIDEBAR_W - RAIL_W) * travel.get()
        }
    });
    let drawn_width = shell::sidebar_width();
    effect(move || drawn_width.set(shell::SidebarWidth(width.get())));
    let visibility = computed(move || {
        if motion::reduced_motion() {
            fade.get()
        } else {
            travel.get()
        }
    });
    bind_keys(&state, palette, open, narrow, language);
    let strip_state = state.clone();
    let panel_state = state.clone();
    let collapsed = signal(HashSet::<PathBuf>::new());
    let clip = view()
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .left(px(if narrow { RAIL_W } else { 0.0 }))
        .w(move || {
            px(if motion::reduced_motion() {
                SIDEBAR_W
            } else if narrow {
                SIDEBAR_W * travel.get()
            } else {
                width.get()
            })
        })
        .test_id("sidebar-panel-clip")
        .style_when(fullscreen, |style| style.hidden())
        .overflow_hidden()
        .pointer_events(PointerEvents::BoxNone)
        .child(when(
            move || open.get() || visibility.get() > 0.0,
            move || {
                panel::panel(
                    panel::PanelContext {
                        state: panel_state.clone(),
                        language,
                        palette,
                        open,
                        narrow,
                    },
                    travel,
                    visibility,
                    collapsed,
                )
            },
        ));
    view()
        .test_id("sidebar")
        .style_when(
            move || fullscreen.get() && !palette.open.get(),
            |style| style.hidden(),
        )
        .relative()
        .z_index(4)
        .flex_shrink_0()
        .w(move || px(width.get()))
        .h(relative(1.0))
        .bg(move || tokens::palette().room)
        .child(clip)
        .child(when(
            move || !open.get() || visibility.get() < 1.0,
            move || strip(strip_state.clone(), palette, open, visibility, fullscreen),
        ))
        .child(when(move || palette.open.get(), {
            move || palette::palette_line(state.clone(), language, palette).into_element()
        }))
}

fn bind_keys(
    state: &AppState,
    palette: Palette,
    open: Signal<bool>,
    narrow: bool,
    language: Language,
) {
    // Every Escape binding runs the same fixed-order decision, so the
    // palette cannot be closed out of turn while a guard or menu is up.
    effect({
        let escape_state = state.clone();
        move || {
            if palette.open.get() || (narrow && open.get()) {
                let press_state = escape_state.clone();
                on_key_with(
                    "escape",
                    KeyOptions {
                        when: When::Always,
                        ..KeyOptions::default()
                    },
                    move |_| {
                        room::escape(&press_state);
                    },
                );
            }
        }
    });

    // Step palette rows while the input holds focus (`Always` + `pass_through`
    // keeps caret movement intact).
    let down_state = state.clone();
    on_key_with(
        "down",
        KeyOptions {
            when: When::Always,
            pass_through: true,
            ..KeyOptions::default()
        },
        move |_: &str| {
            if palette.open.get() {
                palette.step(&down_state, language, 1);
            }
        },
    );
    let up_state = state.clone();
    on_key_with(
        "up",
        KeyOptions {
            when: When::Always,
            pass_through: true,
            ..KeyOptions::default()
        },
        move |_: &str| {
            if palette.open.get() {
                palette.step(&up_state, language, -1);
            }
        },
    );
}

fn strip(
    state: AppState,
    palette: Palette,
    open: Signal<bool>,
    visibility: Memo<f32>,
    fullscreen: Signal<bool>,
) -> impl IntoElement {
    let tabs = state.tabs;
    let active = state.active;
    view()
        .test_id("sidebar-strip")
        .style_when(fullscreen, |style| style.hidden())
        .role(AccessibilityRole::Group)
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .w(px(RAIL_W))
        .pt(px(SPACE_4))
        .flex_col()
        .opacity(move || 1.0 - visibility.get())
        .pointer_events(move || {
            if open.get() {
                PointerEvents::None
            } else {
                PointerEvents::BoxNone
            }
        })
        .child(each(
            move || tabs.get(),
            |tab| tab.id,
            move |row: ReadSignal<Tab>, _| {
                let id = row.get_untracked().id;
                let press_state = state.clone();
                let hover = signal(false);
                let opacity = animated_value(0.0);
                let shift = animated_value(-SIDEBAR_TICK_LABEL_SHIFT);
                effect(move || {
                    let hovered = hover.get();
                    let reduced = motion::reduced_motion();
                    opacity.timing(
                        if hovered { 1.0 } else { 0.0 },
                        if reduced {
                            motion::REDUCED_CROSSFADE_MS
                        } else {
                            motion::HOVER_MS
                        },
                        motion::EASE_OUT,
                    );
                    if reduced {
                        shift.set(0.0);
                    } else {
                        shift.timing(
                            if hovered {
                                0.0
                            } else {
                                -SIDEBAR_TICK_LABEL_SHIFT
                            },
                            motion::RAIL_WIDEN_MS,
                            motion::EASE_OUT,
                        );
                    }
                });
                let strong = move || active.get() == Some(id) || hover.get();
                panel::press_row(
                    "rail-file-row",
                    move || row.get().title,
                    move || !open.get(),
                )
                .w(px(RAIL_W))
                .h(px(SPACE_4))
                .pl(px(SIDEBAR_TICK_INSET))
                .relative()
                .on_mouse_enter(move |_: &MouseEvent| hover.set(true))
                .on_mouse_leave(move |_: &MouseEvent| hover.set(false))
                .on_press(move || activate(&press_state, palette, id, false))
                .child(
                    view()
                        .w(px(SIDEBAR_TICK_W))
                        .h(move || {
                            px(if strong() {
                                SIDEBAR_MARK_W
                            } else {
                                SIDEBAR_TICK_H
                            })
                        })
                        .bg(move || {
                            if strong() {
                                tokens::palette().ink
                            } else {
                                tokens::palette().ink_at(0.45)
                            }
                        }),
                )
                .child(
                    view()
                        .test_id("sidebar-tick-label")
                        .absolute()
                        .left(px(SIDEBAR_TICK_LABEL_X))
                        .top(px(SPACE_1))
                        .pointer_events(PointerEvents::None)
                        .bg(move || tokens::palette().room)
                        .bind_opacity(&opacity)
                        .bind_translate_x(&shift)
                        .child(
                            view()
                                .px(px(SPACE_2))
                                .bg(move || tokens::palette().afterimage_plate)
                                .child(prims::ink(move || row.get().title).number_of_lines(1)),
                        ),
                )
                .child(when(
                    move || row.get().dirty.get(),
                    move || {
                        // A tab with unsaved text carries the same ink dot as
                        // the title row, at the rail row's own scale.
                        view()
                            .test_id("rail-dirty")
                            .absolute()
                            .right(px(SIDEBAR_TICK_INSET))
                            .top(px(SPACE_2))
                            .w(px(SIDEBAR_TICK_W))
                            .h(px(SIDEBAR_TICK_W))
                            .bg(move || tokens::palette().ink)
                            .into_element()
                    },
                ))
            },
        ))
}

fn activate(state: &AppState, palette: Palette, id: u64, narrow_panel: bool) {
    state.set_active(id);
    if narrow_panel {
        state.sidebar_overlay.set(false);
    }
    if palette.open.get() {
        palette.close(state);
    } else {
        state.focus_editor();
    }
}
