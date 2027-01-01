//! Owner lane: settings.
//!
//! Full-room Settings surface under the title row (the shell keeps the room
//! mounted beneath it). The page is TSX (`app/settings/`); Rust keeps its
//! Escape binding and the credential field, whose text never reaches JS.
//!
//! Contract: [`is_open`] reports whether Settings owns the room; [`page`]
//! places it.

use mt_core::settings::Language;
use nsh_base::input;
use nsh_core::{Color, keymap::When, prelude::*};

use crate::{
    host::{self, slot_with},
    i18n::{self, Key},
    state::AppState,
    ui::{
        notices, prims, room,
        tokens::{FONT_INPUT, HAIRLINE, MEASURE_NARROW, SPACE_1, SPACE_5, TYPE_UI},
    },
};

/// Field box height: text line, hairline rule, and clearance.
pub(crate) const FIELD_BOX_H: f32 = SPACE_5 / 2.0;

/// Whether the settings page is up.
pub fn is_open(state: &AppState) -> bool {
    state.settings_open.get()
}

pub(crate) fn page(
    state: AppState,
    _language: Language,
    _presence: notices::StatusPresence,
) -> impl IntoElement {
    // External processes can mutate the OS keychain; re-read on every page mount.
    state.forget_credential_status();
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        },
        move |_| {
            room::escape(&state);
        },
    );
    view()
        .test_id("settings-page")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .flex_col()
        .child(slot_with("settings", |place| {
            place.flex_1().min_h(px(0.0)).w_full().flex_col()
        }))
}

/// The masked replacement-key input and its rule. A Rust component: the key's
/// plaintext stays on this side of the bridge.
#[component]
pub fn CredentialField() -> impl IntoElement {
    let state = host::state();
    let value_state = state.clone();
    let change_state = state.clone();
    let label_state = state.clone();
    let placeholder_state = state;
    let language = move |state: &AppState| state.settings.get().language;
    view()
        .max_w(px(MEASURE_NARROW))
        .flex_col()
        .h(px(FIELD_BOX_H))
        .pb(px(SPACE_1 - HAIRLINE))
        .child(
            input()
                .test_id("api-key")
                .label(move || SharedString::from(i18n::t(language(&label_state), Key::ApiKey)))
                .masked(true)
                .value(move || value_state.settings_credential.get())
                .placeholder(move || {
                    match language(&placeholder_state) {
                        Language::English => "Enter API key or token",
                        Language::Chinese => "输入 API 密钥或令牌",
                    }
                    .to_owned()
                })
                .font_family(FONT_INPUT)
                .text_size(px(TYPE_UI))
                .bg(Color::TRANSPARENT)
                .on_change(move |value: &str| {
                    change_state.settings_credential.set(value.to_owned());
                })
                .w_full(),
        )
        .child(prims::hairline())
}
