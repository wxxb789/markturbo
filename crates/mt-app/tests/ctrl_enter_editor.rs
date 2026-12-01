//! `Ctrl+Enter` from the focused source editor runs the app's command for the
//! state on screen — `Review`, the Revision field's `Done` — and never edits
//! the text. The editor binds `mod+enter` (insert a line below) every time it
//! takes the focus, so the app binds again after it, and the tests move the
//! focus away and back.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use nsh_core::element::{Idiom, Os};
use nsh_testing::Headless;

mod support;

const SOURCE: &str = "Original\nUnchanged\n";
const EDITOR: &str = "label:Markdown source";

/// The app on `SOURCE`, with a loopback provider that answers a Review with
/// no findings and a Revision of two changes. The temporary directory lives
/// as long as the returned guards.
fn start(fixture: &support::AppFixture) -> (Headless, tempfile::TempDir) {
    let review = serde_json::json!({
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
    })
    .to_string();
    let revision = serde_json::json!({
        "schema_version": "revision-v1",
        "groups": [{
            "rationale": "Use the reviewed title.",
            "edits": [{
                "range": {"start": 0, "end": 8},
                "expected_source": "Original",
                "replacement": "Revised"
            }]
        }, {
            "rationale": "Change the second line.",
            "edits": [{
                "range": {"start": 9, "end": 18},
                "expected_source": "Unchanged",
                "replacement": "Changed"
            }]
        }],
        "question_coverage": []
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                return;
            };
            let body = read_http_body(&mut stream);
            let request: serde_json::Value =
                serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
            if request["stream"].as_bool().unwrap_or(false) {
                write_sse(&mut stream, &revision);
            } else {
                write_review_json(&mut stream, &review);
            }
        }
    });
    let directory = tempfile::tempdir().expect("document dir");
    let document = directory.path().join("plan.md");
    std::fs::write(&document, SOURCE).expect("write document");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target();
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\n"
        ),
    )
    .expect("write settings");
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");
    let start = support::Start::new()
        .os(Os::Linux)
        .idiom(Idiom::Desktop)
        .viewport(1440.0, 900.0);
    let mut app = fixture.start_with(start.open(&document));
    app.wait_for(EDITOR).expect("the source editor");
    app.settle();
    (app, directory)
}

/// The keyboard focus into the source editor, as a click into it gives it:
/// nothing typed.
fn focus_editor(app: &mut Headless) {
    app.type_text(EDITOR, "").expect("focus the editor");
    app.settle();
}

/// The focus out of the editor (into the palette's line) and back.
fn blur_and_refocus_editor(app: &mut Headless) {
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "")
        .expect("the focus moves to the palette's line");
    // Escape belongs to the consent card's layer first (contract order), so
    // submit the listed file: it closes the palette without the card.
    app.submit("id:palette-input")
        .expect("close the palette by opening the file");
    app.wait_for_gone("id:palette", Duration::from_secs(2))
        .expect("the palette closed");
    focus_editor(app);
}

/// The editor's lines as drawn (the gutter's line numbers left out).
fn editor_lines(app: &Headless) -> Vec<String> {
    let all = app
        .screen()
        .count("id:source-editor >> text:/.*/")
        .expect("line selector");
    let numbers = app
        .screen()
        .count(r"id:source-editor >> text:/^\d+$/")
        .expect("gutter selector");
    // Each line the fixtures can hold, in the fixtures' order, then the
    // empty lines; every drawn line must be one of them.
    let mut lines = Vec::new();
    for line in SOURCE_LINES {
        if app
            .screen()
            .matches(&format!("id:source-editor >> text:/^{line}$/"))
            .expect("line selector")
        {
            lines.push(line.to_string());
        }
    }
    let empty = app
        .screen()
        .count("id:source-editor >> text:/^$/")
        .expect("empty-line selector");
    lines.extend(std::iter::repeat_n(String::new(), empty));
    assert_eq!(
        lines.len(),
        all - numbers,
        "every drawn line is one the fixtures know: {:?}",
        app.screen().texts()
    );
    lines
}

/// The texts a line of the fixtures can hold.
const SOURCE_LINES: [&str; 4] = ["Original", "Revised", "Unchanged", "Changed"];

/// `text`'s lines as the editor draws them: the last line is the empty one
/// after the final line break.
fn lines(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_owned).collect()
}

fn cancel_card(app: &mut Headless) {
    app.press("id:consent-cancel-button").expect("press Cancel");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");
}

fn close_card_with_key(app: &mut Headless, key: &str) {
    app.press_key(key).expect("a key");
    assert!(
        app.wait_for_gone("id:consent-card", Duration::from_secs(2))
            .is_ok(),
        "{key} cancels the card opened from the editor: {:?}",
        app.screen().texts()
    );
}

fn is_dirty(app: &Headless) -> bool {
    app.screen()
        .matches("id:title-dirty")
        .expect("dirty selector")
}

/// `Ctrl+Enter` with the editor focused, then `Review` must be on screen
/// and the text exactly as it was.
fn ctrl_enter_reviews(app: &mut Headless, what: &str) {
    let lines = editor_lines(app);
    let dirty = is_dirty(app);
    app.press_key("ctrl+enter").expect("ctrl+enter");
    assert!(
        app.wait_for_within("id:consent-card", Duration::from_secs(2))
            .is_ok(),
        "{what}: Ctrl+Enter from the focused editor starts Review: {:?}",
        app.screen().texts()
    );
    assert_eq!(editor_lines(app), lines, "{what}: the text is untouched");
    assert_eq!(is_dirty(app), dirty, "{what}: the dirty flag is untouched");
}

#[test]
fn ctrl_enter_from_the_focused_editor_starts_review_after_every_refocus() {
    let fixture = support::AppFixture::new();
    let (mut app, _directory) = start(&fixture);
    focus_editor(&mut app);
    assert_eq!(editor_lines(&app), lines(SOURCE), "the document is loaded");
    assert!(!is_dirty(&app), "a focus edits nothing");
    ctrl_enter_reviews(&mut app, "first focus");
    assert_eq!(editor_lines(&app), lines(SOURCE));
    assert!(!is_dirty(&app));

    // The card opened from the editor answers its own keys: Escape and
    // Enter cancel it (the editor's Enter would insert a line), as Cancel
    // does. The editor's keys are bound again on every focus, and the
    // shortcut must stay the app's after each.
    close_card_with_key(&mut app, "escape");
    for (cycle, key) in ["enter", ""].into_iter().enumerate() {
        blur_and_refocus_editor(&mut app);
        ctrl_enter_reviews(&mut app, &format!("refocus {cycle}"));
        if key.is_empty() {
            cancel_card(&mut app);
        } else {
            close_card_with_key(&mut app, key);
        }
    }
    assert_eq!(
        editor_lines(&app),
        lines(SOURCE),
        "no line was ever inserted"
    );
    assert!(!is_dirty(&app), "and the document is still clean");
}

#[test]
fn ctrl_enter_from_the_focused_editor_is_done_while_hunks_are_docked() {
    let fixture = support::AppFixture::new();
    let (mut app, _directory) = start(&fixture);
    app.press("id:title-review").expect("start review");
    app.wait_for("id:consent-card").expect("review disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("review ready");
    app.press("label:Prepare revision")
        .expect("prepare revision");
    app.wait_for("text:Ask for a revision?")
        .expect("revision disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:revision-accept", Duration::from_secs(20))
        .expect("the hunks arrive");
    app.press("label:Accept").expect("accept the first hunk");
    app.wait_for("text:1 of 2 decided").expect("one decided");
    let decided = lines("Revised\nUnchanged\n");
    assert_eq!(editor_lines(&app), decided, "the accepted hunk is written");

    focus_editor(&mut app);
    blur_and_refocus_editor(&mut app);
    app.press_key("ctrl+enter").expect("ctrl+enter");
    assert!(
        app.wait_for("text:/^Approved changes applied to the document/")
            .is_ok(),
        "Ctrl+Enter from the focused editor is Done: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        editor_lines(&app),
        decided,
        "only the decided hunk changed the text: {:?}",
        app.screen().texts()
    );
}

fn read_http_body(stream: &mut TcpStream) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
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
    write_response(stream, "application/json", response.as_bytes());
}

fn write_sse(stream: &mut TcpStream, output: &str) {
    let mut events = String::from("data: ");
    events.push_str(
        &serde_json::json!({
            "id": "chatcmpl-revision",
            "object": "chat.completion.chunk",
            "model": "review-model",
            "choices": [{"index": 0, "delta": {"content": output}, "finish_reason": null}]
        })
        .to_string(),
    );
    events.push_str("\n\ndata: [DONE]\n\n");
    write_response(stream, "text/event-stream", events.as_bytes());
}

fn write_response(stream: &mut TcpStream, content_type: &str, body: &[u8]) {
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len(),
    );
    let _ = stream.write_all(body);
    let _ = stream.flush();
}
