//! Owner lane: settings.
//!
//! Full-room Settings surface under the title row (the shell keeps the room
//! mounted beneath it). Nothing here emits light.
//!
//! Contract: [`is_open`] reports whether Settings owns the room; [`page`]
//! renders it; `cjk_font_section` is re-exported under `#[cfg(test)]` for
//! companion-font tests.
//! Stable `test_id`s: `api-key`, `usage-counters`, `usage-summary`,
//! `usage-retention`, `usage-details`.
//!
//! `shell_root` re-keys on language change, so labels read once; choices,
//! validation notes, usage counters and credential status stay signal-bound.

use mt_core::settings::{Language, SettingsData};
use nsh_core::{element::ScrollEvent, keymap::When, prelude::*};

use crate::{
    i18n::{self, Key},
    state::AppState,
    ui::{
        notices, prims, room,
        tokens::{
            self, COLUMN_GAP, FONT_INPUT, FONT_UI, HAIRLINE, MEASURE_NARROW, MEASURE_WIDE, RAIL_W,
            SETTINGS_HEADER_H, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_5, TYPE_PREVIEW,
            TYPE_PREVIEW_LINE, TYPE_UI, TYPE_UI_LINE, WEIGHT_MEDIUM,
        },
    },
};

mod copy;
mod endpoint;
mod preferences;

#[cfg(test)]
pub(crate) use preferences::cjk_font_section;

/// Field box height: text line, hairline rule, and clearance.
const FIELD_BOX_H: f32 = SPACE_5 / 2.0;
/// Reserved 2-line note slot so validation errors never shift rows below.
const NOTE_BOX_H: f32 = 2.0 * TYPE_UI_LINE;

/// Whether the settings page is up.
pub fn is_open(state: &AppState) -> bool {
    state.settings_open.get()
}

pub(crate) fn page(
    state: AppState,
    language: Language,
    presence: notices::StatusPresence,
) -> impl IntoElement {
    // External processes can mutate the OS keychain; re-read on every page mount.
    state.forget_credential_status();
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
    let close_state = state.clone();
    let scroll_state = state.clone();
    let scroll_offset = state.settings_scroll_offset.get();
    view()
        .test_id("settings-page")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .flex_col()
        .pl(px(RAIL_W + COLUMN_GAP))
        .pr(px(SPACE_5))
        .pt(px(SPACE_4))
        .pb(px(SPACE_4))
        .child(
            view()
                .test_id("settings-header")
                .w_full()
                .max_w(px(MEASURE_NARROW))
                .min_h(px(SETTINGS_HEADER_H))
                .flex_row()
                .items_center()
                .child(heading(i18n::t(language, Key::Settings)))
                .child(view().flex_1())
                .child(view().flex_row().items_center().gap(px(SPACE_3)).child(
                    prims::quiet_action(
                        "settings-close",
                        i18n::t(language, Key::Close),
                        move || close_state.close_settings(),
                    ),
                )),
        )
        .child(
            view()
                .w_full()
                .h(px(SPACE_3))
                .border_b(px(HAIRLINE))
                .border_b_color(move || tokens::palette().hairline),
        )
        .child(
            scroll()
                .test_id("settings-scroll")
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .flex_col()
                .pt(px(SPACE_3))
                .content_offset(point(Points(0.0), Points(scroll_offset)))
                .on_scroll(move |event: &ScrollEvent| {
                    scroll_state.settings_scroll_offset.set(event.offset.y.0);
                })
                .child(content(state.clone(), language)),
        )
        .child(notice_line(state.clone()))
        .child(notices::status_line_at(
            state,
            language,
            presence,
            crate::state::StatusSurface::Settings,
        ))
}

fn heading(content: &'static str) -> impl IntoElement {
    text(content)
        .font_family(FONT_UI)
        .font_weight(WEIGHT_MEDIUM)
        .text_size(px(TYPE_PREVIEW))
        .line_height(px(TYPE_PREVIEW_LINE))
        .text_color(move || tokens::palette().ink)
}

/// Reserved slot above the status line so appearing notices never shrink scroll height.
fn notice_line(state: AppState) -> impl IntoElement {
    let condition_state = state.clone();
    let text_state = state.clone();
    let color_state = state;
    view()
        .test_id("settings-notice")
        .min_h(px(SPACE_3 + TYPE_UI_LINE))
        .child(when(
            move || !condition_state.settings_notice.get().is_empty(),
            move || {
                view()
                    .pt(px(SPACE_3))
                    .child(
                        text(move || text_state.settings_notice.get())
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_UI))
                            .line_height(px(TYPE_UI_LINE))
                            .text_color(move || {
                                if color_state.settings_notice_error.get() {
                                    tokens::palette().danger
                                } else {
                                    tokens::palette().ink_rest
                                }
                            }),
                    )
                    .into_element()
            },
        ))
}

fn content(state: AppState, language: Language) -> impl IntoElement {
    view()
        .test_id("settings-content")
        .w_full()
        .max_w(px(MEASURE_WIDE))
        .flex_col()
        .gap(px(SPACE_4))
        .child(endpoint::endpoint_section(state.clone(), language))
        .child(endpoint::credential_section(state.clone(), language))
        .child(preferences::translation_section(state.clone(), language))
        .child(choice_row(
            "settings-language",
            i18n::t(language, Key::Language_),
            &[
                ("settings-language-english", "English", Language::English),
                (
                    "settings-language-chinese",
                    "\u{7b80}\u{4f53}\u{4e2d}\u{6587}",
                    Language::Chinese,
                ),
            ],
            |settings: &SettingsData| settings.language,
            state.clone(),
            |state, value| state.set_language(value),
        ))
        .child(preferences::theme_row(state.clone(), language))
        .child(preferences::cjk_font_section(
            state.companion_font.clone(),
            language,
        ))
        .child(preferences::usage_section(state, language))
}

fn section(label: &'static str, rows: impl IntoElement) -> impl IntoElement {
    view()
        .flex_col()
        .gap(px(SPACE_3))
        .child(prims::rest(label).h(px(prims::UI_TEXT_BOX_H)))
        .child(rows)
}

/// Pinned-height labelled input + 2-line note slot to preserve the 4px vertical rhythm.
fn field_row(
    label: &'static str,
    field: impl IntoElement,
    note: impl IntoElement,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap(px(SPACE_2))
        .child(prims::rest(label).h(px(prims::UI_TEXT_BOX_H)))
        .child(
            view()
                .max_w(px(MEASURE_NARROW))
                .h(px(FIELD_BOX_H))
                .child(field),
        )
        .child(
            view()
                .max_w(px(MEASURE_NARROW))
                .h(px(NOTE_BOX_H))
                .child(note),
        )
}

/// Mutually exclusive choice row; every choice remains a focusable control so
/// keyboard selection keeps focus, and `.flex_wrap()` avoids overflow at 720×480.
fn choice_row<T: Copy + PartialEq + 'static>(
    test_id: &'static str,
    label: &'static str,
    choices: &[(&'static str, &'static str, T)],
    read: fn(&SettingsData) -> T,
    state: AppState,
    set: fn(&AppState, T),
) -> impl IntoElement {
    let mut row = view()
        .test_id(test_id)
        .role(AccessibilityRole::Radiogroup)
        .optional_label(Some(SharedString::from(label)))
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(SPACE_3));
    if !label.is_empty() {
        row = row.child(prims::rest(label));
    }
    for (id, name, value) in choices {
        let id = *id;
        let name = *name;
        let value = *value;
        let current_state = state.clone();
        let press_state = state.clone();
        row = row.child(prims::action(
            id,
            name,
            prims::ActionTone::Quiet,
            prims::ActionOptions {
                chosen: Some(
                    (move || read(&current_state.settings.get()) == value).into_reactive(),
                ),
                line_height: Some(prims::UI_TEXT_BOX_H),
                ..Default::default()
            },
            move || {
                if read(&press_state.settings.get()) != value {
                    set(&press_state, value);
                }
            },
        ));
    }
    row
}

#[cfg(test)]
mod tests;
