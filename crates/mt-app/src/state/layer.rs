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

/// One Escape layer: whether it is up, what Escape does (returning the layer
/// it closed — a refusal lets a lower layer take the key), and where the
/// keyboard goes when it closes.
struct Layer {
    up: fn(&AppState) -> bool,
    escape: fn(&AppState) -> Option<ClosedLayer>,
    focus: LayerFocus,
}

/// The layer an Escape closed; the surfaces a layer holds close from this
/// answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClosedLayer {
    TitleMenu,
    Guard,
    ReviewConsent,
    RevisionConsent,
    TranslationConsent,
    AgentEditConsent,
    Palette,
    Sidebar,
    Settings,
    FullscreenReading,
    ReviewWait,
    RevisionRun,
    TranslationWait,
    AgentEditRun,
    Bilingual,
    Compare,
    Context,
    AgentEdit,
    Review,
}

/// The layers, top first. Every Escape binding calls
/// [`AppState::escape_top_layer`], so which layer closes never depends on
/// which binding the keymap offered the key to.
const LAYERS: [Layer; 20] = [
    Layer {
        up: |state| state.title_menu_is_open(),
        escape: |state| {
            state.close_title_menu();
            Some(ClosedLayer::TitleMenu)
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.guard_is_open(),
        escape: |state| {
            state.guard_cancel();
            Some(ClosedLayer::Guard)
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.pending_consent_kind() == Some(RequestKind::Review),
        escape: |state| {
            state.cancel_review();
            Some(ClosedLayer::ReviewConsent)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.pending_consent_kind() == Some(RequestKind::Revision),
        escape: |state| {
            state.cancel_revision();
            Some(ClosedLayer::RevisionConsent)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.pending_consent_kind() == Some(RequestKind::Translation),
        escape: |state| {
            state.cancel_translation();
            Some(ClosedLayer::TranslationConsent)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.pending_consent_kind() == Some(RequestKind::AgentEdit),
        escape: |state| {
            state.cancel_agent_edit();
            Some(ClosedLayer::AgentEditConsent)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.palette_is_open(),
        escape: |state| {
            state.close_palette();
            Some(ClosedLayer::Palette)
        },
        focus: LayerFocus::Own,
    },
    Layer {
        // The narrow sidebar overlay is hidden chrome while full-screen
        // reading is active; Escape exits full screen first and leaves the
        // remembered overlay state to return with the chrome.
        up: |state| state.sidebar_overlay_is_open() && !state.fullscreen_reading_active(),
        escape: |state| {
            state.close_sidebar_overlay();
            Some(ClosedLayer::Sidebar)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.settings_is_open(),
        escape: |state| {
            state.close_settings();
            Some(ClosedLayer::Settings)
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.fullscreen_reading_active(),
        escape: |state| {
            state.exit_fullscreen_reading();
            Some(ClosedLayer::FullscreenReading)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.review_busy(),
        escape: |state| {
            state.cancel_review_in_flight();
            Some(ClosedLayer::ReviewWait)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.revision_busy(),
        escape: |state| {
            state.cancel_active_revision();
            Some(ClosedLayer::RevisionRun)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.translation_busy(),
        escape: |state| {
            state
                .cancel_translation_in_flight()
                .then_some(ClosedLayer::TranslationWait)
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.agent_edit_busy(),
        escape: |state| {
            state.cancel_active_agent_edit();
            Some(ClosedLayer::AgentEditRun)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.bilingual_open(),
        escape: |state| {
            state.close_bilingual();
            Some(ClosedLayer::Bilingual)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.compare_is_open(),
        escape: |state| {
            state.close_compare();
            Some(ClosedLayer::Compare)
        },
        focus: LayerFocus::Own,
    },
    Layer {
        up: |state| state.context_field_open(),
        escape: |state| {
            state.close_context();
            Some(ClosedLayer::Context)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.agent_edit_view_tracked().is_some(),
        escape: |state| {
            state.reject_agent_edit();
            Some(ClosedLayer::AgentEdit)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        // The open bar with no proposal or run above it: Escape closes the
        // field it opened.
        up: |state| state.agent_edit_field_open(),
        escape: |state| {
            state.dismiss_agent_edit();
            Some(ClosedLayer::AgentEdit)
        },
        focus: LayerFocus::Editor,
    },
    Layer {
        up: |state| state.surface() == FieldSurface::Review,
        escape: |state| {
            state.close_review();
            Some(ClosedLayer::Review)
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
    /// the closed layer, or `None` when none closed.
    pub fn escape_top_layer(&self) -> Option<ClosedLayer> {
        for spec in &LAYERS {
            if !(spec.up)(self) {
                continue;
            }
            if let Some(layer) = (spec.escape)(self) {
                if spec.focus == LayerFocus::Editor {
                    self.focus_editor();
                }
                return Some(layer);
            }
        }
        None
    }
}
