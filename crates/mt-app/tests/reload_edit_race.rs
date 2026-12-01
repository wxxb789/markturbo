//! A reload confirmation is bound to the revision it was confirmed for: an
//! edit made while the disk was read keeps the buffer, its recovery record
//! and the conflict instead of being replaced by the disk version.

use std::time::Duration;

use mt_core::recovery::RecoveryKey;
use nsh_testing::Headless;

mod support;

fn editor_text(app: &Headless) -> String {
    app.screen()
        .input_text("label:Markdown source")
        .expect("read editor text")
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn edits_during_the_reload_read_stay_in_the_buffer() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("plan.md");
    let release = dir.path().join("release-reload");
    std::fs::write(&path, "# Original\n").expect("write fixture");

    let fixture = support::AppFixture::new();
    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // A local edit makes the tab dirty, then the external write raises the
    // conflict banner with its Use-disk choice at once (Goal 22, decision 4:
    // a dirty document conflicts on the event, not at save).
    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# External change\n").expect("replace the file");
    app.wait_for_within("id:conflict-use-disk", Duration::from_secs(20))
        .expect("the conflict banner's use-disk choice");

    // The reload's disk read waits on the test's gate: the user edits again
    // while the confirmation is being carried out.
    mt_app::test_vault::gate_manual_reload(&path, &release);
    app.press("id:conflict-use-disk")
        .expect("ask to reload from disk");
    app.wait_for("id:guard-reload").expect("the reload guard");
    app.press("id:guard-reload").expect("confirm the reload");
    support::wait_for_marker(
        &mut app,
        "the manual reload's read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::manual_reload_gate_started(&path) == 1,
    );
    app.type_text("label:Markdown source", "\n\nWhile reading.")
        .expect("edit during the disk read");
    std::fs::write(&release, "go").expect("release the disk read");
    support::wait_for_marker(
        &mut app,
        "the reload answer to keep the newer edit and its conflict",
        Duration::from_secs(20),
        |_| {
            mt_app::test_vault::manual_reload_answers(&path)
                .contains(&mt_app::test_vault::ManualReloadAnswer::KeptConflict)
        },
    );

    // The confirmed revision moved: the buffer, its dirty mark and the
    // conflict stay; the disk text never replaces the newer edit.
    assert!(
        editor_text(&app).contains("While reading."),
        "the reload dropped the edit made during the read: {:?}",
        editor_text(&app)
    );
    assert!(
        !editor_text(&app).contains("External change"),
        "the disk version replaced the newer edit: {:?}",
        editor_text(&app)
    );
    assert!(
        app.screen().matches("id:title-dirty").expect("selector"),
        "the newer edit stays dirty"
    );
    assert!(
        app.screen()
            .matches("id:conflict-banner")
            .expect("selector"),
        "the conflict is still shown"
    );

    // The dirty buffer keeps its crash-recovery record.
    if cfg!(windows) {
        let record = mt_core::runtime_paths::recovery_dir()
            .expect("the recovery directory")
            .join(format!(
                "{}.mtrecovery",
                RecoveryKey::for_path(&mt_core::workspace::long_path(&path)).as_str()
            ));
        support::wait_for_path(
            &mut app,
            &record,
            "the kept edit's recovery record",
            Duration::from_secs(10),
        );
    }
}

/// Two Reloads of one tab whose answers come back in reverse order: the
/// later confirmation's disk version lands first, and the older request's
/// answer must not mistake that sync for an edit and re-raise the conflict.
#[test]
fn a_stale_reload_answer_does_not_reconflict_a_synced_tab() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("plan.md");
    let first_release = dir.path().join("release-first");
    let second_release = dir.path().join("release-second");
    std::fs::write(&path, "# Original\n").expect("write fixture");

    let fixture = support::AppFixture::new();
    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // A local edit makes the tab dirty, then the external write raises the
    // conflict banner with its Use-disk choice at once (Goal 22, decision 4:
    // a dirty document conflicts on the event, not at save).
    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# External change\n").expect("replace the file");
    app.wait_for_within("id:conflict-use-disk", Duration::from_secs(20))
        .expect("the conflict banner's use-disk choice");

    // Each of the two Reloads parks on its own release, so the second's
    // answer is forced to land before the first's. The gates belong to the
    // two confirmed Reloads: an automatic read of the same path takes
    // neither.
    mt_app::test_vault::gate_manual_reloads(&path, [first_release.clone(), second_release.clone()]);
    app.press("id:conflict-use-disk")
        .expect("ask to reload from disk");
    app.wait_for("id:guard-reload").expect("the reload guard");
    app.press("id:guard-reload")
        .expect("confirm the first reload");
    support::wait_for_marker(
        &mut app,
        "the first reload's read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::manual_reload_gate_started(&path) == 1,
    );
    app.press("id:conflict-use-disk")
        .expect("ask to reload from disk again");
    app.wait_for("id:guard-reload")
        .expect("the second reload guard");
    app.press("id:guard-reload")
        .expect("confirm the second reload");
    support::wait_for_marker(
        &mut app,
        "the second reload's read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::manual_reload_gate_started(&path) == 2,
    );

    // The second request's answer arrives first and syncs the tab.
    std::fs::write(&second_release, "go").expect("release the second reload");
    app.wait_for_gone("id:conflict-banner", Duration::from_secs(20))
        .expect("the disk version lands and the conflict clears");
    assert!(
        editor_text(&app).contains("External change"),
        "the disk version is in the buffer: {:?}",
        editor_text(&app)
    );

    // The first request's answer arrives last. It is stale: the tab is
    // already synced, so no conflict may come back and the buffer stays.
    std::fs::write(&first_release, "go").expect("release the first reload");
    support::wait_for_marker(
        &mut app,
        "the stale reload answer to be handled",
        Duration::from_secs(10),
        |_| mt_app::test_vault::reload_superseded(&path),
    );
    assert!(
        !app.screen()
            .matches("id:conflict-banner")
            .expect("selector"),
        "the stale reload re-conflicted the synced tab: {:?}",
        app.screen().texts()
    );
    assert!(
        editor_text(&app).contains("External change"),
        "the stale answer wrote over the synced buffer: {:?}",
        editor_text(&app)
    );
}

/// The same reverse order with a *failing* older read: the newer Reload
/// syncs the tab, then the older read's source is gone and its answer is an
/// error. The token check owns that answer before any notice, so the stale
/// failure must not post `Reload failed` over the newer sync.
#[test]
fn a_stale_reload_failure_writes_no_notice() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("plan.md");
    let first_release = dir.path().join("release-first");
    let second_release = dir.path().join("release-second");
    std::fs::write(&path, "# Original\n").expect("write fixture");

    let fixture = support::AppFixture::new();
    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // A local edit makes the tab dirty, then the external write raises the
    // conflict banner with its Use-disk choice at once (Goal 22, decision 4:
    // a dirty document conflicts on the event, not at save).
    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# External change\n").expect("replace the file");
    app.wait_for_within("id:conflict-use-disk", Duration::from_secs(20))
        .expect("the conflict banner's use-disk choice");

    // Each of the two Reloads parks on its own release, so the second's
    // answer is forced to land before the first's. The gates belong to the
    // two confirmed Reloads: an automatic read of the same path takes
    // neither.
    mt_app::test_vault::gate_manual_reloads(&path, [first_release.clone(), second_release.clone()]);
    app.press("id:conflict-use-disk")
        .expect("ask to reload from disk");
    app.wait_for("id:guard-reload").expect("the reload guard");
    app.press("id:guard-reload")
        .expect("confirm the first reload");
    support::wait_for_marker(
        &mut app,
        "the first reload's read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::manual_reload_gate_started(&path) == 1,
    );
    app.press("id:conflict-use-disk")
        .expect("ask to reload from disk again");
    app.wait_for("id:guard-reload")
        .expect("the second reload guard");
    app.press("id:guard-reload")
        .expect("confirm the second reload");
    support::wait_for_marker(
        &mut app,
        "the second reload's read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::manual_reload_gate_started(&path) == 2,
    );

    // The second request's answer arrives first and syncs the tab.
    std::fs::write(&second_release, "go").expect("release the second reload");
    app.wait_for_gone("id:conflict-banner", Duration::from_secs(20))
        .expect("the disk version lands and the conflict clears");

    // The first read now fails: its source is gone. The answer is stale,
    // and its handling is the only proof the failure was processed.
    std::fs::remove_file(&path).expect("remove the source of the stale read");
    std::fs::write(&first_release, "go").expect("release the first reload");
    support::wait_for_marker(
        &mut app,
        "the stale reload failure to be handled",
        Duration::from_secs(10),
        |_| mt_app::test_vault::reload_superseded(&path),
    );
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Reload failed")),
        "the stale failure posted over the newer sync: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_failed_manual_reload_answers_with_the_failure_kind() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("plan.md");
    let release = dir.path().join("release-reload");
    std::fs::write(&path, "# Original\n").expect("write fixture");

    let fixture = support::AppFixture::new();
    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# External change\n").expect("replace the file");
    app.wait_for_within("id:conflict-use-disk", Duration::from_secs(20))
        .expect("the conflict banner's use-disk choice");

    mt_app::test_vault::gate_manual_reload(&path, &release);
    app.press("id:conflict-use-disk")
        .expect("ask to reload from disk");
    app.wait_for("id:guard-reload").expect("the reload guard");
    app.press("id:guard-reload").expect("confirm the reload");
    support::wait_for_marker(
        &mut app,
        "the reload's read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::manual_reload_gate_started(&path) == 1,
    );

    // The read fails: its source is gone when the gate releases it.
    std::fs::remove_file(&path).expect("remove the source of the read");
    std::fs::write(&release, "go").expect("release the disk read");
    support::wait_for_marker(
        &mut app,
        "the failed reload answer",
        Duration::from_secs(20),
        |_| {
            mt_app::test_vault::manual_reload_answers(&path)
                .contains(&mt_app::test_vault::ManualReloadAnswer::Failed)
        },
    );
    assert!(
        app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Reload failed")),
        "the failed read says so: {:?}",
        app.screen().texts()
    );
    assert!(
        !mt_app::test_vault::manual_reload_answers(&path)
            .contains(&mt_app::test_vault::ManualReloadAnswer::KeptConflict),
        "a failed read is not the kept-conflict answer"
    );
    assert!(
        editor_text(&app).contains("Local edit."),
        "the failed read kept the buffer: {:?}",
        editor_text(&app)
    );
}
