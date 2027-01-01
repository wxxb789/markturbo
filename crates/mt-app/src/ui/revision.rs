//! Owner lane: revision.
//!
//! The field during an approved revision: the proposed hunks (one docked in
//! the reading position with old text struck cold and new text a hot proposal,
//! the others as single ember lines) and the decision row (`Accept` / `Reject`
//! on `A` / `R`, one pip per hunk, `Undo` on `Mod+Z`, `Copy`, and `Done` on
//! `Ctrl+Enter`).
//!
//! Contract: [`AppState::revision_field_open`] says the field belongs to the
//! revision; [`field`] places it and `app/review` draws it; [`column_decorations`] draws the matching
//! cold-struck ranges in the source column for `ui::document`. Every document
//! mutation goes through `AppState`'s ledger; this surface never saves.

use nsh_base::editor::EditorDecoration;
use nsh_core::{PropertyValue, StyleKey, TextDecoration, element::Style, keymap::When, prelude::*};

use crate::{
    host::slot_with,
    state::{AppState, RevisionDecisions, RevisionHunkView, Tab},
    ui::{glow, motion::Heat, room, tokens},
};

pub(crate) mod copy;
pub(crate) mod heat;

/// Column marks for `tab`: every undecided hunk's removed range is struck cold
/// using ledger coordinates (never text search). Reads signals only so the
/// editor binding follows every decision and edit.
pub fn column_decorations(state: &AppState, tab: &Tab) -> Vec<EditorDecoration> {
    let hunks = state.revision_hunks.get();
    if hunks.is_empty() {
        return Vec::new();
    }
    let decided = state.revision_decisions.with(|now| now.synced(&hunks));
    let removed = removed_style();
    tab.text.with(|text| {
        hunks
            .iter()
            .filter(|hunk| !hunk.accepted.get() && decided.decision(hunk.change_id).is_none())
            .filter_map(|hunk| state.revision_hunk_range(tab.id, hunk.ordinal))
            .filter_map(|range| glow::positions(text, range.start, range.end))
            .map(|range| {
                // `EditorDecoration` is `#[non_exhaustive]`.
                let mut decoration = EditorDecoration::default();
                decoration.range = range;
                decoration.style = Some(removed.clone());
                decoration
            })
            .collect()
    })
}

pub(crate) fn removed_style() -> Style {
    let lines = TextDecoration {
        underline: true,
        line_through: true,
    };
    Style::default()
        .with(
            StyleKey::TextDecorationLine,
            PropertyValue::TextDecoration(Some(lines)),
        )
        .with(
            StyleKey::TextDecorationColor,
            PropertyValue::Color(Some(tokens::palette().removed)),
        )
        .with(
            StyleKey::TextDecorationThickness,
            PropertyValue::OptPoints(Some(px(tokens::HAIRLINE))),
        )
}

/// The revision field: the place, its keys and the docked hunk's heat.
/// `app/review` draws what is in it.
pub fn field(state: AppState) -> impl IntoElement {
    let heat = Heat::cold();
    revision_heat().set(DockedHeat(heat.clone()));

    bind_keys(&state, heat.clone());
    bind_busy_escape(&state);
    watch_heat(state.revision_hunks, state.revision_decisions, heat);

    let done_key_state = state.clone();
    view()
        .test_id("revision-field")
        .w_full()
        .h(move || px(field_height()))
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .flex_col()
        .child(slot_with("revision", |place| {
            place.w_full().flex_col().flex_1().min_h(px(0.0))
        }))
        // Re-bind `Ctrl+Enter` only while a proposal can apply so this binding
        // outranks Review's earlier binding; stays out of flex flow.
        .child(when(
            move || state.revision_done_applies(),
            move || {
                let state = done_key_state.clone();
                effect(move || room::bind_mod_enter(&state));
                view().absolute().pointer_events(PointerEvents::None)
            },
        ))
}

/// The heat of the mounted field's docked hunk.
#[derive(Clone, Default)]
pub(crate) struct DockedHeat(pub(crate) Heat);

pub(crate) fn revision_heat() -> Signal<DockedHeat> {
    global::<DockedHeat>()
}

fn field_height() -> f32 {
    (window().height.0 - tokens::TITLE_ROW_H).max(0.0)
}

/// Bind `A`/`R`/`J`/`K`/`Mod+Z` while a proposal is visible and no consent
/// card is modal. Input-focused text editors still win `Mod+Z`.
fn bind_keys(state: &AppState, heat: Heat) {
    let state = state.clone();
    effect(move || {
        if state.revision_hunks.get().is_empty() || state.consent_open() {
            return;
        }
        let keys = state.clone();
        let accept = heat.clone();
        on_key("a", move |_| decide(&keys, &accept, true));
        let keys = state.clone();
        let reject = heat.clone();
        on_key("r", move |_| decide(&keys, &reject, false));
        let keys = state.clone();
        on_key("j", move |_| keys.revision_move_by(1));
        let keys = state.clone();
        on_key("k", move |_| keys.revision_move_by(-1));
        let keys = state.clone();
        on_key("mod+z", move |_| {
            keys.revision_undo();
        });
    });
}

/// `Esc` cancels a Revision in flight, wherever the focus is.
fn bind_busy_escape(state: &AppState) {
    let state = state.clone();
    effect(move || {
        if !state.revision_busy() {
            return;
        }
        let keys = state.clone();
        on_key_with(
            "escape",
            KeyOptions {
                when: When::Always,
                ..KeyOptions::default()
            },
            move |_| {
                room::escape(&keys);
            },
        );
    });
}

pub(crate) fn decide(state: &AppState, heat: &Heat, accepted: bool) {
    if state.revision_decide(accepted) {
        heat.extinguish();
    }
}

/// Pin heat on the docked undecided hunk and extinguish it once decided.
fn watch_heat(hunks: Signal<Vec<RevisionHunkView>>, now: Signal<RevisionDecisions>, heat: Heat) {
    let last = std::rc::Rc::new(std::cell::Cell::new((usize::MAX, usize::MAX)));
    effect(move || {
        let key = hunks.with(|hunks| {
            now.with(|now| {
                (
                    now.current(hunks).unwrap_or(usize::MAX),
                    now.counts(hunks).0,
                    now.undecided(hunks),
                )
            })
        });
        let (current, decided, hot) = key;
        let previous = last.replace((current, decided));
        if !hot {
            heat.extinguish();
            return;
        }
        if previous == (current, decided) {
            return;
        }
        heat.ignite_hold();
    });
}
