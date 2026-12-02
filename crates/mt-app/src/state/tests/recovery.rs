//! Restoring an untitled draft drops the stale `recovered.md` recent row in
//! memory only: `settings.toml` keeps it, as before the slice split, until
//! some other settings write replaces the snapshot.

use super::*;

fn recovered_record() -> RecoveredRecord {
    RecoveredRecord {
        record: mt_core::recovery::RecoveryRecord {
            key: RecoveryKey::for_document_id("restore-recency"),
            text: "Recovered draft".to_owned(),
            metadata: RecoveryMetadata {
                source_path: None,
                encoding_name: "UTF-8".to_owned(),
                had_bom: false,
                newline: Newline::Lf,
                original_stamp: FileStamp {
                    modified: None,
                    len: 0,
                    digest: [0; 32],
                    object_id: None,
                },
                source_identity: SourceIdentity::Regular,
                decode_had_errors: false,
            },
            checkpointed_at: SystemTime::UNIX_EPOCH,
            revision: None,
        },
        source_conflicted: false,
    }
}

static RESTORE_RECENTS: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);

#[component]
fn RestoreRecentsProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.restore_recovered(&recovered_record());
    let recovered = Path::new("recovered.md");
    // The restore's own tab registration (`add_tab_with`) persists the row;
    // dropping it must stay in memory, so the file still lists it.
    let kept_on_disk = SettingsData::load()
        .recent_targets
        .iter()
        .any(|target| target.path == recovered);
    let dropped_in_memory = !state
        .settings
        .get()
        .recent_targets
        .iter()
        .any(|target| target.path == recovered);
    *RESTORE_RECENTS.lock().expect("the outcome") = Some((kept_on_disk, dropped_in_memory));
    view()
}

#[test]
fn restoring_an_untitled_draft_keeps_the_recent_row_on_disk() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            RestoreRecentsProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (kept_on_disk, dropped_in_memory) = RESTORE_RECENTS
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(
        kept_on_disk,
        "the restore persisted the recents removal: settings.toml must keep recovered.md"
    );
    assert!(dropped_in_memory, "the stale recent row survives in memory");
}
