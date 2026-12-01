//! A successful save must advance the loaded file's conflict stamp and every
//! source fact the commit refreshed.

use std::time::{Duration, Instant};

mod support;

#[test]
fn saving_twice_does_not_report_its_own_first_save_as_a_conflict() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Notes\n").expect("write fixture");

    let mut app = fixture.start_with(support::Start::new().open(&path));

    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.wait_for("id:title-settings")
        .expect("the settings glyph");
    app.type_text("label:Markdown source", "\nFirst edit.")
        .expect("first edit");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("first save");
    app.type_text("label:Markdown source", "\nSecond edit.")
        .expect("second edit");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("second save");

    // Pump the app's frames while the second save lands instead of sleeping in
    // this thread, which never advances the app.
    let deadline = Instant::now() + Duration::from_secs(20);
    while !std::fs::read_to_string(&path)
        .unwrap_or_default()
        .contains("Second edit.")
    {
        assert!(
            Instant::now() < deadline,
            "the second save never landed: {:?}",
            app.screen().texts()
        );
        app.next_change(Duration::from_millis(25))
            .expect("settle while saving");
    }

    let saved = std::fs::read_to_string(&path).expect("read saved file");
    assert!(
        saved.contains("First edit."),
        "first edit was lost: {saved:?}"
    );
    assert!(
        saved.contains("Second edit."),
        "second edit was lost: {saved:?}"
    );
    assert!(
        !app.screen()
            .matches("id:conflict-banner")
            .expect("the conflict selector parses"),
        "the second save was reported as a conflict: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Save refused")),
        "the second save was refused: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_skill_entrypoint_saves_twice() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let root = dir.path().join("tool");
    std::fs::create_dir(&root).expect("skill directory");
    let path = root.join("SKILL.md");
    std::fs::write(&path, "# Tool\n").expect("write the skill");

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.wait_for("id:title-settings")
        .expect("the settings glyph");
    app.type_text("label:Markdown source", "\nFirst edit.")
        .expect("first edit");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("first save");
    support::wait_for_file(
        &mut app,
        &path,
        |text| text.contains("First edit."),
        "the first save lands",
        Duration::from_secs(20),
    );

    // The commit replaced the entrypoint object: the second save must validate
    // the refreshed Skill binding, not the identity it replaced.
    app.type_text("label:Markdown source", "\nSecond edit.")
        .expect("second edit");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("second save");
    support::wait_for_file(
        &mut app,
        &path,
        |text| text.contains("Second edit."),
        "the second save lands",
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
