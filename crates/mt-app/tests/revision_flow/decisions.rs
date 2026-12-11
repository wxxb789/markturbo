use super::*;

#[test]
fn cancelling_revision_stops_the_pending_request_and_restores_review() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let question = "Which audience should this revision prioritize?";
    let unanswered_question = "What should readers do after reading it?";
    let answer = "Readers new to the topic.";
    let (review, _) = two_change_outputs(source);
    let mut review: serde_json::Value = serde_json::from_str(&review).expect("Review output");
    review["findings"] = serde_json::json!([{
        "kind": "inference",
        "text": "The title needs a clearer promise.",
        "anchor": {"kind": "document_wide"}
    }]);
    review["clarification_questions"] = serde_json::json!([{
        "question": question,
        "priority": "high",
        "impact": null
    }, {
        "question": unanswered_question,
        "priority": "medium",
        "impact": null
    }]);
    let review = review.to_string();
    let server = serve(2, move |index, _| {
        if index == 0 {
            CannedResponse::json(review_body(&review))
        } else {
            CannedResponse::Hold
        }
    });
    let (document, _directory) = revision_fixture(&fixture, source, server.base_url());
    let mut app = fixture.start_with(support::Start::new().viewport(1440.0, 900.0));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\nUnsaved edit.")
        .expect("edit the buffer without saving");
    app.wait_for("id:title-dirty").expect("the dirty buffer");
    let buffer = app
        .screen()
        .input_text("label:Markdown source")
        .expect("read the unsaved buffer")
        .map(str::to_owned)
        .expect("the editor contains text");
    assert!(buffer.contains("Unsaved edit.") && buffer.contains(source));
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the buffer"),
        Some(buffer.as_str())
    );
    app.press("id:title-review").expect("prepare Review");
    app.wait_for("id:consent-card").expect("Review disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("Review ready");
    server.requests().try_recv().expect("Review request");
    app.wait_for(&format!("text:{question}"))
        .expect("the clarification question");
    app.type_text("id:review-answer-input", answer)
        .expect("answer the clarification question");
    support::wait_for_marker(
        &mut app,
        "the typed answer before submission",
        Duration::from_secs(5),
        |screen| {
            screen
                .input_text("id:review-answer-input")
                .expect("read the answer before submission")
                == Some(answer)
        },
    );
    app.press("id:review-answer-submit")
        .expect("submit the answer");
    app.wait_for("text:Answered")
        .expect("the question is answered");
    app.wait_for(&format!("text:{unanswered_question}"))
        .expect("the remaining clarification is unanswered");
    app.press("id:review-findings-step")
        .expect("expand the finding");
    app.wait_for("text:The title needs a clearer promise.")
        .expect("the finding is expanded");
    app.press("id:review-prepare").expect("prepare Revision");
    app.wait_for("text:Ask for a revision?")
        .expect("Revision disclosure");
    assert!(
        !app.screen()
            .matches("id:review-finding")
            .expect("the finding selector"),
        "preparing Revision hides the expanded finding"
    );
    support::hold_send(&mut app);
    server
        .requests()
        .recv_timeout(Duration::from_secs(5))
        .expect("request waiting for headers");
    app.press("id:revision-cancel").expect("cancel Revision");
    app.wait_for("id:review-prepare")
        .expect("original Review restored");
    app.wait_for("text:The title needs a clearer promise.")
        .expect("the expanded finding is restored");
    // The fake's own read times out after 10 s; require the client's close
    // within 5 s.
    let outcome = server
        .held_outcomes()
        .recv_timeout(Duration::from_secs(5))
        .expect("the client closed the pending HTTP request within 5 s");
    assert_eq!(
        outcome,
        HoldOutcome::ClientClosed,
        "the pending HTTP request ended without the client closing it"
    );
    let restored_buffer = app
        .screen()
        .input_text("label:Markdown source")
        .expect("read the restored buffer")
        .map(str::to_owned);
    app.press(&format!("label:{question}"))
        .expect("reopen the answered question");
    support::wait_for_marker(
        &mut app,
        "the reopened question's restored answer",
        Duration::from_secs(5),
        |screen| {
            screen
                .input_text("id:review-answer-input")
                .expect("read the restored clarification answer")
                == Some(answer)
        },
    );
    let restored_answer = app
        .screen()
        .input_text("id:review-answer-input")
        .expect("read the restored clarification answer")
        .map(str::to_owned);
    assert_eq!(
        (restored_buffer.as_deref(), restored_answer.as_deref(),),
        (Some(buffer.as_str()), Some(answer))
    );
    assert!(
        !app.screen()
            .matches("id:revision-field")
            .expect("revision selector"),
        "the cancelled request left a revision surface"
    );
    assert_eq!(std::fs::read_to_string(document).expect("document"), source);
}

#[test]
fn partial_accept_records_the_final_split_once() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let review_output = serde_json::json!({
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
    let revision_output = serde_json::json!({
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
    });

    let server =
        serve_review_and_revision(4, review_output.to_string(), revision_output.to_string());

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, source).expect("write fixture");
    settings_pointing_at(&fixture, server.base_url());
    fixture.set_var("MARKTURBO_OPEN", &document);
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");

    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.press("id:title-review").expect("start review");
    app.wait_for("id:consent-card").expect("review disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("review ready");

    // Prepare revision is the result's one next action.
    app.press("label:Prepare revision")
        .expect("prepare revision");
    app.wait_for("text:Ask for a revision?")
        .expect("revision disclosure names the revision");
    support::hold_send(&mut app);
    // The hunks arrive with the reading position on the first group.
    app.wait_for("id:revision-accept").expect("revision hunk");
    app.wait_for(
        "text:Revision ready. Each accepted change enters the buffer at once; nothing is saved.",
    )
    .expect("revision ready");
    app.wait_for("text:Use the reviewed title.")
        .expect("the first hunk is the one docked");
    // Both hunks start undecided, and an undecided hunk is rejected: `Done`
    // applies accepted changes only. The docked one waits for its decision,
    // the other waits in the list with no decision on its own row, and
    // neither counts as decided or as an applied change.
    app.wait_for("id:revision-reject")
        .expect("the docked hunk waits for a decision");
    app.wait_for("text:0 of 2 decided")
        .expect("both hunks start undecided");
    assert_eq!(
        app.screen()
            .span_style("text:0 of 2 decided")
            .expect("the revision decision count")
            .font_family
            .expect("the decision count font")
            .name()
            .as_ref(),
        mt_app::ui::tokens::FONT_SOURCE
    );
    app.wait_for("text:2 not applied")
        .expect("both hunks start rejected");
    assert_eq!(
        app.screen()
            .count("text:/ · (Accepted|Rejected)$/")
            .expect("decision-suffix selector"),
        0,
        "no hunk starts decided"
    );
    app.wait_for("text:Change the second line.")
        .expect("the second hunk waits in the list");
    // Approve the docked hunk only: the second hunk stays rejected.
    app.press("label:Accept")
        .expect("approve the first hunk only");
    app.wait_for("text:1 of 2 decided")
        .expect("exactly one hunk is decided");
    // The decision is per hunk and reads on the accepted hunk's own row: the
    // dock extinguishes, the next undecided hunk takes it, and the accepted
    // one keeps its `Accepted` word.
    app.wait_for("text:Use the reviewed title. · Accepted")
        .expect("the accepted hunk shows its decision");
    app.wait_for("text:1 not applied")
        .expect("the second hunk stays rejected");
    app.press("label:Done")
        .expect("apply the approved revision");
    app.wait_for("text:/^Approved changes applied to the document/")
        .expect("apply status");
    // Save through the title row's menu: the applied revision lands on disk.
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-save")
        .expect("save applied revision");
    support::wait_for_file(
        &mut app,
        &document,
        |text| text == "Revised\nUnchanged\n",
        "the applied revision is saved",
        Duration::from_secs(20),
    );
    let counts = mt_core::usage::UsageStore::open(true)
        .inspect(std::time::SystemTime::now())
        .unwrap();
    let day = counts.days().values().next().expect("daily usage counts");
    assert_eq!(day.accepted_hunks, 1);
    assert_eq!(day.rejected_hunks, 1);
    assert_eq!(
        day.events[&mt_core::usage::UsageEventKind::RevisionDecision],
        1
    );
    assert_eq!(
        day.events[&mt_core::usage::UsageEventKind::RevisionApplied],
        1
    );
    assert_eq!(
        day.events[&mt_core::usage::UsageEventKind::ArtifactSaved],
        1
    );
    assert_eq!(
        std::fs::read_to_string(&document).expect("read saved file"),
        "Revised\nUnchanged\n"
    );
}

/// Accept writes its hunk into the buffer at once, and only that hunk; a
/// later hunk lands on its own bytes after an earlier one changed length;
/// Reject writes nothing; `Ctrl+Z` takes each decision back with exactly
/// its text; `Done` keeps what was accepted, discards the undecided hunk
/// unwritten, and nothing reaches the disk.
#[test]
fn decisions_write_at_once_and_undo_restores_the_exact_text() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (mut app, document, _directory, _server) = start_field_over_buffer(&fixture, source);

    // Accept the docked first hunk: its replacement is in the buffer now,
    // before any `Done`, and the second line is untouched.
    app.press_key("a").expect("press A");
    app.wait_for("text:Buffer: Revised\nUnchanged\n")
        .expect("the accepted hunk is written at once, and only it");
    app.wait_for("text:1 of 2 decided").expect("one decided");
    // The reading position moves on once the dock extinguishes.
    app.wait_for("text:Use the reviewed title. · Accepted")
        .expect("the second hunk is docked");

    // The second hunk sits one byte earlier now; it still replaces exactly
    // its own word.
    app.press_key("a").expect("press A on the second hunk");
    app.wait_for("text:Buffer: Revised\nChanged\n")
        .expect("the later hunk follows the earlier length change");
    app.wait_for("text:2 of 2 decided").expect("both decided");

    // Ctrl+Z takes the last decision back together with its text.
    app.press_key("ctrl+z").expect("undo the second accept");
    app.wait_for("text:1 of 2 decided")
        .expect("the decision is back");
    app.wait_for("text:Buffer: Revised\nUnchanged\n")
        .expect("exactly the second hunk's reviewed bytes are back");

    // Reject writes nothing.
    app.press_key("r").expect("reject the second hunk");
    app.wait_for("text:2 of 2 decided").expect("rejected");
    assert!(
        buffer_shows(&app, "Revised\nUnchanged\n"),
        "a rejection leaves the text: {:?}",
        app.screen().texts()
    );
    app.press_key("ctrl+z").expect("undo the rejection");
    app.wait_for("text:1 of 2 decided")
        .expect("the rejection is taken back");
    assert!(
        buffer_shows(&app, "Revised\nUnchanged\n"),
        "undoing a rejection writes nothing: {:?}",
        app.screen().texts()
    );

    // Repeated Ctrl+Z walks further back, to the reviewed bytes exactly.
    app.press_key("ctrl+z").expect("undo the first accept");
    app.wait_for("text:0 of 2 decided")
        .expect("no decision is left");
    app.wait_for(&format!("text:Buffer: {source}"))
        .expect("the reviewed text, byte for byte");
    assert_eq!(
        std::fs::read_to_string(&document).unwrap(),
        source,
        "deciding saves nothing"
    );

    // Accept the first hunk again and finish with the second undecided.
    app.press_key("a").expect("accept the first hunk again");
    app.wait_for("text:Buffer: Revised\nUnchanged\n")
        .expect("written again");
    app.wait_for("text:1 of 2 decided").expect("one decided");
    app.press_key("ctrl+enter").expect("Done");
    app.wait_for("text:/^Approved changes applied to the document/")
        .expect("Done keeps the accepted change");
    app.wait_for("text:1 not applied")
        .expect("Done reports the undecided hunk as not applied");
    assert!(
        buffer_shows(&app, "Revised\nUnchanged\n"),
        "Done writes nothing for the undecided hunk: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        std::fs::read_to_string(&document).unwrap(),
        source,
        "Done saves nothing"
    );
    assert_eq!(
        revision_usage_totals(),
        (1, 1, 1, 1),
        "one decision record: one accepted, one not, one applied"
    );
}

/// `R` on every hunk in the field and then `Done` leaves the buffer and the
/// disk byte for byte as reviewed — CRLF line ends on disk, CJK and emoji
/// included — with the tab clean, and records one decision of two
/// rejections. A second `Ctrl+Enter` records nothing more.
#[test]
fn rejecting_every_hunk_then_done_keeps_the_exact_bytes() {
    let fixture = support::AppFixture::new();
    let source = "Original 标题 🎉\r\nUnchanged 第二行 😀\r\n";
    let (mut app, document, _directory, _server) = start_field_over_buffer(&fixture, source);
    // The editor breaks lines at `\r\n` and holds `\n`; saving restores the
    // file's line ends, which nothing here does.
    let bytes = format!("Bytes: {:?}", source.replace("\r\n", "\n"));
    assert!(
        app.shows(&bytes),
        "the buffer before any decision: {:?}",
        app.screen().texts()
    );

    app.press_key("r").expect("reject the first hunk");
    app.wait_for("text:1 of 2 decided").expect("one decided");
    app.wait_for("text:Use the reviewed title. · Rejected")
        .expect("the second hunk is docked");
    app.press_key("r").expect("reject the second hunk");
    app.wait_for("text:2 of 2 decided").expect("both decided");
    assert!(
        app.shows(&bytes),
        "a rejection writes nothing: {:?}",
        app.screen().texts()
    );

    app.press_key("ctrl+enter").expect("Done");
    app.wait_for("text:/^No changes were approved/")
        .expect("Done with nothing approved");
    assert!(
        app.shows(&bytes) && app.shows("Dirty: false"),
        "the buffer is the reviewed source, clean: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        std::fs::read(&document).unwrap(),
        source.as_bytes(),
        "the disk is the reviewed source"
    );
    assert_eq!(
        revision_usage_totals(),
        (1, 0, 2, 0),
        "one decision record: two rejected, nothing applied"
    );

    let store = fixture.data().join("usage.json");
    let finalized = std::fs::read(&store).expect("finalized usage aggregate");
    app.press_key("ctrl+enter").expect("Ctrl+Enter again");
    support::wait_for_marker(
        &mut app,
        "the second Ctrl+Enter to leave the buffer and the clean mark as they were",
        Duration::from_secs(5),
        |screen| screen.shows(&bytes) && screen.shows("Dirty: false"),
    );
    assert_eq!(std::fs::read(&store).unwrap(), finalized);
    assert!(app.shows(&bytes) && app.shows("Dirty: false"));
    assert_eq!(std::fs::read(&document).unwrap(), source.as_bytes());
}

/// The user edits between decisions: an edit inside an accepted change
/// refuses its undo with a message (the decision and the edit both stand),
/// while the untouched hunk still lands on its own, moved bytes.
#[test]
fn an_edit_between_decisions_refuses_the_undo_it_would_corrupt() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (mut app, document, _directory, _server) = start_field_over_buffer(&fixture, source);

    app.press_key("a").expect("accept the first hunk");
    app.wait_for("text:Buffer: Revised\nUnchanged\n")
        .expect("written at once");
    app.wait_for("text:Use the reviewed title. · Accepted")
        .expect("the second hunk is docked");

    // The user types inside the accepted replacement.
    app.press("text:Edit the first line")
        .expect("edit the accepted text");
    app.wait_for("text:Buffer: Re-vised\nUnchanged\n")
        .expect("the edit is in the buffer");

    // The second hunk was not touched: it still accepts, one byte later.
    app.press_key("a").expect("accept the second hunk");
    app.wait_for("text:Buffer: Re-vised\nChanged\n")
        .expect("the untouched hunk follows the user's edit");
    app.wait_for("text:2 of 2 decided").expect("both decided");

    // Undo the second accept: its part is intact, so its bytes come back.
    app.press_key("ctrl+z").expect("undo the second accept");
    app.wait_for("text:Buffer: Re-vised\nUnchanged\n")
        .expect("the second hunk's reviewed bytes are back");
    app.wait_for("text:1 of 2 decided").expect("one decided");

    // Undo the first: the user edited it since, so the undo is refused with
    // a message and nothing is written over the edit.
    app.press_key("ctrl+z").expect("undo the edited accept");
    app.wait_for("text:Can't undo — this section was edited after the change was accepted.")
        .expect("the refusal says why");
    assert!(
        buffer_shows(&app, "Re-vised\nUnchanged\n") && app.shows("1 of 2 decided"),
        "the text and the decision both stand: {:?}",
        app.screen().texts()
    );
    assert_eq!(std::fs::read_to_string(&document).unwrap(), source);
}

/// `Copy` puts exactly the approved result on the clipboard — the buffer
/// with the accepted change in it and nothing of the undecided one — and
/// leaves the editor, the dirty flag, the decisions and the file as they
/// were.
#[test]
fn copy_exports_only_the_approved_result_and_saves_nothing() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (mut app, document, _directory, _server) = start_field_over_buffer(&fixture, source);
    // The footer's actions lead with `Done`: a phone-width window would clip
    // the trailing ones, so the whole row is judged at a desktop size.
    app.set_viewport(nsh_core::Size::new(px(1440.0), px(900.0)))
        .expect("wide viewport");

    // One button, found by its id and named for a screen reader.
    assert_eq!(
        app.screen()
            .count("role:button[Copy]")
            .expect("the role selector"),
        1,
        "Copy is one named button: {:?}",
        app.screen().texts()
    );

    // Nothing accepted yet: the approved result is the reviewed text.
    app.set_clipboard(None);
    app.press("id:revision-copy").expect("press Copy");
    support::wait_for_marker(
        &mut app,
        "nothing approved yet: the reviewed text",
        Duration::from_secs(5),
        |screen| screen.clipboard() == Some(source),
    );
    assert!(
        app.shows("Dirty: false"),
        "Copy dirties nothing: {:?}",
        app.screen().texts()
    );

    // Accept the first hunk, leave the second undecided.
    app.press_key("a").expect("accept the first hunk");
    app.wait_for("text:Buffer: Revised\nUnchanged\n")
        .expect("the accepted hunk is written");
    app.wait_for("text:Dirty: true").expect("the tab is dirty");
    app.set_clipboard(None);
    app.press("id:revision-copy").expect("press Copy");
    support::wait_for_marker(
        &mut app,
        "the approved result exactly: the accepted change, not the undecided one",
        Duration::from_secs(5),
        |screen| screen.clipboard() == Some("Revised\nUnchanged\n"),
    );
    assert!(
        buffer_shows(&app, "Revised\nUnchanged\n") && app.shows("1 of 2 decided"),
        "Copy changes neither the editor nor the decisions: {:?}",
        app.screen().texts()
    );
    assert!(
        app.shows("Dirty: true"),
        "Copy does not mark the document saved: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        std::fs::read_to_string(&document).unwrap(),
        source,
        "Copy writes nothing to the file"
    );
}

/// `Copy` in the Revision field while a Settings Undo is live: the
/// confirmation is the status line's newest message and the control names
/// what it would reverse.
#[test]
fn copy_beside_a_live_undo_keeps_its_own_confirmation() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (review, revision) = two_change_outputs(source);
    let server = serve_review_and_revision(2, review, revision);
    let (_document, _directory) = revision_fixture(&fixture, source, server.base_url());
    let mut app = fixture.start_with(support::Start::new().viewport(1440.0, 900.0));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.press("id:title-review").expect("prepare Review");
    app.wait_for("id:consent-card").expect("Review disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("Review ready");
    app.press("label:Prepare revision")
        .expect("prepare Revision");
    app.wait_for("text:Ask for a revision?")
        .expect("Revision disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:revision-accept", Duration::from_secs(20))
        .expect("the hunks arrive");

    app.press("id:title-settings").expect("open the title menu");
    app.press("id:title-menu-settings").expect("open Settings");
    app.wait_for("id:settings-page").expect("settings page");
    app.scroll("id:settings-scroll", nsh_engine::Points(10_000.0))
        .expect("scroll to the usage counters");
    app.settle();
    app.press("id:usage-clear").expect("clear the counts");
    app.wait_for("id:settings-page >> id:status-action")
        .expect("the Undo");
    app.press("id:settings-close").expect("close Settings");
    app.wait_for("id:revision-copy")
        .expect("the Revision field is back");

    app.press("id:revision-copy").expect("press Copy");
    app.wait_for("text:Approved result copied to the clipboard.")
        .expect("the confirmation keeps its own text");
    app.wait_for("id:field >> text:Undo clear counts")
        .expect("the Undo names the action it would reverse");
    assert!(
        app.screen()
            .matches("role:button[Undo clear counts]")
            .expect("the role selector"),
        "the Undo keeps its named accessible label"
    );
    assert_eq!(
        app.screen().count("id:status-action").expect("selector"),
        1,
        "the Undo stayed on exactly one status line"
    );
}

#[test]
fn an_edit_over_every_hunk_keeps_accept_disabled_and_done_writes_nothing() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (mut app, document, _directory, _server) = start_field_over_buffer(&fixture, source);

    app.press("text:Replace the document")
        .expect("type over the document");
    app.wait_for(&format!("text:Buffer: {REPLACEMENT}"))
        .expect("the user's text is in the buffer");
    app.wait_for("text:Can't apply — this section was edited since the review.")
        .expect("the docked hunk says it can't apply");
    assert!(
        app.screen()
            .matches("id:revision-accept")
            .expect("the selector"),
        "Accept stays in the row: {:?}",
        app.screen().texts()
    );
    assert!(
        app.press("id:revision-accept").is_err(),
        "the unavailable Accept cannot be pressed"
    );
    app.press_key("a").expect("press A");
    app.press_key("j").expect("dock the second hunk");
    app.settle();
    assert!(
        app.shows("0 of 2 decided")
            && app.shows("Can't apply — this section was edited since the review.")
            && app
                .screen()
                .matches("id:revision-accept")
                .expect("the selector"),
        "the unavailable Accept remains visible: {:?}",
        app.screen().texts()
    );
    assert!(
        app.press("id:revision-accept").is_err(),
        "the second unavailable Accept cannot be pressed"
    );

    app.press_key("ctrl+enter").expect("Done");
    app.wait_for("text:/^No changes were approved/")
        .expect("Done with nothing approved");
    assert!(
        buffer_shows(&app, REPLACEMENT),
        "Done writes nothing over the user's text: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        std::fs::read(&document).unwrap(),
        source.as_bytes(),
        "the disk keeps the reviewed bytes"
    );
}
