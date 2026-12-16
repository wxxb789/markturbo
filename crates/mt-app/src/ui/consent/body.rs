//! Consent card disclosure body, scope switcher, manifest rows, and action buttons.

use std::rc::Rc;

use mt_core::{
    model::{EndpointIdentity, OutboundScopeKind, TransportEncryption},
    settings::Language,
};
use nsh_core::{TransformKind, prelude::*};

use super::consent_copy::S;
use super::consent_hold::{FilamentGlow, Hold, HoldLabel};
use super::manifest::{
    CARD_MAX_FRACTION, Row, Rows, bytes_label, destination, hold_accessibility, rows, rows_max_h,
};
use super::{CardFocus, ConsentKind, RingStop, Waiting, cancel, is_open};
use crate::{
    i18n::{self, Key},
    state::{AppState, OutboundConsent, OutboundOrigin, ReviewScopeChoice},
    ui::{motion, prims, tokens},
};

const FILAMENT_H: f32 = 2.0;
const TERM_W: f32 = 96.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Leaving,
    Loopback,
    Unlit,
}

fn tone_of(loopback: bool) -> Tone {
    if loopback {
        Tone::Loopback
    } else {
        Tone::Leaving
    }
}

/// The disclosure and hold use the same manifest binding.
pub(super) fn card_body(
    state: &AppState,
    language: Language,
    hold: &Hold,
    waiting: &Waiting,
    ring: &Rc<CardFocus>,
) -> AnyElement {
    if let Some(agent) = waiting.agent.as_ref() {
        let total = agent.selection_bytes() + agent.context_bytes();
        hold.rebuild(None, total);
        return view()
            .flex_col()
            .gap(px(tokens::SPACE_4))
            .child(agent_body(language, agent, total))
            .child(buttons(
                state.clone(),
                waiting.kind,
                language,
                hold.clone(),
                total,
                ring.clone(),
            ))
            .into_element();
    }
    let manifest_rows = waiting
        .consent
        .as_ref()
        .map(|consent| rows(consent, language));
    let total = manifest_rows.as_ref().map_or(0, |rows| rows.total);
    hold.rebuild(waiting.consent.as_ref(), total);
    match waiting.consent.as_ref() {
        Some(consent) => view()
            .flex_col()
            .gap(px(tokens::SPACE_4))
            .child(disclosure_body(
                state,
                language,
                hold,
                waiting,
                consent,
                manifest_rows.expect("a manifest has its rows"),
                ring,
            ))
            .child(buttons(
                state.clone(),
                waiting.kind,
                language,
                hold.clone(),
                total,
                ring.clone(),
            ))
            .into_element(),
        None => text(waiting.fallback.clone())
            .font_family(tokens::FONT_UI)
            .text_size(px(tokens::TYPE_UI))
            .line_height(px(tokens::TYPE_UI_LINE))
            .text_color(move || tokens::palette().ink_rest)
            .into_element(),
    }
}

/// What one local CLI run discloses: the verified image, the profile's
/// read-only flags, the exact byte counts, and the remote-forwarding notice.
fn agent_body(
    language: Language,
    agent: &mt_core::agent_edit::AgentEditDisclosure,
    total: u64,
) -> impl IntoElement {
    let row = |term: &'static str, value: String| {
        view()
            .flex_row()
            .items_start()
            .child(term_view(term))
            .child(
                text(SharedString::from(value))
                    .font_family(tokens::FONT_SOURCE)
                    .text_size(px(tokens::TYPE_UI))
                    .line_height(px(tokens::TYPE_UI_LINE))
                    .text_color(move || tokens::palette().ink)
                    .flex_1()
                    .min_w(px(0.0)),
            )
    };
    let identity = agent.image();
    let mut list = view()
        .test_id("consent-agent")
        .flex_col()
        .gap(px(tokens::SPACE_1));
    list = list.child(row(
        S::AgentExecutable.text(language),
        identity.path().to_string_lossy().into_owned(),
    ));
    list = list.child(view().test_id("consent-agent-digest").child(row(
        S::AgentDigest.text(language),
        identity.digest_hex().to_owned(),
    )));
    list = list.child(row(
        S::AgentProfile.text(language),
        format!("{} {}", identity.profile(), identity.profile_version()),
    ));
    list = list.child(view().test_id("consent-agent-flags").child(row(
        S::AgentFlags.text(language),
        agent.mandatory_flags().join(" "),
    )));
    list = list.child(view().test_id("consent-agent-selection").child(row(
        S::AgentSelection.text(language),
        bytes_label(agent.selection_bytes()),
    )));
    list = list.child(if agent.context_bytes() > 0 {
        row(
            S::AgentContext.text(language),
            bytes_label(agent.context_bytes()),
        )
        .into_element()
    } else {
        row(
            S::AgentContext.text(language),
            S::AgentNoContext.text(language).to_owned(),
        )
        .into_element()
    });
    list.child(
        view()
            .test_id("consent-agent-total")
            .flex_col()
            .gap(px(tokens::SPACE_2))
            .child(prims::hairline())
            .child(
                view()
                    .test_id("consent-total")
                    .flex_row()
                    .items_center()
                    .gap(px(tokens::SPACE_2))
                    .child(view().flex_1().child(prims::rest(S::Total.text(language))))
                    .child(
                        tokens::mono_count(text(SharedString::from(bytes_label(total))))
                            .text_size(px(tokens::TYPE_UI))
                            .line_height(px(tokens::TYPE_UI_LINE))
                            .text_color(move || tokens::palette().ink),
                    ),
            )
            .child(
                view()
                    .test_id("consent-agent-boundary")
                    .child(prims::rest(S::AgentBoundary.text(language))),
            ),
    )
}

fn disclosure_body(
    state: &AppState,
    language: Language,
    hold: &Hold,
    waiting: &Waiting,
    consent: &OutboundConsent,
    rows: Rows,
    ring: &Rc<CardFocus>,
) -> impl IntoElement {
    let loopback =
        consent.disclosure.endpoint().transport().encryption() == TransportEncryption::Unencrypted;
    let scope_state = state.clone();
    let total = rows.total;
    view()
        .test_id("consent-disclosure")
        .flex_col()
        .gap(px(tokens::SPACE_4))
        .child(
            view()
                .flex_col()
                .gap(px(tokens::SPACE_1))
                .child(destination_list(language, consent.disclosure.endpoint()))
                .child(scope_row(scope_state, language, hold, waiting, ring)),
        )
        .child(
            // Scroll long manifests in place so scope, total, and controls stay visible.
            scroll()
                .test_id("consent-rows-scroll")
                .max_h(px(rows_max_h(window().height.0 * CARD_MAX_FRACTION)))
                .child(rows_section(language, rows, loopback)),
        )
        .child(
            view()
                .flex_col()
                .gap(px(tokens::SPACE_2))
                .child(prims::hairline())
                .child(
                    view()
                        .test_id("consent-total")
                        .flex_row()
                        .items_center()
                        .gap(px(tokens::SPACE_2))
                        .child(view().flex_1().child(prims::rest(S::Total.text(language))))
                        .child(
                            tokens::mono_count(text(SharedString::from(bytes_label(total))))
                                .text_size(px(tokens::TYPE_UI))
                                .line_height(px(tokens::TYPE_UI_LINE))
                                .text_color(move || tokens::palette().ink),
                        ),
                )
                .child(framing_section(language, loopback)),
        )
        .child(prims::rest(S::Boundary.text(language)))
}

fn destination_list(language: Language, endpoint: &EndpointIdentity) -> impl IntoElement {
    let mut list = view()
        .test_id("consent-destination")
        .flex_col()
        .gap(px(tokens::SPACE_1));
    for (term, value) in destination(language, endpoint) {
        list = list.child(
            view()
                .flex_row()
                .items_start()
                .child(term_view(term.text(language)))
                .child(
                    text(SharedString::from(value))
                        .font_family(tokens::FONT_SOURCE)
                        .text_size(px(tokens::TYPE_UI))
                        .line_height(px(tokens::TYPE_UI_LINE))
                        .text_color(move || tokens::palette().ink)
                        .flex_1()
                        .min_w(px(0.0)),
                ),
        );
    }
    list
}

fn term_view(term: &'static str) -> impl IntoElement {
    view()
        .w(px(TERM_W))
        .flex_shrink_0()
        .child(prims::rest(term))
}

fn scope_row(
    state: AppState,
    language: Language,
    hold: &Hold,
    waiting: &Waiting,
    ring: &Rc<CardFocus>,
) -> impl IntoElement {
    let kind = waiting
        .consent
        .as_ref()
        .map(|consent| consent.disclosure.scope().kind());
    let with_context = waiting.consent.as_ref().is_some_and(|consent| {
        !consent
            .disclosure
            .scope()
            .effective_context_sources()
            .is_empty()
    });
    let current = if kind == Some(OutboundScopeKind::Selection) {
        ReviewScopeChoice::Selection
    } else if with_context {
        ReviewScopeChoice::DocumentWithContext
    } else {
        ReviewScopeChoice::Document
    };
    let option = |choice: ReviewScopeChoice,
                  stop: RingStop,
                  test_id: &'static str,
                  label: S,
                  offered: bool| {
        let label = label.text(language);
        if current == choice {
            return Some(scope_word(test_id, label));
        }
        let state = state.clone();
        let ring = ring.clone();
        offered.then(|| {
            let enabled = state.clone();
            let blur = hold.clone();
            let action = prims::quiet_action(test_id, label, move || {
                state.set_review_consent_scope(choice)
            })
            .element_ref(ring.at(stop))
            .on_blur(move || blur.release());
            let ring = ring.clone();
            let action = action.on_focus(move || {
                ring.land(stop);
                #[cfg(test)]
                super::tests::record_focus(super::tests::FocusStop::Scope);
            });
            view()
                .child(action.disabled(move || !is_open(&enabled)))
                .into_element()
        })
    };
    let options: Vec<AnyElement> = [
        option(
            ReviewScopeChoice::Selection,
            RingStop::ScopeSelection,
            "consent-scope-selection",
            S::ScopeSelection,
            waiting.offers_selection,
        ),
        option(
            ReviewScopeChoice::Document,
            RingStop::ScopeDocument,
            "consent-scope-document",
            S::ScopeDocument,
            waiting.kind != ConsentKind::Revision,
        ),
        option(
            ReviewScopeChoice::DocumentWithContext,
            RingStop::ScopeContext,
            "consent-scope-context",
            S::ScopeContext,
            waiting.offers_context,
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    view()
        .test_id("consent-scope")
        .flex_row()
        .items_center()
        .child(term_view(S::Scope.text(language)))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(tokens::SPACE_3))
                .children(options),
        )
}

fn scope_word(test_id: &'static str, label: &'static str) -> AnyElement {
    view()
        .test_id(test_id)
        .child(prims::ink(label))
        .into_element()
}

fn rows_section(language: Language, rows: Rows, loopback: bool) -> impl IntoElement {
    let tone = tone_of(loopback);
    let mut section = view()
        .test_id("consent-rows")
        .flex_col()
        .w_full()
        .gap(px(tokens::SPACE_1));
    if !rows.leaving.is_empty() {
        section = section.child(prims::rest(S::LeavesThisDevice.text(language)));
        for row in rows.leaving {
            section = section.child(row_view(row, tone));
        }
    }
    if !rows.metadata.is_empty() {
        section = section.child(
            view()
                .pt(px(tokens::SPACE_2))
                .child(prims::rest(S::MetadataOnly.text(language))),
        );
        for row in rows.metadata {
            section = section.child(row_view(row, Tone::Unlit));
        }
    }
    if !rows.stays.is_empty() {
        section = section.child(
            view()
                .pt(px(tokens::SPACE_2))
                .child(prims::rest(S::StaysHere.text(language))),
        );
        for row in rows.stays {
            section = section.child(row_view(row, Tone::Unlit));
        }
    }
    section
}

fn framing_section(language: Language, loopback: bool) -> AnyElement {
    let row = Row {
        origin: OutboundOrigin::Document,
        label: S::RequestFraming.text(language).to_owned(),
        reason: S::FramingReason.text(language).to_owned(),
        bytes: 0,
        has_bytes: false,
    };
    view()
        .test_id("consent-framing")
        .flex_col()
        .w_full()
        .gap(px(tokens::SPACE_1))
        .child(row_view(row, tone_of(loopback)))
        .into_element()
}

fn row_view(row: Row, tone: Tone) -> impl IntoElement {
    let label = SharedString::from(row.label);
    let reason = SharedString::from(row.reason);
    let bytes = row.bytes;
    let has_bytes = row.has_bytes;
    let gloss = move || {
        let palette = tokens::palette();
        match tone {
            Tone::Leaving => (palette.leaving, tokens::with_alpha(palette.leaving, 0.62)),
            Tone::Loopback => (palette.loopback, tokens::with_alpha(palette.loopback, 0.55)),
            Tone::Unlit => (palette.ink_rest, palette.hairline),
        }
    };
    let test_id = match row.origin {
        OutboundOrigin::Omission | OutboundOrigin::ExcludedSource => "consent-row-stays",
        OutboundOrigin::NamedSource => "consent-row-source",
        OutboundOrigin::PackageFile => "consent-row-file",
        _ => "consent-row",
    };
    let content = || {
        view()
            .flex_row()
            .items_center()
            .gap(px(tokens::SPACE_2))
            .child(
                text(label.clone())
                    .font_family(tokens::FONT_UI)
                    .text_size(px(tokens::TYPE_UI))
                    .line_height(px(tokens::TYPE_UI_LINE))
                    .text_color(move || gloss().0),
            )
            .child(
                text(reason.clone())
                    .font_family(tokens::FONT_UI)
                    .text_size(px(tokens::TYPE_UI))
                    .line_height(px(tokens::TYPE_UI_LINE))
                    .text_color(move || gloss().1),
            )
            .child(view().flex_1())
            .child(
                tokens::mono_count(text(move || {
                    if has_bytes {
                        SharedString::from(bytes_label(bytes))
                    } else {
                        SharedString::from("")
                    }
                }))
                .text_size(px(tokens::TYPE_UI))
                .line_height(px(tokens::TYPE_UI_LINE))
                .text_color(move || gloss().0),
            )
    };
    // Only white-hot outbound rows sit on the emitter plate; loopback and
    // unlit rows stay on the room.
    let content = match tone {
        Tone::Leaving => prims::emitter_plate(content()).into_element(),
        Tone::Loopback | Tone::Unlit => content().into_element(),
    };
    view()
        .test_id(test_id)
        .flex_col()
        .gap(px(tokens::SPACE_1))
        .child(content)
        .child(
            view()
                .h(px(tokens::HAIRLINE))
                .w_full()
                .bg(move || gloss().1),
        )
}

fn buttons(
    state: AppState,
    kind: ConsentKind,
    language: Language,
    hold: Hold,
    total: u64,
    ring: Rc<CardFocus>,
) -> impl IntoElement {
    view()
        .test_id("consent-buttons")
        .flex_row()
        .items_center()
        .gap(px(tokens::SPACE_3))
        .child(cancel_button(
            state,
            kind,
            language,
            hold.clone(),
            ring.clone(),
        ))
        .child(send_button(hold, language, total, ring))
        .child(
            view()
                .test_id("consent-key-hint")
                .flex_row()
                .items_center()
                .gap(px(tokens::SPACE_1))
                .child(prims::rest(S::OrHold.text(language)))
                .child(prims::kbd("Ctrl"))
                .child(prims::rest("+"))
                .child(prims::kbd("Enter")),
        )
}

fn cancel_button(
    state: AppState,
    kind: ConsentKind,
    language: Language,
    hold: Hold,
    ring: Rc<CardFocus>,
) -> impl IntoElement {
    let enabled = state.clone();
    let blur = hold.clone();
    let focused = ring.clone();
    view().test_id("consent-cancel").child(prims::action(
        "consent-cancel-button",
        i18n::t(language, Key::Cancel),
        prims::ActionTone::Quiet,
        prims::ActionOptions {
            disabled: Some((move || !is_open(&enabled)).into_reactive()),
            reference: Some(*ring.at(RingStop::Cancel)),
            on_focus: Some(Rc::new(move || {
                focused.land(RingStop::Cancel);
                #[cfg(test)]
                super::tests::record_focus(super::tests::FocusStop::Cancel);
            })),
            on_blur: Some(Rc::new(move || blur.release())),
            underline_offset: Some(4.0),
            ..Default::default()
        },
        move || cancel(&state, kind),
    ))
}

fn send_button(
    hold: Hold,
    language: Language,
    total: u64,
    ring: Rc<CardFocus>,
) -> impl IntoElement {
    let heat = hold.heat();
    let blur = hold.clone();
    let focused = hold.clone();
    let ring_landing = ring.clone();
    let down = hold.clone();
    let up = hold.clone();
    let tap = hold.clone();
    let label = hold.label();
    let enabled = hold.state();
    prims::press_feedback(
        view()
            .test_id("consent-send")
            .w(px(tokens::CONSENT_BUTTON_W))
            .h(px(tokens::CONSENT_BUTTON_H))
            .relative()
            .flex_col()
            .items_center()
            .justify_center()
            .border(px(tokens::HAIRLINE))
            .border_color(move || tokens::palette().ink_caption)
            .focus_visible(|s| s.border_color(|| tokens::palette().ink))
            .cursor_pointer()
            .focusable(true)
            .disabled(move || !is_open(&enabled))
            .label(SharedString::from(hold_accessibility(language, total)))
            .element_ref(ring.at(RingStop::Send))
            .on_focus(move || {
                focused.set_send_focused(true);
                ring_landing.land(RingStop::Send);
                #[cfg(test)]
                super::tests::record_focus(super::tests::FocusStop::Hold);
            })
            // A hold must not authorize once focus leaves Send.
            .on_blur(move || {
                blur.set_send_focused(false);
            })
            .on_press_down(move |_: &PressEvent| down.press())
            .on_press_up(move |_: &PressEvent| up.release())
            // Assistive technology activation arrives as one whole press: treat as ended.
            .on_press(move |_: &PressEvent| tap.release())
            .child(
                text(move || match label.get() {
                    HoldLabel::Idle => SharedString::from(S::HoldToSend.text(language)),
                    HoldLabel::Holding => SharedString::from(S::KeepHolding.text(language)),
                    HoldLabel::StepOne => SharedString::from(S::StepOne.text(language)),
                    HoldLabel::StepTwo => SharedString::from(S::StepTwo.text(language)),
                    HoldLabel::StepThree => SharedString::from(S::Sending.text(language)),
                    HoldLabel::Released => SharedString::from(S::NothingWasSent.text(language)),
                    HoldLabel::Sent => SharedString::from(S::Sent.text(language)),
                })
                .font_family(tokens::FONT_UI)
                .text_size(px(tokens::TYPE_UI))
                .line_height(px(tokens::TYPE_UI_LINE))
                .text_color(move || tokens::palette().ink),
            )
            .child(
                view()
                    .absolute()
                    .left(px(0.0))
                    .bottom(px(0.0))
                    .w_full()
                    .h(px(FILAMENT_H))
                    .bg(move || tokens::palette().filament[0]),
            )
            .child(dynamic(move || {
                let filament_fill = view()
                    .absolute()
                    .left(px(0.0))
                    .bottom(px(0.0))
                    .w_full()
                    .h(px(FILAMENT_H))
                    .test_id("consent-filament")
                    .origin_bottom_left()
                    .bind_background(&heat.filament_glow());
                if motion::reduced_motion() {
                    filament_fill.bind_opacity(&heat)
                } else {
                    filament_fill.bind_transform(TransformKind::ScaleX, &heat)
                }
            })),
    )
}
