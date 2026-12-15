//! The room's own shortcuts: one table, one gate.
//!
//! Every entry runs only while no consent card is open — the card is modal,
//! so a shortcut must not act behind it (the keymap still consumes the key).

use nsh_core::prelude::*;

use crate::{
    state::{AppState, ClosedLayer},
    ui::{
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
const ROOM_KEYS: [RoomKey; 10] = [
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
