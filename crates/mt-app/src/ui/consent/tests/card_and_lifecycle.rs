use std::time::Duration;

use mt_core::model::{
    EndpointIdentity, ModelOperation, ModelRequestDisclosure, OutboundScope, Provider,
};
use mt_core::settings::Language;
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::*;

#[test]
fn the_card_shows_the_manifest_and_a_tap_authorizes_nothing() {
    let mut app = start_harness();
    app.wait_for("id:consent-total").expect("the total");
    assert!(app.shows("Send for review?"), "the headline");
    assert!(app.shows("Leaves this device"), "the manifest caption");
    assert!(app.shows("plan.md"), "the document row");
    assert!(app.shows("~/AGENTS.md"), "the named source row");
    assert!(app.shows("800 B"), "the content total");
    assert!(app.shows("Hold to send"), "the hold's label");
    assert!(app.shows("Content total"), "the sum named for what it is");
    assert!(
        app.shows("Request framing (not counted)"),
        "the framing disclosure, without a figure"
    );
    assert!(
        !app.shows("Protocol framing"),
        "no figure is claimed for the wire request"
    );
    assert!(
        app.wait_for("id:consent-key-hint >> text:Enter").is_ok(),
        "the card's hint names the hold's keys"
    );
    assert!(
        app.wait_for("id:consent-destination >> text:/^Remote · /")
            .is_ok()
            && app.shows("may use the configured system proxy"),
        "the destination discloses the location and the proxy"
    );
    assert!(app.shows("Document + context"), "the scope in force");
    assert!(app.shows("Document"), "the scope it can switch back to");
    assert!(
        app.wait_for("id:consent-scope-document").is_ok(),
        "the switch back to the plain document is on the card"
    );
    app.press("id:consent-send").expect("tap the send control");
    app.wait_for("text:Nothing was sent.")
        .expect("the early release says so");
    assert!(!app.shows("Sent"), "nothing left the device");
}

#[component]
fn RevisionSelectionHarness() -> impl IntoElement {
    let state = AppState::new();
    state.show_consent_for_test(
        RequestKind::Revision,
        "disclosure text",
        OutboundConsent {
            disclosure: ModelRequestDisclosure::new(
                ModelOperation::Revision,
                EndpointIdentity::parse(Provider::OpenAiResponses, None).expect("endpoint"),
                OutboundScope::selection(120),
            ),
            items: vec![item(OutboundOrigin::Selection, "plan.md", 120, true)],
            stays: Vec::new(),
        },
    );
    view()
        .w(px(1_200.0))
        .h(px(800.0))
        .child(card(state, Language::English))
}

#[test]
fn a_revision_of_a_selection_names_its_scope_and_offers_no_other() {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<RevisionSelectionHarness>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(config).expect("start the harness");
    app.set_viewport(nsh_core::Size::new(Points(1_200.0), Points(800.0)))
        .expect("viewport");
    app.wait_for("id:consent-scope-selection >> text:Selection")
        .expect("the scope in force, in words");
    assert!(
        app.shows("Ask for a revision?"),
        "the revision card's question"
    );
    let scope_ids: Vec<String> = app
        .screen()
        .layout_nodes()
        .iter()
        .filter_map(|node| node.test_id.as_deref().map(str::to_owned))
        .filter(|id| id.starts_with("consent-scope-"))
        .collect();
    assert_eq!(
        scope_ids,
        ["consent-scope-selection"],
        "a Revision's scope cannot switch, so no other scope is drawn"
    );
}

#[component]
fn TranslationHarness() -> impl IntoElement {
    let state = AppState::new();
    state.show_consent_for_test(
        RequestKind::Translation,
        "disclosure text",
        OutboundConsent {
            disclosure: ModelRequestDisclosure::new(
                ModelOperation::Translation,
                EndpointIdentity::parse(Provider::OpenAiChat, None).expect("endpoint"),
                OutboundScope::document(120),
            ),
            items: vec![item(OutboundOrigin::Document, "plan.md", 120, true)],
            stays: Vec::new(),
        },
    );
    view()
        .w(px(1_200.0))
        .h(px(800.0))
        .child(card(state, Language::English))
}

#[test]
fn translation_uses_the_hold_to_send_card() {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<TranslationHarness>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(config).expect("start the harness");
    app.set_viewport(nsh_core::Size::new(Points(1_200.0), Points(800.0)))
        .expect("viewport");
    app.wait_for("id:consent-card").expect("the card");
    assert!(
        app.shows("Send for translation?"),
        "the translation card's question: {:?}",
        app.screen().texts()
    );
    assert!(app.shows("Document"), "the scope in force");
    let scope_ids: Vec<String> = app
        .screen()
        .layout_nodes()
        .iter()
        .filter_map(|node| node.test_id.as_deref().map(str::to_owned))
        .filter(|id| id.starts_with("consent-scope-"))
        .collect();
    assert_eq!(
        scope_ids,
        ["consent-scope-document"],
        "a Translation's scope cannot switch"
    );
    assert!(!app.shows("Sent"), "nothing left the device");
    hold_send(&mut app);
    assert!(
        app.shows("Sent"),
        "the full hold authorizes the translation send"
    );
}

#[test]
fn escape_cancels_and_closes_the_card() {
    let mut app = start_harness();
    app.press_key("escape").expect("escape");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");
}

#[test]
fn the_cancel_control_cancels() {
    let mut app = start_harness();
    app.press("id:consent-cancel-button").expect("press Cancel");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");
}

#[test]
fn a_held_press_sends_once() {
    let mut app = start_harness();
    hold_send(&mut app);
    assert!(app.shows("Sent"), "a full hold authorized one send");
}

#[test]
fn every_cancel_path_leaves_no_disposed_signal_write() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static DISPOSED_WRITES: AtomicUsize = AtomicUsize::new(0);

    type PanicHook = Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync + 'static>;

    DISPOSED_WRITES.store(0, Ordering::SeqCst);
    let original: std::sync::Arc<PanicHook> = std::sync::Arc::new(std::panic::take_hook());
    let forwards = original.clone();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        if message.contains("after its owner was disposed") {
            DISPOSED_WRITES.fetch_add(1, Ordering::SeqCst);
        } else {
            forwards(info);
        }
    }));

    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut app = start_harness();
        app.press_key("escape").expect("escape");
        app.wait_for_gone("id:consent-card", Duration::from_secs(2))
            .expect("the card closed");
        assert!(!app.shows("Sent"), "Escape authorized nothing");

        app.press("id:harness-reopen").expect("reopen");
        app.wait_for("id:consent-card").expect("the card");
        app.press_key("tab").expect("tab to Cancel");
        app.press_key("enter").expect("enter on Cancel");
        app.wait_for_gone("id:consent-card", Duration::from_secs(2))
            .expect("the card closed");

        app.press("id:harness-reopen").expect("reopen");
        app.wait_for("id:consent-card").expect("the card");
        let cancelled_sends = send_count(&app);
        press_down_without_settling(&app, "id:consent-send");
        app.catch_up();
        assert!(app.shows("Keep holding…"), "the hold is charging");
        app.press_key("escape").expect("escape mid-hold");
        app.wait_for_gone("id:consent-card", Duration::from_secs(2))
            .expect("the card closed");
        app.run_for(Duration::from_millis(1_100))
            .expect("the full charge's time passes");
        assert!(!app.shows("Sent"), "a cancelled hold sent nothing");
        assert_eq!(
            send_count(&app),
            cancelled_sends,
            "a cancelled hold authorized no completion"
        );

        app.press("id:harness-reopen").expect("reopen again");
        app.wait_for("id:consent-card").expect("the card again");
    }));

    std::panic::set_hook(Box::new(move |info| original(info)));
    if let Err(payload) = outcome {
        std::panic::resume_unwind(payload);
    }
    assert_eq!(
        DISPOSED_WRITES.load(Ordering::SeqCst),
        0,
        "a cancel wrote a signal whose owner was disposed"
    );
}

fn assert_mono_consent_bytes(selector: &str) {
    let mut app = start_harness();
    app.wait_for("id:consent-total").expect("consent total");
    let style = app.screen().span_style(selector).expect(selector);
    assert_eq!(
        style.font_family.expect(selector).name().as_ref(),
        tokens::FONT_SOURCE,
        "{selector}"
    );
}

#[test]
fn consent_total_bytes_use_mono_figures() {
    assert_mono_consent_bytes("id:consent-total >> text:800 B");
}

#[test]
fn consent_item_bytes_use_mono_figures() {
    assert_mono_consent_bytes("id:consent-row-source >> text:200 B");
}

#[test]
fn the_card_follows_a_scope_switch() {
    let mut app = start_harness();
    app.wait_for("id:consent-total").expect("the total");
    assert!(app.shows("~/AGENTS.md"), "the context source leaves");
    assert!(app.shows("800 B"), "the content with the context");
    app.press("id:consent-send").expect("tap the send control");
    app.wait_for("text:Nothing was sent.")
        .expect("the early release says so");
    app.press("id:harness-swap").expect("switch the scope");
    app.wait_for("id:consent-scope")
        .expect("the card stayed up");
    assert!(
        app.wait_for_gone("id:consent-row-source", Duration::from_secs(2))
            .is_ok(),
        "the source row went"
    );
    assert!(app.shows("Stays here"), "the source is shown staying");
    assert!(
        app.wait_for("text:600 B").is_ok(),
        "the total followed the manifest"
    );
    assert!(
        app.wait_for_gone("text:800 B", Duration::from_secs(2))
            .is_ok(),
        "the old total is gone"
    );
    assert!(
        app.wait_for_gone("text:Nothing was sent.", Duration::from_secs(2))
            .is_ok(),
        "the hold was re-armed, not left spent"
    );
    assert!(app.shows("Hold to send"), "the invitation is back");
    hold_send(&mut app);
    assert!(app.shows("Sent"), "the re-armed hold authorized the send");
}
