use super::*;

#[test]
fn a_package_missing_a_referenced_file_is_reviewed_as_partial() {
    // Take the app lock before starting the endpoint's accept deadline.
    let fixture = support::AppFixture::new();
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
    let response = CannedResponse::json(review_body(&output.to_string()));
    let server = serve(2, move |_, _| response.clone());
    let base_url = server.base_url();
    let received = server.requests();

    let dir = tempfile::tempdir().expect("temp dir");
    let skill_root = dir.path().join("tool");
    std::fs::create_dir_all(skill_root.join("references")).expect("skill directory");
    let skill = skill_root.join("SKILL.md");
    std::fs::write(&skill, SKILL).expect("write the skill");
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
    let request = received
        .recv_timeout(Duration::from_secs(20))
        .expect("the request reached the endpoint");
    let body = String::from_utf8_lossy(&request.body);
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
    let request = received
        .recv_timeout(Duration::from_secs(20))
        .expect("the second request reached the endpoint");
    let body = String::from_utf8_lossy(&request.body);
    assert!(body.contains("Guide."), "the supporting file is sent");
    app.wait_for_within("text:run the tool", Duration::from_secs(20))
        .expect("the second result");
    assert!(
        app.wait_for_gone("id:review-partial", Duration::from_secs(2))
            .is_ok(),
        "a complete package is not labelled partial"
    );
}

#[test]
fn a_preserved_review_reopens_and_escapes_the_wait() {
    let fixture = support::AppFixture::new();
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
    let response = CannedResponse::json(review_body(&output));
    let (release_late, late_waiting) = mpsc::channel();
    let server = serve(3, move |request, _| {
        if request == 2 {
            late_waiting
                .recv_timeout(Duration::from_secs(20))
                .expect("release the late review");
        }
        response.clone()
    });
    let base_url = server.base_url();

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    let other = dir.path().join("other.md");
    std::fs::write(&document, "# Plan\nA document under review.\n").expect("write fixture");
    std::fs::write(&other, "# Other\n").expect("write other fixture");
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
    let fixture = support::AppFixture::new();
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
    let (release, waiting) = mpsc::channel();
    let server = serve(1, move |_, _| {
        let _ = waiting.recv_timeout(Duration::from_secs(60));
        CannedResponse::json(review_body(&output))
    });
    let base_url = server.base_url();

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    let other = dir.path().join("other.md");
    std::fs::write(&document, "# Plan\nA document under review.\n").expect("write fixture");
    std::fs::write(&other, "# Other\n").expect("write other fixture");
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

    // A's Review goes out; the server holds the answer.
    app.press("id:title-review").expect("open A's Review");
    app.wait_for("id:consent-card").expect("A's disclosure");
    support::hold_send(&mut app);
    app.wait_for("id:review-cancel").expect("A's waiting line");
    server
        .requests()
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
}

// A late Review result never takes the keyboard from an open consent card:
// the card keeps the focus, a character never reaches the answer field
// behind it, and the card's own handlers still measure `Ctrl+Enter`.
#[test]
fn a_late_review_result_leaves_the_card_its_focus() {
    let fixture = support::AppFixture::new();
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
    let (release, waiting) = mpsc::channel();
    let server = serve(1, move |_, _| {
        waiting
            .recv_timeout(Duration::from_secs(20))
            .expect("release the Review answer");
        CannedResponse::json(review_body(&output))
    });
    let base_url = server.base_url();

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Plan\nA document under review.\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");

    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");

    // A platform that delivers raw key events to the focused card, as the
    // Windows host does: the headless backend does so on `Os::Linux`.
    let mut app = fixture.start_with(
        support::Start::new()
            .open(&document)
            .os(nsh_core::element::Os::Linux)
            .idiom(nsh_core::element::Idiom::Desktop),
    );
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

    // The card kept the keyboard: a character never reaches the answer field
    // behind it...
    app.press_key("x").expect("type under the card");
    support::wait_for_marker(
        &mut app,
        "the card to hold the keyboard",
        Duration::from_secs(5),
        |screen| screen.matches("id:consent-card").unwrap_or(false),
    );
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

#[test]
fn a_selection_review_sends_only_the_selection_and_anchors_its_findings() {
    let fixture = support::AppFixture::new();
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
    let response = CannedResponse::json(review_body(&output.to_string()));
    // Keep accepting after the first request so the test can detect a duplicate.
    let server = serve(2, move |_, _| response.clone());
    let base_url = server.base_url();
    let received = server.requests();

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, DOCUMENT).expect("write fixture");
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
    let request = received
        .recv_timeout(Duration::from_secs(20))
        .expect("the request reached the endpoint");
    let body = String::from_utf8_lossy(&request.body);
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
        matches!(
            received.recv_timeout(Duration::from_millis(200)),
            Err(RecvTimeoutError::Timeout)
        ),
        "one consent sent one request; the loopback channel closed or a second request arrived"
    );
}
