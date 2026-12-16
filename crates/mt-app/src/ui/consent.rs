//! Owner lane: consent.
//!
//! The hold-to-send card: the one floating surface in the app, and the gate
//! before anything leaves the device.
//!
//! Trust invariants:
//! * The card renders the manifest frozen when state bound the request (or the
//!   verbatim disclosure text when no manifest exists); a scope switch replaces
//!   the manifest and re-arms the hold for the new binding.
//! * Authorization requires one continuous [`super::motion::FILAMENT_CHARGE_MS`] hold
//!   from a single input path (pointer, `Ctrl+Enter`, or `Enter`/`Space` on the
//!   focused Send control). Release, blur, window deactivation, unmount, or a
//!   rebuilt body resets the charge to zero; auto-repeats never arm a hold;
//!   each consent is single-use.
//! * Keyboard holds are measured exclusively from the card's own `KeyDown`/
//!   `KeyUp` events (no OS key-state polling or hooks). `key_capture` blocks
//!   platform Enter/Space/Tab defaults while the card is open.

use std::{cell::Cell, rc::Rc, time::Duration};

use mt_core::settings::Language;
use nsh_core::element::desktop::window_state;
use nsh_core::keymap::Keystroke;
use nsh_core::platform::Lifecycle;
use nsh_core::{Color, prelude::*};

use crate::{
    state::{AppState, OutboundConsent, RequestKind},
    ui::{review, room, tokens},
};

mod body;
#[path = "consent_copy.rs"]
mod consent_copy;
#[path = "consent_hold.rs"]
mod consent_hold;
mod manifest;

use body::card_body;
use consent_copy::S;
use consent_hold::Hold;

const HEADLINE_SIZE: f32 = 16.0;
const HEADLINE_LINE: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyRole {
    Enter,
    Space,
    Modifier,
    Other,
}

/// Classify a raw logical key event. nsh 0.9.0 reports Space as `" "` and
/// watched modifiers as `"Control"`/`"Meta"` (macOS Command), plus `code`
/// spellings (`"Space"`, `ControlLeft`, `MetaLeft`).
fn role_of(key: &str) -> KeyRole {
    if key == "Enter" || key == "NumpadEnter" {
        KeyRole::Enter
    } else if key == " " || key == "Space" {
        KeyRole::Space
    } else if key == "Control"
        || key.starts_with("Control")
        || key == "Meta"
        || key.starts_with("Meta")
        || key.starts_with("Super")
    {
        KeyRole::Modifier
    } else {
        KeyRole::Other
    }
}

/// Keys captured while the card is open so platform defaults (Enter/Space
/// pressing focused controls, window-wide Tab) never fire while the card still
/// receives raw `on_key_down`.
pub(crate) fn key_capture() -> KeyCapture {
    let apple = apple_keys();
    let mut strokes = Vec::new();
    let mut bind = |keys: &str| {
        if let Ok(stroke) = Keystroke::parse_with(keys, apple) {
            strokes.push(stroke);
        }
    };
    for keys in [
        "enter",
        "shift+enter",
        "space",
        "shift+space",
        "mod+enter",
        "tab",
        "shift+tab",
    ] {
        bind(keys);
    }
    if apple {
        // Hint names Ctrl even on Apple keyboards where `mod` is Command.
        bind("ctrl+enter");
    }
    KeyCapture::keys(strokes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConsentKind {
    Review,
    Revision,
    Translation,
    AgentEdit,
}

impl ConsentKind {
    fn of(kind: RequestKind) -> Self {
        match kind {
            RequestKind::Review => Self::Review,
            RequestKind::Revision => Self::Revision,
            RequestKind::Translation => Self::Translation,
            RequestKind::AgentEdit => Self::AgentEdit,
        }
    }
}

pub fn is_open(state: &AppState) -> bool {
    state.consent_open()
}

pub(crate) fn kind_of(state: &AppState) -> Option<ConsentKind> {
    state.pending_consent_kind().map(ConsentKind::of)
}

/// Untracked [`kind_of`] so the open card does not rebuild when its own
/// consent clears during the `Sent` exit fade.
fn kind_of_untracked(state: &AppState) -> Option<ConsentKind> {
    state.pending_consent_kind_untracked().map(ConsentKind::of)
}

struct Waiting {
    kind: ConsentKind,
    consent: Option<OutboundConsent>,
    agent: Option<mt_core::agent_edit::AgentEditDisclosure>,
    fallback: SharedString,
    offers_selection: bool,
    offers_context: bool,
}

fn waiting(state: &AppState) -> Waiting {
    match kind_of(state) {
        Some(ConsentKind::Revision) => Waiting {
            kind: ConsentKind::Revision,
            consent: state.pending_consent_manifest(),
            agent: None,
            fallback: state.pending_consent_disclosure().unwrap_or_default(),
            offers_selection: false,
            offers_context: false,
        },
        Some(ConsentKind::Translation) => Waiting {
            kind: ConsentKind::Translation,
            consent: state.pending_consent_manifest(),
            agent: None,
            fallback: state.pending_consent_disclosure().unwrap_or_default(),
            offers_selection: false,
            offers_context: false,
        },
        Some(ConsentKind::AgentEdit) => Waiting {
            kind: ConsentKind::AgentEdit,
            consent: None,
            agent: state.pending_agent_edit_disclosure(),
            fallback: state.pending_consent_disclosure().unwrap_or_default(),
            offers_selection: false,
            offers_context: false,
        },
        _ => Waiting {
            kind: ConsentKind::Review,
            consent: state.pending_consent_manifest(),
            agent: None,
            fallback: state.pending_consent_disclosure().unwrap_or_default(),
            offers_selection: state.review_consent_offers_selection(),
            offers_context: state.review_consent_offers_context(),
        },
    }
}

/// Dedicated global keep-alive slot for the card's post-commit focus step so it
/// never displaces another UI timer slot.
#[allow(
    dead_code,
    reason = "a keep-alive handle: the slot's occupancy is the whole contract"
)]
#[derive(Default)]
pub(crate) struct CardFocusStep(pub(crate) Option<Spawned<()>>);

pub(crate) fn card_focus_step() -> Signal<CardFocusStep> {
    global::<CardFocusStep>()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RingStop {
    Card,
    ScopeSelection,
    ScopeDocument,
    ScopeContext,
    Cancel,
    Send,
}

impl RingStop {
    fn index(self) -> Option<usize> {
        match self {
            RingStop::Card => None,
            RingStop::ScopeSelection => Some(0),
            RingStop::ScopeDocument => Some(1),
            RingStop::ScopeContext => Some(2),
            RingStop::Cancel => Some(3),
            RingStop::Send => Some(4),
        }
    }
}

/// Modal Tab focus ring confined to the open consent card's mounted controls.
struct CardFocus {
    card: ElementRef,
    scope_selection: ElementRef,
    scope_document: ElementRef,
    scope_context: ElementRef,
    cancel: ElementRef,
    send: ElementRef,
    landed: Cell<Option<usize>>,
}

impl CardFocus {
    const RING: [RingStop; 5] = [
        RingStop::ScopeSelection,
        RingStop::ScopeDocument,
        RingStop::ScopeContext,
        RingStop::Cancel,
        RingStop::Send,
    ];

    fn new() -> Self {
        Self {
            card: element_ref(),
            scope_selection: element_ref(),
            scope_document: element_ref(),
            scope_context: element_ref(),
            cancel: element_ref(),
            send: element_ref(),
            landed: Cell::new(None),
        }
    }

    fn at(&self, stop: RingStop) -> &ElementRef {
        match stop {
            RingStop::Card => &self.card,
            RingStop::ScopeSelection => &self.scope_selection,
            RingStop::ScopeDocument => &self.scope_document,
            RingStop::ScopeContext => &self.scope_context,
            RingStop::Cancel => &self.cancel,
            RingStop::Send => &self.send,
        }
    }

    fn land(&self, stop: RingStop) {
        self.landed.set(stop.index());
    }

    fn step(&self, back: bool) {
        let len = Self::RING.len();
        let here = self.landed.get().filter(|index| *index < len);
        for offset in 1..=len {
            let index = match (here, back) {
                (None, false) => offset - 1,
                (None, true) => len - offset,
                (Some(here), false) => (here + offset) % len,
                (Some(here), true) => (here + len - offset) % len,
            };
            let stop = Self::RING[index];
            if self.at(stop).node().is_some() {
                self.at(stop).focus();
                self.land(stop);
                return;
            }
        }
    }
}

pub fn card(state: AppState, language: Language) -> impl IntoElement {
    state.blur_source_editor();
    let kind = kind_of_untracked(&state).unwrap_or(ConsentKind::Review);
    let shadow = shadow();
    let hold = Hold::new(state.clone(), kind, language);
    keyboard(state.clone());
    cleanup({
        let hold = hold.clone();
        move || hold.cancel_hold()
    });
    // Window deactivation or native-sheet focus loss cancels any active hold.
    effect({
        let hold = hold.clone();
        move || {
            let window_focused = window_state().is_none_or(|state| state.focused);
            if lifecycle() != Lifecycle::Active || !window_focused {
                hold.release();
            }
        }
    });
    let ring = Rc::new(CardFocus::new());
    let body_state = state.clone();
    let body_hold = hold.clone();
    let presented = signal_with(None, SignalEquals::Never);
    effect({
        let state = state.clone();
        let hold = hold.clone();
        move || {
            if is_open(&state) {
                presented.set(Some(waiting(&state)));
            } else {
                hold.rebuild(None, 0);
            }
        }
    });
    let down = hold.clone();
    let up = hold.clone();
    let blur = hold.clone();
    let focus = ring.card;
    let focus_step = card_focus_step();
    effect(move || {
        focus_step.set(CardFocusStep(Some(set_timeout(
            Duration::from_millis(0),
            move || {
                focus.focus();
            },
        ))));
    });
    view()
        .test_id("consent-card")
        .w_full()
        .max_w(px(tokens::CONSENT_CARD_MAX_W))
        .flex_col()
        .gap(px(tokens::SPACE_4))
        .p(px(tokens::SPACE_5))
        .focusable(true)
        .element_ref(&focus)
        .on_focus({
            let ring = ring.clone();
            move || {
                ring.land(RingStop::Card);
                #[cfg(test)]
                tests::record_focus(tests::FocusStop::Card);
            }
        })
        .capture_keys(key_capture())
        .on_key_down({
            let ring = ring.clone();
            move |event: &KeyEvent| {
                if event.key == "Tab" && !event.repeat {
                    ring.step(event.modifiers.shift);
                    return;
                }
                down.key_down(event);
            }
        })
        .on_key_up(move |event: &KeyEvent| up.key_up(event))
        .on_blur(move || blur.release())
        .bg(move || tokens::palette().card_ground)
        .border(px(tokens::HAIRLINE))
        .border_color(move || {
            let palette = tokens::palette();
            if palette.is_dark {
                palette.hairline
            } else {
                Color::TRANSPARENT
            }
        })
        .shadow([shadow])
        .shadow_color(AdaptiveColor::new(
            Color::rgba(0, 0, 0, 36),
            Color::rgba(0, 0, 0, 115),
        ))
        .child(
            text(match kind {
                ConsentKind::Review => S::HeadlineReview.text(language),
                ConsentKind::Revision => S::HeadlineRevision.text(language),
                ConsentKind::Translation => S::HeadlineTranslation.text(language),
                ConsentKind::AgentEdit => S::HeadlineAgentEdit.text(language),
            })
            .font_family(tokens::FONT_MEDIUM)
            .font_weight(tokens::WEIGHT_MEDIUM)
            .text_size(px(HEADLINE_SIZE))
            .line_height(px(HEADLINE_LINE))
            .text_color(move || tokens::palette().ink),
        )
        .child(dynamic(move || {
            presented.with(|waiting| {
                waiting
                    .as_ref()
                    .map(|waiting| card_body(&body_state, language, &body_hold, waiting, &ring))
            })
        }))
}

fn keyboard(state: AppState) {
    effect(move || {
        if !is_open(&state) {
            return;
        }
        on_key_with("escape", KeyOptions::default(), {
            let state = state.clone();
            move |_| {
                room::escape(&state);
            }
        });
    });
}

fn cancel(state: &AppState, kind: ConsentKind) {
    match kind {
        ConsentKind::Revision => review::cancel_revision(state),
        ConsentKind::Review => state.cancel_review(),
        ConsentKind::Translation => state.cancel_translation(),
        ConsentKind::AgentEdit => state.cancel_agent_edit(),
    }
    state.focus_editor();
}

fn shadow() -> BoxShadow {
    BoxShadow {
        offset_x: Points(0.0),
        offset_y: Points(30.0),
        blur: Points(80.0),
        spread: Points(0.0),
        color: Color::TRANSPARENT,
        inset: false,
    }
}

#[cfg(test)]
mod tests;
