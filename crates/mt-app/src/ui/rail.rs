//! Owner lane: chrome.
//!
//! The Shoji sidebar pushes the stage above the narrow breakpoint and
//! overlays it below. Its folded edge strip gives every open tab one tick;
//! its unfolded panel shows the workspace tree and tabs outside the folder.
//! `app/rail` draws it; its motion, keys and palette state are here.
//!
//! Ctrl+P and Ctrl+Shift+F still open the file and content palettes.

mod copy;
mod input;
mod palette;

use std::{cell::Cell, collections::HashSet, path::PathBuf};

use nsh_core::{
    element::{KeyOptions, create_root},
    keymap::When,
    prelude::*,
};

use crate::{
    state::{AppState, TrackCurve, TrackTween},
    ui::{
        motion, room, shell,
        tokens::{self, Layout, RAIL_W, SIDEBAR_W},
    },
};

pub(crate) use copy::{S, s};
pub use input::*;
pub(crate) use palette::{Palette, PaletteMode, notice};

/// The signal the rail's open state reads: the overlay while narrow, the
/// saved push state otherwise. The room's `mod+b` reads it too.
pub(crate) fn open_signal(state: &AppState, layout: Layout) -> Signal<bool> {
    if layout.field_overlays() {
        state.sidebar_overlay
    } else {
        state.sidebar_open
    }
}

pub(crate) fn layout_now() -> Layout {
    Layout::of(shell::client_width_now())
}

/// What the sidebar's drawing follows, made once so the bundle can read it
/// before and after the region mounts.
#[derive(Clone, Copy)]
pub(crate) struct Motion {
    pub(crate) travel: Signal<f32>,
    fade: Signal<f32>,
    pub(crate) visibility: Memo<f32>,
    pub(crate) width: Memo<f32>,
    /// The tree's folded folders.
    pub(crate) collapsed: Signal<HashSet<PathBuf>>,
}

pub(crate) fn sidebar(state: &AppState) -> Motion {
    let slot = global::<Option<Motion>>();
    if let Some(motion) = slot.get_untracked() {
        return motion;
    }
    let (_, motion) = Owner::detached().run(|| create_root(|| Motion::new(state)));
    slot.set(Some(motion));
    motion
}

impl Motion {
    fn new(state: &AppState) -> Self {
        let open = untracked(|| open_signal(state, layout_now()).get());
        let initial = if open { 1.0 } else { 0.0 };
        let travel = signal(initial);
        let fade = signal(initial);
        let fullscreen = state.fullscreen_reading;
        let width = computed(move || {
            if fullscreen.get() {
                0.0
            } else if layout_now().field_overlays() {
                RAIL_W
            } else {
                RAIL_W + (SIDEBAR_W - RAIL_W) * travel.get()
            }
        });
        let visibility = computed(move || {
            if motion::reduced_motion() {
                fade.get()
            } else {
                travel.get()
            }
        });
        Self {
            travel,
            fade,
            visibility,
            width,
            collapsed: signal(HashSet::new()),
        }
    }
}

/// Runs the sidebar's motion, publishes its drawn width and binds its keys,
/// for as long as the region that calls it.
pub(super) fn bind(state: &AppState, layout: Memo<Layout>, palette: Palette) {
    let Motion {
        travel,
        fade,
        width,
        collapsed,
        ..
    } = sidebar(state);
    let start = untracked(|| open_signal(state, layout.get()).get());
    travel.set(if start { 1.0 } else { 0.0 });
    fade.set(if start { 1.0 } else { 0.0 });
    let travel_tween = TrackTween::default();
    let fade_tween = TrackTween::default();
    let owner = Owner::current();
    let narrow = computed(move || layout.get().field_overlays());
    let open_state = state.clone();
    let open = computed(move || open_signal(&open_state, layout.get()).get());
    let before = Cell::new((
        untracked(|| narrow.get()),
        untracked(|| open.get()),
        untracked(motion::reduced_motion),
    ));
    let overlay = state.sidebar_overlay;
    effect(move || {
        let narrow = narrow.get();
        if !narrow {
            overlay.set(false);
        }
        let target = open.get();
        let reduced = motion::reduced_motion();
        let (was_narrow, was_open, was_reduced) = before.replace((narrow, target, reduced));
        let to = if target { 1.0 } else { 0.0 };
        if was_narrow != narrow {
            travel_tween.set_now(travel, to);
            fade_tween.set_now(fade, to);
        } else if reduced {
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
    // A new breakpoint or language starts the tree unfolded.
    let settings = state.settings;
    let language = computed(move || settings.get().language);
    let rekey = computed(move || (layout.get(), language.get()));
    let keyed = Cell::new(untracked(|| rekey.get()));
    effect(move || {
        let key = rekey.get();
        if keyed.replace(key) != key {
            collapsed.set(HashSet::new());
        }
    });
    let drawn_width = shell::sidebar_width();
    effect(move || drawn_width.set(shell::SidebarWidth(width.get())));
    bind_keys(state, palette, open, narrow);
}

fn bind_keys(state: &AppState, palette: Palette, open: Memo<bool>, narrow: Memo<bool>) {
    // Every Escape binding runs the same fixed-order decision, so the
    // palette cannot be closed out of turn while a guard or menu is up.
    effect({
        let escape_state = state.clone();
        move || {
            if palette.open.get() || (narrow.get() && open.get()) {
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
    for (key, step) in [("down", 1), ("up", -1)] {
        let step_state = state.clone();
        on_key_with(
            key,
            KeyOptions {
                when: When::Always,
                pass_through: true,
                ..KeyOptions::default()
            },
            move |_: &str| {
                if palette.open.get() {
                    let language = step_state.settings.get().language;
                    palette.step(&step_state, language, step);
                }
            },
        );
    }
}

/// Where the palette's backdrop and line go, in the sidebar's own space.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PaletteFrame {
    pub(crate) scrim_left: f32,
    pub(crate) scrim_width: f32,
    pub(crate) left: f32,
    pub(crate) width: f32,
}

/// The line belongs to the field: its left edge follows the field's own (the
/// overlay's, below 1040), and it is no wider than the field's reading measure.
/// In full-screen reading it centres on the reading measure instead of the
/// hidden sidebar.
pub(crate) fn palette_frame(state: &AppState) -> PaletteFrame {
    let client = shell::client_width_now();
    let fullscreen = state.fullscreen_reading.get() && state.active.get().is_some();
    let (left, width) = if fullscreen {
        let width = (client - 2.0 * tokens::SPACE_3).clamp(0.0, tokens::READING_MEASURE_W);
        (((client - width) / 2.0).max(tokens::SPACE_3), width)
    } else {
        let left = Layout::of(client).field_left_at(client, shell::sidebar_width_now());
        let width =
            (client - left - tokens::FIELD_RIGHT_INSET).clamp(0.0, tokens::FIELD_READING_MAX_W);
        (left, width)
    };
    PaletteFrame {
        scrim_left: shell::sidebar_width_now(),
        scrim_width: shell::stage_width(),
        left,
        width,
    }
}
