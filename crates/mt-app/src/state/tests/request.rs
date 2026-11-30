use super::*;

/// The one request-slot vocabulary: a newer ticket supersedes, a slot owns
/// exactly its ticket, a late answer after a cancel is refused, and the
/// derived busy flags follow the owner tab.
static REQUEST_OUTCOMES: std::sync::Mutex<Option<Vec<bool>>> = std::sync::Mutex::new(None);

#[component]
fn RequestSlotProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    let mut out = Vec::new();

    // A ticket is superseded by the next mint, and nothing else.
    let tickets = TicketSlot::new();
    let first = tickets.begin();
    out.push(tickets.accepts(first));
    let second = tickets.supersede();
    out.push(!tickets.accepts(first));
    out.push(tickets.accepts(second));

    // One value waits at a time: a newer preparation replaces the kind.
    out.push(!state.consent_open() && state.pending_consent_kind().is_none());
    out.push(
        state.request_phase_for_test(RequestKind::Review) == RequestPhase::Idle
            && state.request_phase_for_test(RequestKind::Translation) == RequestPhase::Idle,
    );
    state.show_bare_consent_for_test(RequestKind::Translation, "translation");
    out.push(state.pending_consent_kind() == Some(RequestKind::Translation));
    out.push(
        state.request_phase_for_test(RequestKind::Translation) == RequestPhase::AwaitingConsent
            && state.request_phase_for_test(RequestKind::Review) == RequestPhase::Idle,
    );
    state.show_bare_consent_for_test(RequestKind::Review, "review");
    out.push(state.pending_consent_kind() == Some(RequestKind::Review));
    out.push(
        state.request_phase_for_test(RequestKind::Review) == RequestPhase::AwaitingConsent
            && state.request_phase_for_test(RequestKind::Translation) == RequestPhase::Idle,
    );
    state.clear_consent_for_test();
    out.push(!state.consent_open());
    out.push(state.request_phase_for_test(RequestKind::Review) == RequestPhase::Idle);

    // `busy` and `busy_elsewhere` derive from the slot and the active tab.
    state.new_document();
    let reviewing = state.active.get().expect("the reviewing tab");
    state.new_document();
    let waiting = state.active.get().expect("the waiting tab");
    state.set_active(reviewing);
    state.arm_request_for_test(RequestKind::Review, reviewing);
    out.push(state.review_busy() && !state.review_busy_elsewhere());
    out.push(state.request_phase_for_test(RequestKind::Review) == RequestPhase::InFlight);
    state.set_active(waiting);
    out.push(!state.review_busy() && state.review_busy_elsewhere());

    // A cancel refuses the late answer and frees the slot.
    let ticket = state.request_ticket_for_test(RequestKind::Review);
    state.cancel_review_owned_by(reviewing);
    out.push(state.request_refused_for_test(RequestKind::Review, ticket));
    out.push(!state.review_busy_elsewhere());

    // The Revision and Translation lifecycles use the same slot type.
    state.arm_request_for_test(RequestKind::Revision, waiting);
    out.push(state.revision_busy() && !state.revision_busy_elsewhere());
    state.finish_request_for_test(RequestKind::Revision, waiting);
    out.push(!state.revision_busy() && !state.revision_busy_elsewhere());
    state.arm_request_for_test(RequestKind::Translation, waiting);
    out.push(state.translation_busy());
    state.finish_request_for_test(RequestKind::Translation, waiting);
    out.push(!state.translation_busy());

    *REQUEST_OUTCOMES.lock().expect("the outcome") = Some(out);
    view()
}

#[test]
fn one_ticket_slot_type_drives_every_request_lifecycle() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            RequestSlotProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let outcomes = REQUEST_OUTCOMES
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert_eq!(outcomes.len(), 20, "every outcome recorded");
    for (index, passed) in outcomes.iter().enumerate() {
        assert!(*passed, "outcome {index} failed");
    }
}
