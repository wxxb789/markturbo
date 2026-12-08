//! Non-applied instruction inventory, skills inventory, and profile assumptions.

use mt_core::settings::Language;
use nsh_base::button;
use nsh_core::{Color, prelude::*};

use crate::{
    i18n::{self, Key},
    state::AppState,
    ui::{
        prims,
        tokens::{self, FONT_UI, SPACE_1, SPACE_2, TYPE_UI, TYPE_UI_LINE},
    },
};

use super::{
    copy::{S, s},
    model::{InventoryRow, instruction_rows, skill_rows},
};

pub(super) fn instructions_section(state: AppState, language: Language) -> impl IntoElement {
    inventory_section(
        state,
        s(S::NotAppliedByCodex, language),
        instruction_rows,
        instruction_ink,
    )
}

pub(super) fn skills_section(state: AppState, language: Language) -> impl IntoElement {
    inventory_section(
        state,
        i18n::t(language, Key::SectionSkills),
        skill_rows,
        skill_ink,
    )
}

fn inventory_section(
    state: AppState,
    label: &'static str,
    rows: fn(&AppState) -> Vec<InventoryRow>,
    ink: fn() -> Color,
) -> impl IntoElement {
    let items = computed({
        let state = state.clone();
        move || rows(&state)
    });
    when(
        move || items.with(|list| !list.is_empty()),
        move || {
            let section_state = state.clone();
            view()
                .flex_col()
                .gap(px(SPACE_2))
                .child(section_label(label, move || {
                    items.with(|list| list.len().to_string())
                }))
                .child(each(
                    move || items.get(),
                    |row: &InventoryRow| row.key.clone(),
                    move |row, _| inventory_row(section_state.clone(), row, ink),
                ))
        },
    )
}

pub(super) fn assumptions_section(
    state: AppState,
    language: Language,
    open: Signal<bool>,
) -> impl IntoElement {
    let condition_state = state.clone();
    let rows_state = state;
    when(
        move || {
            condition_state.context_resolved.with(|resolved| {
                resolved
                    .as_ref()
                    .is_some_and(|resolved| !resolved.assumptions.is_empty())
            })
        },
        move || {
            let rows_state = rows_state.clone();
            let toggle = open;
            view()
                .flex_col()
                .gap(px(SPACE_2))
                .child(prims::quiet_action(
                    "context-profile-details",
                    s(S::ProfileRules, language),
                    move || toggle.update(|open| *open = !*open),
                ))
                .child(when(
                    move || toggle.get(),
                    move || {
                        let rows_state = rows_state.clone();
                        view().flex_col().gap(px(SPACE_2)).child(each(
                            move || {
                                rows_state.context_resolved.with(|resolved| {
                                    resolved
                                        .as_ref()
                                        .map(|resolved| resolved.assumptions.clone())
                                        .unwrap_or_default()
                                })
                            },
                            |assumption: &String| assumption.clone(),
                            move |assumption: ReadSignal<String>, _| {
                                prims::faint(move || {
                                    format!(
                                        "{}: {}",
                                        i18n::t(language, Key::Assumption),
                                        assumption.get()
                                    )
                                })
                            },
                        ))
                    },
                ))
        },
    )
}

fn instruction_ink() -> Color {
    tokens::palette().afterimage_ink
}

fn skill_ink() -> Color {
    tokens::palette().ink_rest
}

fn inventory_row(
    state: AppState,
    row: ReadSignal<InventoryRow>,
    ink: fn() -> Color,
) -> impl IntoElement {
    let path = row.get_untracked().path.clone();
    let id = row.get_untracked().id.clone();
    let label = move || row.get().label.clone();
    let origin = move || row.get().origin.clone();
    let name = move || {
        SharedString::from(format!(
            "{} \u{b7} {}",
            row.get_untracked().label,
            row.get_untracked().origin
        ))
    };
    view()
        .test_id(&id)
        .flex_row()
        .items_center()
        .gap(px(SPACE_2))
        .child(
            prims::press_feedback(
                button()
                    .accessibility_label(name)
                    .px(px(0.0))
                    .py(px(SPACE_1))
                    .bg(Color::TRANSPARENT)
                    .rounded(px(0.0))
                    .cursor_pointer()
                    .hover(|style| style.text_color(|| tokens::palette().ink).underline())
                    .focus_visible(|style| style.text_color(|| tokens::palette().ink).underline())
                    .on_press(move || state.open_file(path.clone())),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(SPACE_2))
                    .child(
                        text(label)
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_UI))
                            .line_height(px(TYPE_UI_LINE))
                            .text_color(ink),
                    )
                    .child(
                        text(origin)
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_UI))
                            .line_height(px(TYPE_UI_LINE))
                            .text_color(move || tokens::palette().ink_caption),
                    ),
            ),
        )
}

fn section_label(label: &'static str, count: impl Fn() -> String + 'static) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(SPACE_2))
        .child(
            text(label)
                .font_family(FONT_UI)
                .text_size(px(TYPE_UI))
                .line_height(px(TYPE_UI_LINE))
                .text_color(move || tokens::palette().ink_rest),
        )
        .child(
            text(move || format!("({})", count()))
                .font_family(FONT_UI)
                .text_size(px(TYPE_UI))
                .line_height(px(TYPE_UI_LINE))
                .text_color(move || tokens::palette().ink_caption),
        )
}
