//! Untitled drafts must enter the recovery store while they are dirty.

mod support;

#[test]
fn untitled_draft_is_checkpointed() {
    if !cfg!(windows) {
        // DPAPI is the production protector; non-Windows builds intentionally
        // have no plaintext recovery fallback.
        return;
    }
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    let recovery = fixture.config().join("data").join("recovery");
    let baseline = recovery_entries(&recovery);
    app.wait_for("id:welcome").expect("welcome");
    app.press("label:New file").expect("new draft");
    app.wait_for("label:Markdown source").expect("draft editor");
    app.type_text("label:Markdown source", "Recover me")
        .expect("edit draft");

    // Pump the app's frames: sleeping in this thread never advances it.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if recovery_entries(&recovery)
            .difference(&baseline)
            .next()
            .is_some()
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "draft never reached recovery store"
        );
        app.next_change(std::time::Duration::from_millis(25))
            .expect("settle while the checkpoint lands");
    }
    drop(app);

    let (store, _maintenance) =
        mt_core::recovery::RecoveryStore::open().expect("open recovery store");
    let scan = store.recover().expect("scan recovery");
    let record = scan
        .records
        .iter()
        .find(|record| record.record.text.contains("Recover me"))
        .expect("draft recovery record");
    assert_eq!(record.record.metadata.source_path, None);
    for record in scan.records {
        store
            .invalidate_and_delete(&record.record.key)
            .expect("cleanup recovery");
    }
}

/// The first tick after an edit writes a new draft's checkpoint: the window
/// between the edit and the first durable copy stays one tick wide.
#[test]
fn a_new_draft_reaches_the_recovery_store_by_the_first_tick() {
    if !cfg!(windows) {
        // DPAPI is the production protector; non-Windows builds intentionally
        // have no plaintext recovery fallback.
        return;
    }
    let fixture = support::AppFixture::new();
    let mut app = fixture.start_with(support::Start::new().manual_clock().reduce_motion());
    let recovery = fixture.config().join("data").join("recovery");
    app.wait_for("id:welcome").expect("welcome");
    app.press("label:New file").expect("new draft");
    app.wait_for("label:Markdown source").expect("draft editor");
    let baseline = recovery_entries(&recovery);
    app.type_text("label:Markdown source", "First tick recovery")
        .expect("edit draft");

    // Past one ticker interval; well inside the 2 s an idle wait would need.
    app.run_for(std::time::Duration::from_millis(1_100))
        .expect("the first ticker tick");

    assert!(
        recovery_entries(&recovery)
            .difference(&baseline)
            .next()
            .is_some(),
        "the first tick after the edit must checkpoint the draft"
    );
    drop(app);

    let (store, _maintenance) =
        mt_core::recovery::RecoveryStore::open().expect("open recovery store");
    let scan = store.recover().expect("scan recovery");
    let record = scan
        .records
        .iter()
        .find(|record| record.record.text.contains("First tick recovery"))
        .expect("the first tick's record");
    assert_eq!(record.record.metadata.source_path, None);
    for record in scan.records {
        store
            .invalidate_and_delete(&record.record.key)
            .expect("cleanup recovery");
    }
}

fn recovery_entries(path: &std::path::Path) -> std::collections::HashSet<std::path::PathBuf> {
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default()
}
