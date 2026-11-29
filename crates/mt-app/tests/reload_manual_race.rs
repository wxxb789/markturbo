//! A manual Reload confirmation is bound to the revision and the disk event
//! it was confirmed for: an edit made during the read keeps the buffer, and a
//! failure whose request a newer confirmation replaced writes no notice.

mod support;

use std::time::Duration;

use nsh_testing::Headless;

const EDITOR: &str = "label:Markdown source";

fn editor_text(app: &Headless) -> String {
    app.screen()
        .input_text(EDITOR)
        .expect("read editor text")
        .unwrap_or_default()
        .to_owned()
}

/// The editor's conflict banner with a Use-disk choice, after the buffer was
/// edited and the file replaced externally.
fn start_conflicted() -> (
    support::AppFixture,
    tempfile::TempDir,
    std::path::PathBuf,
    Headless,
) {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("plan.md");
    std::fs::write(&path, "# Original\n").expect("write fixture");

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for(EDITOR).expect("source editor");
    app.type_text(EDITOR, "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# External change\n").expect("replace the file");
    app.wait_for("id:conflict-use-disk")
        .expect("the conflict banner's use-disk choice");
    (fixture, dir, path, app)
}

fn confirm_reload(app: &mut Headless) {
    app.press("id:conflict-use-disk")
        .expect("ask to reload from disk");
    app.wait_for("id:guard-reload").expect("the reload guard");
    app.press("id:guard-reload").expect("confirm the reload");
}

#[test]
fn an_edit_during_a_manual_reloads_read_keeps_the_buffer() {
    let (_fixture, dir, path, mut app) = start_conflicted();
    let release = dir.path().join("release-reload");

    mt_app::test_vault::gate_read(&path, &release);
    confirm_reload(&mut app);
    support::wait_for_marker(
        &mut app,
        "the reload's read to reach its gate",
        Duration::from_secs(10),
        |_| mt_app::test_vault::gate_reads_started(&path) >= 1,
    );
    app.type_text(EDITOR, "\n\nWhile reading.")
        .expect("edit during the disk read");
    std::fs::write(&release, "go").expect("release the disk read");
    app.settle();
    app.idle(Duration::from_millis(500)).expect("quiesce");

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
        "the conflict is still shown: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_stale_manual_reload_failure_writes_no_notice() {
    let (_fixture, dir, path, mut app) = start_conflicted();
    let first_release = dir.path().join("release-first");
    let second_release = dir.path().join("release-second");

    mt_app::test_vault::gate_reads(&path, [first_release.clone(), second_release.clone()]);
    confirm_reload(&mut app);
    support::wait_for_marker(
        &mut app,
        "the first reload's read to reach its gate",
        Duration::from_secs(10),
        |_| mt_app::test_vault::gate_reads_started(&path) == 1,
    );
    confirm_reload(&mut app);
    support::wait_for_marker(
        &mut app,
        "the second reload's read to reach its gate",
        Duration::from_secs(10),
        |_| mt_app::test_vault::gate_reads_started(&path) == 2,
    );

    std::fs::write(&second_release, "go").expect("release the second reload");
    app.wait_for_gone("id:conflict-banner", Duration::from_secs(20))
        .expect("the disk version lands and the conflict clears");

    // The first read's source is gone: its answer is an error, and its
    // request is the one the user replaced.
    std::fs::remove_file(&path).expect("remove the source of the stale read");
    std::fs::write(&first_release, "go").expect("release the first reload");
    support::wait_for_marker(
        &mut app,
        "the stale reload failure to be handled",
        Duration::from_secs(10),
        |_| mt_app::test_vault::reload_superseded(&path),
    );
    app.settle();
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
fn a_stale_manual_reload_answer_does_not_reconflict_a_synced_tab() {
    let (_fixture, dir, path, mut app) = start_conflicted();
    let first_release = dir.path().join("release-first");
    let second_release = dir.path().join("release-second");

    mt_app::test_vault::gate_reads(&path, [first_release.clone(), second_release.clone()]);
    confirm_reload(&mut app);
    support::wait_for_marker(
        &mut app,
        "the first reload's read to reach its gate",
        Duration::from_secs(10),
        |_| mt_app::test_vault::gate_reads_started(&path) == 1,
    );
    confirm_reload(&mut app);
    support::wait_for_marker(
        &mut app,
        "the second reload's read to reach its gate",
        Duration::from_secs(10),
        |_| mt_app::test_vault::gate_reads_started(&path) == 2,
    );

    std::fs::write(&second_release, "go").expect("release the second reload");
    app.wait_for_gone("id:conflict-banner", Duration::from_secs(20))
        .expect("the disk version lands and the conflict clears");
    assert!(
        editor_text(&app).contains("External change"),
        "the disk version is in the buffer: {:?}",
        editor_text(&app)
    );

    std::fs::write(&first_release, "go").expect("release the first reload");
    support::wait_for_marker(
        &mut app,
        "the stale reload answer to be handled",
        Duration::from_secs(10),
        |_| mt_app::test_vault::reload_superseded(&path),
    );
    app.settle();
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
