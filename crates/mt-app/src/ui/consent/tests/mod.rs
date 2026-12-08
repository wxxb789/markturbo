use std::time::Duration;

use mt_core::model::{
    EndpointIdentity, ModelOperation, ModelRequestDisclosure, OutboundScope, Provider,
};
use mt_core::settings::Language;
use nsh_core::keymap::Modifiers;
use nsh_engine::EngineConfig;
use nsh_testing::{DragOptions, Headless};

use super::consent_hold::{charged_for_test as charged, reduced_step_for_test as reduced_step};
use super::manifest::{CARD_MAX_FRACTION, ROW_H, bytes_label, destination, rows, rows_max_h};
use super::*;
use crate::state::{AppState, OutboundConsent, OutboundItem, OutboundOrigin, RequestKind};
use crate::ui::{motion, prims, tokens};

mod card_and_lifecycle;
mod keyboard_hold;
mod manifest_and_hold;
mod motion_and_focus;

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub(super) struct FocusTrace(Vec<FocusStop>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FocusStop {
    Card,
    Scope,
    Cancel,
    Hold,
}

pub(super) fn record_focus(stop: FocusStop) {
    global::<FocusTrace>().update(|trace| {
        if trace.0.len() == 3 {
            trace.0.remove(0);
        }
        trace.0.push(stop);
    });
}

fn remaining_ms(charge: f32) -> f32 {
    (1.0 - charge).max(0.0) * motion::FILAMENT_CHARGE_MS
}

fn disclosure(scope: OutboundScope) -> ModelRequestDisclosure {
    ModelRequestDisclosure::new(
        ModelOperation::Review,
        EndpointIdentity::parse(Provider::OpenAiResponses, None).expect("endpoint"),
        scope,
    )
}

fn item(origin: OutboundOrigin, path: &str, bytes: u64, content_leaves: bool) -> OutboundItem {
    OutboundItem {
        origin,
        path: Some(path.to_owned()),
        reason: None,
        bytes,
        content_leaves,
    }
}

fn sample_consent() -> OutboundConsent {
    OutboundConsent {
        disclosure: disclosure(
            OutboundScope::document_with_effective_agent_context(600, ["~/AGENTS.md"])
                .expect("a named source"),
        ),
        items: vec![
            item(OutboundOrigin::Document, "plan.md", 600, true),
            item(OutboundOrigin::NamedSource, "~/AGENTS.md", 200, true),
        ],
        stays: Vec::new(),
    }
}

fn sample_consent_without_context() -> OutboundConsent {
    OutboundConsent {
        disclosure: disclosure(OutboundScope::document(600)),
        items: vec![item(OutboundOrigin::Document, "plan.md", 600, true)],
        stays: vec![item(
            OutboundOrigin::ExcludedSource,
            "~/AGENTS.md",
            200,
            false,
        )],
    }
}

fn large_consent() -> OutboundConsent {
    let file =
        |name: String, bytes, leaves| item(OutboundOrigin::PackageFile, &name, bytes, leaves);
    OutboundConsent {
        disclosure: disclosure(OutboundScope::document(1)),
        items: (0..40)
            .map(|index| file(format!("skills/file{index}.md"), 100, true))
            .chain((0..12).map(|index| file(format!("skills/asset{index}.png"), 4_000, false)))
            .collect(),
        stays: (0..12)
            .map(|index| {
                item(
                    OutboundOrigin::ExcludedSource,
                    &format!("stay{index}.md"),
                    50,
                    false,
                )
            })
            .collect(),
    }
}

#[component]
fn Harness() -> impl IntoElement {
    let focus_trace = global::<FocusTrace>();
    let state = AppState::new();
    state.show_consent_for_test(RequestKind::Review, "disclosure text", sample_consent());
    let card_state = state.clone();
    let switch_state = state.clone();
    let reopen_state = state.clone();
    let large_state = state.clone();
    let sends_state = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(800.0))
        .child(
            view()
                .test_id("harness-swap")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    switch_state.set_consent_manifest_for_test(sample_consent_without_context());
                })
                .child(prims::rest("swap")),
        )
        .child(
            view()
                .test_id("harness-large")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    large_state.set_consent_manifest_for_test(large_consent());
                })
                .child(prims::rest("large")),
        )
        .child(
            view()
                .test_id("harness-reopen")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    reopen_state.show_consent_for_test(
                        RequestKind::Review,
                        "disclosure text",
                        sample_consent(),
                    );
                })
                .child(prims::rest("reopen")),
        )
        .child(when(
            move || is_open(&state),
            move || card(card_state.clone(), Language::English),
        ))
        .child(
            text(move || {
                format!(
                    "sends: {}",
                    sends_state.status_generation.latest_tracked().value()
                )
            })
            .test_id("hold-sends"),
        )
        .child(
            view()
                .absolute()
                .w(px(1.0))
                .h(px(1.0))
                .opacity(0.0)
                .child(text(move || {
                    SharedString::from(format!("focus order: {:?}", focus_trace.get().0))
                })),
        )
}

fn start_harness() -> Headless {
    // A late frame once ran hold completion before its timer; manual time orders them.
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    config.environment.os = nsh_core::element::Os::Linux;
    config.viewport = nsh_core::Size::new(Points(1_200.0), Points(800.0));
    let mut app = Headless::start(config).expect("start the harness");
    app.wait_for("id:consent-card").expect("the card");
    app
}

fn press_down_without_settling(app: &Headless, selector: &str) {
    use std::sync::mpsc;

    let id = app.screen().id(selector).expect("the control");
    let engine = app.engine().control();
    engine.dispatch_event(
        id,
        nsh_core::EventKind::PressDown,
        nsh_core::EventPayload::Press(Default::default()),
    );
    let (sent, received) = mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received
        .recv_timeout(Duration::from_secs(5))
        .expect("the press-down flushed");
}

fn hold_send(app: &mut Headless) {
    use nsh_core::geometry::point;

    app.drag_and_hold(
        "id:consent-send",
        point(px(0.0), px(0.0)),
        DragOptions::default(),
    )
    .expect("hold the send control");
    app.run_for(Duration::from_millis(1_100))
        .expect("the full charge");
    app.drop_held().expect("release the send control");
}

fn send_count(app: &Headless) -> u64 {
    let text = app
        .screen()
        .layout_nodes()
        .iter()
        .find(|node| node.test_id.as_deref() == Some("hold-sends"))
        .and_then(|node| node.text.as_ref().map(|text| text.text.text.to_string()))
        .expect("the send counter");
    text.trim_start_matches("sends: ")
        .parse()
        .expect("the send count")
}

fn dispatch_key(app: &mut Headless, key: &str, down: bool, modifiers: Modifiers, repeat: bool) {
    let id = app.screen().id("id:consent-card").expect("the card");
    let mut event = KeyEvent::default();
    event.key = SharedString::from(key.to_owned());
    event.modifiers = modifiers;
    event.repeat = repeat;
    let engine = app.engine().control();
    engine.dispatch_event(
        id,
        if down {
            EventKind::KeyDown
        } else {
            EventKind::KeyUp
        },
        EventPayload::Key(event),
    );
    let (sent, received) = std::sync::mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received
        .recv_timeout(Duration::from_secs(5))
        .expect("the key flushed");
    app.catch_up();
}

fn ctrl_enter() -> Modifiers {
    Modifiers {
        ctrl: true,
        ..Modifiers::default()
    }
}

fn cmd_enter() -> Modifiers {
    Modifiers {
        cmd: true,
        ..Modifiers::default()
    }
}

fn dispatch_blur(app: &mut Headless) {
    let id = app.screen().id("id:consent-card").expect("the card");
    let engine = app.engine().control();
    engine.dispatch_event(id, EventKind::Blur, EventPayload::None);
    let (sent, received) = std::sync::mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received
        .recv_timeout(Duration::from_secs(5))
        .expect("the blur flushed");
    app.catch_up();
}

fn key_down(app: &mut Headless, key: &str, modifiers: Modifiers) {
    dispatch_key(app, key, true, modifiers, false);
}

fn key_up(app: &mut Headless, key: &str, modifiers: Modifiers) {
    dispatch_key(app, key, false, modifiers, false);
}
