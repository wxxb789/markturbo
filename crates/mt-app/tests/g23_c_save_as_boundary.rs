//! A result computed for an old source must not land after Save As, even when
//! the text and revision match: Save As closes the originating tab and opens
//! the saved copy under a new tab id, the source identity the in-flight work
//! was bound to.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use nsh_engine::{EngineConfig, Points, Root};
use nsh_testing::Headless;

mod support;

const TIMEOUT: Duration = Duration::from_secs(20);

#[test]
fn a_translation_result_does_not_land_after_save_as() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let (request_arrived, arrived) = std::sync::mpsc::channel();
    let (release_response, response_ready) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_http_body(&mut stream);
        request_arrived.send(()).expect("report the request");
        response_ready
            .recv_timeout(Duration::from_secs(30))
            .expect("release the response after Save As");
        write_json(&mut stream, "[\"你好\"]");
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    let saved_as = dir.path().join("saved-as.md");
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

    // SAFETY: this binary has one test.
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
    app.set_viewport(nsh_core::Size::new(Points(1280.0), Points(800.0)))
        .expect("wide viewport");
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start translation");
    app.wait_for("id:consent-card")
        .expect("translation disclosure");
    support::hold_send(&mut app);

    let deadline = Instant::now() + TIMEOUT;
    while arrived.try_recv().is_err() {
        assert!(
            Instant::now() < deadline,
            "the translation request never left: {:?}",
            app.screen().texts()
        );
        app.next_change(Duration::from_millis(25)).expect("settle");
    }

    // Save As while the request is out: the buffer and its text are unchanged,
    // only the tab identity moves.
    app.on_pick_save_path(Some(saved_as.clone()))
        .expect("pick the Save As destination");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-save-as").expect("Save As");
    app.wait_for("text:saved-as.md").expect("the tab moved");
    support::wait_for_file(
        &mut app,
        &saved_as,
        |text| text == "# Hello\n",
        "Save As never wrote the unchanged buffer",
        TIMEOUT,
    );

    release_response.send(()).expect("release the response");

    app.wait_for_within(
        "text:Model request cancelled because the document closed",
        TIMEOUT,
    )
    .expect("the old answer is refused");
    assert!(
        app.screen()
            .matches("id:source-editor >> text:# Hello")
            .expect("selector"),
        "the late translation must not land: {:?}",
        app.screen().texts()
    );
    assert!(!app.shows("你好"), "the old answer landed");
    assert_eq!(
        std::fs::read_to_string(&saved_as).expect("read the saved file"),
        "# Hello\n"
    );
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
