//! Owner lane: revision.
//!
//! The field during an approved revision: the proposed hunks (one docked in
//! the reading position with old text struck cold and new text a hot proposal,
//! the others as single ember lines) and the decision row (`Accept` / `Reject`
//! on `A` / `R`, one pip per hunk, `Undo` on `Mod+Z`, `Copy`, and `Done` on
//! `Ctrl+Enter`).
//!
//! Contract: [`AppState::revision_field_open`] says the field belongs to the
//! revision; [`field`] draws it; [`column_decorations`] draws the matching
//! cold-struck ranges in the source column for `ui::document`. Every document
//! mutation goes through `AppState`'s ledger; this surface never saves.

use mt_core::settings::Language;
use nsh_base::editor::EditorDecoration;
use nsh_core::{PropertyValue, StyleKey, TextDecoration, element::Style, keymap::When, prelude::*};

use crate::{
    i18n::{self, Key},
    state::{AppState, RevisionDecisions, RevisionHunkView, Tab},
    ui::{
        glow,
        motion::Heat,
        prims, review, room, titlebar,
        tokens::{self, SPACE_3},
    },
};

mod copy;
mod footer;
mod proposal;

use copy::S;
use footer::decisions;
use proposal::rows;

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

/// The revision field.
pub fn field(state: AppState, language: Language) -> impl IntoElement {
    let hunks = state.revision_hunks;
    let status = state.revision_status;
    let busy_state = state.clone();
    let now = state.revision_decisions;
    let heat = Heat::cold();

    bind_keys(&state, heat.clone());
    bind_busy_escape(&state);
    watch_heat(hunks, now, heat.clone());

    let stale_state = state.clone();
    let stale_action = state.clone();
    let done_key_state = state.clone();
    let done_key_gate = state.clone();
    let outcome_state = state.clone();
    let rows_state = state.clone();
    let decisions_state = state.clone();
    let cancel_state = state.clone();

    view()
        .test_id("revision-field")
        .w_full()
        .h(move || px(field_height()))
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .flex_col()
        .gap(px(SPACE_3))
        .child(when(
            move || {
                !stale_state.revision_hunks.with(|hunks| hunks.is_empty())
                    && stale_state.revision_is_stale()
            },
            move || {
                let state = stale_action.clone();
                view()
                    .test_id("revision-stale")
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(SPACE_3))
                    .child(prims::ink(S::OtherDocument.text(language)))
                    .child(prims::primary_action(
                        "revision-review-again",
                        S::ReviewAgain.text(language),
                        move || state.start_review(),
                    ))
            },
        ))
        .child(when(
            move || status.get().is_some(),
            move || outcome(outcome_state.clone(), language),
        ))
        .child(when(
            move || busy_state.revision_busy(),
            move || {
                let state = cancel_state.clone();
                view()
                    .test_id("revision-busy")
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(SPACE_3))
                    .child(prims::rest(i18n::t(language, Key::Revising)))
                    .child(prims::quiet_action(
                        "revision-cancel",
                        i18n::t(language, Key::Cancel),
                        move || {
                            review::cancel_active_revision(&state);
                            state.focus_editor();
                        },
                    ))
                    .child(prims::kbd("Esc"))
            },
        ))
        .child(when(
            move || hunks.with(|hunks| !hunks.is_empty()),
            move || rows(rows_state.clone(), language, hunks, now, heat.clone()),
        ))
        .child(when(
            move || hunks.with(|hunks| !hunks.is_empty()),
            move || decisions(decisions_state.clone(), language, hunks, now),
        ))
        .child(when(
            move || hunks.with(|hunks| !hunks.is_empty()),
            move || footer::key_hints(language),
        ))
        // Re-bind `Ctrl+Enter` only while a proposal can apply so this binding
        // outranks Review's earlier binding; stays out of flex flow.
        .child(when(
            move || done_key_gate.revision_done_applies(),
            move || {
                let state = done_key_state.clone();
                effect(move || titlebar::bind_mod_enter(&state));
                view().absolute().pointer_events(PointerEvents::None)
            },
        ))
}

fn field_height() -> f32 {
    (window().height.0 - tokens::TITLE_ROW_H).max(0.0)
}

fn outcome(state: AppState, language: Language) -> impl IntoElement {
    let status_state = state.clone();
    let condition_state = state.clone();
    let close_state = state.clone();
    let discarded = state.revision_not_applied;
    let error = state.revision_status_error;
    view()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(SPACE_3))
        .child(
            prims::rest(move || status_state.revision_status.get().unwrap_or_default()).text_color(
                move || {
                    if error.get() {
                        tokens::palette().danger
                    } else {
                        tokens::palette().ink_rest
                    }
                },
            ),
        )
        .child(when(
            move || discarded.get() > 0,
            move || {
                tokens::mono_count(prims::faint(move || {
                    S::NotApplied(discarded.get()).text(language)
                }))
            },
        ))
        .child(when(
            move || {
                condition_state
                    .revision_hunks
                    .with(|hunks| hunks.is_empty())
            },
            move || {
                let state = close_state.clone();
                prims::quiet_action("revision-dismiss", S::Dismiss.text(language), move || {
                    dismiss(&state);
                    state.focus_editor();
                })
            },
        ))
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

pub(super) fn decide(state: &AppState, heat: &Heat, accepted: bool) {
    if state.revision_decide(accepted) {
        heat.extinguish();
    }
}

/// Consume the outcome text so a repeated identical failure opens the field again.
fn dismiss(state: &AppState) {
    state.revision_status.set(None);
    state.revision_not_applied.set(0);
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

#[cfg(test)]
mod tests;
