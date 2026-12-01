//! The room's Escape layers: one top-first table, one helper.

use super::*;

/// Where the keyboard goes when a layer closes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LayerFocus {
    /// The layer's own close decides.
    Own,
    /// The editor takes the keyboard back.
    Editor,
}

/// One Escape layer: whether it is up, what Escape does (returning whether it
/// closed the layer — a refusal lets a lower layer take the key), and where
/// the keyboard goes when it closes.
struct Layer {
    up: fn(&AppState) -> bool,
    escape: fn(&AppState) -> bool,
    focus: LayerFocus,
}

/// The layers, top first. Every Escape binding calls
/// [`AppState::escape_top_layer`], so which layer closes never depends on
/// which binding the keymap offered the key to.
const LAYERS: [Layer; 12] = [
    Layer {
        up: |state| state.title_menu_open.get(),
        escape: |state| {
            state.close_title_menu();
            true
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.guard.get().is_some(),
        escape: |state| {
            state.guard_cancel();
            true
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.pending_consent_kind().is_some(),
        escape: |state| match state.pending_consent_kind() {
            Some(RequestKind::Review) => {
                state.cancel_review();
                true
            }
            Some(RequestKind::Revision) => {
                crate::ui::review::cancel_revision(state);
                true
            }
            Some(RequestKind::Translation) => {
                state.cancel_translation();
                true
            }
            None => false,
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.palette_open.get(),
        escape: |state| {
            state.close_palette();
            true
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.sidebar_overlay.get(),
        escape: |state| {
            state.sidebar_overlay.set(false);
            true
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.settings_open.get(),
        escape: |state| {
            state.close_settings();
            true
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.review_busy(),
        escape: |state| {
            crate::ui::review::mark_wait_cancelled();
            state.cancel_review_in_flight();
            true
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.revision_busy(),
        escape: |state| {
            crate::ui::review::cancel_active_revision(state);
            true
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.translation_busy(),
        escape: |state| state.cancel_translation_in_flight(),
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.compare_is_open(),
        escape: |state| {
            state.close_compare();
            true
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.context_open.get(),
        escape: |state| {
            state.close_context();
            true
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.surface() == FieldSurface::Review,
        escape: |state| {
            state.close_review();
            true
        },
        focus: LayerFocus::Editor,
    },
];

impl AppState {
    /// Escape closes at most one layer, in the contract's fixed order — the
    /// title menu, the guard or consent card, the palette, sidebar, Settings, a
    /// request in flight, the disk comparison, the Agent Context field, the
    /// Review field. Every Escape binding runs this, so which layer closes
    /// never depends on which binding the keymap offered the key to. Returns
    /// whether one closed.
    pub fn escape_top_layer(&self) -> bool {
        for spec in &LAYERS {
            if !(spec.up)(self) {
                continue;
            }
            if (spec.escape)(self) {
                if spec.focus == LayerFocus::Editor {
                    self.focus_editor();
                }
                return true;
            }
        }
        false
    }
}
