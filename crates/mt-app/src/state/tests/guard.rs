use super::*;

static KEPT_SKILL_BINDING: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);
static MISSING_STATE_AFTER_THE_RACE: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);
static CONFLICT_STATE_AFTER_THE_RACE: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

fn skill_entrypoint(directory: &Path) -> PathBuf {
    let root = directory.join("tool");
    std::fs::create_dir(&root).expect("the skill directory");
    let path = root.join("SKILL.md");
    std::fs::write(&path, "# Tool\n").expect("the skill entrypoint");
    path
}

fn tab_of(state: &AppState, id: u64) -> Tab {
    state
        .tabs
        .get()
        .into_iter()
        .find(|tab| tab.id == id)
        .expect("the tab")
}

#[component]
fn SaveOutcomeWithoutASkillOriginProbe() -> impl IntoElement {
    let directory = tempfile::tempdir().expect("a temp dir");
    let path = skill_entrypoint(directory.path());
    let loaded = io::load(&path).expect("load the skill");
    let bound = loaded.skill_origin.is_some();
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    let id = state.add_tab_with(loaded, false);
    let tab = tab_of(&state, id);
    AppState::apply_save_outcome(
        &tab,
        &io::SaveOutcome {
            stamp: FileStamp {
                modified: None,
                len: 0,
                digest: [0; 32],
                object_id: None,
            },
            encoding: encoding_rs::UTF_8,
            had_bom: false,
            source_identity: SourceIdentity::Regular,
            skill_origin: None,
        },
    );
    *KEPT_SKILL_BINDING.lock().expect("the outcome") =
        Some((bound, tab.loaded.borrow().skill_origin.is_some()));
    view()
}

#[test]
fn a_save_outcome_without_a_skill_origin_keeps_the_binding() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            SaveOutcomeWithoutASkillOriginProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (bound, kept) = KEPT_SKILL_BINDING
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(bound, "the fixture must have bound the Skill origin");
    assert!(
        kept,
        "a save that could not re-verify the root keeps the binding"
    );
}

#[component]
fn KeepMineAfterTheProbeLosesTheFileProbe() -> impl IntoElement {
    let directory = tempfile::tempdir().expect("a temp dir");
    let path = directory.path().join("notes.md");
    std::fs::write(&path, "# Reappeared on disk\n").expect("the reappeared file");
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    let id = state.add_tab_with(io::load(&path).expect("load the file"), true);
    let tab = tab_of(&state, id);
    tab.disk_missing.set(true);
    crate::test_vault::on_keep_mine_probe(path.clone(), |path| {
        std::fs::remove_file(path).expect("remove the reappeared file");
        std::fs::create_dir(path).expect("put a directory at the path");
    });
    state.restore_missing_active(tab.clone());
    *MISSING_STATE_AFTER_THE_RACE.lock().expect("the outcome") = Some(tab.disk_missing.get());
    view()
}

#[test]
fn keep_mine_keeps_the_missing_state_when_the_path_turns_into_a_directory() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            KeepMineAfterTheProbeLosesTheFileProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let missing = MISSING_STATE_AFTER_THE_RACE
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(
        missing,
        "the path stopped being a readable regular file: the banner stays missing"
    );
}

#[component]
fn KeepMineAfterTheProbeKeepsAReadablePathProbe() -> impl IntoElement {
    let directory = tempfile::tempdir().expect("a temp dir");
    let root = directory.path().join("tool");
    let path = skill_entrypoint(directory.path());
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    let id = state.add_tab_with(io::load(&path).expect("load the skill"), true);
    let tab = tab_of(&state, id);
    tab.disk_missing.set(true);
    let entrypoint = path.clone();
    let moved = directory.path().join("moved-away");
    crate::test_vault::on_keep_mine_probe(path.clone(), move |_| {
        std::fs::rename(&root, &moved).expect("replace the skill root");
        std::fs::create_dir(&root).expect("a new directory at the root");
        std::fs::write(&entrypoint, "# Another tool\n").expect("an entrypoint under the new root");
    });
    state.restore_missing_active(tab.clone());
    *CONFLICT_STATE_AFTER_THE_RACE.lock().expect("the outcome") = Some(tab.disk_missing.get());
    view()
}

#[test]
fn keep_mine_does_not_restore_the_missing_state_for_a_readable_path() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            KeepMineAfterTheProbeKeepsAReadablePathProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let missing = CONFLICT_STATE_AFTER_THE_RACE
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(
        !missing,
        "the overwrite's version could not be read, but the path is still a readable regular file"
    );
}
