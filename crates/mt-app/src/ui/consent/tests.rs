use std::time::Duration;

use mt_core::model::{
    EndpointIdentity, ModelOperation, ModelRequestDisclosure, OutboundScope, Provider,
};
use mt_core::settings::Language;
use nsh_core::keymap::Modifiers;
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::consent_hold::charged_for_test as charged;
use super::*;
use crate::state::{AppState, OutboundConsent, OutboundItem, OutboundOrigin, RequestKind};
use crate::ui::motion;

#[derive(Default, Clone)]
struct CardFocused(bool);

pub(super) fn record_card_focus() {
    global::<CardFocused>().set(CardFocused(true));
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

#[component]
fn Harness() -> impl IntoElement {
    let state = AppState::new();
    state.show_consent_for_test(RequestKind::Review, "disclosure text", sample_consent());
    let card_state = state.clone();
    let sends_state = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(800.0))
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

#[component]
fn KeyboardHarness() -> impl IntoElement {
    let state = AppState::new();
    state.show_consent_for_test(RequestKind::Review, "disclosure text", sample_consent());
    let card_state = state.clone();
    let sends_state = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(800.0))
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
        .child(text(move || {
            SharedString::from(format!("card focused: {}", global::<CardFocused>().get().0))
        }))
}

fn start_keyboard_harness() -> Headless {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<KeyboardHarness>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    config.environment.os = nsh_core::element::Os::Linux;
    config.environment.reduce_motion = true;
    let mut app = Headless::start(config).expect("start the harness");
    app.set_viewport(nsh_core::Size::new(Points(1_200.0), Points(800.0)))
        .expect("viewport");
    app.wait_for("id:consent-card").expect("the card");
    app.wait_until("the card's focus", Duration::from_secs(5), |screen| {
        screen.matches("text:card focused: true") == Ok(true)
    })
    .expect("the card takes the keyboard focus");
    app
}

#[test]
fn a_keyboard_tap_alone_sends_nothing_and_cancels() {
    let mut app = start_harness();
    app.press_key("space").expect("space");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed, cancelled");
    assert!(!app.shows("Sent"), "a tap authorizes nothing");
}

#[test]
fn a_continuous_keyboard_hold_sends_exactly_once() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000))
        .expect("the full charge");
    assert_eq!(send_count(&app), 1, "the full hold sent once");
    key_up(&mut app, "Enter", ctrl_enter());
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000)).expect("again");
    assert_eq!(send_count(&app), 1, "the spent hold never sends again");
}

#[test]
fn ctrl_released_and_pressed_again_mid_hold_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(548)).expect("to 548 ms");
    dispatch_key(&mut app, "Control", false, Modifiers::default(), false);
    app.run_for(Duration::from_millis(8)).expect("to 556 ms");
    dispatch_key(&mut app, "Control", true, Modifiers::default(), false);
    app.run_for(Duration::from_millis(400))
        .expect("past the first hold's 900 ms");
    assert_eq!(
        send_count(&app),
        0,
        "a broken hold cannot authorize at its old deadline"
    );
}

#[test]
fn blur_mid_hold_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(400)).expect("held");
    dispatch_blur(&mut app);
    app.run_for(Duration::from_millis(600))
        .expect("past 900 ms");
    assert_eq!(send_count(&app), 0, "a blurred card sends nothing");
}

#[test]
fn window_deactivation_mid_hold_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(300)).expect("held");
    app.set_environment("the window lost the foreground", |env| {
        env.lifecycle = nsh_core::platform::Lifecycle::Inactive;
    })
    .expect("deactivation");
    app.run_for(Duration::from_millis(700))
        .expect("past 900 ms");
    assert_eq!(send_count(&app), 0, "a deactivated window sends nothing");
    app.set_environment("the window is foreground again", |env| {
        env.lifecycle = nsh_core::platform::Lifecycle::Active;
    })
    .expect("activation");
    key_up(&mut app, "Enter", ctrl_enter());
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000))
        .expect("the fresh hold");
    assert_eq!(send_count(&app), 1, "the card works again in front");
}

#[test]
fn a_tap_can_never_complete_a_hold() {
    let tapped = charged(0.0, 50.0);
    assert!(
        remaining_ms(tapped) > 0.0,
        "a single tap leaves charge to hold for"
    );
}
