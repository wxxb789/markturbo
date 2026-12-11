use super::*;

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
    let fixture = support::AppFixture::new();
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
    let output = output.to_string();
    let server = serve(1, move |_, _| CannedResponse::json(review_body(&output)));
    let base_url = server.base_url();

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Plan\nPRIVATE-REVIEW-DOCUMENT-SENTINEL\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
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
            base_url,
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
    let fixture = support::AppFixture::new();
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
    let output = output.to_string();
    let server = serve(1, move |_, _| CannedResponse::json(review_body(&output)));
    let base_url = server.base_url();

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Plan\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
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
        let ticks = mt_app::test_vault::checkpoint_ticks();
        support::wait_for_marker(
            &mut app,
            "the checkpoint tick after the reload",
            Duration::from_secs(20),
            |_| mt_app::test_vault::checkpoint_ticks() > ticks,
        );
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
    let fixture = support::AppFixture::new();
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
    let output = output.to_string();
    let (release_response, response_waiting) = mpsc::channel();
    let server = serve(1, move |_, _| {
        // The answer is held back: the loading line must be up while the test
        // prepares the next review.
        response_waiting
            .recv_timeout(Duration::from_secs(20))
            .expect("release the superseded answer");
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
    // The second Review's answer waits until the test releases it, so the
    // field is observably busy while the glow clock should still step.
    let (release, waiting) = mpsc::channel::<()>();
    let server = serve(2, move |request, _| {
        if request == 1 {
            let _ = waiting.recv_timeout(Duration::from_secs(30));
        }
        response.clone()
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
    let fixture = support::AppFixture::new();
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
    let output = output.to_string();
    let server = serve(1, move |_, _| CannedResponse::json(review_body(&output)));
    let base_url = server.base_url();

    let dir = tempfile::tempdir().expect("temp dir");
    let startup = dir.path().join("b.md");
    let reviewed = dir.path().join("a.md");
    let later = dir.path().join("c.md");
    std::fs::write(&startup, "# B\n").expect("write startup");
    std::fs::write(&reviewed, "# A\n").expect("write reviewed");
    std::fs::write(&later, "# C\n").expect("write later");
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
