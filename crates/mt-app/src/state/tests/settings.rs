use super::*;

static FAILED_SAVE_UNDO: std::sync::Mutex<Option<(bool, bool, bool)>> = std::sync::Mutex::new(None);

#[component]
fn FailedSaveKeepsUndoProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(
        FailingWriteStore,
    )));
    configure_endpoint(&state);
    state.clear_usage();
    let before = state.pending_undo.borrow().is_some();
    let failed = state
        .store_persistent_credential("synthetic")
        .expect_err("the store refuses the write");
    let after = state.pending_undo.borrow().is_some();
    *FAILED_SAVE_UNDO.lock().expect("the outcome") = Some((before, !failed.is_empty(), after));
    view()
}

#[test]
fn a_failing_credential_save_keeps_an_unrelated_pending_undo() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            FailedSaveKeepsUndoProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (before, failed, after) = FAILED_SAVE_UNDO
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(before, "there was no pending Undo to keep");
    assert!(failed, "the credential save did not fail");
    assert!(after, "a failing save committed the unrelated pending Undo");
}

static CAPTURE_FAILURE: std::sync::Mutex<Option<(String, bool, bool, String)>> =
    std::sync::Mutex::new(None);

#[component]
fn CaptureFailureProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(FailingReadStore)));
    configure_endpoint(&state);
    let error = state
        .remove_credential()
        .expect_err("the read failure refuses the removal");
    let undo = state.pending_undo.borrow().is_some();
    let status_action = state.status.get_untracked().action.is_some();
    let notice = state.settings_notice.get_untracked().to_string();
    *CAPTURE_FAILURE.lock().expect("the outcome") = Some((error, undo, status_action, notice));
    view()
}

#[test]
fn a_capture_read_failure_reports_it_without_a_deletion_or_undo() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            CaptureFailureProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (error, undo, status_action, notice) = CAPTURE_FAILURE
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert_eq!(
        error,
        "The secure credential could not be read. Retry, or use \"Use for session\" or an environment variable."
    );
    assert!(!undo, "a failed capture opened an Undo hold");
    assert!(!status_action, "a failed capture offered an Undo");
    assert!(notice.is_empty(), "a failed capture said {notice:?}");
}

static FAILED_CAPTURE_KEEPS_UNDO: std::sync::Mutex<Option<(bool, bool, bool, bool)>> =
    std::sync::Mutex::new(None);

#[component]
fn FailedCaptureKeepsUndoProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(FailingReadStore)));
    configure_endpoint(&state);
    state.clear_usage();
    let before = state.pending_undo.borrow().is_some();
    let error = state
        .remove_credential()
        .expect_err("the read failure refuses the removal");
    let after = state.pending_undo.borrow().is_some();
    let status_action = state.status.get_untracked().action.is_some();
    *FAILED_CAPTURE_KEEPS_UNDO.lock().expect("the outcome") =
        Some((before, !error.is_empty(), after, status_action));
    view()
}

#[test]
fn a_capture_read_failure_keeps_the_previous_undo_live() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            FailedCaptureKeepsUndoProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (before, failed, after, status_action) = FAILED_CAPTURE_KEEPS_UNDO
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(before, "there was no pending Undo to keep");
    assert!(failed, "the credential read did not fail");
    assert!(after, "a failed capture committed the previous Undo");
    assert!(
        status_action,
        "the status line lost the previous Undo's action"
    );
}

static USAGE_CAPTURE_FAILURE: std::sync::Mutex<Option<(bool, String, bool)>> =
    std::sync::Mutex::new(None);

#[component]
fn UsageCaptureFailureProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    let directory = tempfile::tempdir().expect("a temp dir");
    let data = directory.path().join("data");
    // A directory named `usage.json`: every read of the store fails.
    std::fs::create_dir_all(data.join("usage.json")).expect("the decoy store");
    *state.usage.borrow_mut() =
        UsageStore::open_in(&data, &directory.path().join("settings.toml"), true);
    state.clear_usage();
    let undo = state.pending_undo.borrow().is_some();
    let notice = state.settings_notice.get_untracked().to_string();
    let store_untouched = data.join("usage.json").is_dir();
    *USAGE_CAPTURE_FAILURE.lock().expect("the outcome") = Some((undo, notice, store_untouched));
    view()
}

#[test]
fn a_failed_usage_capture_reports_it_without_a_deletion_or_undo() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            UsageCaptureFailureProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (undo, notice, store_untouched) = USAGE_CAPTURE_FAILURE
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(!undo, "a failed capture opened an Undo hold");
    assert_eq!(
        notice,
        "Local usage counts could not be read or written. Editing and Review remain available."
    );
    assert!(
        store_untouched,
        "a failed capture scheduled the whole store for deletion"
    );
}

#[component]
fn FailedDeleteProbe() -> impl IntoElement {
    let store = Arc::new(FailingDeleteStore::default());
    let state = AppState::with_vault(CredentialVault::with_test_store(store.clone()));
    configure_endpoint(&state);
    state
        .store_persistent_credential("synthetic")
        .expect("the write succeeds");
    let remove_state = state.clone();
    view()
        .flex_1()
        .w_full()
        .h(relative(1.0))
        .child(crate::ui::prims::primary_action(
            "probe-arm",
            "Arm",
            move || {
                store
                    .fail_delete
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                remove_state
                    .remove_credential()
                    .expect("the capture succeeds");
                remove_state.open_settings();
                remove_state.close_settings();
            },
        ))
        .child(crate::ui::shell(
            state,
            Language::English,
            crate::ui::tokens::Layout::Wide,
        ))
}

#[test]
fn a_failed_commit_delete_reaches_the_status_line_after_settings_closes() {
    let mut config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FailedDeleteProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = nsh_testing::Headless::start(config).expect("start the probe");
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1440.0),
        nsh_engine::Points(900.0),
    ))
    .expect("viewport");
    app.wait_for("id:shell").expect("the shell");
    app.press("id:probe-arm").expect("arm the removal");
    app.wait_for_gone("id:settings-page", std::time::Duration::from_secs(5))
        .expect("the user left Settings");
    app.run_for(std::time::Duration::from_millis(
        crate::ui::motion::UNDO_HOLD_MS + 1_000,
    ))
    .expect("the undo hold elapses");
    app.wait_for(
        "text:Could not delete the stored credential. Try again, or remove it in your OS keychain.",
    )
    .expect("the failed delete reaches the editor status line");
}
