use super::*;

/// Whether a Review-unavailable reason stays with the tab that failed.
static REVIEW_UNAVAILABLE_TABS: std::sync::Mutex<Option<(bool, bool, bool)>> =
    std::sync::Mutex::new(None);

#[component]
fn ReviewUnavailablePerTabProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
    let a = state.active.get().expect("A");
    state.set_review_unavailable(ReviewUnavailable::NotSetUp);
    state.new_document();
    let b = state.active.get().expect("B");
    let other_clean = state.review_unavailable.get().is_none();
    state.set_review_unavailable(ReviewUnavailable::Unpreparable);
    state.set_active(a);
    let a_reason = state.review_unavailable.get() == Some(ReviewUnavailable::NotSetUp);
    state.set_active(b);
    let b_reason = state.review_unavailable.get() == Some(ReviewUnavailable::Unpreparable);
    *REVIEW_UNAVAILABLE_TABS.lock().expect("the outcome") = Some((other_clean, a_reason, b_reason));
    view()
}

#[test]
fn a_review_unavailable_reason_stays_with_its_tab() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ReviewUnavailablePerTabProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (other_clean, a_reason, b_reason) = REVIEW_UNAVAILABLE_TABS
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(other_clean, "a new tab starts with no failure of another");
    assert!(a_reason, "returning to A shows A's own reason");
    assert!(b_reason, "B keeps its own reason");
}

static CLOSED_TAB_SESSION: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);

#[component]
fn ClosedTabSessionProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let a = state.active.get().expect("A");
    state.write_revision_session(
        a,
        RevisionSession {
            status: Some(SharedString::from("A's revision")),
            ..RevisionSession::default()
        },
    );
    state.new_document();
    let b = state.active.get().expect("B");
    state.set_active(a);
    state.close_tab_now(a);
    let still_stored = state.tab_sessions.borrow().contains_key(&a);
    *CLOSED_TAB_SESSION.lock().expect("the outcome") =
        Some((still_stored, state.active.get() == Some(b)));
    view()
}

#[test]
fn closing_a_tab_releases_its_revision_session() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ClosedTabSessionProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (still_stored, active_b) = CLOSED_TAB_SESSION
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(
        !still_stored,
        "the closed tab's Revision session stayed in the store"
    );
    assert!(active_b, "the other tab became active");
}

static CLOSED_ACTIVE_TAB_OPEN_REVIEW: std::sync::Mutex<Option<(bool, bool)>> =
    std::sync::Mutex::new(None);

#[component]
fn ClosedActiveTabOpenReviewProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let mut sizes = Vec::new();
    for _ in 0..4 {
        state.new_document();
        let opened = state.active.get().expect("the opened tab");
        state.close_tab_now(opened);
        sizes.push(state.tab_sessions.borrow().len());
    }
    let grew = sizes.windows(2).any(|pair| pair[1] > pair[0]);
    let open: Vec<u64> = state.tabs.get().iter().map(|tab| tab.id).collect();
    let closed_entries = state
        .tab_sessions
        .borrow()
        .keys()
        .any(|id| !open.contains(id));
    *CLOSED_ACTIVE_TAB_OPEN_REVIEW.lock().expect("the outcome") = Some((grew, closed_entries));
    view()
}

#[test]
fn closing_the_active_tab_leaves_no_open_review_entry() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ClosedActiveTabOpenReviewProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (grew, closed_entries) = CLOSED_ACTIVE_TAB_OPEN_REVIEW
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(
        !grew,
        "the open-review map grew while active tabs were closed"
    );
    assert!(
        !closed_entries,
        "a closed tab kept an entry in the open-review map"
    );
}

static CLOSED_TAB_NO_ENTRY: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);

/// One tab holding every part of the session record, closed: the record is
/// gone, so nothing of it can come back with the tab's id.
#[component]
fn ClosedTabNoEntryProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
    let tab = state.active_tab().expect("the document");
    let snapshot = SourceSnapshot::new(tab.revision.get(), 0);
    let request = ReviewRequest::document(ArtifactLens::default_lens(), SOURCE, snapshot)
        .expect("a review request");
    state.set_review_result(
        ReviewView {
            tab_id: Some(tab.id),
            ..ReviewView::default()
        },
        Some(ReviewOrigin {
            tab_id: tab.id,
            snapshot,
        }),
    );
    state.set_review_unavailable(ReviewUnavailable::Unpreparable);
    state.review_open.set(true);
    state.write_revision_session(
        tab.id,
        RevisionSession {
            status: Some(SharedString::from("A's revision")),
            ..RevisionSession::default()
        },
    );
    let had_record = state.tab_sessions.borrow().contains_key(&tab.id);
    state.close_tab_now(tab.id);
    let gone = !state.tab_sessions.borrow().contains_key(&tab.id);
    *CLOSED_TAB_NO_ENTRY.lock().expect("the outcome") = Some((had_record, gone));
    view()
}

#[test]
fn closing_a_tab_leaves_no_session_entry() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ClosedTabNoEntryProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (had_record, gone) = CLOSED_TAB_NO_ENTRY
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(had_record, "the probe never filled the record");
    assert!(
        gone,
        "the closed tab's session record stayed in the one map"
    );
}

type LastTabRevisionOutcome = (bool, bool, bool, bool, bool);

static LAST_TAB_REVISION: std::sync::Mutex<Option<LastTabRevisionOutcome>> =
    std::sync::Mutex::new(None);

#[component]
fn LastTabRevisionProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
    let tab = state.active_tab().expect("the only tab");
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
    let start = SOURCE.find("compiles but").expect("in the source") as u64;
    let range = ByteRange::new(start, start + 12).expect("a range");
    let change = RevisionChange::new(
        "Tighten.",
        vec![RevisionEdit::new(range, "compiles but", "compiles, but")],
    );
    let proposal = RevisionProposal::validate(
        SOURCE,
        SourceSnapshot::new(0, 0),
        vec![change],
        RevisionLimits::default(),
    )
    .expect("a valid proposal");
    state.present_revision(proposal);
    let open_before = state.revision_field_open();

    state.close_tab_now(tab.id);
    let open_after = state.revision_field_open();
    let context_cleared = state.revision_context.borrow().is_none();
    let hunks_cleared = state.revision_hunks.get_untracked().is_empty();
    let ledger_cleared = state.revision_ledger.borrow().is_none();
    *LAST_TAB_REVISION.lock().expect("the outcome") = Some((
        open_before,
        open_after,
        context_cleared,
        hunks_cleared,
        ledger_cleared,
    ));
    view()
}

#[test]
fn closing_the_last_tab_clears_the_shown_revision() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            LastTabRevisionProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (open_before, open_after, context_cleared, hunks_cleared, ledger_cleared) =
        LAST_TAB_REVISION
            .lock()
            .expect("the outcome")
            .take()
            .expect("the probe ran");
    assert!(open_before, "the probe never showed a Revision");
    assert!(
        !open_after,
        "closing the last tab left the Revision field open"
    );
    assert!(context_cleared, "the Review's output stayed in memory");
    assert!(hunks_cleared, "the hunks stayed on screen");
    assert!(ledger_cleared, "the decision stack stayed in memory");
}

static CLOSED_TAB_TICKETS: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

#[component]
fn ClosedTabTicketsProbe() -> impl IntoElement {
    let state = AppState::new();
    let mut disposed = true;
    for _ in 0..4 {
        state.new_document();
        let tab = state.active_tab().expect("the opened tab");
        let reload = tab.reload;
        let disk_generation = tab.disk_generation;
        state.close_tab_now(tab.id);
        disposed &= !reload.is_live() && !disk_generation.is_live();
    }
    *CLOSED_TAB_TICKETS.lock().expect("the outcome") = Some(disposed);
    view()
}

#[test]
fn closing_a_tab_disposes_its_ticket_signals() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ClosedTabTicketsProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let disposed = CLOSED_TAB_TICKETS
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(
        disposed,
        "a closed tab's ticket signals stayed in the reactive graph"
    );
}

#[cfg(windows)]
static SPELLING_LOOKUP: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);

/// A tab is keyed by the long spelling its read registered
/// (`crates/mt-core/src/document/io.rs`); a path naming the same file through
/// another spelling must still meet it.
#[cfg(windows)]
#[component]
fn SpellingLookupProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    let folder = std::rc::Rc::new(tempfile::tempdir().expect("the probe's folder"));
    let first = folder.path().join("first.md");
    std::fs::write(&first, "# First\n").expect("write the document");
    let id = state.add_tab(mt_core::document::io::load(&first).expect("load the document"));
    // On a case-insensitive volume `FIRST.MD` names the same file, the way an
    // 8.3 `C:\Users\RUNNER~1\…` path names the same directory; a
    // case-sensitive one keeps the two apart, and there is nothing to meet.
    let alias = folder.path().join("FIRST.MD");
    let resolved = alias.exists();
    let met = state.tab_showing(&alias).is_some_and(|tab| tab.id == id);
    *SPELLING_LOOKUP.lock().expect("the outcome") = Some((resolved, met));
    view()
}

#[cfg(windows)]
#[test]
fn a_tab_meets_another_spelling_of_its_path() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            SpellingLookupProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (resolved, met) = SPELLING_LOOKUP
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    if !resolved {
        return;
    }
    assert!(
        met,
        "the lookup takes the on-disk spelling a read registers, so a launch \
         through an 8.3 short path meets its tab"
    );
}

static AGENT_EDIT_PER_TAB: std::sync::Mutex<Option<(bool, bool, bool)>> =
    std::sync::Mutex::new(None);

#[component]
fn AgentEditPerTabProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let a = state.active.get().expect("A");
    state.open_agent_edit();
    state.start_agent_edit(mt_core::agent_edit::AgentEditAction::Tighten);
    let a_status = state
        .agent_edit_status
        .with(|status| status.clone().unwrap_or_default().to_string());
    let a_open = state.agent_edit_field_open();
    state.new_document();
    let b = state.active.get().expect("B");
    let b_clean =
        !state.agent_edit_field_open() && state.agent_edit_status.with(|status| status.is_none());
    state.set_active(a);
    let a_restored = state.agent_edit_field_open()
        && state.agent_edit_status.with(|status| {
            status
                .clone()
                .unwrap_or_default()
                .to_string()
                .contains("Select the text")
        });
    state.set_active(b);
    let b_again_clean =
        !state.agent_edit_field_open() && state.agent_edit_status.with(|status| status.is_none());
    *AGENT_EDIT_PER_TAB.lock().expect("the outcome") = Some((
        a_open && a_status.contains("Select the text"),
        b_clean,
        a_restored && b_again_clean,
    ));
    view()
}

#[test]
fn the_inline_agent_field_and_notice_stay_with_their_tab() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            AgentEditPerTabProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (a_own, b_clean, restored) = AGENT_EDIT_PER_TAB
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(a_own, "A opened the field and kept its own notice");
    assert!(b_clean, "B does not inherit A's field or notice");
    assert!(restored, "returning to each tab restores its own state");
}
