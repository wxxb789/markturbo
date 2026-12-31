//! The room's own shortcuts: one table, one gate.
//!
//! Every entry runs only while no consent card is open — the card is modal,
//! so a shortcut must not act behind it (the keymap still consumes the key).

use nsh_core::{
    element::KeyOptions,
    keymap::{OverFocused, When},
    prelude::*,
};

use crate::{
    state::{AppState, ClosedLayer, View as DocumentView},
    ui::{
        notices,
        rail::{Palette, PaletteMode},
        review,
        tokens::Layout,
        welcome,
    },
};

/// One room shortcut: the key, what it runs, and whether the Settings page
/// (which covers the rail) leaves it bound.
struct RoomKey {
    key: &'static str,
    action: fn(&AppState, &RoomKeys),
    /// The page keeps the shortcut: the document commands work while the
    /// rail — and with it the palette and the tab strip — is covered.
    in_settings: bool,
}

/// What the room's shortcuts act on besides the state: the palette's signals
/// (the rail owns the palette) and the shell's breakpoint.
#[derive(Clone, Copy)]
pub(super) struct RoomKeys {
    palette: Palette,
    layout: Memo<Layout>,
}

impl RoomKeys {
    pub(super) fn new(palette: Palette, layout: Memo<Layout>) -> Self {
        Self { palette, layout }
    }
}

/// The room's own keys, one table. None of them is a text input's key, so
/// they fire from the editor too.
const ROOM_KEYS: [RoomKey; 11] = [
    RoomKey {
        key: "mod+o",
        action: |state, _| welcome::choose_folder(state.clone()),
        in_settings: true,
    },
    RoomKey {
        key: "mod+n",
        action: |state, _| state.new_document(),
        in_settings: true,
    },
    RoomKey {
        key: "mod+s",
        action: |state, _| state.save_active(),
        in_settings: true,
    },
    RoomKey {
        key: "shift+mod+s",
        action: |state, _| state.save_as_active(),
        in_settings: true,
    },
    RoomKey {
        key: "mod+,",
        action: |state, _| state.toggle_settings(),
        in_settings: true,
    },
    RoomKey {
        key: "mod+p",
        action: |_, keys| keys.palette.show(PaletteMode::Files, String::new()),
        in_settings: false,
    },
    RoomKey {
        key: "shift+mod+f",
        action: |state, keys| {
            keys.palette
                .show(PaletteMode::Search, state.search_query.get())
        },
        in_settings: false,
    },
    RoomKey {
        key: "mod+w",
        action: |state, _| {
            if let Some(tab) = state.active_tab() {
                state.request_close_tab(tab.id);
            }
        },
        in_settings: false,
    },
    RoomKey {
        key: "mod+b",
        action: |state, keys| {
            if state.fullscreen_reading.get_untracked() {
                return;
            }
            let narrow = keys.layout.get_untracked().field_overlays();
            state.toggle_sidebar(narrow);
            let open = if narrow {
                state.sidebar_overlay
            } else {
                state.sidebar_open
            };
            if narrow && !open.get_untracked() {
                state.focus_editor();
            }
        },
        in_settings: false,
    },
    RoomKey {
        key: "shift+mod+r",
        action: |state, _| state.toggle_fullscreen_reading(),
        in_settings: false,
    },
    RoomKey {
        key: "shift+mod+e",
        action: |state, _| state.open_agent_edit(),
        in_settings: false,
    },
];

/// Bind every entry of the table behind the one gate: the consent card is
/// modal, and the Settings page takes the shortcuts the rail carried.
pub(super) fn bind_room_keys(state: &AppState, keys: RoomKeys) {
    for entry in ROOM_KEYS {
        let state = state.clone();
        on_key(entry.key, move |_| {
            if state.consent_open() || (state.settings_open.get() && !entry.in_settings) {
                return;
            }
            (entry.action)(&state, &keys);
        });
    }
}

/// Undo and redo while the source editor has the keyboard.
///
/// `nsh`'s `Editor` binds `Mod+Z` itself and keeps the history inside its
/// mounted component, so a tab switch would lose it. These bindings are
/// mounted only while the source editor is focused, and they are the ones
/// that may come after the focused component's (`OverFocused::Always`), so
/// `Mod+Z` walks the tab's own `undo_active` history and the
/// editor's private stack never runs a second undo. A focused native text
/// input elsewhere keeps its own keys: the bindings drop with the editor's
/// focus.
pub(super) fn bind_editor_history(state: &AppState) {
    let state = state.clone();
    effect(move || {
        if !state.source_editor_focused.get() {
            return;
        }
        let undo_state = state.clone();
        on_key_with("mod+z", editor_history_key(), move |_| {
            if undo_state.consent_open() || undo_state.settings_open.get_untracked() {
                return;
            }
            // A live Revision decides first; when the ledger refuses (an edit
            // touched the hunk), the tab's own history takes the key instead of
            // stranding undo behind a decision it cannot take back.
            if !undo_state.revision_undo_owns_key() || !undo_state.revision_undo() {
                undo_state.undo_active();
            }
        });
        for key in ["shift+mod+z", "mod+y"] {
            let redo_state = state.clone();
            on_key_with(key, editor_history_key(), move |_| {
                if !redo_state.consent_open() && !redo_state.settings_open.get_untracked() {
                    redo_state.redo_active();
                }
            });
        }
    });
}

/// The options every editor-history binding uses: it fires in a text input
/// and comes after the focused component's own bindings of its keystroke.
fn editor_history_key() -> KeyOptions {
    KeyOptions {
        when: When::Always,
        over_focused: OverFocused::Always,
        ..KeyOptions::default()
    }
}

/// The title row's shortcuts: `Ctrl+Enter`, `Mod+E` and `Escape`.
pub(super) fn bind_title_keys(state: &AppState) {
    let review_state = state.clone();
    effect(move || bind_mod_enter(&review_state));
    let cycle_state = state.clone();
    on_key("mod+e", move |_: &str| cycle_view(&cycle_state));

    // Escape cancels an in-flight Translation unless consent or a higher layer owns it.
    let translation_state = state.clone();
    effect(move || {
        if !translation_state.translation_busy() || translation_state.consent_open() {
            return;
        }
        let keys_state = translation_state.clone();
        on_key_with(
            "escape",
            KeyOptions {
                when: When::Always,
                ..KeyOptions::default()
            },
            move |_| {
                escape(&keys_state);
            },
        );
    });

    let escape_state = state.clone();
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            pass_through: true,
            ..KeyOptions::default()
        },
        move |_: &str| {
            escape(&escape_state);
        },
    );
}

/// Binds `Ctrl+Enter` (`mod+enter`; plus `ctrl+enter` on Apple keyboards) to
/// [`mod_enter`]. Call inside an effect so bindings drop while a consent card
/// is open and owns raw `KeyDown`/`KeyUp` hold events.
pub(super) fn bind_mod_enter(state: &AppState) {
    if state.consent_open() {
        return;
    }
    let keys: &[&str] = if apple_keys() {
        &["mod+enter", "ctrl+enter"]
    } else {
        &["mod+enter"]
    };
    for keystroke in keys {
        let state = state.clone();
        on_key_with(
            keystroke,
            KeyOptions {
                when: When::Always,
                ..KeyOptions::default()
            },
            move |_: &str| mod_enter(&state),
        );
    }
}

fn mod_enter(state: &AppState) {
    if state.consent_open() {
        return;
    }
    if state.revision_done_applies() {
        state.revision_done();
        return;
    }
    if state.active.get().is_some()
        && state.revision_hunks.get().is_empty()
        && !notices::guard_is_open(state)
        && !state.review_busy()
        && !state.reopen_review()
    {
        state.start_review();
    }
}

pub(crate) fn cycle_view(state: &AppState) {
    if state.consent_open() {
        return;
    }
    if state.fullscreen_reading.get_untracked() {
        // One step out of reading and into the text, with the live preview.
        state.edit_from_reading();
        return;
    }
    let from_preview = state.active_view() == DocumentView::Preview;
    state.cycle_view();
    if from_preview && let Some(tab) = state.active_tab() {
        state.hand_off_reading_line(tab.id);
    }
    state.focus_editor();
}

/// Escape: the state's fixed-order stack closes at most one layer; the
/// Review field's own session finishes the close for the layers whose
/// display the state cannot name.
pub(super) fn escape(state: &AppState) -> bool {
    match state.escape_top_layer() {
        None => false,
        Some(ClosedLayer::RevisionConsent | ClosedLayer::RevisionRun) => {
            review::restore_showing_finding();
            true
        }
        Some(ClosedLayer::ReviewWait) => {
            review::mark_wait_cancelled();
            true
        }
        Some(_) => true,
    }
}
