use super::*;

#[test]
fn an_error_routes_to_the_settings_status_while_it_is_open() {
    #[component]
    fn ErrorRoutingProbe() -> impl IntoElement {
        let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
        state.notify_error("checkpoint failed");
        let editor = state.status_surface.get();
        state.settings_open.set(true);
        state.notify_error("checkpoint failed");
        let settings = state.status_surface.get();
        let routed = editor == StatusSurface::Editor && settings == StatusSurface::Settings;
        view().child(text(if routed { "routed" } else { "wrong surface" }))
    }
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ErrorRoutingProbe,
        >()))
        .expect("start the probe");
    app.wait_for("text:routed")
        .expect("the settings surface receives the error");
}

static REVISION_CANCEL_KEEPS_UNDO: std::sync::Mutex<Option<(bool, bool)>> =
    std::sync::Mutex::new(None);

#[component]
fn RevisionCancelKeepsUndoProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let tab = state.active.get().expect("the tab");
    // The Undo's line is the Review line, as it is while a Revision runs.
    state.review_open.set(true);
    let reversed = Rc::new(Cell::new(false));
    let reverse = Rc::clone(&reversed);
    state.notify_undo(
        StatusSurface::Editor,
        crate::state::copy::discarded_draft,
        UndoNotice {
            label: |_| "Undo discard",
            reverse: Rc::new(move || {
                reverse.set(true);
                Ok(())
            }),
            commit: Rc::new(|| {}),
        },
    );
    state.arm_request_for_test(RequestKind::Revision, tab);
    state.cancel_revision_owned_by(tab);
    let offered = state.status.get_untracked().action.is_some();
    state.undo_last();
    *REVISION_CANCEL_KEEPS_UNDO.lock().expect("the outcome") = Some((offered, reversed.get()));
    view()
}

#[test]
fn cancelling_a_revision_keeps_a_live_undo_reachable() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            RevisionCancelKeepsUndoProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (offered, restored) = REVISION_CANCEL_KEEPS_UNDO
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(offered, "the Revision cancel removed the live Undo");
    assert!(restored, "the Undo did not restore its work");
}

fn review_wait_text() -> String {
    flow_copy::S::ReviewWaitingElsewhere
        .text(Language::English)
        .to_owned()
}

/// B waits on A's in-flight Review while a live Undo owns the status
/// line: the wait notice carries the Undo's action.
fn waiting_with_a_live_undo() -> AppState {
    let state = AppState::new();
    state.new_document();
    let reviewing = state.active.get().expect("the reviewing tab");
    state.arm_request_for_test(RequestKind::Review, reviewing);
    state.new_document();
    state.notify_undo(
        StatusSurface::Editor,
        crate::state::copy::discarded_draft,
        UndoNotice {
            label: |_| "Undo discard",
            reverse: Rc::new(|| Ok(())),
            commit: Rc::new(|| {}),
        },
    );
    state.start_review();
    state
}

fn release_the_review_slot(state: &AppState) {
    let owner = state.review_request.owner().map(|origin| origin.tab_id);
    if let Some(tab) = owner {
        state.finish_request_for_test(RequestKind::Review, tab);
    }
}

type WaitClearOutcome = (bool, bool, String, bool, bool);

static WAIT_CLEAR_BEFORE_UNDO: std::sync::Mutex<Option<WaitClearOutcome>> =
    std::sync::Mutex::new(None);

#[component]
fn WaitClearsBeforeUndoProbe() -> impl IntoElement {
    let state = waiting_with_a_live_undo();
    let waiting = state.status.get_untracked().text.to_string() == review_wait_text();
    let carried = state.status.get_untracked().action.is_some();

    release_the_review_slot(&state);
    let text = state.status.get_untracked().text.to_string();
    let kept = state.status.get_untracked().action.is_some();

    state.commit_pending_undo();
    let spent = state.status.get_untracked().action.is_none();
    *WAIT_CLEAR_BEFORE_UNDO.lock().expect("the outcome") =
        Some((waiting, carried, text, kept, spent));
    view()
}

#[test]
fn a_freed_review_slot_clears_the_wait_notice_before_the_undo_expires() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            WaitClearsBeforeUndoProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (waiting, carried, text, kept, spent) = WAIT_CLEAR_BEFORE_UNDO
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(waiting, "B never showed the wait notice");
    assert!(carried, "the wait notice dropped the live Undo's action");
    assert!(
        text.is_empty(),
        "a freed Review slot left the wait text on the line"
    );
    assert!(kept, "clearing the wait text dropped the live Undo");
    assert!(spent, "the Undo expiry left its action behind");
}

static WAIT_OUTLIVES_UNDO: std::sync::Mutex<Option<(bool, bool, String)>> =
    std::sync::Mutex::new(None);

#[component]
fn WaitOutlivesUndoProbe() -> impl IntoElement {
    let state = waiting_with_a_live_undo();
    state.commit_pending_undo();
    let wait_kept = state.status.get_untracked().text.to_string() == review_wait_text();
    let action_gone = state.status.get_untracked().action.is_none();

    release_the_review_slot(&state);
    let text = state.status.get_untracked().text.to_string();
    *WAIT_OUTLIVES_UNDO.lock().expect("the outcome") = Some((wait_kept, action_gone, text));
    view()
}

#[test]
fn an_expired_undo_leaves_no_wait_notice_once_the_slot_frees() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            WaitOutlivesUndoProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (wait_kept, action_gone, text) = WAIT_OUTLIVES_UNDO
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(wait_kept, "the expiry cleared a wait still in progress");
    assert!(action_gone, "the Undo expiry left its action behind");
    assert!(
        text.is_empty(),
        "a freed Review slot left the wait text on the line: {text:?}"
    );
}

static UNDO_CARRY: std::sync::Mutex<Option<(bool, bool, bool, bool, bool, bool)>> =
    std::sync::Mutex::new(None);

/// A live Undo kept while Settings and the Review panel open and close:
/// every transition moves the Undo to the surface the user sees, and the
/// carried action still reverses its work (contract amendment 18).
#[component]
fn UndoCarryProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    state.new_document();
    state.review_open.set(true);
    let reversed = Rc::new(Cell::new(false));
    let reverse = Rc::clone(&reversed);
    state.notify_undo(
        StatusSurface::Editor,
        crate::state::copy::discarded_draft,
        UndoNotice {
            label: |_| "Undo discard",
            reverse: Rc::new(move || {
                reverse.set(true);
                Ok(())
            }),
            commit: Rc::new(|| {}),
        },
    );
    let review = state.status_surface.get() == StatusSurface::Review
        && state.status.get_untracked().action.is_some();
    state.open_settings();
    let settings = state.status_surface.get() == StatusSurface::Settings
        && state.status.get_untracked().action.is_some();
    state.close_settings();
    let review_again = state.status_surface.get() == StatusSurface::Review
        && state.status.get_untracked().action.is_some();
    state.close_review();
    let editor = state.status_surface.get() == StatusSurface::Editor
        && state.status.get_untracked().action.is_some();
    state.undo_last();
    let spent = state.status.get_untracked().action.is_none();
    *UNDO_CARRY.lock().expect("the outcome") = Some((
        review,
        settings,
        review_again,
        editor,
        reversed.get(),
        spent,
    ));
    view()
}

#[test]
fn a_live_undo_follows_the_visible_surface() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            UndoCarryProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (review, settings, review_again, editor, reversed, spent) = UNDO_CARRY
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(review, "the live Undo did not render on the review surface");
    assert!(settings, "opening Settings dropped the live Undo");
    assert!(
        review_again,
        "closing Settings left the Undo off the surface still open"
    );
    assert!(
        editor,
        "closing the review panel left the Undo off the editor line"
    );
    assert!(reversed, "the carried Undo no longer reversed its work");
    assert!(spent, "the spent Undo kept its action on the line");
}
