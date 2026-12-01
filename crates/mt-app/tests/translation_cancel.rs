//! Escape on a waiting Translation closes the wait, discards the late answer
//! by its cancellation token, and says nothing will be applied.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

mod support;

static TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn escape_discards_a_late_translation() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let (release_response, response_waiting) = mpsc::channel();
    let (answer_read, _answer_read_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_http_body(&mut stream);
        response_waiting
            .recv_timeout(Duration::from_secs(20))
            .expect("release the translation");
        write_json(&mut stream, "[\"你好\"]");
        // `connection: close` makes the client close after reading, which
        // signals the late answer was read and only its stale check is left.
        let _ = stream.read(&mut [0u8; 1]);
        let _ = answer_read.send(());
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Hello\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"translation-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");

    let mut app = fixture.start_with(support::Start::new().open(&document));
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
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
    let superseded = mt_app::state::translation_superseded();
    app.press_key("escape").expect("Escape cancels the wait");
    app.wait_for("text:Cancelled — nothing will be applied.")
        .expect("the notice says nothing will be applied");
    support::wait_for_marker(
        &mut app,
        "the withdrawn translation to be dropped",
        Duration::from_secs(10),
        |_| mt_app::state::translation_superseded() > superseded,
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
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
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
    std::fs::write(&document, "# Hello\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        config.path().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"translation-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");

    // SAFETY: TEST_LOCK serializes app lifetimes and environment changes.
    unsafe {
        std::env::set_var("MARKTURBO_OPEN", &document);
        std::env::set_var("MARKTURBO_CONFIG_DIR", config.path());
        std::env::set_var("MARKTURBO_DATA_DIR", config.path().join("data"));
        std::env::set_var(
            "MARKTURBO_TEST_LOCK_NAMESPACE",
            std::process::id().to_string(),
        );
        std::env::set_var("OPENAI_API_KEY", "loopback-test-key");
    }

    let mut app =
        Headless::start(EngineConfig::new(Root::of::<mt_app::App>())).expect("start the app");
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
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
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Hello\n").expect("write fixture");
    let base_url = "http://127.0.0.1:1/v1/";
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        config.path().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"translation-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");

    // SAFETY: TEST_LOCK serializes app lifetimes and environment changes.
    unsafe {
        std::env::set_var("MARKTURBO_OPEN", &document);
        std::env::set_var("MARKTURBO_CONFIG_DIR", config.path());
        std::env::set_var("MARKTURBO_DATA_DIR", config.path().join("data"));
        std::env::set_var(
            "MARKTURBO_TEST_LOCK_NAMESPACE",
            std::process::id().to_string(),
        );
        std::env::set_var("OPENAI_API_KEY", "loopback-test-key");
    }

    let release = config.path().join("release-translation-start");
    mt_app::test_vault::gate_translation_start(&release);
    let starts_before = mt_app::test_vault::translation_starts_reached();

    let mut app =
        Headless::start(EngineConfig::new(Root::of::<mt_app::App>())).expect("start the app");
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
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
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Hello\n").expect("write fixture");
    let base_url = "http://127.0.0.1:1/v1/";
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        config.path().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"translation-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");

    // SAFETY: TEST_LOCK serializes app lifetimes and environment changes.
    unsafe {
        std::env::set_var("MARKTURBO_OPEN", &document);
        std::env::set_var("MARKTURBO_CONFIG_DIR", config.path());
        std::env::set_var("MARKTURBO_DATA_DIR", config.path().join("data"));
        std::env::set_var(
            "MARKTURBO_TEST_LOCK_NAMESPACE",
            std::process::id().to_string(),
        );
        std::env::set_var("OPENAI_API_KEY", "loopback-test-key");
    }

    let release = config.path().join("release-translation-start");
    mt_app::test_vault::gate_translation_start(&release);
    let starts_before = mt_app::test_vault::translation_starts_reached();

    let mut app =
        Headless::start(EngineConfig::new(Root::of::<mt_app::App>())).expect("start the app");
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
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
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).expect("non-blocking probe");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Hello\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        config.path().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"translation-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");

    // SAFETY: TEST_LOCK serializes app lifetimes and environment changes.
    unsafe {
        std::env::set_var("MARKTURBO_OPEN", &document);
        std::env::set_var("MARKTURBO_CONFIG_DIR", config.path());
        std::env::set_var("MARKTURBO_DATA_DIR", config.path().join("data"));
        std::env::set_var(
            "MARKTURBO_TEST_LOCK_NAMESPACE",
            std::process::id().to_string(),
        );
        std::env::set_var("OPENAI_API_KEY", "loopback-test-key");
    }

    let release = config.path().join("release-translation-start");
    mt_app::test_vault::gate_translation_start(&release);
    let starts_before = mt_app::test_vault::translation_starts_reached();

    let mut app =
        Headless::start(EngineConfig::new(Root::of::<mt_app::App>())).expect("start the app");
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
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

    match listener.accept() {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
        Ok((mut stream, _)) => {
            let mut bytes = Vec::new();
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let _ = stream.read_to_end(&mut bytes);
            panic!(
                "the cancelled translation reached the loopback server: {} bytes",
                bytes.len()
            );
        }
        Err(error) => panic!("the loopback probe failed: {error}"),
    }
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

fn write_json(stream: &mut TcpStream, content: &str) {
    let response = serde_json::json!({
        "id": "chatcmpl-translation",
        "object": "chat.completion",
        "model": "translation-model",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": content},
            "finish_reason": "stop"
        }]
    })
    .to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        response.len(),
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}
