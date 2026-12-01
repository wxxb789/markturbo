//! The welcome surface: first use, leaving it for a workspace or the sample,
//! the recent targets under it, and the quiet chrome it shows without a document.

use std::time::Duration;

use nsh_testing::Headless;

mod support;

#[test]
fn clean_launch_shows_welcome() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();

    app.wait_for("id:welcome").expect("welcome surface");
    app.wait_for("text:Opening, editing and search stay on this device.")
        .expect("welcome guidance");

    // The welcome states its one status line once: the four choices already
    // say how to begin, so no second line repeats them under it.
    let texts = app.screen().texts();
    assert_eq!(
        app.screen()
            .count("text:Opening, editing and search stay on this device.")
            .expect("selector"),
        1,
        "the local-only line, once: {texts:?}"
    );
    assert!(
        !app.shows("Open a folder to begin."),
        "a second status line under the welcome: {texts:?}"
    );

    // On the welcome, Settings stays available and both document controls
    // are present but disabled until a document opens.
    assert_eq!(
        app.screen()
            .count("id:title-row >> role:button")
            .expect("selector"),
        3,
        "the welcome's title row: {texts:?}"
    );
    assert_eq!(
        app.screen()
            .count("id:title-row >> role:button[Settings]")
            .expect("selector"),
        1,
        "the Settings action"
    );
    assert_eq!(
        app.screen()
            .accessibility(Some("id:title-view"))
            .expect("select the view control")
            .expect("View stays in the row")
            .name,
        "View: Edit — switch to Split"
    );
    for selector in ["id:title-view", "id:title-review"] {
        assert!(
            app.screen()
                .accessibility_state(selector)
                .expect("the control stays in the row")
                .disabled,
            "{selector} is disabled without a document"
        );
        assert_eq!(
            app.screen().press_target(selector).unwrap(),
            None,
            "{selector} cannot be pressed without a document"
        );
    }
}

const GONE: Duration = Duration::from_secs(5);

#[test]
fn opening_a_workspace_replaces_the_welcome() {
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::write(workspace.path().join("readme.md"), "# Readme\n").expect("write a document");

    // The folder picker's choice.
    let fixture = support::AppFixture::new();
    let mut app = fixture.start();
    app.wait_for("id:welcome-open-folder")
        .expect("the welcome's next action");
    app.on_pick_paths(vec![workspace.path().to_path_buf()])
        .expect("answer the folder picker");
    app.press("id:welcome-open-folder").expect("open a folder");
    app.wait_for_gone("id:welcome", GONE)
        .expect("the picked folder replaces the welcome");
    app.wait_for("id:workspace-home")
        .expect("the workspace in the column");
    let home_file = "id:workspace-home >> role:button[readme.md]";
    app.wait_for(home_file)
        .expect("the workspace home's document, ready to open");
    app.press(home_file)
        .expect("open the document from the home");
    app.wait_for("label:Markdown source")
        .expect("the document's editor");
    drop(app);
    drop(fixture);

    // Open sample.
    let fixture = support::AppFixture::new();
    let mut app = fixture.start();
    app.wait_for("id:welcome-open-sample")
        .expect("the welcome's Open sample");
    app.press("id:welcome-open-sample")
        .expect("open the sample");
    app.wait_for_gone("id:welcome", GONE)
        .expect("the sample replaces the welcome");
    app.wait_for("id:workspace-home")
        .expect("the sample workspace in the column");
    drop(app);
    drop(fixture);

    // A directory on the command line never shows the welcome.
    let fixture = support::AppFixture::new();
    let mut app = fixture.start_with(support::Start::new().open(workspace.path()));
    app.wait_for("id:workspace-home")
        .expect("the directory's workspace in the column");
    assert_eq!(
        app.screen().count("id:welcome").expect("selector"),
        0,
        "no welcome under a directory argument: {:?}",
        app.screen().texts()
    );
    app.wait_for("id:workspace-home-file")
        .expect("the directory's document listed");
    assert_eq!(
        app.screen()
            .count("id:workspace-home-empty")
            .expect("selector"),
        0,
        "a folder with a document is not called empty"
    );
    drop(app);
    drop(fixture);

    // An empty folder says so, and lists nothing.
    let empty = tempfile::tempdir().expect("empty workspace");
    let fixture = support::AppFixture::new();
    let mut app = fixture.start_with(support::Start::new().open(empty.path()));
    app.wait_for("id:workspace-home-empty")
        .expect("the empty folder's line");
    assert_eq!(
        app.screen()
            .count("id:workspace-home-file")
            .expect("selector"),
        0,
        "no file rows in an empty folder"
    );
}

fn recent(path: &std::path::Path) -> String {
    // The app records the long spelling; the fixture writes the same one, so
    // the two name one target.
    let path = mt_core::workspace::long_path(path);
    format!(
        "[[recent-targets]]\npath = {:?}\nkind = \"file\"\ndisplay-name = {:?}\n\n",
        path.display().to_string(),
        path.file_name().unwrap().to_str().unwrap()
    )
}

#[test]
fn a_missing_recent_is_marked_disabled_and_opens_nothing() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let present = workspace.path().join("present.md");
    std::fs::write(&present, "# Present\n").expect("write the present target");
    let missing = workspace.path().join("gone.md");
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!("{}{}", recent(&missing), recent(&present)),
    )
    .expect("write the settings");

    let mut app = fixture.start();
    app.wait_for("id:welcome-recents")
        .expect("the recent targets");
    let texts = app.screen().texts().join(" | ");

    // Both rows are buttons sharing the one id, each named by its target.
    assert_eq!(
        app.screen().count("id:welcome-recent").expect("selector"),
        2,
        "two recent rows: {texts}"
    );
    assert_eq!(
        app.screen()
            .count("role:button[File present.md]")
            .expect("selector"),
        1,
        "the present target's row: {texts}"
    );
    assert_eq!(
        app.screen()
            .count("role:button[File gone.md — Missing]")
            .expect("selector"),
        1,
        "the missing target's row names it missing: {texts}"
    );
    assert!(
        app.screen()
            .count("id:welcome-recent-row >> text:Missing \u{00B7} Remove")
            .expect("selector")
            == 1,
        "the missing row offers Missing \u{00B7} Remove on screen: {texts}"
    );
    assert!(
        !app.screen()
            .enabled("role:button[File gone.md — Missing]")
            .expect("selector"),
        "the missing row cannot be pressed"
    );
    assert!(
        app.screen()
            .enabled("role:button[File present.md]")
            .expect("selector"),
        "the present row can"
    );

    // A press on the missing row opens nothing and changes no file.
    let _ = app.press("role:button[File gone.md — Missing]");
    app.idle(Duration::from_millis(200)).expect("settle");
    assert!(!missing.exists(), "no file was created for the missing row");
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        0,
        "no document opened"
    );
    app.wait_for("id:welcome-open-folder")
        .expect("the welcome stays");

    // The missing row's badge is one press to forget the entry.
    app.press("id:welcome-recent-remove-0")
        .expect("remove the missing target");
    app.wait_until("the missing row to go", Duration::from_secs(5), |screen| {
        screen.count("id:welcome-recent").unwrap_or(0) == 1
    })
    .expect("the missing row is removed");
    support::wait_for_file(
        &mut app,
        &fixture.config().join("settings.toml"),
        |text| !text.contains("gone.md"),
        "the removal never reached settings.toml",
        Duration::from_secs(10),
    );

    // The present row reopens its document.
    app.press("role:button[File present.md]")
        .expect("reopen the present target");
    app.wait_for("label:Markdown source")
        .expect("the reopened document's editor");
    app.wait_for_gone("id:welcome", Duration::from_secs(5))
        .expect("the welcome leaves");
}

#[test]
fn a_recent_that_vanishes_after_render_flips_to_missing() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let vanish = workspace.path().join("vanish.md");
    std::fs::write(&vanish, "# Vanish\n").expect("write the target");
    std::fs::write(fixture.config().join("settings.toml"), recent(&vanish))
        .expect("write the settings");

    let mut app = fixture.start();
    app.wait_for("id:welcome-recents")
        .expect("the recent target");
    // The row is drawn as openable; the file goes missing behind it.
    std::fs::remove_file(&vanish).expect("remove the target after the render");
    app.press("role:button[File vanish.md]")
        .expect("press the stale row");
    app.wait_until(
        "the stale row to flip to missing",
        Duration::from_secs(5),
        |screen| {
            screen
                .count("role:button[File vanish.md — Missing]")
                .unwrap_or(0)
                == 1
        },
    )
    .expect("a press on a vanished recent says so");
    assert_eq!(
        app.screen()
            .count("id:welcome-recent-row >> text:Missing \u{00B7} Remove")
            .expect("selector"),
        1,
        "the flipped row offers Missing \u{00B7} Remove: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.screen()
            .enabled("role:button[File vanish.md — Missing]")
            .expect("selector"),
        "the flipped row is no longer pressable"
    );
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        0,
        "the vanished target opened no document"
    );

    // The badge still forgets the entry.
    app.press("id:welcome-recent-remove-0")
        .expect("remove the vanished target");
    app.wait_until("the row to go", Duration::from_secs(5), |screen| {
        screen.count("id:welcome-recent").unwrap_or(0) == 0
    })
    .expect("the vanished row is removed");
}

/// Eleven recorded targets: the history keeps ten, a reopen writes exactly
/// ten back to `settings.toml` (the oldest dropped, the reopened target
/// first), and a restarted app reads those ten back. The welcome lists the
/// five most recent of them.
#[test]
fn the_recent_history_holds_ten_targets_across_a_restart() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let targets: Vec<_> = (0..11)
        .map(|index| {
            let path = workspace.path().join(format!("note-{index:02}.md"));
            std::fs::write(&path, format!("# Note {index}\n")).expect("write a target");
            path
        })
        .collect();
    let settings = fixture.config().join("settings.toml");
    std::fs::write(
        &settings,
        targets.iter().map(|path| recent(path)).collect::<String>(),
    )
    .expect("write the settings");
    let persisted = || {
        let text = std::fs::read_to_string(&settings).expect("read the settings");
        (
            text.matches("[[recent-targets]]").count(),
            reopened_first(&text),
            text.contains("note-10.md"),
        )
    };
    let listed = |app: &Headless| {
        assert_eq!(
            app.screen().count("id:welcome-recent").expect("selector"),
            5,
            "the five most recent targets are listed: {:?}",
            app.screen().texts()
        );
    };

    let mut app = fixture.start();
    app.wait_for("id:welcome-recents")
        .expect("the recent targets");
    listed(&app);
    app.press("role:button[File note-03.md]")
        .expect("reopen a listed target");
    app.wait_for("label:Markdown source")
        .expect("the reopened document's editor");
    support::wait_for_file(
        &mut app,
        &settings,
        reopened_first,
        "the reopen never moved its target first",
        Duration::from_secs(10),
    );
    assert_eq!(
        persisted(),
        (10, true, false),
        "exactly ten targets are written back, the reopened first, the oldest gone"
    );
    drop(app);

    let mut app = fixture.start();
    app.wait_for("id:welcome-recents")
        .expect("the recent targets after the restart");
    listed(&app);
    assert_eq!(
        app.screen()
            .count("role:button[File note-03.md]")
            .expect("selector"),
        1,
        "the reopened target is listed after the restart"
    );
    assert_eq!(
        persisted(),
        (10, true, false),
        "the restart keeps ten on disk"
    );
}

/// Whether the settings list the reopened `note-03.md` before `note-00.md`,
/// the target that was first before the reopen.
fn reopened_first(settings: &str) -> bool {
    matches!(
        (settings.find("note-03.md"), settings.find("note-00.md")),
        (Some(reopened), Some(first)) if reopened < first
    )
}

/// Two recents with the same file name carry their parent folders, so the
/// rows tell the files apart.
#[test]
fn shared_recent_filenames_carry_their_parent_folders() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let drafts = workspace.path().join("drafts");
    let archive = workspace.path().join("archive");
    std::fs::create_dir(&drafts).expect("drafts dir");
    std::fs::create_dir(&archive).expect("archive dir");
    let first = drafts.join("plan.md");
    let second = archive.join("plan.md");
    std::fs::write(&first, "# Drafts plan\n").expect("write first");
    std::fs::write(&second, "# Archive plan\n").expect("write second");
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!("{}{}", recent(&first), recent(&second)),
    )
    .expect("write the settings");

    let mut app = fixture.start();
    app.wait_for("id:welcome-recents")
        .expect("the recent targets");
    assert!(
        app.shows("drafts/plan.md"),
        "the drafts plan is named by its folder: {:?}",
        app.screen().texts()
    );
    assert!(
        app.shows("archive/plan.md"),
        "the archive plan is named by its folder: {:?}",
        app.screen().texts()
    );
}

#[test]
fn welcome_has_one_next_action_and_no_document_toolbar() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();

    // The state's one next action, and the quiet choices under it.
    app.wait_for("id:welcome-open-folder")
        .expect("the welcome's next action");
    app.wait_for("text:Open folder\u{2026}")
        .expect("the next action's copy");
    for choice in [
        "id:welcome-new-file",
        "id:welcome-paste",
        "id:welcome-open-sample",
    ] {
        assert_eq!(
            app.screen().count(choice).expect("parse choice selector"),
            1,
            "welcome choice `{choice}`"
        );
    }
    app.wait_for("text:Opening, editing and search stay on this device.")
        .expect("the local-only line");

    // No document is open, so no document surface or document action is on
    // the welcome: no editor, no Save, no pane controls. Review is the
    // document state's own action and appears with a document (below), not
    // before one; with nothing to review, the welcome states the local-only
    // promise instead.
    for chrome in [
        "id:source-editor",
        "id:title-save",
        "id:title-edit",
        "id:title-preview",
        "id:title-split",
        "id:title-context",
    ] {
        assert_eq!(
            app.screen().count(chrome).expect("parse chrome selector"),
            0,
            "`{chrome}` leaked into Welcome"
        );
    }
    assert!(!app.shows("Save"), "document toolbar leaked into Welcome");
    assert!(
        !app.shows("Web preview"),
        "advanced layouts leaked into Welcome"
    );

    // Review becomes available as soon as a document opens — here through
    // the welcome's own New file choice, since a headless run has no folder
    // picker — and the welcome yields to the document surface.
    app.press("label:New file")
        .expect("the welcome's New file choice");
    app.wait_for("id:source-editor")
        .expect("the new document's editor");
    app.wait_for("id:title-review")
        .expect("Review is available once a document is open");
    app.wait_for_gone("id:welcome", Duration::from_secs(5))
        .expect("the welcome yields to the document");
}
