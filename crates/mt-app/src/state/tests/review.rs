use super::*;

/// The shown Review survives preparing a new one and cancelling it; a
/// cancel with nothing shown closes the field cleanly.
static REVIEW_PRESERVATION: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);

#[component]
fn ReviewPreservationProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
    let kept = ReviewView {
        status: "kept".to_owned(),
        ..ReviewView::default()
    };
    state.review_view.set(Some(kept.clone()));
    state.review_open.set(true);
    state.start_review();
    let after_prepare = state.review_view.get() == Some(kept.clone()) && state.review_open.get();
    state.cancel_review();
    let after_cancel = state.review_view.get() == Some(kept);
    state.review_view.set(None);
    state.cancel_review();
    *REVIEW_PRESERVATION.lock().expect("the outcome") =
        Some((after_prepare && after_cancel, state.review_open.get()));
    view()
}

#[test]
fn preparing_or_cancelling_a_review_keeps_the_shown_result() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ReviewPreservationProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (kept, closed) = REVIEW_PRESERVATION
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(kept, "preparing and cancelling never discard the result");
    assert!(!closed, "a cancel with nothing shown closes the field");
}

/// The whole Review session a new preparation parks and a cancel puts
/// back: result (stale against the current revision), binding, selection
/// scope, answers, Revision state, and the per-tab display rule.
/// What the R7 interleaving proves: the restored result is stale, the
/// binding and selection come back, the answers survive, and the Revision
/// that arrived while the card waited is kept — the cancel never puts the
/// pre-answer state back.
type SessionOutcome = (bool, bool, bool, String, bool, bool, bool, bool, bool);

static SESSION_PRESERVATION: std::sync::Mutex<Option<SessionOutcome>> = std::sync::Mutex::new(None);

#[component]
fn ReviewSessionProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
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
        revision_output("keep the plan", "Which one?"),
        ReviewLanguage::English,
    );
    state
        .revision_questions
        .get()
        .first()
        .expect("the question")
        .answer
        .set(String::from("answered"));
    state.set_review_result(
        ReviewView {
            status: "kept".to_owned(),
            tab_id: Some(tab.id),
            ..ReviewView::default()
        },
        Some(ReviewOrigin {
            tab_id: tab.id,
            snapshot,
        }),
    );
    state.review_open.set(true);
    state.review_selection.set(Some((1, 4)));

    state.start_review();
    // While the consent card waits, the in-flight Revision's answer
    // arrives and presents a proposal, and a write moves the document
    // past the result's binding. The cancel must keep the arrived
    // proposal and restore the review stale (R7).
    let change = RevisionChange::new(
        "the in-flight answer",
        vec![RevisionEdit::new(
            ByteRange::new(0, 8).expect("a range"),
            "compiles",
            "ships",
        )],
    );
    let proposal = RevisionProposal::validate(
        SOURCE,
        SourceSnapshot::new(0, 0),
        vec![change],
        RevisionLimits::default(),
    )
    .expect("a valid proposal");
    state.present_revision_for(tab.id, proposal);
    state.write_model_text(&tab, "changed while consent waited".to_owned());
    state.cancel_review();

    let restored = state.review_view.get().expect("the restored result");
    let stale = restored.stale
        && restored.status
            == crate::i18n::t(state.settings.get().language, crate::i18n::Key::ReviewStale);
    let binding_ok = (*state.review_binding.borrow()).is_some_and(|binding| {
        binding.tab_id == tab.id && binding.snapshot.revision < tab.revision.get()
    });
    let selection_ok = state.review_selection.get() == Some((1, 4));
    let answers = state
        .revision_questions
        .get()
        .first()
        .map(|question| question.answer.get())
        .unwrap_or_default();
    let arrived_kept = state
        .revision_hunks
        .get()
        .first()
        .is_some_and(|hunk| hunk.after == "ships");
    let revision_kept = state.revision_status.get()
        == Some(SharedString::from(
            flow_copy::S::RevisionReady.text(state.settings.get().language),
        ));
    let shown = state.review_field_open();

    let hidden = {
        state.close_review();
        !state.review_open.get() && state.review_view.get().is_some()
    };
    let reopened = state.reopen_review() && state.review_open.get();

    // Results belong to their tab: another tab shows none, and switching
    // back shows the result again.
    state.new_document();
    let hidden_on_other = !state.review_field_open();
    state.set_active(tab.id);
    let shown_on_return = state.review_field_open();

    *SESSION_PRESERVATION.lock().expect("the outcome") = Some((
        stale,
        binding_ok,
        selection_ok,
        answers,
        arrived_kept,
        revision_kept,
        shown,
        hidden && reopened,
        hidden_on_other && shown_on_return,
    ));
    view()
}

#[test]
fn cancelling_a_new_review_keeps_the_revision_that_arrived() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ReviewSessionProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (stale, binding, selection, answers, arrived, revision, shown, closed, tabs) =
        SESSION_PRESERVATION
            .lock()
            .expect("the outcome")
            .take()
            .expect("the probe ran");
    assert!(
        stale,
        "the restored result is stale against the moved-on document"
    );
    assert!(binding, "the binding came back");
    assert!(selection, "the selection scope came back");
    assert_eq!(answers, "answered", "the answers survived the wait");
    assert!(
        arrived,
        "the Revision that arrived while the card waited is kept"
    );
    assert!(revision, "its ready status is kept");
    assert!(shown, "the restored result and its Revision are both open");
    assert!(
        closed,
        "closing hides the result, and the titlebar reopens it"
    );
    assert!(tabs, "results show only on their tab");
}

static PREPARE_SNAPSHOT: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);

#[component]
fn PrepareSnapshotProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    configure_endpoint(&state);
    state
        .store_session_credential("probe-key")
        .expect("a session credential");
    state.new_document();
    // A: Review selection with no selection fails before showing anything.
    state.prepare_review(true);

    state.new_document();
    let b = state.active.get().expect("B");
    state
        .active_tab()
        .expect("B's tab")
        .text
        .set(SharedString::from("# B\nA document with text.\n"));
    state.review_open.set(true);
    state.set_review_result(
        ReviewView {
            tab_id: Some(b),
            status: "B's result".to_owned(),
            ..ReviewView::default()
        },
        None,
    );
    state.prepare_review(false);
    let disclosed = state.pending_consent_kind() == Some(RequestKind::Review);
    state.cancel_review();
    let kept = state
        .review_view
        .get()
        .is_some_and(|view| view.status == "B's result");
    *PREPARE_SNAPSHOT.lock().expect("the outcome") = Some((disclosed, kept));
    view()
}

#[test]
fn a_failed_selection_prepare_does_not_park_another_tabs_session() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            PrepareSnapshotProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (disclosed, kept) = PREPARE_SNAPSHOT
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(disclosed, "B's preparation did not reach its disclosure");
    assert!(kept, "cancelling B's Review restored A's empty snapshot");
}

static PREPARE_CLOSES_CONTEXT: std::sync::Mutex<Option<(bool, bool, bool)>> =
    std::sync::Mutex::new(None);

#[component]
fn PrepareClosesTheContextFieldProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    configure_endpoint(&state);
    state
        .store_session_credential("probe-key")
        .expect("a session credential");
    state.new_document();
    let tab = state.active_tab().expect("the new document");
    tab.text
        .set(SharedString::from("# Notes\nA document to review.\n"));
    state.toggle_context();
    let opened_before = state.context_field_open();
    state.prepare_review(false);
    let disclosed = state.pending_consent_kind() == Some(RequestKind::Review);
    *PREPARE_CLOSES_CONTEXT.lock().expect("the outcome") =
        Some((opened_before, disclosed, !state.context_field_open()));
    view()
}

#[test]
fn preparing_a_review_closes_the_context_field() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            PrepareClosesTheContextFieldProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (opened_before, disclosed, closed) = PREPARE_CLOSES_CONTEXT
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(opened_before, "the probe opened the Context field first");
    assert!(disclosed, "the document prepared its Review");
    assert!(closed, "a prepared Review closes the Context field");
}
