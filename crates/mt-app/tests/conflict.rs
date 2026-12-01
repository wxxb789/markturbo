//! Headless acceptance for the save-conflict banner: an external write is
//! detected, saving is refused, and the explicit resolution choices appear.
//!
//! Afterglow: the title row's Save refuses the write, the column shows the
//! 'Changed on disk' banner with its Compare, Keep mine, Use disk version
//! choices, and 'Keep mine' still asks through the platform's destructive
//! confirmation before anything on disk changes.

use std::io::Write;
use std::time::Duration;

mod support;

#[test]
fn external_change_shows_conflict_resolution() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("AGENTS.md");
    let mut file = std::fs::File::create(&path).expect("create fixture");
    // The same length as the external rewrite below.
    writeln!(file, "# Original header").expect("write fixture");
    drop(file);

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\n\nLocal edit.")
        .expect("edit the buffer");

    // A same-length rewrite with the original modification time restored:
    // neither the size nor the stamp tells, so only the save's own check of
    // the file can refuse the write.
    let modified = std::fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .expect("the fixture's modification time");
    std::fs::write(&path, "# External change\n").expect("replace the file");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_times(std::fs::FileTimes::new().set_modified(modified)))
        .expect("restore the modification time");
    assert_eq!(
        std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .expect("the rewritten file's modification time"),
        modified,
        "the test must neutralize the stamp check"
    );
    app.wait_for("id:title-settings")
        .expect("the settings glyph");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("attempt save");

    // The refusal is visible with its decisions, and nothing was written.
    app.wait_for("id:conflict-banner").expect("conflict banner");
    app.wait_for("id:conflict-use-disk")
        .expect("use-disk choice");
    app.wait_for("id:conflict-keep-mine")
        .expect("keep-mine choice");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read untouched file"),
        "# External change\n",
        "a refused save must not touch the disk"
    );
    // The editor's whole text (a text selector trims the typed blank lines).
    assert!(
        app.screen()
            .matches("id:source-editor >> text:Local edit.# Original header")
            .expect("selector"),
        "a refused save keeps the edit in the editor: {:?}",
        app.screen().texts()
    );

    // 'Keep mine' opens the quiet in-app guard, not a native alert: nothing
    // is written until its Overwrite is pressed.
    app.press("label:Keep mine").expect("choose keep mine");
    app.wait_for("id:guard-overwrite")
        .expect("the overwrite guard");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read the file while asked"),
        "# External change\n",
        "nothing is written before the overwrite is confirmed"
    );
    app.press("id:guard-overwrite")
        .expect("confirm the overwrite");
    app.wait_for_gone("id:conflict-banner", Duration::from_secs(5))
        .expect("conflict resolved");
    let saved = std::fs::read_to_string(&path).expect("read overwritten file");
    assert!(saved.contains("Local edit."));
    assert!(!saved.contains("External change"));
}

#[test]
fn keep_mine_recreates_a_deleted_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("AGENTS.md");
    std::fs::write(&path, "# Original header\n").expect("write fixture");

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\n\nLocal edit.")
        .expect("edit the buffer");

    std::fs::remove_file(&path).expect("delete the file");
    support::wait_for_marker(
        &mut app,
        "the deleted-file banner",
        Duration::from_secs(20),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|text| text.contains("Moved or deleted on disk"))
        },
    );

    app.press("label:Keep mine").expect("choose keep mine");
    support::wait_for_file(
        &mut app,
        &path,
        |text| text.contains("Local edit."),
        "keep mine writes the buffer to the path",
        Duration::from_secs(20),
    );
    let saved = std::fs::read_to_string(&path).expect("read the recreated file");
    assert!(saved.contains("# Original header"), "{saved}");
    for failure in ["Save failed", "Overwrite failed"] {
        assert!(
            !app.screen()
                .texts()
                .iter()
                .any(|text| text.starts_with(failure)),
            "a recreated file reports no failure: {:?}",
            app.screen().texts()
        );
    }
}

#[test]
fn a_recreated_skill_entrypoint_saves_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let root = dir.path().join("tool");
    std::fs::create_dir(&root).expect("skill directory");
    let path = root.join("SKILL.md");
    std::fs::write(&path, "# Tool\n").expect("write the skill");

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\n\nLocal edit.")
        .expect("edit the buffer");

    let moved = dir.path().join("moved-away.md");
    std::fs::rename(&path, &moved).expect("rename the entrypoint away");
    support::wait_for_marker(
        &mut app,
        "the deleted-file banner",
        Duration::from_secs(20),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|text| text.contains("Moved or deleted on disk"))
        },
    );

    app.press("label:Keep mine").expect("choose keep mine");
    support::wait_for_file(
        &mut app,
        &path,
        |text| text.contains("Local edit."),
        "keep mine recreates the entrypoint",
        Duration::from_secs(20),
    );

    // The recreated entrypoint is a new filesystem object: the tab's Skill
    // binding must follow what the save wrote, or this save reports a changed
    // source identity instead of writing.
    app.type_text("label:Markdown source", "\n\nSecond edit.")
        .expect("second edit");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save")
        .expect("save the recreated entrypoint");
    support::wait_for_file(
        &mut app,
        &path,
        |text| text.contains("Second edit."),
        "the second save writes the recreated entrypoint",
        Duration::from_secs(20),
    );
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.starts_with("Save failed")),
        "the second save reports no failure: {:?}",
        app.screen().texts()
    );
}

#[test]
fn keep_mine_keeps_the_missing_banner_when_a_directory_holds_the_path() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Original header\n").expect("write fixture");

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\n\nLocal edit.")
        .expect("edit the buffer");

    // The path becomes a directory: no disk version to compare with or take.
    std::fs::remove_file(&path).expect("remove the file");
    std::fs::create_dir(&path).expect("put a directory at the path");
    support::wait_for_marker(
        &mut app,
        "the deleted-file banner",
        Duration::from_secs(20),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|text| text.contains("Moved or deleted on disk"))
        },
    );

    app.press("label:Keep mine").expect("choose keep mine");
    support::wait_for_marker(
        &mut app,
        "the failure to be reported",
        Duration::from_secs(20),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|text| text.starts_with("Overwrite failed"))
        },
    );
    assert!(
        app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Moved or deleted on disk")),
        "the banner stays in its missing state: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        app.screen().count("id:conflict-compare").expect("selector"),
        0,
        "no disk version to compare: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        app.screen()
            .count("id:conflict-use-disk")
            .expect("selector"),
        0,
        "no disk version to take: {:?}",
        app.screen().texts()
    );
    assert!(path.is_dir(), "the directory at the path was left alone");
}

#[test]
fn a_confirmed_overwrite_of_a_skill_entrypoint_saves_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let root = dir.path().join("tool");
    std::fs::create_dir(&root).expect("skill directory");
    let path = root.join("SKILL.md");
    std::fs::write(&path, "# Tool\n").expect("write the skill");

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\n\nLocal edit.")
        .expect("edit the buffer");

    std::fs::write(&path, "# External change\n").expect("replace the file");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("attempt the save");
    app.wait_for("id:conflict-banner")
        .expect("the conflict banner");
    app.press("label:Keep mine").expect("choose keep mine");
    app.wait_for("id:guard-overwrite")
        .expect("the overwrite guard");
    app.press("id:guard-overwrite")
        .expect("confirm the overwrite");
    support::wait_for_file(
        &mut app,
        &path,
        |text| text.contains("Local edit."),
        "the overwrite writes the buffer",
        Duration::from_secs(20),
    );

    // The overwrite replaced the entrypoint object: the next save must
    // validate the refreshed Skill binding, not the identity it replaced.
    app.type_text("label:Markdown source", "\n\nSecond edit.")
        .expect("second edit");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("save again");
    support::wait_for_file(
        &mut app,
        &path,
        |text| text.contains("Second edit."),
        "the next save writes the overwritten entrypoint",
        Duration::from_secs(20),
    );
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.starts_with("Save failed")),
        "the next save reports no failure: {:?}",
        app.screen().texts()
    );
}
