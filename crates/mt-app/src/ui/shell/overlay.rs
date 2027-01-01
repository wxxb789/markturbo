//! Window overlay layer (consent, guard, drop screen) and animated presence
//! slots for banners and modal cards.

use std::cell::Cell;

use mt_core::settings::Language;
use nsh_core::prelude::*;

use crate::{
    state::AppState,
    ui::{consent, motion, notices, shell::surface_pointer, tokens},
};

/// The overlay layer: consent card, notices guard, and file-drop screen.
///
/// The layer itself is `PointerEvents::BoxNone` so empty space passes presses
/// through to the room while active scrims and cards still capture them.
pub(in crate::ui) fn overlay_layer(state: AppState, language: Language) -> impl IntoElement {
    let consent_state = state.clone();
    let guard_state = state.clone();
    overlay()
        .test_id("overlay")
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        .child(modal_presence(
            "consent-layer",
            "consent-motion-card",
            {
                let condition_state = consent_state.clone();
                move || consent::is_open(&condition_state)
            },
            {
                let session = signal(0usize);
                let previous = Cell::new(None);
                effect({
                    let state = consent_state.clone();
                    move || {
                        let kind = consent::kind_of(&state);
                        if previous.replace(kind) != kind && kind.is_some() {
                            session.update(|session| *session += 1);
                        }
                    }
                });
                move || {
                    let state = consent_state.clone();
                    dynamic(move || {
                        session.get();
                        consent::card(state.clone(), language)
                    })
                }
            },
        ))
        .child(modal_presence(
            "guard-layer",
            "guard-motion-card",
            {
                let condition_state = guard_state.clone();
                move || notices::guard_is_open(&condition_state)
            },
            move || notices::guard(guard_state.clone(), language),
        ))
        .child(crate::host::slot_with("drop-screen", |place| {
            place
                .absolute()
                .inset_0()
                .pointer_events(PointerEvents::None)
        }))
}

/// Mount at the banner's current height; only changes to a mounted slot
/// animate. The child keeps its natural height while the slot clips it.
pub(crate) fn banner_slot<E: IntoElement + 'static>(
    id: &'static str,
    fade_id: &'static str,
    open: impl Fn() -> bool + Clone + 'static,
    content: impl Fn() -> E + 'static,
    on_reflow: impl Fn(f32) + 'static,
) -> impl IntoElement {
    let frame = element_ref();
    let presence = motion::Presence::with_initial(open.clone(), true);
    effect({
        let open = open.clone();
        let before = Cell::new(None);
        move || {
            let open = open();
            if before.replace(Some(open)) == Some(!open) && !motion::reduced_motion() {
                let ms = if open {
                    motion::ENTER_MS
                } else {
                    motion::EXIT_MS
                };
                frame.animate_layout(motion::ease_out_layout(ms));
                on_reflow(ms);
            }
        }
    });
    view()
        .test_id(id)
        .element_ref(&frame)
        .w_full()
        .h({
            let open = open.clone();
            move || if open() { auto() } else { px(0.0).into() }
        })
        .flex_shrink_0()
        .flex_col()
        .overflow_hidden()
        .pointer_events(move || surface_pointer(open()))
        .child(when(
            // Keep comparison state mounted through the fade, including reversals.
            move || presence.visible.get(),
            move || {
                view()
                    .w_full()
                    .flex_col()
                    .flex_shrink_0()
                    .test_id(fade_id)
                    .bind_opacity(&presence.opacity)
                    .child(content())
            },
        ))
}

fn modal_presence<E: IntoElement + 'static>(
    id: &'static str,
    card_id: &'static str,
    open: impl Fn() -> bool + Clone + 'static,
    content: impl Fn() -> E + 'static,
) -> impl IntoElement {
    let presence = motion::Presence::new(open.clone());
    when(
        move || presence.visible.get(),
        move || {
            view()
                .test_id(id)
                .absolute()
                .inset_0()
                .flex_col()
                .items_center()
                .justify_center()
                .pointer_events({
                    let open = open.clone();
                    move || surface_pointer(open())
                })
                .bind_opacity(&presence.opacity)
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .pointer_events(PointerEvents::None)
                        .bg(move || tokens::palette().scrim()),
                )
                .child(motion::card_geometry(
                    // Keep a horizontal margin at the minimum window while
                    // letting the card fill up to its own max width.
                    view()
                        .test_id(card_id)
                        .w_full()
                        .px(px(tokens::SPACE_5))
                        .flex_col()
                        .items_center()
                        .child(content()),
                    open.clone(),
                ))
        },
    )
}
