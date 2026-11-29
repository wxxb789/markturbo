use super::*;

type Outcome = (String, String);

static OUTCOME: std::sync::Mutex<Option<Outcome>> = std::sync::Mutex::new(None);

#[component]
fn RevisionWriteProbe() -> impl IntoElement {
    let (state, tab) = proposed();
    assert!(state.set_revision_change_applied(0, true), "accept");
    let accepted = read_text(&tab);
    assert!(state.set_revision_change_applied(0, false), "undo");
    let undone = read_text(&tab);
    *OUTCOME.lock().expect("the outcome") = Some((accepted, undone));
    view()
}

/// A new document holding [`SOURCE`] with a one-change Revision on
/// screen, over an empty credential store.
fn proposed() -> (AppState, Tab) {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    state.new_document();
    let tab = state.active_tab().expect("the new document");
    tab.text.set(SharedString::from(SOURCE));
    let changes = [("Tighten.", "compiles but", "compiles, but")]
        .iter()
        .map(|&(reason, before, after)| {
            let start = SOURCE.find(before).expect("in the source") as u64;
            let range = ByteRange::new(start, start + before.len() as u64).expect("a range");
            RevisionChange::new(reason, vec![RevisionEdit::new(range, before, after)])
        })
        .collect();
    let proposal = RevisionProposal::validate(
        SOURCE,
        SourceSnapshot::new(0, 0),
        changes,
        RevisionLimits::default(),
    )
    .expect("a valid proposal");
    state.present_revision(proposal);
    (state, tab)
}

#[test]
fn revision_accept_and_undo_update_the_buffer() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            RevisionWriteProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (accepted, undone) = OUTCOME
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert_eq!(accepted, "compiles, but no check\n");
    assert_eq!(undone, SOURCE);
}

/// Whether A's own Review output, question and answer are what A's
/// `Prepare revision` discloses after B completed one.
static REVISION_TABS: std::sync::Mutex<Option<(bool, bool, bool, bool)>> =
    std::sync::Mutex::new(None);

#[component]
fn RevisionPerTabProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    state.settings.update(|settings| {
        settings.model_provider = mt_core::model::Provider::OpenAiChat.key().to_owned();
        settings.model_base_url = "http://127.0.0.1:9/v1".to_owned();
    });
    state
        .store_session_credential("probe-key")
        .expect("a session credential");
    state.new_document();
    let context_on = |state: &AppState, goal: &str, question: &str| {
        let tab = state.active_tab().expect("the tab");
        tab.text.set(SharedString::from(SOURCE));
        let snapshot = SourceSnapshot::new(tab.revision.get(), 0);
        let request = ReviewRequest::document(ArtifactLens::default_lens(), SOURCE, snapshot)
            .expect("a review request");
        state.set_revision_context(
            ReviewOrigin {
                tab_id: tab.id,
                snapshot,
            },
            request,
            revision_output(goal, question),
            ReviewLanguage::English,
        );
        tab.id
    };
    let a = context_on(&state, "A goal", "Which A?");
    state
        .revision_questions
        .get()
        .first()
        .expect("A's question")
        .answer
        .set(String::from("A answer"));
    state.new_document();
    let b = context_on(&state, "B goal", "Which B?");
    state
        .revision_questions
        .get()
        .first()
        .expect("B's question")
        .answer
        .set(String::from("B answer"));

    // Back on A: its own question and answer show, and Prepare revision
    // discloses A's output and answers, never B's.
    state.set_active(a);
    let shown_a = state
        .revision_questions
        .get()
        .first()
        .is_some_and(|question| {
            question.question == "Which A?" && question.answer.get() == "A answer"
        });
    state.start_revision();
    let (output_a, answer_is_a, disclosed) = {
        let bound = state.pending_revision.borrow();
        match bound.as_ref() {
            Some((_, bound)) => {
                let answer_is_a = bound.answers().as_slice().first().is_some_and(
                    |answer| matches!(answer, RevisionAnswer::Answered(text) if text == "A answer"),
                );
                (
                    bound.review_output().understood_intent.stated_goal.as_str() == "A goal",
                    answer_is_a,
                    state.revision_consent.get().is_some(),
                )
            }
            None => (false, false, false),
        }
    };
    // B's session is untouched by A's preparation.
    state.set_active(b);
    let shown_b = state
        .revision_questions
        .get()
        .first()
        .is_some_and(|question| {
            question.question == "Which B?" && question.answer.get() == "B answer"
        });
    *REVISION_TABS.lock().expect("the outcome") =
        Some((shown_a, output_a, answer_is_a, disclosed && shown_b));
    view()
}

#[test]
fn preparing_a_revision_discloses_the_tabs_own_review() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            RevisionPerTabProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (shown_a, output_a, answer_a, b_kept) = REVISION_TABS
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(shown_a, "returning to A shows A's own question and answer");
    assert!(output_a, "the disclosure carries A's Review output");
    assert!(answer_a, "the disclosure carries A's answer");
    assert!(b_kept, "A's preparation left B's session untouched");
}

/// The status after a first and a second `Done` over one proposal.
static DONE_TWICE: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);

#[component]
fn DoneTwiceProbe() -> impl IntoElement {
    let (state, _tab) = proposed();
    let status = || {
        state
            .revision_status
            .get()
            .map(|status| status.to_string())
            .unwrap_or_default()
    };
    state.finish_revision(1);
    let first = status();
    state.finish_revision(1);
    *DONE_TWICE.lock().expect("the outcome") = Some((first, status()));
    view()
}

#[test]
fn a_second_done_without_a_proposal_decides_nothing() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            DoneTwiceProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (first, second) = DONE_TWICE
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert_eq!(
        first,
        flow_copy::S::RevisionNoChanges.text(Language::English)
    );
    assert_eq!(
        second,
        flow_copy::S::RevisionUnavailable.text(Language::English)
    );
}

/// Whether `start_revision` did anything (a disclosure or a status),
/// over a Review of the text as it was, then over one the text has
/// since moved past.
static PREPARED: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);

#[component]
fn StaleRevisionProbe() -> impl IntoElement {
    let output = ReviewModelOutput {
        schema_version: mt_core::review::REVIEW_SCHEMA_VERSION.to_owned(),
        scope: ReviewScope::Document,
        understood_intent: mt_core::review::ReviewSections {
            stated_goal: "keep the plan".into(),
            relevant_context: Vec::new(),
            constraints: Vec::new(),
            non_goals: Vec::new(),
            expected_deliverable: "a plan".into(),
            success_evidence: Vec::new(),
            inferred_assumptions: Vec::new(),
            unresolved_decisions: Vec::new(),
        },
        findings: Vec::new(),
        clarification_questions: Vec::new(),
    };
    let prepared = |edit: bool| {
        let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
        state.new_document();
        let tab = state.active_tab().expect("the new document");
        tab.text.set(SharedString::from(SOURCE));
        let snapshot = SourceSnapshot::new(tab.revision.get(), 0);
        let request = ReviewRequest::document(ArtifactLens::default_lens(), SOURCE, snapshot)
            .expect("a review request");
        let origin = ReviewOrigin {
            tab_id: tab.id,
            snapshot,
        };
        state.set_revision_context(origin, request, output.clone(), ReviewLanguage::English);
        if edit {
            tab.revision.update(|revision| *revision += 1);
        }
        state.start_revision();
        state.revision_consent.get().is_some() || state.revision_status.get().is_some()
    };
    *PREPARED.lock().expect("the outcome") = Some((prepared(false), prepared(true)));
    view()
}

#[test]
fn a_review_the_text_moved_past_prepares_no_revision() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            StaleRevisionProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (current, stale) = PREPARED
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(current, "a current review prepared nothing");
    assert!(!stale, "a stale review prepared a revision");
}
