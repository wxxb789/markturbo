//! The status line, its undo and the surfaces it watches.

use std::{cell::Cell, rc::Rc, time::Duration};

use mt_core::settings::Language;
use nsh_core::{
    element::{AnimatedValue, Owner, create_root, untracked},
    prelude::*,
};

use crate::{
    host::slot_with,
    state::{AppState, StatusSurface},
    ui::{
        motion::{self, reduced_motion},
        shell, tokens,
    },
};

/// How far the narrow field's overlay eats into the column's content: a
/// banner inside the covered strip would sit under a preview and take no
/// press. Zero while the field is in the row or absent.
pub(super) fn field_overlay_inset(state: &AppState) -> f32 {
    let width = shell::client_width_now();
    let layout = tokens::Layout::of(width);
    if !layout.field_overlays() || !shell::field_overlays_source(state) {
        return 0.0;
    }
    let sidebar = shell::sidebar_width_now();
    let content_right = sidebar + tokens::COLUMN_GAP + layout.measure();
    (content_right - layout.field_left_at(width, sidebar)).max(0.0)
}

pub(super) fn clear_status_if_current(state: &AppState, generation: crate::state::Ticket) {
    if state.status_generation.accepts(generation) {
        state.clear_status();
    }
}

/// Create under the app owner so its motion and timer survive workspace remounts.
#[derive(Clone, Copy)]
pub(crate) struct StatusPresence {
    pub(super) opacity: AnimatedValue,
    pub(super) rise: AnimatedValue,
}

impl StatusPresence {
    pub(crate) fn new(state: AppState) -> Self {
        let (opacity, rise) = status_motion();
        let presence = Self { opacity, rise };
        observe_status(state, presence);
        presence
    }
}

/// The status line's opacity and rise. The TSX line binds the values the
/// observer drives, whichever of the two asks first.
pub(crate) fn status_motion() -> (AnimatedValue, AnimatedValue) {
    let slot = global::<Option<(AnimatedValue, AnimatedValue)>>();
    if let Some(values) = slot.get_untracked() {
        return values;
    }
    let (_, values) = Owner::detached()
        .run(|| create_root(|| (animated_value(0.0), animated_value(motion::CARD_RISE_PX))));
    slot.set(Some(values));
    values
}

pub(crate) fn status_line(
    state: AppState,
    language: Language,
    presence: StatusPresence,
) -> impl IntoElement {
    status_line_at(state, language, presence, StatusSurface::Editor)
}

pub(crate) fn status_line_at(
    state: AppState,
    language: Language,
    _presence: StatusPresence,
    surface: StatusSurface,
) -> impl IntoElement {
    let name = match surface {
        StatusSurface::Review => "status-review",
        _ => "status-editor",
    };
    // The Rust root has no TSX line, and its safety tests read the notice.
    let renderer = global::<Option<Renderer<SharedString>>>();
    let (message, owner) = (state.status, state.status_surface);
    view()
        .w_full()
        .flex_col()
        .child(slot_with(name, |place| place.w_full().flex_col()))
        .child(when(
            move || renderer.get().is_none() && owner.get() == surface,
            move || text(move || message.get().text_in(language)),
        ))
}

pub(crate) fn undo_max_width(surface: StatusSurface) -> f32 {
    let width = shell::client_width_now();
    if surface == StatusSurface::Editor {
        tokens::Layout::of(width)
            .column_width(width)
            .min(shell::stage_width())
    } else {
        width
    }
}

fn observe_status(watched: AppState, presence: StatusPresence) {
    // Effect reruns dispose their tasks; notice deadlines belong to the app owner.
    let owner = Owner::current();
    let active_fade = Cell::new(None::<Spawned<()>>);
    let entry_deadline = Cell::new(None::<nsh_core::time::Instant>);
    let exit_deadline = Rc::new(Cell::new(None::<nsh_core::time::Instant>));
    let previous = Cell::new(None::<(crate::state::Ticket, bool, bool)>);
    let opacity = presence.opacity;
    let rise = presence.rise;
    effect(move || {
        let message = watched.status.get();
        let generation = watched.status_generation.latest_tracked();
        // A live Undo on the line holds it open too: its deadline is the
        // hold's, not the message's fade.
        let held = watched.status_held.get_untracked() || message.action.is_some();
        let reduced = reduced_motion();
        let before = previous.replace(Some((generation, message.is_empty(), reduced)));
        let same_status = before.is_some_and(|(old_generation, was_empty, _)| {
            old_generation == generation && was_empty == message.is_empty()
        });
        if same_status {
            if before.is_some_and(|(_, _, was_reduced)| !was_reduced && reduced)
                && !message.is_empty()
            {
                rise.set(0.0);
                let now = nsh_core::time::now();
                let duration = Duration::from_secs_f32(motion::REDUCED_CROSSFADE_MS / 1000.0);
                let reduced_deadline = now + duration;
                if let Some(deadline) = exit_deadline.get() {
                    if deadline > reduced_deadline {
                        exit_deadline.set(Some(reduced_deadline));
                        if let Some(fade) = active_fade.take() {
                            fade.cancel();
                        }
                        let clearing = watched.clone();
                        let exit_deadline = Rc::clone(&exit_deadline);
                        active_fade.set(Some(owner.run(|| {
                            spawn(async move {
                                if opacity
                                    .timing(0.0, motion::REDUCED_CROSSFADE_MS, motion::EASE_OUT)
                                    .await
                                {
                                    exit_deadline.set(None);
                                    clear_status_if_current(&clearing, generation);
                                }
                            })
                        })));
                    }
                } else if entry_deadline
                    .get()
                    .is_some_and(|deadline| deadline > reduced_deadline)
                {
                    entry_deadline.set(Some(reduced_deadline));
                    opacity.timing(1.0, motion::REDUCED_CROSSFADE_MS, motion::EASE_OUT);
                }
            }
            return;
        }
        if let Some(fade) = active_fade.take() {
            fade.cancel();
        }
        entry_deadline.set(None);
        exit_deadline.set(None);
        opacity.stop();
        rise.stop();
        if message.is_empty() {
            if message.action.is_none() {
                opacity.set(0.0);
                rise.set(motion::CARD_RISE_PX);
            }
            return;
        }
        let enter_ms = if reduced {
            motion::REDUCED_CROSSFADE_MS
        } else {
            motion::ENTER_MS
        };
        let entry_end = nsh_core::time::now() + Duration::from_millis(enter_ms as u64);
        entry_deadline.set(Some(entry_end));
        if reduced {
            rise.set(0.0);
        } else {
            rise.timing(0.0, motion::ENTER_MS, motion::EASE_OUT);
        }
        opacity.timing(1.0, enter_ms, motion::EASE_OUT);
        if held {
            return;
        }
        let clearing = watched.clone();
        let exit_deadline = Rc::clone(&exit_deadline);
        let hold_deadline = entry_end + Duration::from_millis(motion::STATUS_HOLD_MS);
        active_fade.set(Some(owner.run(|| {
            spawn(async move {
                nsh_core::element::timer_until(hold_deadline).await;
                let reduced = untracked(reduced_motion);
                let exit_ms = if reduced {
                    motion::REDUCED_CROSSFADE_MS
                } else {
                    motion::EXIT_MS
                };
                exit_deadline.set(Some(
                    nsh_core::time::now() + Duration::from_secs_f32(exit_ms / 1000.0),
                ));
                if opacity.timing(0.0, exit_ms, motion::EASE_OUT).await {
                    exit_deadline.set(None);
                    clear_status_if_current(&clearing, generation);
                }
            })
        })));
    });
}
