//! Escape on a waiting Translation closes the wait, discards the late answer
//! by its cancellation token, and says nothing will be applied.

use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use mt_core::test_support::loopback::{CannedResponse, serve};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

mod support;

#[test]
fn escape_discards_a_late_translation() {
    let _guard = mt_app::test_env::lock();
    let (release_response, response_waiting) = mpsc::channel();
    let provider = serve(1, move |_, _| {
        response_waiting
            .recv_timeout(Duration::from_secs(20))
            .expect("release the translation");
        CannedResponse::json(translation_body("[\"你好\"]"))
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    configure_translation(config.path(), &document, provider.base_url());

    let mut app = start_translation_app();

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
    let _guard = mt_app::test_env::lock();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let (aborted_tx, aborted) = mpsc::channel();
    let (started_tx, started) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_http_body(&mut stream);
        let _ = started_tx.send(());
        stream
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("bounded read");
        let mut byte = [0_u8; 1];
        for _ in 0..200 {
            match stream.read(&mut byte) {
                Ok(0) => {
                    let _ = aborted_tx.send(());
                    return;
                }
                Ok(_) => {}
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        || error.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_) => {
                    let _ = aborted_tx.send(());
                    return;
                }
            }
        }
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    configure_translation(config.path(), &document, &base_url);

    let mut app = start_translation_app();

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
        |_| started.try_recv().is_ok(),
    );

    app.press_key("escape").expect("Escape cancels the wait");
    app.wait_for("text:Cancelled — nothing will be applied.")
        .expect("the notice says nothing will be applied");
    aborted
        .recv_timeout(Duration::from_secs(10))
        .expect("the cancelled request is aborted");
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
    let _guard = mt_app::test_env::lock();
    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    configure_translation(config.path(), &document, "http://127.0.0.1:1/v1/");

    let release = config.path().join("release-translation-start");
    mt_app::test_vault::gate_translation_start(&release);
    let starts_before = mt_app::test_vault::translation_starts_reached();

    let mut app = start_translation_app();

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
    let _guard = mt_app::test_env::lock();
    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    configure_translation(config.path(), &document, "http://127.0.0.1:1/v1/");

    let release = config.path().join("release-translation-start");
    mt_app::test_vault::gate_translation_start(&release);
    let starts_before = mt_app::test_vault::translation_starts_reached();

    let mut app = start_translation_app();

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
    let _guard = mt_app::test_env::lock();
    let provider = serve(1, |_, _| {
        CannedResponse::json(translation_body("[\"你好\"]"))
    });
    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    configure_translation(config.path(), &document, provider.base_url());

    let release = config.path().join("release-translation-start");
    mt_app::test_vault::gate_translation_start(&release);
    let starts_before = mt_app::test_vault::translation_starts_reached();

    let mut app = start_translation_app();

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

    assert!(
        provider.requests().try_recv().is_err(),
        "the cancelled translation reached the loopback server"
    );
}

fn configure_translation(config: &Path, document: &Path, base_url: &str) {
    std::fs::write(document, "# Hello\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target();
    std::fs::write(
        config.join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"translation-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");

    // SAFETY: Every caller holds the shared test environment lock for the app's lifetime.
    unsafe {
        std::env::set_var("MARKTURBO_OPEN", document);
        std::env::set_var("MARKTURBO_CONFIG_DIR", config);
        std::env::set_var("MARKTURBO_DATA_DIR", config.join("data"));
        std::env::set_var(
            "MARKTURBO_TEST_LOCK_NAMESPACE",
            std::process::id().to_string(),
        );
        std::env::set_var("OPENAI_API_KEY", "loopback-test-key");
    }
}

fn start_translation_app() -> Headless {
    let mut app =
        Headless::start(EngineConfig::new(Root::of::<mt_app::App>())).expect("start the app");
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app
}

fn read_http_body(stream: &mut TcpStream) -> Vec<u8> {
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
    let mut content_length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).expect("read header");
        if line == "\r\n" || line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse().expect("content length");
        }
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).expect("read body");
    body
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
