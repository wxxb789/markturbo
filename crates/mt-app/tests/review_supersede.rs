//! A review prepared while one is in flight replaces it: the loading line goes
//! with the superseded request, and its answer never lands.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

mod support;

#[test]
fn a_second_review_replaces_the_loading_state_of_the_first() {
    let output = serde_json::json!({
        "schema_version": "review-v1",
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "keep the document intent",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a reviewed document",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [],
        "clarification_questions": []
    });
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let review_text = output.to_string();
    let (release_response, response_waiting) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_http_body(&mut stream);
        // The answer is held back: the loading line must be up while the test
        // prepares the next review.
        response_waiting
            .recv_timeout(Duration::from_secs(20))
            .expect("release the superseded answer");
        write_review_json(&mut stream, &review_text);
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Plan\nA document under review.\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\n"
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
    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card").expect("Review disclosure");
    let superseded_checked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let checked = superseded_checked.clone();
    mt_app::test_vault::on_review_generation_checked(move || {
        checked.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    support::hold_send(&mut app);
    app.wait_for("id:review-cancel").expect("the loading line");

    // Another Review, pressed while the first is in flight.
    app.press("id:title-review").expect("open Review again");
    app.wait_for("id:consent-card").expect("the new disclosure");
    app.wait_for_gone("id:review-cancel", Duration::from_secs(2))
        .expect("the superseded loading line goes");

    // The superseded answer arrives (the loopback held it back) and changes
    // nothing: no result, and the new disclosure still waits.
    release_response
        .send(())
        .expect("release the superseded answer");
    support::wait_for_marker(
        &mut app,
        "the superseded answer to reach its generation check",
        Duration::from_secs(10),
        |_| superseded_checked.load(std::sync::atomic::Ordering::SeqCst),
    );
    // The task runs on the engine thread: the flush is handled after the
    // current turn, so the result branch has decided before the assertions.
    app.settle();
    let ids: Vec<String> = app
        .screen()
        .layout_nodes()
        .iter()
        .filter_map(|node| node.test_id.as_deref().map(str::to_owned))
        .collect();
    assert!(
        !ids.iter().any(|id| id == "review-prepare"),
        "the superseded result must never land: {ids:?}"
    );
    assert!(
        ids.iter().any(|id| id == "consent-card"),
        "the new disclosure stays up: {ids:?}"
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

fn write_review_json(stream: &mut TcpStream, output: &str) {
    let response = serde_json::json!({
        "id": "chatcmpl-review",
        "object": "chat.completion",
        "model": "review-model",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": output},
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
