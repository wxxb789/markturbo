//! Owner lane: inline agent edit.
//!
//! `app/agent_edit` draws the docked field; this holds what stays native: its
//! key bindings, the proposal's text, and [`column_decorations`], which strikes
//! the removed range in the source column using the ledger's coordinates (never
//! a text search). Every document mutation goes through `AppState`; this
//! surface never saves.

use nsh_base::editor::EditorDecoration;
use nsh_core::{keymap::When, prelude::*};

use crate::{
    state::{AppState, Tab},
    ui::{
        glow,
        motion::Heat,
        prims, revision, room,
        tokens::{self, SPACE_2, TYPE_SOURCE, TYPE_SOURCE_LINE},
    },
};

mod copy;

pub(crate) use copy::S;

const PROPOSAL_MAX_H: f32 = 320.0;

/// Column marks for `tab`: the proposal's removed range is struck cold at its
/// ledger coordinates while it is undecided. Reads signals only.
pub fn column_decorations(state: &AppState, tab: &Tab) -> Vec<EditorDecoration> {
    let Some((start, end)) = state.agent_edit_removed_range(tab.id) else {
        return Vec::new();
    };
    let style = revision::removed_style();
    tab.text.with(|text| {
        let decoration = glow::positions(text, start, end).map(|range| {
            let mut decoration = EditorDecoration::default();
            decoration.range = range;
            decoration.style = Some(style.clone());
            decoration
        });
        decoration.into_iter().collect()
    })
}

/// The inline agent field: its keys, around what `app/agent_edit` draws.
pub fn field(state: AppState) -> impl IntoElement {
    bind_keys(&state);
    bind_escape(&state);
    crate::host::slot("agent-edit")
}

pub(crate) fn accept(state: &AppState) {
    state.accept_agent_edit();
    extinguished().update(|count| count.0 += 1);
}

pub(crate) fn reject(state: &AppState) {
    state.reject_agent_edit();
    extinguished().update(|count| count.0 += 1);
}

/// Counts the decisions, each of which cools the shown proposal's glow.
#[derive(Clone, Copy, Default, PartialEq)]
struct Extinguished(u32);

fn extinguished() -> Signal<Extinguished> {
    global::<Extinguished>()
}

/// The shown proposal's two texts. They stay native, so no document text
/// enters the JS heap.
#[component]
pub fn AgentEditDiff() -> impl IntoElement {
    let state = crate::host::state();
    let shown = computed({
        let state = state.clone();
        move || {
            state
                .agent_edit_active_view()
                .map(|view| (view.before, view.after))
        }
    });
    let before = move || {
        SharedString::from(
            shown
                .with(|view| view.as_ref().map(|view| view.0.clone()))
                .unwrap_or_default(),
        )
    };
    let after = move || {
        SharedString::from(
            shown
                .with(|view| view.as_ref().map(|view| view.1.clone()))
                .unwrap_or_default(),
        )
    };
    let heat = Heat::cold();
    heat.ignite_hold();
    let seen = extinguished().get_untracked();
    effect({
        let heat = heat.clone();
        move || {
            if extinguished().get() != seen {
                heat.extinguish();
            }
        }
    });
    let added = tokens::adaptive_color(|palette| palette.added);
    let before_state = state.clone();
    scroll()
        .test_id("agent-edit-diff")
        .max_h(px(PROPOSAL_MAX_H))
        .child(
            view()
                .w_full()
                .flex_col()
                .gap(px(SPACE_2))
                .child(
                    view()
                        .test_id("agent-edit-before")
                        .optional_label(move || {
                            let language = before_state.settings.get().language;
                            Some(SharedString::from(S::Selected.text(language)))
                        })
                        .w_full()
                        .flex_col()
                        .child(
                            text(before)
                                .font_family(tokens::FONT_SOURCE)
                                .text_size(px(TYPE_SOURCE))
                                .line_height(px(TYPE_SOURCE_LINE))
                                .text_color(move || tokens::palette().removed)
                                .line_through()
                                .underline()
                                .text_decoration_color(move || tokens::palette().removed)
                                .text_decoration_thickness(px(tokens::HAIRLINE)),
                        ),
                )
                .child(
                    view()
                        .test_id("agent-edit-after")
                        .optional_label(move || {
                            let language = state.settings.get().language;
                            Some(SharedString::from(S::Proposed.text(language)))
                        })
                        .w_full()
                        .flex_col()
                        .bg(move || tokens::palette().added_plate)
                        .child(
                            text(after)
                                .font_family(tokens::FONT_SOURCE)
                                .text_size(px(TYPE_SOURCE))
                                .line_height(px(TYPE_SOURCE_LINE))
                                .text_color(move || tokens::palette().added)
                                .bind_color(&heat.glyph(added, added, added)),
                        ),
                ),
        )
        .child(prims::bloom(heat, 6.0))
}

/// `A`/`R` while a proposal is visible and no consent card is modal.
fn bind_keys(state: &AppState) {
    let state = state.clone();
    effect(move || {
        if state.agent_edit_active_view().is_none() || state.consent_open() {
            return;
        }
        let accepted = state.clone();
        on_key("a", move |_| accept(&accepted));
        let rejected = state.clone();
        on_key("r", move |_| reject(&rejected));
    });
}

/// `Esc` runs the room's one fixed layer order whenever the inline field is
/// up: it cancels a preparation or run in flight, rejects a proposal, or
/// closes the bar, in that precedence.
fn bind_escape(state: &AppState) {
    let state = state.clone();
    effect(move || {
        if !state.agent_edit_field_open() {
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
