//! Review results are kept work: a result belongs to the tab that asked,
//! reopens after the field closes, goes stale when the document moves, and a
//! newer Review supersedes the loading one; the hint and glow timers step
//! independently.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use mt_core::recovery::RecoveryKey;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

mod support;

const SKILL: &str = "---\nname: tool\ndescription: Runs the tool.\n---\n# Tool\n\nFollow [the guide](references/guide.md).\n";

#[test]
fn a_package_missing_a_referenced_file_is_reviewed_as_partial() {
    let output = serde_json::json!({
        "schema_version": "review-v1",
        "scope": {"kind": "agent_skill_package"},
        "understood_intent": {
            "stated_goal": "run the tool",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a reviewed skill",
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
    let (bodies, received) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                return;
            };
            let body = read_http_body(&mut stream);
            let _ = bodies.send(String::from_utf8_lossy(&body).into_owned());
            write_review_json(&mut stream, &review_text);
        }
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let skill_root = dir.path().join("tool");
    std::fs::create_dir_all(skill_root.join("references")).expect("skill directory");
    let skill = skill_root.join("SKILL.md");
    std::fs::write(&skill, SKILL).expect("write the skill");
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

    let mut app = fixture.start_with(support::Start::new().open(&skill));
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // An Agent Skill is reviewed as one package: Review selection says so
    // and prepares nothing.
    app.type_text("label:Markdown source", "")
        .expect("focus the editor");
    app.press_key("ctrl+a").expect("select all");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-review-selection")
        .expect("Review selection");
    app.wait_for("text:An Agent Skill is reviewed as one package: use Review.")
        .expect("the package is reviewed whole");
    assert!(
        !app.screen()
            .matches("id:consent-card")
            .expect("the selector"),
        "nothing was prepared"
    );
    assert!(
        !app.screen()
            .matches("id:review-unavailable")
            .expect("the selector"),
        "not a failure to prepare"
    );

    // The consent names the omission among what stays.
    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card").expect("package disclosure");
    app.wait_for("id:consent-row-stays")
        .expect("the omission is disclosed");
    assert!(app.shows("references/guide.md"), "the omitted path");
    assert!(app.shows("referenced file not found"), "why it is not sent");
    support::hold_send(&mut app);
    let body = received
        .recv_timeout(Duration::from_secs(20))
        .expect("the request reached the endpoint");
    assert!(
        body.contains("Follow [the guide]"),
        "the entrypoint is sent"
    );
    app.wait_for_within("text:run the tool", Duration::from_secs(20))
        .expect("the result");
    app.wait_for("id:review-partial")
        .expect("the result is labelled partial");
    assert!(app.shows("Partial review"), "the label's copy");

    // With the referenced file present, the package is whole and so is the
    // result.
    std::fs::write(skill_root.join("references").join("guide.md"), "Guide.\n")
        .expect("add the guide");
    app.press("id:title-review").expect("Review again");
    app.wait_for("id:consent-card").expect("package disclosure");
    assert!(
        app.wait_for_gone("id:consent-row-stays", Duration::from_secs(2))
            .is_ok(),
        "nothing stays behind"
    );
    support::hold_send(&mut app);
    let body = received
        .recv_timeout(Duration::from_secs(20))
        .expect("the second request reached the endpoint");
    assert!(body.contains("Guide."), "the supporting file is sent");
    app.wait_for_within("text:run the tool", Duration::from_secs(20))
        .expect("the second result");
    assert!(
        app.wait_for_gone("id:review-partial", Duration::from_secs(2))
            .is_ok(),
        "a complete package is not labelled partial"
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

static TEST_LOCK: Mutex<()> = Mutex::new(());

const RESULT: &str = "keep the document intent";

// Whether the cancelled Review's task evaluated its generation check, set by
// the test-vault hook (`test_vault::on_review_generation_checked`) the task
// runs right after the check — the synchronization point the assertions
// need, instead of the transport's EOF.
static LATE_GENERATION_CHECKED: AtomicBool = AtomicBool::new(false);

#[test]
fn a_preserved_review_reopens_and_escapes_the_wait() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let output = serde_json::json!({
        "schema_version": "review-v1",
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": RESULT,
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
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let (release_late, late_waiting) = mpsc::channel();
    let server = std::thread::spawn(move || -> std::io::Result<usize> {
        for request in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                return Ok(0);
            };
            let _ = read_http_body(&mut stream);
            if request == 2 {
                late_waiting
                    .recv_timeout(Duration::from_secs(20))
                    .expect("release the late review");
            }
            write_review_json(&mut stream, &output);
            if request == 2 {
                // The response is written; whether the client reads it is
                // not the test's business — the test-side hook reports when
                // the Review task reached its generation check.
                return Ok(0);
            }
        }
        Ok(0)
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    let other = dir.path().join("other.md");
    std::fs::write(&document, "# Plan\nA document under review.\n").expect("write fixture");
    std::fs::write(&other, "# Other\n").expect("write other fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        config.path().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\n"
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
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // One Review, then its result is up.
    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card").expect("Review disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("Review result");
    app.wait_for(&format!("text:{RESULT}"))
        .expect("the result's intent");

    // Closing the field hides the result; the titlebar Review reopens it
    // instead of preparing a new one.
    app.press("id:review-close").expect("close the field");
    app.wait_for_gone("id:review-field", Duration::from_secs(2))
        .expect("the field closed");
    app.press("id:title-review").expect("reopen Review");
    app.wait_for("id:review-prepare")
        .expect("the preserved result came back");
    assert!(
        app.screen().matches("id:consent-card") == Ok(false),
        "reopening never starts a new consent: {:?}",
        app.screen().texts()
    );

    // Results belong to their tab: another document shows none, and coming
    // back shows the result again.
    app.press_key("mod+p").expect("open the file palette");
    app.wait_for("id:palette-input").expect("the palette input");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("the other tab");
    app.wait_for_gone("id:review-field", Duration::from_secs(2))
        .expect("no result for another tab");
    app.press_key("mod+p").expect("open the palette again");
    app.type_text("id:palette-input", "plan")
        .expect("filter back to plan.md");
    app.press("id:palette-row").expect("back to plan.md");
    app.wait_for(&format!("text:{RESULT}"))
        .expect("the result shows on its own tab again");

    // A Review completed on another tab does not replace this tab's result:
    // B completes one, and coming back to A still shows A's own result.
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("the other tab");
    app.press("id:title-review")
        .expect("prepare the other tab's Review");
    app.wait_for("id:consent-card").expect("the disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("the other tab's result");
    app.press_key("mod+p").expect("open the palette again");
    app.type_text("id:palette-input", "plan")
        .expect("filter back to plan.md");
    app.press("id:palette-row").expect("back to plan.md");
    app.wait_for(&format!("text:{RESULT}"))
        .expect("plan.md's result survived the other tab's Review");

    // An edit while the new consent card waits leaves the restored result
    // stale.
    app.press("id:title-review")
        .expect("prepare another Review");
    app.wait_for("id:consent-card").expect("the new disclosure");
    app.type_text("label:Markdown source", "\nchanged while waiting")
        .expect("the document moves on behind the card");
    app.press("id:consent-cancel-button")
        .expect("cancel the consent");
    app.wait_for_within("id:review-stale", Duration::from_secs(5))
        .expect("the restored result is stale");
    app.wait_for("text:Text changed since this review")
        .expect("the stale banner names the state");

    // Escape on a waiting Review closes the wait. The late answer is
    // discarded by generation, and the notice says nothing was applied.
    app.press("id:review-again").expect("start a fresh Review");
    app.wait_for("id:consent-card").expect("the new disclosure");
    support::hold_send(&mut app);
    app.wait_for("id:review-cancel")
        .expect("the waiting line is up");
    app.press_key("escape").expect("Escape cancels the wait");
    app.wait_for_gone("id:review-field", Duration::from_secs(2))
        .expect("the cancelled field closed");
    app.wait_for("text:Cancelled — nothing will be applied.")
        .expect("the notice says nothing will be applied");
    let notice = || {
        app.screen()
            .texts()
            .into_iter()
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(
        !notice().contains("recall"),
        "the notice never claims a recall: {:?}",
        notice()
    );

    // The loopback answer arrives after the cancel and changes nothing, and
    // it cannot be reopened as a result. The Review task's generation check
    // is where that is decided; the test-vault hook reports it.
    mt_app::test_vault::on_review_generation_checked(|| {
        LATE_GENERATION_CHECKED.store(true, Ordering::SeqCst);
    });
    release_late.send(()).expect("release the late answer");
    let _ = server.join();
    // A plain poll rechecks the marker itself: the engine's own wait can
    // report a timeout even after the marker is set, when no interface
    // batch follows it.
    let deadline = Instant::now() + Duration::from_secs(20);
    while !LATE_GENERATION_CHECKED.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < deadline,
            "the Review task evaluated the generation check: {:?}",
            app.screen().texts()
        );
        let (flushed, flushed_rx) = mpsc::channel();
        app.engine().control().flush(move |_| {
            let _ = flushed.send(());
        });
        let _ = flushed_rx.recv_timeout(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(10));
    }
    app.settle();
    assert!(
        app.screen().matches("id:review-field") == Ok(false),
        "the late result never lands: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.shows(RESULT) && !app.shows("keep the document intent"),
        "nothing of the late result is shown"
    );
    app.press("id:title-review")
        .expect("Review after the late answer");
    assert!(
        app.wait_for("id:consent-card").is_ok(),
        "the discarded result cannot be reopened; a new Review starts instead: {:?}",
        app.screen().texts()
    );
    assert!(!app.shows(RESULT), "the late result never reappears");
    app.press("id:consent-cancel-button")
        .expect("cancel the new consent");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the consent closed");
}

// A Review on one document blocks the Review entry points of another: no
// consent card opens, the reason is visible, and the first document's answer
// still lands on its own tab.
#[test]
fn a_review_in_flight_elsewhere_blocks_a_second_review() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let output = serde_json::json!({
        "schema_version": "review-v1",
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": RESULT,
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
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let (started_tx, started_rx) = mpsc::sync_channel::<()>(1);
    let (release, waiting) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let Some(mut stream) = accept_within(&listener, Duration::from_secs(20)) else {
            return;
        };
        let _ = read_http_body(&mut stream);
        let _ = started_tx.send(());
        let _ = waiting.recv_timeout(Duration::from_secs(60));
        write_review_json(&mut stream, &output);
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    let other = dir.path().join("other.md");
    std::fs::write(&document, "# Plan\nA document under review.\n").expect("write fixture");
    std::fs::write(&other, "# Other\n").expect("write other fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        config.path().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\n"
        ),
    )
    .expect("write settings");

    // SAFETY: this binary serializes app lifetimes and environment changes
    // behind `TEST_LOCK`.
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

    // A's Review goes out; the server holds the answer.
    app.press("id:title-review").expect("open A's Review");
    app.wait_for("id:consent-card").expect("A's disclosure");
    support::hold_send(&mut app);
    app.wait_for("id:review-cancel").expect("A's waiting line");
    started_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("A's Review reached the server");

    // On B the entry point is disabled and says why: no card, no request.
    app.press_key("mod+p").expect("open the file palette");
    app.wait_for("id:palette-input").expect("the palette input");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("B's tab");
    assert!(
        app.screen()
            .accessibility_state("id:title-review")
            .expect("Review's state")
            .disabled,
        "Review is disabled while another document's Review is in flight"
    );
    app.press_key("mod+enter").expect("Ctrl+Enter on B");
    app.wait_for_within(
        "text:Waiting for Review on another document.",
        Duration::from_secs(5),
    )
    .expect("the reason is shown");
    assert_eq!(
        app.screen().matches("id:consent-card"),
        Ok(false),
        "no consent card opens: {:?}",
        app.screen().texts()
    );

    // A's answer still lands on A; freeing the slot takes B's wait notice
    // with it. The wait is re-stated right before the release so the
    // notice's own fade cannot pass for the slot's clear.
    app.press_key("mod+enter").expect("re-state B's wait");
    app.wait_for_within(
        "text:Waiting for Review on another document.",
        Duration::from_secs(5),
    )
    .expect("the reason is still shown");
    release.send(()).expect("release A's answer");
    app.wait_until(
        "B's Review to stop waiting",
        Duration::from_secs(20),
        |screen| {
            screen
                .accessibility_state("id:title-review")
                .is_ok_and(|state| !state.disabled)
        },
    )
    .expect("the freed slot enables B's Review");
    assert_eq!(
        app.screen()
            .matches("text:Waiting for Review on another document."),
        Ok(false),
        "the wait notice cleared with the slot: {:?}",
        app.screen().texts()
    );
    app.press_key("mod+p").expect("open the palette again");
    app.type_text("id:palette-input", "plan")
        .expect("filter back to plan.md");
    app.press("id:palette-row").expect("back to A");
    app.wait_for("id:title-file >> text:plan.md")
        .expect("A's tab again");
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("A's result landed on A");
    app.wait_for(&format!("text:{RESULT}"))
        .expect("A's result text");
    let _ = server.join();
}

// A late Review result never takes the keyboard from an open consent card:
// the card keeps the focus, a character never reaches the answer field
// behind it, and the card's own handlers still measure `Ctrl+Enter`.
#[test]
fn a_late_review_result_leaves_the_card_its_focus() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let question = "Which audience should this revision prioritize?";
    let output = serde_json::json!({
        "schema_version": "review-v1",
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": RESULT,
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a reviewed document",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [],
        "clarification_questions": [{
            "question": question,
            "priority": "high",
            "impact": null
        }]
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let (release, waiting) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_http_body(&mut stream);
        waiting
            .recv_timeout(Duration::from_secs(20))
            .expect("release the Review answer");
        write_review_json(&mut stream, &output);
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let config = tempfile::tempdir().expect("config dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Plan\nA document under review.\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        config.path().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");

    // SAFETY: this binary serializes app lifetimes and environment changes
    // behind `TEST_LOCK`.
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

    let mut engine = EngineConfig::new(Root::of::<mt_app::App>());
    // A platform that delivers raw key events to the focused card, as the
    // Windows host does: the headless backend does so on `Os::Linux`.
    engine.environment.os = nsh_core::element::Os::Linux;
    engine.environment.idiom = nsh_core::element::Idiom::Desktop;
    let mut app = Headless::start(engine).expect("start the app");
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // A Review goes out; its answer waits.
    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card").expect("Review disclosure");
    support::hold_send(&mut app);
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the Review left with the hold");

    // A Translation consent card opens while the Review is in flight.
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start Translation");
    app.wait_for("id:consent-card")
        .expect("Translation disclosure");
    app.wait_for("text:Send for translation?")
        .expect("the Translation card");

    // The Review's questions arrive behind the card.
    release.send(()).expect("release the Review answer");
    app.wait_for(&format!("text:{question}"))
        .expect("the late questions arrived");
    app.wait(Duration::from_millis(200))
        .expect("the arrival's focus step");

    // The card kept the keyboard: a character never reaches the answer field
    // behind it...
    app.press_key("x").expect("type under the card");
    let answer = app
        .screen()
        .input_text("id:review-answer-input")
        .expect("the answer field's selector");
    assert!(
        answer.is_none_or(str::is_empty),
        "the late result typed behind the card: {answer:?}"
    );
    // ...and the card's own handlers still measure `Ctrl+Enter`.
    app.press_key("ctrl+enter").expect("a tap on the card");
    app.wait_for("text:Nothing was sent.")
        .expect("the card measured the press");
}

fn accept_within(listener: &TcpListener, timeout: Duration) -> Option<TcpStream> {
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let deadline = Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).expect("blocking stream");
                return Some(stream);
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
}

const DOCUMENT: &str = "# Plan\n\nIntro OUTSIDE-BEFORE-SENTINEL.\n\nSELECTED-SENTINEL keep the target words.\n\nAfter OUTSIDE-AFTER-SENTINEL.\n";
const SELECTED: &str = "SELECTED-SENTINEL keep the target words.";

#[test]
fn a_selection_review_sends_only_the_selection_and_anchors_its_findings() {
    let start = DOCUMENT.find(SELECTED).unwrap();
    let end = start + SELECTED.len();
    let output = serde_json::json!({
        "schema_version": "review-v1",
        "scope": {
            "kind": "selection",
            "range": {"start": start, "end": end},
            "missing_context": true
        },
        "understood_intent": {
            "stated_goal": "keep the selected intent",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a reviewed selection",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [{
            "kind": "source",
            "text": "the target words",
            "anchor": {"kind": "document_quote", "quote": "the target words"}
        }],
        "clarification_questions": []
    });
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let review_text = output.to_string();
    let (bodies, received) = mpsc::channel();
    std::thread::spawn(move || {
        // Every request that reaches the endpoint is reported; only a review
        // is answered.
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                return;
            };
            let body = read_http_body(&mut stream);
            let _ = bodies.send(String::from_utf8_lossy(&body).into_owned());
            write_review_json(&mut stream, &review_text);
        }
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let document = dir.path().join("plan.md");
    std::fs::write(&document, DOCUMENT).expect("write fixture");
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

    // With nothing selected, the card offers no selection to switch to.
    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card")
        .expect("document disclosure");
    assert!(
        app.wait_for_gone("id:consent-scope-selection", Duration::from_secs(1))
            .is_ok(),
        "an empty selection is not offered"
    );
    assert!(
        app.shows(&format!("{} B", DOCUMENT.len())),
        "the document's bytes"
    );
    app.press("id:consent-cancel-button").expect("cancel");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");

    // Select the fifth line in the source editor.
    app.type_text("label:Markdown source", "")
        .expect("focus the editor");
    app.press_key("ctrl+home").expect("to the start");
    for _ in 0..4 {
        app.press_key("down").expect("down a line");
    }
    app.press_key("shift+end").expect("select the line");

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-review-selection")
        .expect("Review selection");
    app.wait_for("id:consent-card")
        .expect("selection disclosure");
    app.wait_for("id:consent-scope-selection")
        .expect("the scope says Selection");
    assert!(app.shows("Selection"), "the scope word");
    let selected_bytes = format!("{} B", SELECTED.len());
    assert!(app.shows(&selected_bytes), "exactly the selected bytes");
    assert!(
        app.shows("selected text only"),
        "the row says only the selection leaves"
    );
    assert!(
        !app.shows(&format!("{} B", DOCUMENT.len())),
        "not the document's bytes"
    );

    // The switch rebinds the card to the document and back.
    app.press("label:Document").expect("switch to the document");
    app.wait_for(&format!("text:{} B", DOCUMENT.len()))
        .expect("the document's bytes after the switch");
    app.press("label:Selection")
        .expect("switch back to the selection");
    app.wait_for(&format!("text:{selected_bytes}"))
        .expect("the selection's bytes again");

    support::hold_send(&mut app);
    let body = received
        .recv_timeout(Duration::from_secs(20))
        .expect("the request reached the endpoint");
    assert!(body.contains("SELECTED-SENTINEL"), "the selection is sent");
    for outside in [
        "OUTSIDE-BEFORE-SENTINEL",
        "OUTSIDE-AFTER-SENTINEL",
        "# Plan",
    ] {
        assert!(!body.contains(outside), "{outside} stayed on the device");
    }

    app.wait_for_within("text:keep the selected intent", Duration::from_secs(20))
        .expect("the model's stated goal");
    // The finding is anchored inside the selection, on the document's line 5
    // (the selection's own first line would be line 1).
    app.press("id:review-findings-step")
        .expect("step to the finding");
    app.wait_for_within("text:/line 5/", Duration::from_secs(5))
        .expect("the finding names the document's line");
    assert!(
        received.recv_timeout(Duration::from_millis(200)).is_err(),
        "one consent sent one request"
    );
}

/// The document as it is on disk after an external write: two lines above
/// the selection, so its old line and column now point at the intro line.
const RELOADED: &str = "# Plan\n\nINSERTED-LINE-SENTINEL.\n\nIntro OUTSIDE-BEFORE-SENTINEL.\n\nSELECTED-SENTINEL keep the target words.\n\nAfter OUTSIDE-AFTER-SENTINEL.\n";
const NO_SELECTION: &str = "Select text in the source to review a selection.";

/// Select the document's fifth line (from 0: line 4) in the source editor.
fn select_line_five(app: &mut Headless) {
    app.type_text("label:Markdown source", "")
        .expect("focus the editor");
    app.press_key("ctrl+home").expect("to the start");
    for _ in 0..4 {
        app.press_key("down").expect("down a line");
    }
    app.press_key("shift+end").expect("select the line");
}

fn menu(app: &mut Headless, row: &str) {
    app.press("id:title-settings").expect("open the menu");
    app.press(&format!("id:{row}")).expect("the menu row");
}

/// `Review selection` prepares nothing and says so; a plain Review offers no
/// Selection scope.
fn assert_no_selection_review(app: &mut Headless, after: &str) {
    menu(app, "title-menu-review-selection");
    app.wait_for(&format!("text:{NO_SELECTION}"))
        .unwrap_or_else(|_| panic!("after {after}, Review selection asks for a selection"));
    assert!(
        !app.screen()
            .matches("id:consent-card")
            .expect("the selector"),
        "after {after}, no consent card for a selection nobody sees"
    );
    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card")
        .expect("document disclosure");
    assert!(
        app.wait_for_gone("id:consent-scope-selection", Duration::from_secs(1))
            .is_ok(),
        "after {after}, the card offers no Selection scope"
    );
    assert!(
        !app.shows("selected text only"),
        "after {after}, nothing says only a selection leaves"
    );
    app.press("id:consent-cancel-button").expect("cancel");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");
}

#[test]
fn a_selection_the_editor_no_longer_shows_is_not_reviewed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let document = dir.path().join("plan.md");
    let other = dir.path().join("other.md");
    std::fs::write(&document, DOCUMENT).expect("write fixture");
    std::fs::write(&other, "# Other heading\n").expect("write the other file");
    // Nothing is sent in this test: the endpoint is only configured.
    let base_url = "http://127.0.0.1:9/v1/";
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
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
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // After Edit → Split → Preview, the mounted editor's selection is hidden
    // and may not be reviewed. Cycling back makes that same selection visible.
    select_line_five(&mut app);
    app.press("id:title-view").expect("choose Split");
    app.press("id:title-view").expect("choose Preview");
    app.wait_for("id:stage-dock >> id:preview-column")
        .expect("the preview took the stage");
    assert_no_selection_review(&mut app, "the Preview pane");
    // Context over Preview shows the source screen again, so the selection
    // the mounted editor still holds is on screen and is reviewable.
    app.press("id:title-file")
        .expect("open Context over Preview");
    app.wait_for("id:context-field")
        .expect("Context occupies the dock");
    menu(&mut app, "title-menu-review-selection");
    app.wait_for("id:consent-scope-selection")
        .expect("the visible source selection is reviewable");
    app.press("id:consent-cancel-button").expect("cancel");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");
    app.press_key("escape").expect("close Context");
    app.wait_for_gone("id:context-field", Duration::from_secs(2))
        .expect("Context closed");
    app.press("id:title-view").expect("return to Edit");
    app.wait_for("label:Markdown source")
        .expect("the editor is visible again");
    menu(&mut app, "title-menu-review-selection");
    app.wait_for("id:consent-scope-selection")
        .expect("the visible selection was retained");
    app.press("id:consent-cancel-button").expect("cancel");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");

    // Another tab and back remounts the editor too.
    select_line_five(&mut app);
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input").expect("the palette");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.submit("id:palette-input").expect("open other.md");
    app.wait_for("text:/Other heading/").expect("the other tab");
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input").expect("the palette");
    app.type_text("id:palette-input", "plan")
        .expect("filter to plan.md");
    app.submit("id:palette-input").expect("open plan.md");
    app.wait_for("text:/SELECTED-SENTINEL/")
        .expect("back on the plan");
    app.wait_for("label:Markdown source")
        .expect("the plan's source editor");
    assert_no_selection_review(&mut app, "a tab round trip");

    // The text changes under a live selection (Reload from disk): the
    // selection is reviewed where the editor shows it, not at its old line.
    select_line_five(&mut app);
    std::fs::write(&document, RELOADED).expect("the external write");
    menu(&mut app, "title-menu-save");
    app.wait_for("id:conflict-use-disk")
        .expect("the conflict's use-disk choice");
    app.press("label:Use disk version").expect("use the disk");
    app.wait_for("id:guard-reload").expect("the reload guard");
    app.press("id:guard-reload").expect("confirm the reload");
    app.wait_for("text:/INSERTED-LINE-SENTINEL/")
        .expect("the reloaded text");
    menu(&mut app, "title-menu-review-selection");
    app.wait_for("id:consent-scope-selection")
        .expect("the moved selection is still a selection");
    let intro = "Intro OUTSIDE-BEFORE-SENTINEL.";
    assert!(
        app.shows(&format!("{} B", SELECTED.len())),
        "exactly the selected line's bytes, where the editor moved it"
    );
    assert!(
        !app.shows(&format!("{} B", intro.len())),
        "not the line that now sits at the selection's old place"
    );
}

#[test]
fn editing_the_reviewed_document_marks_the_result_stale() {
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
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_http_body(&mut stream);
        write_review_json(&mut stream, &review_text);
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Plan\nPRIVATE-REVIEW-DOCUMENT-SENTINEL\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\nusage-metrics-enabled = true\n"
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
    // Review is the document's one next action in the title row.
    app.press("id:title-review").expect("open Review");
    // Nothing leaves the device before the consent card's hold completes.
    app.wait_for("id:consent-card").expect("Review disclosure");
    support::hold_send(&mut app);
    // The result is up when the field offers its one next action, and the
    // model's understood intent is on screen.
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("Review result");
    app.wait_for("text:keep the document intent")
        .expect("the model's stated goal");

    app.type_text("label:Markdown source", "\n\nLocal edit.")
        .expect("edit the reviewed document");
    // The result's banner says the source moved on under it.
    app.wait_for_within("id:review-stale", Duration::from_secs(5))
        .expect("Review result marked stale");
    app.wait_for("text:Text changed since this review")
        .expect("stale banner names the state");
    // Review again is the one next step: no Revision is prepared from a
    // review of text that is gone.
    app.wait_for_gone("id:review-prepare", Duration::from_secs(5))
        .expect("a stale review offers no Prepare revision");
    app.wait_for("id:review-again").expect("Review again stays");

    let store = fixture.config().join("data/usage.json");
    let stored = std::fs::read_to_string(&store).expect("usage aggregate");
    let json: serde_json::Value = serde_json::from_str(&stored).unwrap();
    let day = json["days"].as_object().unwrap().values().next().unwrap();
    assert_eq!(day["events"]["review_started"], 1);
    assert_eq!(day["events"]["review_completed"], 1);
    assert_eq!(day["review_started"]["document"]["plan"], 1);
    let usage = mt_core::usage::UsageStore::open(true);
    let exported =
        String::from_utf8(usage.export_json(std::time::SystemTime::now()).unwrap()).unwrap();
    for text in [&stored, &exported] {
        for sentinel in [
            "PRIVATE-REVIEW-DOCUMENT-SENTINEL",
            "plan.md",
            "loopback-test-key",
            &base_url,
            &document.to_string_lossy(),
        ] {
            assert!(
                !text.contains(sentinel),
                "prohibited content entered usage data"
            );
        }
    }
}

#[test]
fn an_external_reload_marks_the_result_stale_without_dirtying_the_tab() {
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
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_http_body(&mut stream);
        write_review_json(&mut stream, &review_text);
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Plan\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(&base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\nusage-metrics-enabled = true\n"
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
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("Review result");
    app.wait_for("text:keep the document intent")
        .expect("the model's stated goal");

    // A clean tab: an external write reloads it, and the result must stop
    // presenting itself as current — without a dirty mark or a recovery
    // record.
    std::fs::write(&document, "# Plan\nexternal addition\n").expect("external write");
    app.wait_for_within("id:review-stale", Duration::from_secs(20))
        .expect("the reloaded Review result is stale");
    app.wait_for("text:external addition")
        .expect("the reloaded text");
    assert!(
        !app.screen().matches("id:title-dirty").expect("selector"),
        "a reload does not dirty the tab: {:?}",
        app.screen().texts()
    );
    app.wait_for_gone("id:review-prepare", Duration::from_secs(5))
        .expect("a stale review offers no Prepare revision");
    app.wait_for("id:review-again").expect("Review again stays");

    if cfg!(windows) {
        app.wait(Duration::from_secs(3))
            .expect("let the checkpoint tick run");
        let record = mt_core::runtime_paths::recovery_dir()
            .expect("the recovery directory")
            .join(format!(
                "{}.mtrecovery",
                RecoveryKey::for_path(&mt_core::workspace::long_path(&document)).as_str()
            ));
        assert!(
            !record.exists(),
            "a reload must not re-create a recovery record"
        );
    }
}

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

#[test]
fn the_hint_timer_advances_while_the_glow_clock_is_stopped_and_steps_after_the_review() {
    let output = serde_json::json!({
        "schema_version": "review-v1",
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": RESULT,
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
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let review_text = output;
    // The second Review's answer waits until the test releases it, so the
    // field is observably busy while the glow clock should still step.
    let (release, waiting) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        for request in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = read_http_body(&mut stream);
            if request == 1 {
                let _ = waiting.recv_timeout(Duration::from_secs(30));
            }
            write_review_json(&mut stream, &review_text);
        }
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
    // A platform that delivers raw key events to the focused card, as the
    // Windows host does: the headless backend does so on `Os::Linux`.
    let mut app = fixture.start_with(
        support::Start::new()
            .os(nsh_core::element::Os::Linux)
            .idiom(nsh_core::element::Idiom::Desktop)
            .manual_clock()
            .open(&document),
    );
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // One Review, then its result is up and its glow clock is stepping.
    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card").expect("Review disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("Review result");
    app.wait_for(&format!("text:{RESULT}"))
        .expect("the result's intent");
    app.run_for(Duration::from_millis(500))
        .expect("the glow clock steps");
    let stepped = mt_app::test_vault::glow_ticks();
    app.run_for(Duration::from_millis(500))
        .expect("the glow clock steps again");
    assert!(
        mt_app::test_vault::glow_ticks() > stepped,
        "the glow clock keeps stepping while a result is live"
    );

    // A fresh Review runs while the stale result's light still shows: the
    // card's own focus step and the wait's hint keep slots of their own.
    app.type_text("label:Markdown source", "\n\nLocal edit.")
        .expect("edit the reviewed document");
    app.wait_for("id:review-stale")
        .expect("the result turns stale");
    app.press("id:review-again").expect("start a fresh Review");
    app.wait_for("id:consent-card").expect("the new disclosure");
    // The stale result's light still shows under the card, and its clock
    // still steps; the card's own focus step takes nothing from it.
    let card_ticks = mt_app::test_vault::glow_ticks();
    app.run_for(Duration::from_millis(400))
        .expect("the glow clock steps under the card");
    assert!(
        mt_app::test_vault::glow_ticks() > card_ticks,
        "the card's focus step does not cancel the glow clock"
    );
    // The card takes the keyboard while the glow clock runs: only the card's
    // own handlers measure the tap.
    app.press_key("ctrl+enter").expect("a tap on the card");
    app.wait_for("text:Nothing was sent.")
        .expect("the card heard the tap while the glow clock ran");
    {
        use nsh_core::geometry::{point, px};
        app.drag_and_hold(
            "id:consent-send",
            point(px(0.0), px(0.0)),
            nsh_testing::DragOptions::default(),
        )
        .expect("hold the send control");
    }
    app.wait_for("id:review-cancel")
        .expect("the waiting line is up");
    app.run_for(Duration::from_millis(500))
        .expect("the last step of the closed result's clock drains");
    let waiting_ticks = mt_app::test_vault::glow_ticks();
    app.wait_for("text:Usually 10–30 seconds. Esc cancels.")
        .expect("the seconds hint shows while the field waits");
    app.run_for(Duration::from_millis(400))
        .expect("the hint timer advances with no view to light");
    assert_eq!(
        mt_app::test_vault::glow_ticks(),
        waiting_ticks,
        "the hint timer advances while the stopped glow clock stays put"
    );
    app.drop_held().expect("release the send control");

    // The answer lands: the clock still steps under the new result.
    release.send(()).expect("release the Review answer");
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("the second result");
    let finished_ticks = mt_app::test_vault::glow_ticks();
    app.run_for(Duration::from_millis(500))
        .expect("the glow clock steps after the Review completes");
    assert!(
        mt_app::test_vault::glow_ticks() > finished_ticks,
        "a Review completing does not freeze the glow clock"
    );
}

#[test]
fn the_slot_keeps_a_reviewed_tab_that_is_not_on_screen() {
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
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_http_body(&mut stream);
        write_review_json(&mut stream, &review_text);
    });

    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let startup = dir.path().join("b.md");
    let reviewed = dir.path().join("a.md");
    let later = dir.path().join("c.md");
    std::fs::write(&startup, "# B\n").expect("write startup");
    std::fs::write(&reviewed, "# A\n").expect("write reviewed");
    std::fs::write(&later, "# C\n").expect("write later");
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

    let mut app = fixture.start_with(support::Start::new().open(&startup));
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1440.0),
        nsh_engine::Points(900.0),
    ))
    .expect("wide viewport");
    app.wait_for("text:# B").expect("the startup document");

    // `a.md` opens from the palette as a normal tab.
    open_from_palette(&mut app, "a.md");
    app.wait_for("text:# A").expect("the reviewed document");

    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card").expect("Review disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("Review result");
    app.wait_for("text:keep the document intent")
        .expect("the model's stated goal");

    // Another file comes to the screen; every tab stays open.
    open_from_palette(&mut app, "b.md");
    app.wait_for("text:# B")
        .expect("the startup document active again");
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        2,
        "both files are open before another opens"
    );

    // A third file opens beside them: the reviewed tab is not on screen, but
    // it is the one holding the answer.
    open_from_palette(&mut app, "c.md");
    app.wait_for("text:# C").expect("the new file opens");
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        3,
        "the reviewed tab stays open: {:?}",
        app.screen().texts()
    );

    // And its Review is still the one the field continues from.
    open_from_palette(&mut app, "a.md");
    app.wait_for("text:# A")
        .expect("the reviewed document active again");
    app.wait_for("id:review-prepare")
        .expect("the Review still belongs to its tab");
    app.wait_for("text:keep the document intent")
        .expect("the answer is still the one on screen");
}

/// `Ctrl+P`, the file's name, Return: the palette opens the file in a normal
/// tab (or activates the tab already holding it).
fn open_from_palette(app: &mut Headless, name: &str) {
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input")
        .expect("the palette's line");
    app.type_text("id:palette-input", name)
        .expect("filter to the file");
    app.submit("id:palette-input").expect("open the file");
}
