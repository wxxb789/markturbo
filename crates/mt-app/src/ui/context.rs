//! Owner lane: context.
//!
//! Effective Agent Context surface: ordered applied sources (global → repo root
//! → nested), non-applied instruction & skill inventories, profile assumptions,
//! and `Include in review` choices.
//!
//! Contract: [`AppState::context_field_open`] claims the docked field; [`field`]
//! draws it. Only outbound selection emits (`Palette::leaving` along each
//! included row's ordinal, path, and underline); everything else is ambient ink.

use std::path::PathBuf;

use mt_core::{
    Severity,
    agent_artifacts::{
        context::{ResolutionStatus, ResolvedContext, SourceOccurrence},
        instruction::Instruction,
        skill::Origin,
    },
    settings::Language,
};
use nsh_base::{button, checkbox};
use nsh_core::{
    Color,
    element::{AdaptiveColor, AnimatedNode, AnimatedValue, animated_value},
    keymap::When,
    prelude::*,
};

use crate::{
    i18n::{self, Key},
    state::{AppState, flow_copy},
    ui::{
        prims, room,
        tokens::{self, FONT_UI, SPACE_1, SPACE_2, SPACE_4, SPACE_5, TYPE_UI, TYPE_UI_LINE},
    },
};

mod copy;
mod inventory;
mod model;
mod sources;

use copy::{S, s};
use model::{DiagnosticRow, SourceRow, diagnostic_rows, source_rows};

pub fn field(state: AppState, language: Language) -> impl IntoElement {
    let escape_state = state.clone();
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        },
        move |_| {
            room::escape(&escape_state);
        },
    );
    let rows_state = state.clone();
    let refresh_state = state.clone();
    let close_state = state.clone();
    // Keyed by path rather than chain index so re-resolution never opens a
    // different file that moved into the same slot.
    let expanded = signal(None::<PathBuf>);
    let assumptions_open = signal(false);
    view()
        .test_id("context-field")
        .w_full()
        .h(move || px(field_height()))
        .flex_col()
        .pt(px(SPACE_5))
        .child(header(state.clone(), language))
        .child(
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.0))
                .flex_col()
                .gap(px(SPACE_4))
                .pt(px(SPACE_4))
                .child(busy_line(state.clone(), language))
                .child(error_line(state.clone()))
                .child(status_line(state.clone(), language))
                .child(diagnostics(state.clone(), language))
                .child(no_sources_line(state.clone(), language))
                .child(each(
                    move || source_rows(&rows_state, language),
                    |row: &SourceRow| row.key.clone(),
                    {
                        let state = state.clone();
                        move |row, _| sources::source_block(state.clone(), language, expanded, row)
                    },
                ))
                .child(inventory::instructions_section(state.clone(), language))
                .child(inventory::skills_section(state.clone(), language))
                .child(inventory::assumptions_section(
                    state.clone(),
                    language,
                    assumptions_open,
                ))
                .child(project_root_line(state.clone(), language)),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(SPACE_4))
                .pt(px(SPACE_4))
                .child(review_action(state.clone(), language))
                .child(prims::quiet_action(
                    "context-refresh",
                    i18n::t(language, Key::Refresh),
                    move || refresh_state.refresh_context(),
                ))
                .child(prims::quiet_action(
                    "context-close",
                    i18n::t(language, Key::Close),
                    move || {
                        close_state.close_context();
                        close_state.focus_editor();
                    },
                )),
        )
}

/// Height under the title row; required because nsh's React Native layout
/// defaults do not resolve percentage heights against an indefinite parent.
fn field_height() -> f32 {
    let insets = prims::caption_insets();
    (window().height.0 - tokens::TITLE_ROW_H.max(insets.top.0)).max(0.0)
}

fn header(state: AppState, language: Language) -> impl IntoElement {
    let caption_state = state.clone();
    let later_state = state;
    view()
        .flex_col()
        .flex_shrink_0()
        .gap(px(SPACE_1))
        .child(prims::ink(s(S::Context, language)))
        .child(when(
            move || source_count(&caption_state) > 0,
            move || prims::rest(s(S::OrderCaption, language)),
        ))
        .child(when(
            move || source_count(&later_state) > 1,
            move || prims::faint(s(S::LaterOverrides, language)),
        ))
}

fn source_count(state: &AppState) -> usize {
    state.context_resolved.with(|resolved| {
        resolved
            .as_ref()
            .map_or(0, |resolved| resolved.sources.len())
    })
}

fn busy_line(state: AppState, language: Language) -> impl IntoElement {
    when(
        move || state.context_busy(),
        move || prims::rest(i18n::t(language, Key::ResolvingInstructions)),
    )
}

fn error_line(state: AppState) -> impl IntoElement {
    let message_state = state.clone();
    when(
        move || state.context_error.get().is_some(),
        move || danger_text(move || message_state.context_error.get().unwrap_or_default()),
    )
}

fn status_line(state: AppState, language: Language) -> impl IntoElement {
    let condition_state = state.clone();
    when(
        move || {
            condition_state.context_resolved.with(|resolved| {
                resolved
                    .as_ref()
                    .is_some_and(|resolved| resolved.status != ResolutionStatus::Resolved)
            })
        },
        move || {
            let text_state = state.clone();
            prims::faint(move || {
                let status = text_state
                    .context_resolved
                    .with(|resolved| resolved.as_ref().map(|r| r.status));
                match status {
                    Some(ResolutionStatus::Partial) => s(S::StatusPartial, language).to_owned(),
                    Some(ResolutionStatus::InvalidInput) => {
                        s(S::StatusInvalid, language).to_owned()
                    }
                    Some(ResolutionStatus::InventoryOnly) => {
                        s(S::StatusInventory, language).to_owned()
                    }
                    _ => String::new(),
                }
            })
        },
    )
}

fn diagnostics(state: AppState, language: Language) -> impl IntoElement {
    let rows = computed(move || diagnostic_rows(&state, language));
    when(
        move || rows.with(|list| !list.is_empty()),
        move || {
            view().flex_col().gap(px(SPACE_2)).child(each(
                move || rows.get(),
                |row: &DiagnosticRow| row.key.clone(),
                move |row, _| {
                    let severity = row.get().severity;
                    text(move || row.get().message.clone())
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_UI))
                        .line_height(px(TYPE_UI_LINE))
                        .text_color(move || match severity {
                            Severity::Error => tokens::palette().danger,
                            Severity::Warning => tokens::palette().ink_rest,
                            Severity::Info => tokens::palette().ink_caption,
                        })
                },
            ))
        },
    )
}

fn no_sources_line(state: AppState, language: Language) -> impl IntoElement {
    when(
        move || {
            !state.context_busy()
                && state.context_error.with(Option::is_none)
                && state.context_resolved.with(|resolved| {
                    resolved.as_ref().is_some_and(|resolved| {
                        matches!(
                            resolved.status,
                            ResolutionStatus::Resolved | ResolutionStatus::Partial
                        ) && resolved.sources.is_empty()
                    })
                })
        },
        move || prims::faint(s(S::NoSources, language)),
    )
}

fn project_root_line(state: AppState, language: Language) -> impl IntoElement {
    let label_state = state.clone();
    when(
        move || {
            label_state.context_resolved.with(|resolved| {
                resolved
                    .as_ref()
                    .is_some_and(|resolved| resolved.project_root.is_some())
            })
        },
        move || {
            let state = state.clone();
            prims::faint(move || {
                let root = state.context_resolved.with(|resolved| {
                    resolved
                        .as_ref()
                        .and_then(|resolved| resolved.project_root.as_ref())
                        .map(|root| root.display().to_string().replace('\\', "/"))
                        .unwrap_or_default()
                });
                format!("{} \u{b7} {root}", s(S::ProjectRoot, language))
            })
        },
    )
}

fn review_action(state: AppState, language: Language) -> impl IntoElement {
    let count_state = state.clone();
    let selected_state = state.clone();
    let enabled_with_context = state.clone();
    let hint_state = state.clone();
    let enabled_plain = state;
    view()
        .flex_row()
        .items_center()
        .gap(px(SPACE_2))
        .min_w(px(0.0))
        .flex_shrink(1.0)
        .child(
            when(
                move || !count_state.context_selected.get().is_empty(),
                move || {
                    let press_state = selected_state.clone();
                    let enabled = enabled_with_context.clone();
                    prims::primary_action(
                        "context-review",
                        i18n::t(language, Key::ReviewWithContext),
                        move || press_state.review_with_context(),
                    )
                    .disabled(move || context_review_disabled(&enabled))
                    .disabled_style(|style| style.opacity(0.5))
                },
            )
            .otherwise({
                let press_state = enabled_plain;
                move || {
                    let press_state = press_state.clone();
                    let enabled = press_state.clone();
                    prims::primary_action(
                        "context-review",
                        i18n::t(language, Key::Review),
                        move || press_state.review_with_context(),
                    )
                    .disabled(move || context_review_disabled(&enabled))
                    .disabled_style(|style| style.opacity(0.5))
                }
            }),
        )
        .child(when(
            move || hint_state.review_busy_elsewhere(),
            move || {
                view()
                    .test_id("context-review-wait")
                    .flex_shrink(1.0)
                    .min_w(px(0.0))
                    .child(
                        prims::faint(move || flow_copy::S::ReviewWaitingElsewhere.text(language))
                            .truncate(),
                    )
            },
        ))
}

fn context_review_disabled(state: &AppState) -> bool {
    state.active.get().is_none() || state.review_busy_elsewhere()
}

fn danger_text(content: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(content)
        .font_family(FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .text_color(move || tokens::palette().danger)
}

#[cfg(test)]
mod tests;
