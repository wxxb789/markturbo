use super::*;

static OPENED_FOLDER: std::sync::Mutex<Option<(String, bool)>> = std::sync::Mutex::new(None);

#[component]
fn OpenFolderProbe() -> impl IntoElement {
    let directory = tempfile::tempdir().expect("the folder fixture");
    std::fs::write(directory.path().join("plan.md"), "# Plan\n").expect("write the file");
    let path = directory.keep();
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    state.open_folder(path);
    let opening = state.status.get_untracked().text.to_string();
    let watched = state.clone();
    effect(move || {
        if watched.root.get().is_some() && watched.entries.get().len() == 1 {
            *OPENED_FOLDER.lock().expect("the outcome") = Some((opening.clone(), true));
        }
    });
    view().child(text(move || {
        if watched.root.get().is_some() {
            "folder open"
        } else {
            "opening"
        }
    }))
}

#[test]
fn opening_a_folder_says_so_at_once_and_lists_it_after() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            OpenFolderProbe,
        >()))
        .expect("start the probe");
    app.wait_for("text:folder open")
        .expect("the walk lands after the status");
    let (opening, opened) = OPENED_FOLDER
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert_eq!(opening, "Opening folder\u{2026}");
    assert!(opened, "the entries arrive after the walk");
}
