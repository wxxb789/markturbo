use super::*;

static REPLACED: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);

#[component]
fn ReplaceProbe() -> impl IntoElement {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("plan.md");
    std::fs::write(
        &path, "on disk
",
    )
    .expect("the file on disk");
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    state.new_document();
    let tab = state.active_tab().expect("the new document");
    tab.text.set(SharedString::from(SOURCE));
    state.write_model_text(
        &tab,
        "translated
"
        .to_owned(),
    );
    let translated = read_text(&tab);
    state.adopt_disk_version(&tab, io::load(&path).expect("load the file"));
    let reloaded = read_text(&tab);
    *REPLACED.lock().expect("the outcome") = Some((translated, reloaded));
    view()
}

#[test]
fn a_translation_and_disk_reload_update_the_buffer() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ReplaceProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (translated, reloaded) = REPLACED
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert_eq!(translated, "translated\n");
    assert_eq!(reloaded, "on disk\n");
}
