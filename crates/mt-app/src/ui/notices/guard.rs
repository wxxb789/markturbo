//! Destructive close, quit, reload, and overwrite confirmation card in the
//! shell's overlay layer. The card and its keys are Rust; what it says and its
//! controls are TSX (`app/guard/`).

use nsh_core::{
    element::{KeyOptions, on_key_with},
    keymap::When,
    prelude::*,
};

use mt_core::settings::Language;

use crate::{
    host::slot,
    state::AppState,
    ui::{
        room,
        tokens::{self, HAIRLINE, SPACE_5},
    },
};

/// The guard card's width: the consent card's widest, so its three controls
/// ([`tokens::CONSENT_BUTTON_W`] × 3 and the gaps) sit on one row inside the
/// padding.
const GUARD_CARD_W: f32 = tokens::CONSENT_CARD_MAX_W;

/// Whether the destructive close or quit guard is on screen.
pub fn guard_is_open(state: &AppState) -> bool {
    state.guard.get().is_some()
}

/// The destructive decision card, in the shell's overlay layer.
pub fn guard(state: AppState, _language: Language) -> impl IntoElement {
    let request = signal(state.guard.get_untracked());
    effect({
        let state = state.clone();
        move || {
            if let Some(open) = state.guard.get() {
                request.set(Some(open));
            }
        }
    });
    // The card is the layer's focus handle: a layer above it closing hands
    // the keyboard back here; the Cancel control takes it on the open.
    let card = element_ref();
    state.attach_guard_view(card);
    dynamic(move || request.get().map(|_| guard_card(state.clone(), card)))
}

fn guard_card(state: AppState, card: ElementRef) -> impl IntoElement {
    // The card owns its keys: the source editor gives up the focus.
    state.blur_source_editor();
    effect(move || {
        if guard_is_open(&state) {
            bind_guard_keys(&state);
        }
    });
    view()
        .test_id("guard-card")
        .focusable(true)
        .element_ref(&card)
        .w_full()
        .max_w(px(GUARD_CARD_W))
        .flex_col()
        .p(px(SPACE_5))
        .bg(move || tokens::palette().column_ground)
        .border(px(HAIRLINE))
        .border_color(move || tokens::palette().hairline)
        .child(slot("guard"))
}

fn bind_guard_keys(state: &AppState) {
    let escape = state.clone();
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        },
        move |_| {
            room::escape(&escape);
        },
    );
    for (key, activate) in [
        ("enter", true),
        ("shift+enter", false),
        ("space", false),
        ("shift+space", false),
    ] {
        let state = state.clone();
        on_key_with(
            key,
            KeyOptions {
                when: When::Always,
                // A pointer-opened guard can leave focus on a background button.
                for_focus: true,
                ..KeyOptions::default()
            },
            move |_| {
                if activate {
                    state.guard_activate();
                }
            },
        );
    }
    for (key, delta) in [
        ("left", -1isize),
        ("shift+tab", -1),
        ("right", 1),
        ("tab", 1),
    ] {
        let state = state.clone();
        on_key_with(
            key,
            KeyOptions {
                when: When::Always,
                ..KeyOptions::default()
            },
            move |_| state.guard_move(delta),
        );
    }
}
