use super::*;

#[test]
fn an_error_routes_to_the_settings_status_while_it_is_open() {
    #[component]
    fn ErrorRoutingProbe() -> impl IntoElement {
        let state = state_with_test_vault();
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

#[test]
fn one_classifier_maps_every_model_call_failure_to_its_usage_event() {
    use crate::state::notices::model_failure_event;
    use mt_core::{
        credentials::Secret,
        model::{ConsentError, EndpointIdentity, ModelCallError, ModelCallFailure, Provider},
        review::provider::{ReviewDecodeError, ReviewError, ReviewRequestError, RevisionError},
        translate::provider::TranslationError,
    };

    let provider = Provider::OpenAiChat;
    let endpoint = EndpointIdentity::parse(provider, Some("http://127.0.0.1:1/v1/")).unwrap();
    let credential = Secret::new("").expect_err("an empty secret is refused");
    let bad_endpoint =
        EndpointIdentity::parse(provider, Some("not a url")).expect_err("an invalid endpoint");
    let review_call = |error| ReviewError::Call {
        provider,
        endpoint: endpoint.clone(),
        error,
    };
    let translation_call = |error| TranslationError::Call {
        provider,
        endpoint: endpoint.clone(),
        error,
    };
    let shared = [
        ModelCallError::Timeout,
        ModelCallError::TransportUnavailable,
        ModelCallError::RequestFailed {
            hint: "the endpoint failed",
        },
        ModelCallError::MissingResponseText,
        ModelCallError::ResponseTooLarge {
            byte_size: 10,
            limit: 4,
        },
    ];

    let mut cases: Vec<(&str, Box<dyn ModelCallFailure>, Option<UsageEvent>)> = vec![
        (
            "review credential access",
            Box::new(ReviewError::CredentialAccess {
                provider,
                endpoint: endpoint.clone(),
                reason: credential.clone(),
            }),
            Some(UsageEvent::CredentialFailure),
        ),
        (
            "review missing credential",
            Box::new(ReviewError::MissingCredential {
                provider,
                endpoint: endpoint.clone(),
                environment_allowed: true,
            }),
            Some(UsageEvent::CredentialFailure),
        ),
        (
            "review no credential",
            Box::new(ReviewError::NoAvailableCredential),
            Some(UsageEvent::CredentialFailure),
        ),
        (
            "review unsupported provider",
            Box::new(ReviewError::UnsupportedConfiguredProvider),
            Some(UsageEvent::ProviderFailure),
        ),
        (
            "review invalid endpoint",
            Box::new(ReviewError::InvalidEndpoint {
                provider,
                reason: bad_endpoint.clone(),
            }),
            Some(UsageEvent::ProviderFailure),
        ),
        (
            "review malformed response",
            Box::new(ReviewError::MalformedResponse {
                provider,
                endpoint: endpoint.clone(),
                reason: ReviewDecodeError::InvalidShape,
            }),
            Some(UsageEvent::ProviderFailure),
        ),
        (
            "review consent rejected",
            Box::new(ReviewError::ConsentRejected {
                provider,
                endpoint: endpoint.clone(),
                reason: ConsentError::Cancelled,
            }),
            None,
        ),
        (
            "review authorization mismatch",
            Box::new(ReviewError::AuthorizationMismatch {
                provider,
                endpoint: endpoint.clone(),
            }),
            None,
        ),
        (
            "review invalid request",
            Box::new(ReviewError::InvalidRequest {
                reason: ReviewRequestError::EmptySource,
            }),
            None,
        ),
        (
            "review request too large",
            Box::new(ReviewError::RequestTooLarge {
                byte_size: 10,
                limit: 4,
            }),
            None,
        ),
        (
            "review agent context",
            Box::new(ReviewError::EffectiveAgentContextNotSupported {
                provider,
                endpoint: endpoint.clone(),
            }),
            None,
        ),
        (
            "review withdrawn call",
            Box::new(review_call(ModelCallError::Cancelled)),
            None,
        ),
        (
            "translation credential access",
            Box::new(TranslationError::CredentialAccess {
                provider,
                endpoint: endpoint.clone(),
                reason: credential,
            }),
            Some(UsageEvent::CredentialFailure),
        ),
        (
            "translation missing credential",
            Box::new(TranslationError::MissingCredential {
                provider,
                endpoint: endpoint.clone(),
                environment_allowed: false,
            }),
            Some(UsageEvent::CredentialFailure),
        ),
        (
            "translation no credential",
            Box::new(TranslationError::NoAvailableCredential),
            Some(UsageEvent::CredentialFailure),
        ),
        (
            "translation unsupported provider",
            Box::new(TranslationError::UnsupportedConfiguredProvider),
            Some(UsageEvent::ProviderFailure),
        ),
        (
            "translation invalid endpoint",
            Box::new(TranslationError::InvalidEndpoint {
                provider,
                reason: bad_endpoint,
            }),
            Some(UsageEvent::ProviderFailure),
        ),
        (
            "translation invalid response",
            Box::new(TranslationError::InvalidTranslationResponse {
                provider,
                endpoint: endpoint.clone(),
            }),
            Some(UsageEvent::ProviderFailure),
        ),
        (
            "translation consent rejected",
            Box::new(TranslationError::ConsentRejected {
                provider,
                endpoint: endpoint.clone(),
                reason: ConsentError::Cancelled,
            }),
            None,
        ),
        (
            "translation authorization mismatch",
            Box::new(TranslationError::AuthorizationMismatch {
                provider,
                endpoint: endpoint.clone(),
            }),
            None,
        ),
        (
            "translation withdrawn call",
            Box::new(translation_call(ModelCallError::Cancelled)),
            None,
        ),
        (
            "revision withdrawn call",
            Box::new(RevisionError::Call(ModelCallError::Cancelled)),
            None,
        ),
        (
            "revision malformed response",
            Box::new(RevisionError::MalformedResponse),
            Some(UsageEvent::ProviderFailure),
        ),
        (
            "revision authorization mismatch",
            Box::new(RevisionError::AuthorizationMismatch),
            None,
        ),
        (
            "revision consent cancelled",
            Box::new(RevisionError::ConsentCancelled),
            None,
        ),
        (
            "revision invalid request",
            Box::new(RevisionError::InvalidRequest),
            None,
        ),
        (
            "revision request too large",
            Box::new(RevisionError::RequestTooLarge),
            None,
        ),
        (
            "revision proposal rejected",
            Box::new(RevisionError::ProposalRejected),
            None,
        ),
    ];
    for error in shared {
        cases.push((
            "review shared call",
            Box::new(review_call(error)),
            Some(UsageEvent::ProviderFailure),
        ));
        cases.push((
            "translation shared call",
            Box::new(translation_call(error)),
            Some(UsageEvent::ProviderFailure),
        ));
        cases.push((
            "revision shared call",
            Box::new(RevisionError::Call(error)),
            Some(UsageEvent::ProviderFailure),
        ));
    }

    for (name, error, expected) in cases {
        assert_eq!(model_failure_event(error.as_ref()), expected, "{name}");
    }
}
