//! Escape on a waiting Translation closes the wait, discards the late answer
//! by its cancellation token, and says nothing will be applied.

use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use mt_core::test_support::loopback::{CannedResponse, serve};
use nsh_testing::Headless;

mod support;

#[test]
fn escape_discards_a_late_translation() {
    let fixture = support::AppFixture::new();
    let (release_response, response_waiting) = mpsc::channel();
    let provider = serve(1, move |_, _| {
        response_waiting
            .recv_timeout(Duration::from_secs(20))
            .expect("release the translation");
        CannedResponse::json(translation_body("[\"你好\"]"))
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    configure_translation(&fixture, &document, provider.base_url());

    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start translation");
    app.wait_for("id:consent-card")
        .expect("translation disclosure");
    support::hold_send(&mut app);
    app.wait_for("text:Waiting for model request approval…")
        .expect("the translation is waiting");
    support::wait_for_marker(
        &mut app,
        "the request to reach the server",
        Duration::from_secs(20),
        |_| provider.requests().try_recv().is_ok(),
    );

    // The menu is the topmost layer: Escape closes it and leaves the waiting
    // translation alone; only the next Escape cancels the request.
    app.press("id:title-settings").expect("open the menu");
    app.wait_for("id:title-menu-translate")
        .expect("the menu is open");
    app.press_key("escape").expect("Escape closes the menu");
    app.wait_for_gone("id:title-menu-translate", Duration::from_secs(2))
        .expect("the menu closed");
    assert!(
        app.shows("Waiting for model request approval…"),
        "the menu's Escape did not cancel the translation: {:?}",
        app.screen().texts()
    );

    // The cancellation token aborts the request, so the task exits and its
    // answer is refused; only then does the test release the response.
    let finished_before = mt_app::test_vault::translation_tasks_finished();
    app.press_key("escape").expect("Escape cancels the wait");
    app.wait_for("text:Cancelled — nothing will be applied.")
        .expect("the notice says nothing will be applied");
    support::wait_for_marker(
        &mut app,
        "the withdrawn translation to exit",
        Duration::from_secs(10),
        |_| mt_app::test_vault::translation_tasks_finished() > finished_before,
    );
    release_response.send(()).expect("release the late answer");
    assert!(
        !app.shows("你好"),
        "the late translation was discarded: {:?}",
        app.screen().texts()
    );
    assert!(
        app.shows("# Hello"),
        "the document was not changed: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.shows("Waiting for model request approval…"),
        "the wait ended"
    );
}

#[test]
fn escape_aborts_an_in_flight_translation_request() {
    let fixture = support::AppFixture::new();
    let provider = serve(1, |_, _| CannedResponse::Hold);
    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    configure_translation(&fixture, &document, provider.base_url());

    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start translation");
    app.wait_for("id:consent-card")
        .expect("translation disclosure");
    support::hold_send(&mut app);
    app.wait_for("text:Waiting for model request approval…")
        .expect("the translation is waiting");
    support::wait_for_marker(
        &mut app,
        "the request to reach the server",
        Duration::from_secs(20),
        |_| provider.requests().try_recv().is_ok(),
    );

    app.press_key("escape").expect("Escape cancels the wait");
    app.wait_for("text:Cancelled — nothing will be applied.")
        .expect("the notice says nothing will be applied");
    // The fake holds the connection until the client disconnects or its 10 s
    // read times out. Require disconnection within 5 s instead.
    let disconnect_deadline = Instant::now() + Duration::from_secs(5);
    let disconnect = provider
        .requests()
        .recv_timeout(disconnect_deadline.saturating_duration_since(Instant::now()));
    assert!(
        matches!(&disconnect, Err(RecvTimeoutError::Disconnected))
            && Instant::now() < disconnect_deadline,
        "the cancelled request did not disconnect: {disconnect:?}"
    );
    assert!(
        !app.shows("你好"),
        "the aborted translation was not applied: {:?}",
        app.screen().texts()
    );
    assert!(
        app.shows("# Hello"),
        "the document was not changed: {:?}",
        app.screen().texts()
    );
}

#[test]
fn escape_keeps_the_single_flight_slot_until_the_request_exits() {
    let fixture = support::AppFixture::new();
    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    configure_translation(&fixture, &document, "http://127.0.0.1:1/v1/");

    let release = fixture.config().join("release-translation-start");
    mt_app::test_vault::gate_translation_start(&release);
    let starts_before = mt_app::test_vault::translation_starts_reached();

    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start translation");
    app.wait_for("id:consent-card")
        .expect("translation disclosure");
    support::hold_send(&mut app);
    support::wait_for_marker(
        &mut app,
        "the translation to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::translation_starts_reached() > starts_before,
    );

    app.press_key("escape").expect("Escape cancels the wait");
    app.wait_for("text:Cancelled — nothing will be applied.")
        .expect("the notice says nothing will be applied");

    app.press("id:title-settings").expect("open the menu");
    app.wait_for("id:title-menu-translate")
        .expect("the menu is open");
    assert!(
        app.screen()
            .accessibility_state("id:title-menu-translate")
            .expect("the Translate row's state")
            .disabled,
        "the cancelled request keeps the single-flight slot: {:?}",
        app.screen().texts()
    );

    let finished_before = mt_app::test_vault::translation_tasks_finished();
    std::fs::write(&release, b"").expect("let the old request exit");
    support::wait_for_marker(
        &mut app,
        "the old translation to exit",
        Duration::from_secs(20),
        |_| mt_app::test_vault::translation_tasks_finished() > finished_before,
    );

    app.press("id:title-menu-translate")
        .expect("start the next translation");
    app.wait_for("id:consent-card")
        .expect("the next translation starts after the exit");
}

fn open_context(app: &mut Headless) {
    app.press("id:title-settings").expect("open the title menu");
    app.press("id:title-menu-context").expect("open Context");
    app.wait_for("id:context-field").expect("the context field");
}

#[test]
fn a_second_escape_while_cancellation_pends_closes_context() {
    let fixture = support::AppFixture::new();
    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    configure_translation(&fixture, &document, "http://127.0.0.1:1/v1/");

    let release = fixture.config().join("release-translation-start");
    mt_app::test_vault::gate_translation_start(&release);
    let starts_before = mt_app::test_vault::translation_starts_reached();

    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    open_context(&mut app);

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start translation");
    app.wait_for("id:consent-card")
        .expect("translation disclosure");
    support::hold_send(&mut app);
    support::wait_for_marker(
        &mut app,
        "the translation to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::translation_starts_reached() > starts_before,
    );

    app.press_key("escape").expect("Escape cancels the wait");
    app.wait_for("text:Cancelled — nothing will be applied.")
        .expect("the notice says nothing will be applied");
    assert!(
        app.screen().matches("id:context-field").expect("selector"),
        "the cancelling Escape closed Context: {:?}",
        app.screen().texts()
    );

    app.press_key("escape").expect("the second Escape");
    app.wait_for_gone("id:context-field", Duration::from_secs(5))
        .expect("the second Escape closes the Context field while cancellation pends");

    let finished_before = mt_app::test_vault::translation_tasks_finished();
    std::fs::write(&release, b"").expect("release the parked translation");
    support::wait_for_marker(
        &mut app,
        "the parked translation to exit",
        Duration::from_secs(20),
        |_| mt_app::test_vault::translation_tasks_finished() > finished_before,
    );
}

#[test]
fn a_translation_cancelled_before_it_starts_never_reaches_the_wire() {
    let fixture = support::AppFixture::new();
    let provider = serve(1, |_, _| {
        CannedResponse::json(translation_body("[\"你好\"]"))
    });
    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    configure_translation(&fixture, &document, provider.base_url());

    let release = fixture.config().join("release-translation-start");
    mt_app::test_vault::gate_translation_start(&release);
    let starts_before = mt_app::test_vault::translation_starts_reached();

    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start translation");
    app.wait_for("id:consent-card")
        .expect("translation disclosure");
    support::hold_send(&mut app);
    support::wait_for_marker(
        &mut app,
        "the translation to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::translation_starts_reached() > starts_before,
    );

    app.press_key("escape").expect("Escape cancels the wait");
    app.wait_for("text:Cancelled — nothing will be applied.")
        .expect("the notice says nothing will be applied");

    let finished_before = mt_app::test_vault::translation_tasks_finished();
    std::fs::write(&release, b"").expect("release the parked translation");
    support::wait_for_marker(
        &mut app,
        "the parked translation to exit",
        Duration::from_secs(20),
        |_| mt_app::test_vault::translation_tasks_finished() > finished_before,
    );

    app.idle(Duration::from_millis(300))
        .expect("let a stray connection reach the fake");
    assert_eq!(
        provider.accepted_connections(),
        0,
        "the cancelled translation opened a connection to the loopback server"
    );
}

fn configure_translation(fixture: &support::AppFixture, document: &Path, base_url: &str) {
    std::fs::write(document, "# Hello\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target();
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"translation-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");

    fixture.set_var("MARKTURBO_OPEN", document);
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");
}

fn translation_body(content: &str) -> String {
    serde_json::json!({
        "id": "chatcmpl-translation",
        "object": "chat.completion",
        "model": "translation-model",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": content},
            "finish_reason": "stop"
        }]
    })
    .to_string()
}
