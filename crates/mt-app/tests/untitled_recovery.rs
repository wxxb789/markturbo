//! Untitled drafts must enter the recovery store while they are dirty.

mod support;

const IDLE_CHECKPOINT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2);

/// The latest the first durable copy may land after an edit, whatever the
/// ticker's tick is: the product contract's idle window (`PRODUCT.md`:
/// "checkpoint after two seconds without an edit") plus at most one 1 s tick
/// plus 100 ms of slack. Deliberately not derived from `CHECKPOINT_TICK`, so a
/// slower production tick fails the deadline test instead of stretching it.
const CHECKPOINT_UPPER_BOUND: std::time::Duration = std::time::Duration::from_millis(3_100);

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

/// The first checkpoint waits out the two-second idle window and lands on the
/// ticker tick at or after it: the window between the edit and the first
/// durable copy is one idle window plus one tick, not one tick. The copy also
/// has to land within the fixed `CHECKPOINT_UPPER_BOUND`, so the test fails if
/// the production tick slows down instead of moving its bounds with it.
#[test]
fn a_new_draft_reaches_the_recovery_store_at_the_idle_deadline() {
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

    // The deadline math below reads the ticker's tick; a slower production
    // tick must fail here rather than stretch the test's own bounds with it.
    let interval = mt_app::app::CHECKPOINT_TICK;
    assert!(
        interval <= std::time::Duration::from_secs(1),
        "CHECKPOINT_TICK is {interval:?}; the deadline bound assumes at most 1 s"
    );
    let ticks = mt_app::test_vault::checkpoint_ticks();
    run_to_tick(&mut app, ticks + 1);
    let reference = app.clock().now();
    app.run_for(interval / 10)
        .expect("the edit lands in the interval after the reference tick");
    app.type_text("label:Markdown source", "First tick recovery")
        .expect("edit draft");
    let edited_at = app.clock().now();
    let placed = edited_at.saturating_duration_since(reference);
    assert!(
        placed < interval / 4,
        "the edit landed {placed:?} after the reference tick, too far for the deadline's ticks"
    );

    let idle_ticks = (IDLE_CHECKPOINT_DEADLINE.as_nanos() / interval.as_nanos()) as usize;
    let last_tick_before = ticks + 1 + idle_ticks;
    let first_tick_at_or_after = last_tick_before + 1;
    run_to_tick(&mut app, last_tick_before);
    assert!(
        recovery_entries(&recovery)
            .difference(&baseline)
            .next()
            .is_none(),
        "the last ticker tick before the idle deadline must not checkpoint the draft"
    );

    run_to_tick(&mut app, first_tick_at_or_after);
    assert!(
        recovery_entries(&recovery)
            .difference(&baseline)
            .next()
            .is_some(),
        "the first tick at or after the idle deadline must checkpoint the draft"
    );
    let first_record_at = app.clock().now().saturating_duration_since(edited_at);
    assert!(
        first_record_at <= CHECKPOINT_UPPER_BOUND,
        "the first recovery record must exist by {CHECKPOINT_UPPER_BOUND:?} after \
         the edit, but it landed {first_record_at:?} after"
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

fn run_to_tick(app: &mut nsh_testing::Headless, tick: usize) {
    let limit = app.clock().now() + mt_app::app::CHECKPOINT_TICK * 2;
    while mt_app::test_vault::checkpoint_ticks() < tick {
        assert!(
            app.clock().now() < limit,
            "the ticker never ran tick {tick}"
        );
        app.next_frame(nsh_core::time::FRAME)
            .expect("a frame towards the ticker's next tick");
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
