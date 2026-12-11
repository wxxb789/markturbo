use super::*;

/// Preparing a new Review does not cancel an in-flight Revision; only
/// sending it does. The late answer presents on its own tab and cannot be
/// applied from another one, and the send clears it without writing either
/// document.
#[test]
fn a_prepared_review_keeps_an_in_flight_revision_until_it_is_sent() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (review_output, revision_output) = two_change_outputs(source);
    let (release, released) = std::sync::mpsc::channel::<()>();
    let server = serve(3, move |_, request| {
        if is_streaming(&request.body) {
            let _ = released.recv();
            CannedResponse::sse(revision_events(&revision_output))
        } else {
            CannedResponse::json(review_body(&review_output))
        }
    });
    let directory = tempfile::tempdir().expect("document dir");
    let document = directory.path().join("plan.md");
    let other = directory.path().join("other.md");
    // The other document starts with the reviewed one's text: a placement
    // that diffs the reviewed text against it would find the first hunk's
    // bytes there.
    let other_source = "Original\nUnchanged\nMore\n";
    std::fs::write(&document, source).expect("write document");
    std::fs::write(&other, other_source).expect("write other document");
    settings_pointing_at(&fixture, server.base_url());
    fixture.set_var("MARKTURBO_OPEN", &document);
    fixture.set_var("MARKTURBO_OTHER", &other);
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");
    let mut app = fixture.start_root(
        support::Start::new(),
        nsh_testing::windowed_root::<RevisionAcrossDocuments>(),
    );
    app.wait_for("text:Tabs: 1").expect("document loaded");
    app.press("text:Review").expect("prepare Review");
    app.press("text:Send Review").expect("send Review");
    app.wait_for_within("text:Review ready", Duration::from_secs(20))
        .expect("Review ready");
    app.press("text:Prepare Revision")
        .expect("prepare Revision");
    app.press("text:Send Revision").expect("send Revision");
    app.wait_for("text:Busy: true")
        .expect("the Revision is out");

    // Switch to the other document and prepare its Review: the in-flight
    // Revision is not cancelled by the preparation alone. The shown tab has
    // no busy row of it; the switch back proves it still owns the request.
    app.press("text:Open other")
        .expect("open the other document");
    app.wait_for("text:Tabs: 2")
        .expect("the other document is open");
    app.press("text:Review").expect("review the other document");
    app.wait_for("text:Busy: false")
        .expect("the other tab is not busy");
    app.wait_for("text:Hunks: 0")
        .expect("the other tab has no Revision hunks");
    assert!(
        app.shows("Busy: false") && app.shows("Hunks: 0"),
        "the other tab shows nothing of the in-flight Revision: {:?}",
        app.screen().texts()
    );
    app.press("text:Open first")
        .expect("back to the reviewed tab");
    app.wait_for("text:Busy: true")
        .expect("preparing a Review must not cancel the Revision");

    // The late answer lands in its own tab's session: the shown tab has no
    // hunks of it, and nothing of it can be applied from there.
    app.press("text:Open other").expect("back to the other tab");
    app.wait_for("text:Busy elsewhere: true")
        .expect("the Revision is still out on the background tab");
    release.send(()).expect("release the Revision answer");
    app.wait_for_within("text:Busy elsewhere: false", Duration::from_secs(20))
        .expect("the late answer lands while the other tab is shown");
    app.wait_for("text:Hunks: 0")
        .expect("the shown tab has none of the late answer's hunks");
    app.press("text:Open first")
        .expect("check the reviewed tab's answer");
    app.wait_for_within("text:Hunks: 2", Duration::from_secs(20))
        .expect("the late answer's hunks landed on the reviewed tab");
    app.press("text:Open other").expect("back to the other tab");
    app.wait_for("text:Active: 2")
        .expect("the other tab is shown");
    app.wait_for("text:Hunks: 0")
        .expect("a background tab's answer never replaces the shown tab");
    app.wait_for("text:Busy: false")
        .expect("a background tab's answer never replaces the shown tab");
    app.press("text:Approve first hunk")
        .expect("try to accept the other tab's hunk");
    let both = format!("[{source}][{other_source}]");
    support::wait_for_marker(
        &mut app,
        "the other tab's inert approve",
        Duration::from_secs(5),
        |screen| screen.matches(&format!("text:{both}")).unwrap_or(false),
    );
    assert!(
        app.screen()
            .matches(&format!("text:{both}"))
            .expect("the documents selector"),
        "neither document changes from another tab: {:?}",
        app.screen().texts()
    );

    // Back on the reviewed tab its own proposal is live, and applying it
    // writes there.
    app.press("text:Open first")
        .expect("back to the reviewed document");
    app.wait_for("text:Hunks: 2")
        .expect("the late answer's hunks are on their own tab");
    app.press("text:Approve first hunk")
        .expect("accept the first hunk on its own tab");
    let revised = "[Revised\nUnchanged\n][Original\nUnchanged\nMore\n]";
    app.wait_for(&format!("text:{revised}"))
        .expect("the accepted hunk entered the reviewed buffer");

    // Sending a new Review of the reviewed tab is what resets its Revision,
    // and it writes neither document.
    app.press("text:Review")
        .expect("prepare the reviewed tab's next Review");
    app.press("text:Send Review")
        .expect("send the reviewed tab's Review");
    app.wait_for("text:Hunks: 0")
        .expect("the sent Review cleared the tab's Revision");
    app.wait_for_within("text:Review ready", Duration::from_secs(20))
        .expect("the new Review's answer lands");
    assert_eq!(std::fs::read_to_string(&document).unwrap(), source);
    assert_eq!(std::fs::read_to_string(&other).unwrap(), other_source);
}

// A Revision prepared on A and sent from B goes out under A's id and its
// answer lands in A's session, never B's: switching tabs between prepare and
// send cannot redirect it.
#[test]
fn a_prepared_revision_lands_on_the_tab_that_prepared_it() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let other_source = "Original\nUnchanged\nMore\n";
    let (review_output, revision_output) = two_change_outputs(source);
    let (release, released) = std::sync::mpsc::channel::<()>();
    let server = serve(3, move |_, request| {
        if is_streaming(&request.body) {
            let _ = released.recv();
            CannedResponse::sse(revision_events(&revision_output))
        } else {
            CannedResponse::json(review_body(&review_output))
        }
    });
    let directory = tempfile::tempdir().expect("document dir");
    let document = directory.path().join("plan.md");
    let other = directory.path().join("other.md");
    std::fs::write(&document, source).expect("write document");
    std::fs::write(&other, other_source).expect("write other document");
    settings_pointing_at(&fixture, server.base_url());
    fixture.set_var("MARKTURBO_OPEN", &document);
    fixture.set_var("MARKTURBO_OTHER", &other);
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");
    let mut app = fixture.start_root(
        support::Start::new(),
        nsh_testing::windowed_root::<RevisionAcrossDocuments>(),
    );
    app.wait_for("text:Tabs: 1").expect("document loaded");

    // A reviews; B reviews too, so B has a Revision context of its own.
    app.press("text:Review").expect("prepare A's Review");
    app.press("text:Send Review").expect("send A's Review");
    app.wait_for_within("text:Review ready", Duration::from_secs(20))
        .expect("A ready");
    app.press("text:Open other").expect("open B");
    app.wait_for("text:Tabs: 2").expect("B open");
    app.press("text:Review").expect("prepare B's Review");
    app.press("text:Send Review").expect("send B's Review");
    app.wait_for_within("text:Review ready", Duration::from_secs(20))
        .expect("B ready");

    // Back on A, prepare its Revision; the consent waits. Then switch to B
    // and send it from there: B has a Revision context, A's is the one that
    // must receive the answer.
    app.press("text:Open first").expect("back to A");
    app.wait_for("text:Active: 1").expect("A is active");
    app.press("text:Prepare Revision")
        .expect("prepare A's Revision");
    app.press("text:Open other").expect("switch to B");
    app.wait_for("text:Tabs: 2").expect("B shown");
    app.wait_for("text:Active: 2").expect("B is active");
    app.press("text:Send Revision")
        .expect("send the prepared Revision");
    app.wait_for("text:Busy elsewhere: true")
        .expect("the sent request runs on the other tab");
    assert!(
        app.shows("Busy: false") && app.shows("Hunks: 0"),
        "the sent request belongs to A, not B: {:?}",
        app.screen().texts()
    );
    app.press("text:Open first").expect("back to A");
    app.wait_for("text:Busy: true")
        .expect("A owns the sent request");
    release.send(()).expect("release the Revision answer");
    app.wait_for_within("text:Busy: false", Duration::from_secs(20))
        .expect("the Revision finished");
    app.wait_for_within("text:Hunks: 2", Duration::from_secs(20))
        .expect("A's own Revision is live");

    // B, the other tab, has nothing of the answer.
    app.press("text:Open other").expect("back to B");
    app.wait_for("text:Active: 2").expect("B is active");
    assert!(
        app.shows("Hunks: 0"),
        "B took A's answer: {:?}",
        app.screen().texts()
    );
    // Neither document changed: nothing was decided.
    let both = format!("[{source}][{other_source}]");
    assert!(
        app.screen()
            .matches(&format!("text:{both}"))
            .expect("the documents selector"),
        "neither document changes: {:?}",
        app.screen().texts()
    );
    assert_eq!(std::fs::read_to_string(&document).unwrap(), source);
    assert_eq!(std::fs::read_to_string(&other).unwrap(), other_source);
}

// While any consent card is open it is modal in full: the Revision keys are
// inert under the Translation card, and nothing of it reaches the proposal.
#[test]
fn revision_keys_are_inert_under_a_translation_card() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (review, revision) = two_change_outputs(source);
    let server = serve_review_and_revision(2, review, revision);
    let (_document, _directory) = revision_fixture(&fixture, source, server.base_url());
    let mut app = fixture.start();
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
    app.wait_for("text:0 of 2 decided")
        .expect("nothing is decided yet");

    // The Translation consent card opens over the proposal.
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start Translation");
    app.wait_for("id:consent-card")
        .expect("Translation disclosure");
    app.wait_for("text:Send for translation?")
        .expect("the Translation card");

    // `A` is the card's to ignore: no decision, no buffer write.
    app.press_key("a").expect("press A under the card");
    support::wait_for_marker(
        &mut app,
        "the Translation card to hold the keyboard",
        Duration::from_secs(5),
        |screen| screen.matches("id:consent-card").unwrap_or(false),
    );
    assert!(
        app.shows("0 of 2 decided"),
        "A decided under the Translation card: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the buffer"),
        Some(source),
        "A wrote the hunk under the Translation card"
    );

    // The card closes with its Cancel; nothing of it reaches the proposal.
    app.press("id:consent-cancel-button")
        .expect("cancel the Translation");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");
    assert!(
        app.shows("0 of 2 decided"),
        "a decision landed after the card closed: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the buffer"),
        Some(source),
        "nothing wrote the hunk"
    );
}

// The per-tab store must never hand back a session older than the screen: a
// decision made before a later Review was prepared survives its cancel, and
// the panel's Undo still takes its text back. Closing the card also returns
// the keyboard to the source editor: a typed character lands in the buffer
// and decides nothing.
#[test]
fn a_decision_survives_the_cancel_of_a_later_review() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (review, revision) = two_change_outputs(source);
    let server = serve_review_and_revision(2, review, revision);
    let (_document, _directory) = revision_fixture(&fixture, source, server.base_url());
    let mut app = fixture.start();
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
    app.wait_for("text:0 of 2 decided")
        .expect("nothing is decided yet");

    // Accept the docked hunk: the text and the decision are the screen's.
    app.press("label:Accept").expect("accept the docked hunk");
    app.wait_for("text:1 of 2 decided").expect("one decided");
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the buffer"),
        Some("Revised\nUnchanged\n"),
        "the accepted hunk entered the buffer"
    );

    // Select a line, start `Review selection` from the menu, then cancel the
    // disclosure: the parked Review comes back and the Revision must too.
    app.type_text("label:Markdown source", "")
        .expect("focus the editor");
    app.press_key("ctrl+home").expect("to the start");
    app.press_key("down").expect("down one line");
    app.press_key("shift+end").expect("select the line");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-review-selection")
        .expect("Review selection");
    app.wait_for("id:consent-card")
        .expect("the selection disclosure");
    app.press_key("escape").expect("cancel the new Review");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the disclosure closed");

    // The decision is still the screen's, and the card's close returned the
    // keyboard to the source editor: `a` is a character in the buffer, not a
    // decision for the docked hunk below it.
    app.wait_for("text:1 of 2 decided")
        .expect("the decision survived the cancel");
    app.press_key("a").expect("type in the editor");
    support::wait_for_marker(
        &mut app,
        "the character to reach the source editor",
        Duration::from_secs(5),
        |screen| {
            screen
                .input_text("label:Markdown source")
                .expect("read the buffer")
                .is_some_and(|text| text.contains('a') && text != "Revised\nUnchanged\n")
        },
    );
    assert!(
        app.shows("1 of 2 decided"),
        "`a` decided a hunk: {:?}",
        app.screen().texts()
    );
    let typed = app
        .screen()
        .input_text("label:Markdown source")
        .expect("read the buffer")
        .map(str::to_owned)
        .expect("the editor contains text");
    assert!(
        typed.contains('a') && typed != "Revised\nUnchanged\n",
        "the character never reached the source editor: {typed:?}"
    );

    // The decision history is independently the panel's: its Undo button
    // takes the pre-cancel accept back, not a decision `a` never made.
    app.press("id:revision-undo")
        .expect("press the panel's Undo");
    app.wait_for("text:0 of 2 decided")
        .expect("Undo took the decision back");
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the buffer"),
        Some(typed.replacen("Revised", "Original", 1).as_str()),
        "Undo restored the pre-cancel text and kept the typed character"
    );
}

// A Review answer for one tab cancels only that tab's Revision work: another
// tab's waiting Revision consent card survives the answer, and sending from
// that card still lands its hunks.
#[test]
fn a_background_reviews_answer_leaves_another_tabs_revision_card() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (review_output, revision_output) = two_change_outputs(source);
    let server = serve(4, move |index, request| {
        if is_streaming(&request.body) {
            CannedResponse::sse(revision_events(&revision_output))
        } else if index == 2 {
            CannedResponse::gated(CannedResponse::json(review_body(&review_output)))
        } else {
            CannedResponse::json(review_body(&review_output))
        }
    });
    let (document, directory) = revision_fixture(&fixture, source, server.base_url());
    let other = directory.path().join("other.md");
    std::fs::write(&other, source).expect("write other document");
    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // Both tabs get a Review result to build a Revision from.
    app.press("id:title-review").expect("prepare A's Review");
    app.wait_for("id:consent-card").expect("A's disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("A's result");
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("B's tab");
    app.press("id:title-review").expect("prepare B's Review");
    app.wait_for("id:consent-card").expect("B's disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("B's result");

    // A's next Review is waiting: switch to B and open B's Revision consent
    // card while the answer is still out.
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "plan")
        .expect("filter back to plan.md");
    app.press("id:palette-row").expect("back to A");
    app.wait_for("id:title-file >> text:plan.md")
        .expect("A's tab");
    app.press("id:title-review")
        .expect("prepare A's next Review");
    app.wait_for("id:consent-card").expect("the new disclosure");
    support::hold_send(&mut app);
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("A's request is out");
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("B's tab");
    app.press("label:Prepare revision")
        .expect("prepare B's Revision");
    app.wait_for("text:Ask for a revision?")
        .expect("B's Revision card");

    // A's answer arrives while B's card waits: the card belongs to B and
    // stays open. The generation-check hook reports the answer's arrival.
    let (checked_tx, checked_rx) = std::sync::mpsc::channel::<()>();
    mt_app::test_vault::on_review_generation_checked(move || {
        let _ = checked_tx.send(());
    });
    server.release(2);
    checked_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("A's answer reached the app");
    app.settle();
    assert!(
        app.shows("Ask for a revision?"),
        "A's answer closed B's Revision card: {:?}",
        app.screen().texts()
    );

    // Sending from B's surviving card still lands B's Revision.
    support::hold_send(&mut app);
    app.wait_for_within("id:revision-accept", Duration::from_secs(20))
        .expect("B's Revision answer still lands");
    app.wait_for("text:0 of 2 decided")
        .expect("B's hunks arrived");
    assert_eq!(
        std::fs::read_to_string(&document).unwrap(),
        source,
        "A's document is untouched"
    );
    assert_eq!(
        std::fs::read_to_string(&other).unwrap(),
        source,
        "B's document is untouched too"
    );
}

// An answer for one tab never cancels another tab's sent Revision: the
// transport stays live while the answer lands, and its hunks still arrive.
#[test]
fn a_background_reviews_answer_leaves_a_sent_revisions_result_alone() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (review_output, revision_output) = two_change_outputs(source);
    let server = serve(4, move |index, request| {
        if is_streaming(&request.body) {
            CannedResponse::gated(CannedResponse::sse(revision_events(&revision_output)))
        } else if index == 2 {
            CannedResponse::gated(CannedResponse::json(review_body(&review_output)))
        } else {
            CannedResponse::json(review_body(&review_output))
        }
    });
    let (_document, directory) = revision_fixture(&fixture, source, server.base_url());
    let other = directory.path().join("other.md");
    std::fs::write(&other, source).expect("write other document");
    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // Both tabs get a Review result to build a Revision from.
    app.press("id:title-review").expect("prepare A's Review");
    app.wait_for("id:consent-card").expect("A's disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("A's result");
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("B's tab");
    app.press("id:title-review").expect("prepare B's Review");
    app.wait_for("id:consent-card").expect("B's disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("B's result");

    // A's next Review waits; B's Revision is prepared and sent while it is
    // still out, so A's answer lands mid-transport.
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "plan")
        .expect("filter back to plan.md");
    app.press("id:palette-row").expect("back to A");
    app.wait_for("id:title-file >> text:plan.md")
        .expect("A's tab");
    app.press("id:title-review")
        .expect("prepare A's next Review");
    app.wait_for("id:consent-card").expect("the new disclosure");
    support::hold_send(&mut app);
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("A's request is out");
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("B's tab");
    app.press("label:Prepare revision")
        .expect("prepare B's Revision");
    app.wait_for("text:Ask for a revision?")
        .expect("B's Revision card");
    support::hold_send(&mut app);
    app.wait_for("id:revision-busy")
        .expect("B's Revision is in flight");

    // A's answer arrives: the sent Revision must not be cancelled with it.
    let (checked_tx, checked_rx) = std::sync::mpsc::channel::<()>();
    mt_app::test_vault::on_review_generation_checked(move || {
        let _ = checked_tx.send(());
    });
    server.release(2);
    checked_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("A's answer reached the app");
    app.settle();
    assert!(
        app.screen()
            .matches("id:revision-busy")
            .expect("the busy state"),
        "A's answer cancelled B's sent Revision: {:?}",
        app.screen().texts()
    );

    // The transport still delivers: releasing the answer lands the hunks.
    server.release(3);
    app.wait_for_within("id:revision-accept", Duration::from_secs(20))
        .expect("B's Revision answer still lands");
    app.wait_for("text:0 of 2 decided")
        .expect("B's hunks arrived");
}

#[test]
fn sending_another_tabs_review_leaves_a_sent_revision_alone() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (review_output, revision_output) = two_change_outputs(source);
    let server = serve(3, move |index, request| {
        if is_streaming(&request.body) {
            CannedResponse::gated(CannedResponse::sse(revision_events(&revision_output)))
        } else if index == 2 {
            CannedResponse::gated(CannedResponse::json(review_body(&review_output)))
        } else {
            CannedResponse::json(review_body(&review_output))
        }
    });
    let (_document, directory) = revision_fixture(&fixture, source, server.base_url());
    let other = directory.path().join("other.md");
    std::fs::write(&other, source).expect("write other document");
    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // A's Revision goes out first; the server holds its stream open.
    app.press("id:title-review").expect("prepare A's Review");
    app.wait_for("id:consent-card").expect("A's disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("A's result");
    app.press("label:Prepare revision")
        .expect("prepare A's Revision");
    app.wait_for("text:Ask for a revision?")
        .expect("A's Revision card");
    support::hold_send(&mut app);
    app.wait_for("id:revision-busy")
        .expect("A's Revision is in flight");
    let reviewed = server
        .requests()
        .recv_timeout(Duration::from_secs(20))
        .expect("A's Review reached the server");
    assert!(!is_streaming(&reviewed.body));
    let revision = server
        .requests()
        .recv_timeout(Duration::from_secs(20))
        .expect("A's Revision reached the server");
    assert!(is_streaming(&revision.body));

    // B is idle: A's Revision row does not follow the tab, and coming back
    // to A shows it again.
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("B's tab");
    app.wait_for_gone("id:revision-busy", Duration::from_secs(2))
        .expect("B never shows A's Revision row");
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "plan")
        .expect("filter back to plan.md");
    app.press("id:palette-row").expect("back to A");
    app.wait_for("id:title-file >> text:plan.md")
        .expect("A's tab");
    app.wait_for("id:revision-busy")
        .expect("A still owns its Revision");

    // B sends its Review while A's Revision still waits.
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("B's tab");
    app.press("id:title-review").expect("prepare B's Review");
    app.wait_for("id:consent-card").expect("B's disclosure");
    support::hold_send(&mut app);
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("B's Review is out");
    let review = server
        .requests()
        .recv_timeout(Duration::from_secs(20))
        .expect("B's Review reached the server");
    assert!(!is_streaming(&review.body));

    // B shows its own waiting line, never A's Revision row; Escape cancels
    // B's Review and discards its late answer.
    app.wait_for_within("id:review-cancel", Duration::from_secs(5))
        .expect("B's own Review waiting line");
    app.wait_for_gone("id:revision-busy", Duration::from_secs(2))
        .expect("A's Revision row is not B's");
    app.press_key("escape").expect("cancel B's Review");
    app.wait_for_gone("id:review-field", Duration::from_secs(2))
        .expect("B's cancelled wait closed");
    let (b_checked_tx, b_checked_rx) = std::sync::mpsc::channel::<()>();
    mt_app::test_vault::on_review_generation_checked(move || {
        let _ = b_checked_tx.send(());
    });
    server.release(2);
    b_checked_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("B's late answer reached its generation check");
    app.settle();
    let ids: Vec<String> = app
        .screen()
        .layout_nodes()
        .iter()
        .filter_map(|node| node.test_id.as_deref().map(str::to_owned))
        .collect();
    assert!(
        !ids.iter().any(|id| id == "review-prepare"),
        "the cancelled Review must never land: {ids:?}"
    );
    // Nor is it stored: `Review` starts a new request instead of reopening a
    // result the cancel discarded.
    app.press("id:title-review")
        .expect("Review after B's late answer");
    app.wait_for_within("id:consent-card", Duration::from_secs(5))
        .expect("the discarded result cannot be reopened; a new Review starts instead");
    assert!(
        !app.shows("keep the document intent"),
        "nothing of the late result is shown"
    );
    app.press("id:consent-cancel-button")
        .expect("cancel the new consent");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the consent closed");

    // A's release must still land on A, under its own name.
    server.release(1);
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "plan")
        .expect("filter back to plan.md");
    app.press("id:palette-row").expect("back to A");
    app.wait_for("id:title-file >> text:plan.md")
        .expect("A's tab");
    app.wait_for_within("id:revision-accept", Duration::from_secs(20))
        .expect("A's Revision still lands");
    app.wait_for("text:0 of 2 decided")
        .expect("A's hunks arrived");
}

// A Revision on one document blocks `Prepare revision` on another, with the
// reason visible; closing the first tab cancels its request and frees the
// slot for the next one.
#[test]
fn a_revision_on_another_document_waits_and_closing_its_tab_frees_it() {
    let fixture = support::AppFixture::new();
    let source = "Original\nUnchanged\n";
    let (review_output, revision_output) = two_change_outputs(source);
    let server = serve(3, move |_, request| {
        if is_streaming(&request.body) {
            CannedResponse::gated(CannedResponse::sse(revision_events(&revision_output)))
        } else {
            CannedResponse::json(review_body(&review_output))
        }
    });
    let (_document, directory) = revision_fixture(&fixture, source, server.base_url());
    let other = directory.path().join("other.md");
    std::fs::write(&other, source).expect("write other document");
    let mut app = fixture.start();
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // A's Review, then A's Revision: the server holds the Revision open.
    app.press("id:title-review").expect("prepare A's Review");
    app.wait_for("id:consent-card").expect("A's disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("A's result");
    app.press("label:Prepare revision")
        .expect("prepare A's Revision");
    app.wait_for("text:Ask for a revision?")
        .expect("A's Revision card");
    support::hold_send(&mut app);
    app.wait_for("id:revision-busy")
        .expect("A's Revision is in flight");
    let reviewed = server
        .requests()
        .recv_timeout(Duration::from_secs(20))
        .expect("A's Review reached the server");
    assert!(!is_streaming(&reviewed.body));
    let revision = server
        .requests()
        .recv_timeout(Duration::from_secs(20))
        .expect("A's Revision reached the server");
    assert!(is_streaming(&revision.body));

    // B gets its own Review result; `Prepare revision` waits, with the reason.
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open other.md");
    app.wait_for("id:title-file >> text:other.md")
        .expect("B's tab");
    app.press("id:title-review").expect("prepare B's Review");
    app.wait_for("id:consent-card").expect("B's disclosure");
    support::hold_send(&mut app);
    app.wait_for_within("id:review-prepare", Duration::from_secs(20))
        .expect("B's result");
    app.wait_for_within(
        "text:Waiting for Revision on another document.",
        Duration::from_secs(5),
    )
    .expect("the reason is shown");
    assert!(
        app.screen()
            .accessibility_state("id:review-prepare")
            .expect("Prepare revision's state")
            .disabled,
        "Prepare revision is disabled while another document's Revision is in flight"
    );

    // Closing A cancels its Revision and frees the slot for B.
    app.press_key("mod+p").expect("open the palette");
    app.type_text("id:palette-input", "plan")
        .expect("filter back to plan.md");
    app.press("id:palette-row").expect("back to A");
    app.wait_for("id:title-file >> text:plan.md")
        .expect("A's tab");
    app.press_key("mod+w").expect("close A");
    app.wait_for("id:title-file >> text:other.md")
        .expect("B is active again");
    app.wait_for_gone(
        "text:Waiting for Revision on another document.",
        Duration::from_secs(2),
    )
    .expect("the reason is gone");
    assert!(
        !app.screen()
            .accessibility_state("id:review-prepare")
            .expect("Prepare revision's state")
            .disabled,
        "the closed tab freed the slot"
    );
    app.press("label:Prepare revision")
        .expect("prepare B's Revision");
    app.wait_for_within("text:Ask for a revision?", Duration::from_secs(5))
        .expect("the slot is free");
    app.press("id:consent-cancel-button")
        .expect("cancel the Revision consent");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the consent closed");
    server.release(1);
}
