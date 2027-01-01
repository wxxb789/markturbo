//! Owner lane: context.
//!
//! Effective Agent Context surface: ordered applied sources (global → repo root
//! → nested), non-applied instruction & skill inventories, profile assumptions,
//! and `Include in review` choices. `app/context` draws it.
//!
//! Contract: [`AppState::context_field_open`] claims the docked field; [`field`]
//! places it. Only outbound selection emits (`Palette::leaving` along each
//! included row's ordinal, path, and underline); everything else is ambient ink.

mod copy;
mod model;

use mt_core::settings::Language;
use nsh_core::{keymap::When, prelude::*};

use crate::{
    state::AppState,
    ui::{
        prims, room,
        tokens::{self, SPACE_5},
    },
};

pub(crate) use copy::{S, hide_text_label, open_label, s, show_text_label};
pub(crate) use model::{diagnostic_rows, instruction_rows, skill_rows, source_rows};

pub fn field(state: AppState, _language: Language) -> impl IntoElement {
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
        .test_id("context-field")
        .w_full()
        .h(move || px(field_height()))
        .flex_col()
        .pt(px(SPACE_5))
        .child(crate::host::slot_with("context", |place| {
            place.w_full().flex_col().flex_1().min_h(px(0.0))
        }))
}

/// Height under the title row; required because nsh's React Native layout
/// defaults do not resolve percentage heights against an indefinite parent.
fn field_height() -> f32 {
    let insets = prims::caption_insets();
    (window().height.0 - tokens::TITLE_ROW_H.max(insets.top.0)).max(0.0)
}
