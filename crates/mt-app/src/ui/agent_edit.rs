//! Owner lane: inline agent edit.
//!
//! The docked field the local coding agent uses: the quick-action bar
//! (`Tighten`, `Rewrite`, `Translate`, a custom instruction, and the optional
//! enclosing-section toggle), the wait while the one-use authorized run is in
//! flight, and the single-span proposal with `Accept` / `Reject`.
//!
//! Contract: [`AppState::agent_edit_field_open`] claims the field; [`field`]
//! draws it; [`column_decorations`] strikes the removed range in the source
//! column using the ledger's coordinates (never a text search). Every document
//! mutation goes through `AppState`; this surface never saves.

use mt_core::agent_edit::AgentEditAction;
use mt_core::settings::Language;
use nsh_base::editor::EditorDecoration;
use nsh_core::{keymap::When, prelude::*};

use crate::{
    i18n::{self, Key},
    state::{AppState, Tab},
    ui::{
        glow,
        motion::Heat,
        prims, revision, room,
        tokens::{self, SPACE_2, SPACE_3, SPACE_5, TYPE_SOURCE, TYPE_SOURCE_LINE},
    },
};

mod copy;

use copy::S;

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

/// The inline agent field.
pub fn field(state: AppState, language: Language) -> impl IntoElement {
    let heat = Heat::cold();
    let shown = state.agent_edit_view;
    watch_heat(shown, heat.clone());
    bind_keys(&state, heat.clone());
    bind_escape(&state);

    let header_state = state.clone();
    let status_state = state.clone();
    let bar_state = state.clone();
    let bar_condition = state.clone();
    let busy_state = state.clone();
    let busy_condition = state.clone();
    let proposal_state = state.clone();
    let proposal_condition = state.clone();
    let hint_state = state.clone();
    view()
        .test_id("agent-edit-field")
        .w_full()
        .h(move || px(field_height()))
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .flex_col()
        .gap(px(SPACE_3))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(SPACE_3))
                .child(
                    text(i18n::t(language, Key::AgentEditTitle))
                        .font_family(tokens::FONT_MEDIUM)
                        .font_weight(tokens::WEIGHT_MEDIUM)
                        .text_size(px(tokens::TYPE_UI))
                        .line_height(px(tokens::TYPE_UI_LINE))
                        .text_color(move || tokens::palette().ink),
                )
                .child(view().flex_1())
                .child(prims::quiet_action(
                    "agent-edit-close",
                    i18n::t(language, Key::AgentEditClose),
                    move || header_state.dismiss_agent_edit(),
                )),
        )
        .child(when(
            move || {
                status_state
                    .agent_edit_status
                    .with(|status| status.is_some())
            },
            move || status(status_state.clone()),
        ))
        .child(when(
            move || {
                busy_condition.agent_edit_busy()
                    && busy_condition.agent_edit_active_view().is_none()
            },
            move || {
                let cancel_state = busy_state.clone();
                view()
                    .test_id("agent-edit-busy")
                    .flex_row()
                    .items_center()
                    .gap(px(SPACE_3))
                    .child(prims::rest(i18n::t(language, Key::AgentEditWaiting)))
                    .child(prims::quiet_action(
                        "agent-edit-cancel",
                        i18n::t(language, Key::Cancel),
                        move || {
                            cancel_state.cancel_active_agent_edit();
                            cancel_state.focus_editor();
                        },
                    ))
                    .child(prims::kbd("Esc"))
            },
        ))
        .child(when(
            move || {
                bar_condition.agent_edit_active_view().is_none() && !bar_condition.agent_edit_busy()
            },
            move || prompt_bar(bar_state.clone(), language),
        ))
        .child(when(
            move || proposal_condition.agent_edit_active_view().is_some(),
            move || proposal(proposal_state.clone(), language, heat.clone()),
        ))
        .child(when(
            move || hint_state.agent_edit_active_view().is_some(),
            move || {
                view()
                    .test_id("agent-edit-hints")
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(SPACE_2))
                    .child(prims::kbd("A"))
                    .child(
                        view()
                            .test_id("agent-edit-hint-accept")
                            .child(prims::faint(S::AcceptHint.text(language))),
                    )
                    .child(prims::kbd("R"))
                    .child(
                        view()
                            .test_id("agent-edit-hint-reject")
                            .child(prims::faint(S::RejectHint.text(language))),
                    )
                    .child(prims::kbd("Esc"))
                    .child(
                        view()
                            .test_id("agent-edit-hint-dismiss")
                            .child(prims::faint(S::DismissHint.text(language))),
                    )
            },
        ))
}

fn prompt_bar(state: AppState, language: Language) -> impl IntoElement {
    let instruction = state.agent_edit_instruction;
    let change_state = state.clone();
    let context = state.agent_edit_include_context;
    let context_state = state.clone();
    let run_state = state.clone();
    let tighten = state.clone();
    let rewrite = state.clone();
    let translate = state.clone();
    view()
        .test_id("agent-edit-bar")
        .flex_col()
        .gap(px(SPACE_2))
        .child(
            view()
                .test_id("agent-edit-actions")
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(SPACE_3))
                .child(prims::quiet_action(
                    "agent-edit-tighten",
                    i18n::t(language, Key::AgentEditTighten),
                    move || tighten.start_agent_edit(AgentEditAction::Tighten),
                ))
                .child(prims::quiet_action(
                    "agent-edit-rewrite",
                    i18n::t(language, Key::AgentEditRewrite),
                    move || rewrite.start_agent_edit(AgentEditAction::Rewrite),
                ))
                .child(prims::quiet_action(
                    "agent-edit-translate",
                    i18n::t(language, Key::AgentEditTranslate),
                    move || translate.start_agent_edit(AgentEditAction::Translate),
                ))
                .child(prims::quiet_action(
                    "agent-edit-context",
                    move || {
                        if context.get() {
                            S::IncludeOn.text(language).to_owned()
                        } else {
                            S::IncludeOff.text(language).to_owned()
                        }
                    },
                    move || {
                        context_state
                            .agent_edit_include_context
                            .update(|on| *on = !*on)
                    },
                )),
        )
        .child(prims::text_field(
            "agent-edit-instruction",
            i18n::t(language, Key::AgentEditInstruction),
            instruction,
            i18n::t(language, Key::AgentEditInstructionHint),
            move |text: &str| change_state.agent_edit_instruction.set(text.to_owned()),
            || {},
        ))
        .child(
            view()
                .test_id("agent-edit-run-row")
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(SPACE_2))
                .child(prims::primary_action(
                    "agent-edit-run",
                    i18n::t(language, Key::AgentEditRun).to_owned(),
                    move || run_state.start_agent_edit(AgentEditAction::Custom),
                ))
                .child(
                    view()
                        .test_id("agent-edit-scope-hint")
                        .child(prims::faint(S::ScopeHint.text(language))),
                ),
        )
}

fn proposal(state: AppState, language: Language, heat: Heat) -> AnyElement {
    let Some(shown) = state.agent_edit_active_view() else {
        return view().into_element();
    };
    let accept_state = state.clone();
    let reject_state = state.clone();
    let accept_heat = heat.clone();
    let reject_heat = heat.clone();
    let added = tokens::adaptive_color(|palette| palette.added);
    view()
        .test_id("agent-edit-proposal")
        .flex_col()
        .gap(px(SPACE_2))
        .child(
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
                                .label(S::Selected.text(language))
                                .w_full()
                                .flex_col()
                                .child(
                                    text(SharedString::from(shown.before))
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
                                .label(S::Proposed.text(language))
                                .w_full()
                                .flex_col()
                                .bg(move || tokens::palette().added_plate)
                                .child(
                                    text(SharedString::from(shown.after))
                                        .font_family(tokens::FONT_SOURCE)
                                        .text_size(px(TYPE_SOURCE))
                                        .line_height(px(TYPE_SOURCE_LINE))
                                        .text_color(move || tokens::palette().added)
                                        .bind_color(&heat.glyph(added, added, added)),
                                ),
                        ),
                )
                .child(prims::bloom(heat.clone(), 6.0)),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(SPACE_3))
                .child(prims::primary_action(
                    "agent-edit-accept",
                    i18n::t(language, Key::AgentEditAccept),
                    move || {
                        accept_state.accept_agent_edit();
                        accept_heat.extinguish();
                    },
                ))
                .child(prims::quiet_action(
                    "agent-edit-reject",
                    i18n::t(language, Key::AgentEditReject),
                    move || {
                        reject_state.reject_agent_edit();
                        reject_heat.extinguish();
                    },
                )),
        )
        .into_element()
}

fn status(state: AppState) -> impl IntoElement {
    let error = state.agent_edit_status_error;
    view()
        .test_id("agent-edit-status")
        .flex_row()
        .items_center()
        .w_full()
        .min_w(px(0.0))
        .child(
            prims::rest(
                state
                    .agent_edit_status
                    .with(|status| status.clone().unwrap_or_default()),
            )
            .flex_1()
            .min_w(px(0.0))
            .text_color(move || {
                if error.get() {
                    tokens::palette().danger
                } else {
                    tokens::palette().ink_rest
                }
            }),
        )
}

/// `A`/`R` while a proposal is visible and no consent card is modal.
fn bind_keys(state: &AppState, heat: Heat) {
    let state = state.clone();
    effect(move || {
        if state.agent_edit_active_view().is_none() || state.consent_open() {
            return;
        }
        let accept = state.clone();
        let accept_heat = heat.clone();
        on_key("a", move |_| {
            accept.accept_agent_edit();
            accept_heat.extinguish();
        });
        let reject = state.clone();
        let reject_heat = heat.clone();
        on_key("r", move |_| {
            reject.reject_agent_edit();
            reject_heat.extinguish();
        });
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

/// Ignite the proposal's heat once, when it first appears.
fn watch_heat(proposal: Signal<Option<crate::state::AgentEditView>>, heat: Heat) {
    let shown = std::rc::Rc::new(std::cell::Cell::new(false));
    effect(move || {
        let present = proposal.with(|view| view.is_some());
        if present == shown.replace(present) {
            return;
        }
        if present {
            heat.ignite_hold();
        } else {
            heat.extinguish();
        }
    });
}

fn field_height() -> f32 {
    (window().height.0 - tokens::TITLE_ROW_H - SPACE_5).max(0.0)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod wrap_tests;
