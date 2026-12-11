use super::*;

#[test]
fn a_superseded_mixed_drop_publishes_no_skipped_notice() {
    let fixture = support::AppFixture::new();
    let first = tempfile::tempdir().expect("dropped folder");
    let other = tempfile::tempdir().expect("picked folder");
    let doc = first.path().join("slow.md");
    let picture = first.path().join("photo.png");
    let release = fixture.config().join("release-slow-drop-read");
    std::fs::write(&doc, "# Slow\n").expect("write slow.md");
    std::fs::write(&picture, b"\x89PNG").expect("write photo.png");
    std::fs::write(other.path().join("other.md"), "# Other\n").expect("write other.md");

    let mut app = start(&fixture, None);
    app.wait_for("id:welcome-open-folder").expect("the welcome");

    // The drop names the slow document, a skipped picture and folder A; its
    // document read parks.
    mt_app::test_vault::gate_read(&doc, &release);
    app.drop_files(
        "id:shell",
        vec![file_uri(&doc), file_uri(&picture), folder_uri(first.path())],
    )
    .expect("drop the mixed set");
    support::wait_for_marker(
        &mut app,
        "the dropped read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&doc) >= 1,
    );

    // While the document loads the user opens folder B.
    app.on_pick_paths(vec![other.path().to_path_buf()])
        .expect("answer the picker");
    app.press("id:welcome-open-folder").expect("open folder B");
    app.wait_for("id:workspace-home-file >> text:other.md")
        .expect("B is the workspace");

    let before = mt_app::test_vault::drops_decided();
    std::fs::write(&release, b"").expect("let the slow read finish");
    support::wait_for_marker(
        &mut app,
        "the superseded drop to finish deciding",
        Duration::from_secs(20),
        |_| mt_app::test_vault::drops_decided() > before,
    );
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Skipped")),
        "a superseded drop publishes no skipped count: {:?}",
        app.screen().texts()
    );
    // The slower document's own `Opened …` notice belongs to the dropped
    // folder's request: opening B superseded it, so it must not overwrite
    // B's success line either.
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Opened slow.md")),
        "a superseded drop publishes no per-document notice: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_superseded_document_only_drop_publishes_no_skipped_notice() {
    let fixture = support::AppFixture::new();
    let first = tempfile::tempdir().expect("dropped dir");
    let other = tempfile::tempdir().expect("picked folder");
    let doc = first.path().join("slow.md");
    let picture = first.path().join("photo.png");
    let release = fixture.config().join("release-slow-doc-only-drop");
    std::fs::write(&doc, "# Slow\n").expect("write slow.md");
    std::fs::write(&picture, b"\x89PNG").expect("write photo.png");
    std::fs::write(other.path().join("other.md"), "# Other\n").expect("write other.md");

    let mut app = start(&fixture, None);
    app.wait_for("id:welcome-open-folder").expect("the welcome");

    // A document-only drop: no folder follows it, but the skipped picture
    // would normally be counted once the slow read lands.
    mt_app::test_vault::gate_read(&doc, &release);
    app.drop_files("id:shell", vec![file_uri(&doc), file_uri(&picture)])
        .expect("drop the slow document and the picture");
    support::wait_for_marker(
        &mut app,
        "the dropped read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&doc) >= 1,
    );

    app.on_pick_paths(vec![other.path().to_path_buf()])
        .expect("answer the picker");
    app.press("id:welcome-open-folder").expect("open folder B");
    app.wait_for("id:workspace-home-file >> text:other.md")
        .expect("B is the workspace");

    let before = mt_app::test_vault::drops_decided();
    std::fs::write(&release, b"").expect("let the slow read finish");
    support::wait_for_marker(
        &mut app,
        "the superseded drop to finish deciding",
        Duration::from_secs(20),
        |_| mt_app::test_vault::drops_decided() > before,
    );
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Skipped")),
        "a superseded document-only drop publishes no skipped count: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_drop_behind_the_review_consent_changes_nothing() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let open_path = directory.path().join("open.md");
    std::fs::write(&open_path, "# Open\n").expect("write open.md");
    let dropped = directory.path().join("dropped.md");
    std::fs::write(&dropped, "# Dropped\n").expect("write dropped.md");

    let base_url = "http://127.0.0.1:1/v1/";
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint");
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"drop-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{}\"\n",
            endpoint.credential_target()
        ),
    )
    .expect("write settings");
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");

    let mut app = start(&fixture, Some(&open_path));
    app.wait_for("text:# Open").expect("the document");
    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card")
        .expect("the Review disclosure");

    let before = mt_app::test_vault::blocked_drags();
    drag_enter(&mut app, vec![file_uri(&dropped)]);
    support::wait_for_marker(
        &mut app,
        "the drag behind the consent card to be refused",
        Duration::from_secs(20),
        |_| mt_app::test_vault::blocked_drags() > before,
    );
    assert_eq!(
        app.screen().count("id:drop-screen").expect("selector"),
        0,
        "no drop screen behind the consent: {:?}",
        app.screen().texts()
    );

    let before = mt_app::test_vault::blocked_drops();
    app.drop_files("id:shell", vec![file_uri(&dropped)])
        .expect("drop behind the consent");
    support::wait_for_marker(
        &mut app,
        "the drop behind the consent card to be refused",
        Duration::from_secs(20),
        |_| mt_app::test_vault::blocked_drops() > before,
    );
    assert_eq!(
        open_tabs(&app),
        1,
        "no tab opens behind the consent: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("# Dropped")),
        "the dropped document stays closed: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_slow_drop_never_overrides_a_newer_workspace_choice() {
    let fixture = support::AppFixture::new();
    let first = tempfile::tempdir().expect("dropped folder");
    let other = tempfile::tempdir().expect("picked folder");
    let doc = first.path().join("slow.md");
    let release = fixture.config().join("release-slow-drop-read");
    std::fs::write(&doc, "# Slow\n").expect("write slow.md");
    std::fs::write(other.path().join("other.md"), "# Other\n").expect("write other.md");

    let mut app = start(&fixture, None);
    app.wait_for("id:welcome-open-folder").expect("the welcome");

    // The drop names the slow document and folder A; its read parks.
    mt_app::test_vault::gate_read(&doc, &release);
    app.drop_files("id:shell", vec![file_uri(&doc), folder_uri(first.path())])
        .expect("drop the slow document and folder A");
    support::wait_for_marker(
        &mut app,
        "the dropped read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&doc) >= 1,
    );

    // While the document loads the user opens folder B.
    app.on_pick_paths(vec![other.path().to_path_buf()])
        .expect("answer the picker");
    app.press("id:welcome-open-folder").expect("open folder B");
    app.wait_for("id:workspace-home-file >> text:other.md")
        .expect("B is the workspace");

    // The older drop's folder must not become the workspace now: the palette
    // still lists B's files and none of A's.
    let before = mt_app::test_vault::drops_decided();
    std::fs::write(&release, b"").expect("let the slow read finish");
    support::wait_for_marker(
        &mut app,
        "the slow drop to finish deciding",
        Duration::from_secs(20),
        |_| mt_app::test_vault::drops_decided() > before,
    );
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input")
        .expect("the palette's line");
    app.type_text("id:palette-input", "slow")
        .expect("filter to A's file");
    app.settle();
    assert_eq!(
        app.screen().count("id:palette-row").expect("selector"),
        0,
        "A's file is not a workspace entry: {:?}",
        app.screen().texts()
    );
    app.press_key("escape").expect("close the palette");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the palette closes");
    app.press_key("mod+p").expect("open the palette again");
    app.wait_for("id:palette-input")
        .expect("the palette's line again");
    app.type_text("id:palette-input", "other")
        .expect("filter to B's file");
    app.wait_for("text:other.md")
        .expect("B stays the workspace");
}

#[test]
fn dropping_a_symlink_to_an_open_target_focuses_the_existing_tab() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    a_link_to_an_open_target_focuses_its_tab(&fixture, workspace.path());
}

#[test]
fn renaming_a_file_on_disk_gives_its_new_name_its_own_tab() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let before = workspace.path().join("a.md");
    let after = workspace.path().join("b.md");
    std::fs::write(&before, "# Renamed\n").expect("write a.md");

    let mut app = start(&fixture, Some(workspace.path()));
    app.wait_for("id:workspace-home")
        .expect("the workspace home");
    app.press("id:workspace-home >> label:a.md")
        .expect("open a.md");
    app.wait_for("text:# Renamed").expect("the document");

    std::fs::rename(&before, &after).expect("rename to b.md");
    support::wait_for_marker(
        &mut app,
        "the tree lists b.md",
        Duration::from_secs(20),
        |screen| {
            screen
                .matches("id:sidebar-file >> text:b.md")
                .unwrap_or(false)
        },
    );

    app.press("id:sidebar-tree >> role:button[b.md]")
        .expect("open b.md");
    support::wait_for_marker(
        &mut app,
        "b.md is its own active tab",
        Duration::from_secs(20),
        |screen| active_title(screen).as_deref() == Some("b.md"),
    );
    assert_eq!(
        open_tabs(&app),
        2,
        "a renamed file opens its own tab: {:?}",
        app.screen().texts()
    );
}

#[test]
fn two_hard_links_to_one_file_are_two_tabs() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let first = workspace.path().join("first.md");
    let second = workspace.path().join("second.md");
    std::fs::write(&first, "# Linked\n").expect("write first.md");
    if let Err(error) = std::fs::hard_link(&first, &second) {
        eprintln!("skipping hard-link test: {error}");
        return;
    }

    let mut app = start(&fixture, Some(workspace.path()));
    app.wait_for("id:workspace-home")
        .expect("the workspace home");
    app.press("id:workspace-home >> label:first.md")
        .expect("open the first link");
    app.wait_for("text:# Linked").expect("the document");
    assert_eq!(open_tabs(&app), 1, "the first link is one tab");

    app.press("id:sidebar-tree >> role:button[second.md]")
        .expect("open the second link");
    support::wait_for_marker(
        &mut app,
        "the second link is its own active tab",
        Duration::from_secs(20),
        |screen| active_title(screen).as_deref() == Some("second.md"),
    );
    assert_eq!(
        open_tabs(&app),
        2,
        "two hard links give two tabs: {:?}",
        app.screen().texts()
    );
}

/// GitHub's Windows runners place their temp directory under a short name. A
/// plain file opened first in long form and then dropped through its 8.3 path
/// is one tab: `io::load` expands the spelling, and without that expansion
/// the drop adds a second tab for the same file.
#[cfg(windows)]
#[test]
fn dropping_a_plain_file_through_a_short_name_path_focuses_the_existing_tab() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("short-name root");
    let long = directory
        .path()
        .join("a-long-workspace-name-for-an-8-3-alias");
    std::fs::create_dir(&long).expect("the long workspace name");
    let Some(short) = short_path(&long) else {
        eprintln!(
            "skipping short-name test: no 8.3 alias for {}",
            long.display()
        );
        return;
    };
    if short == long {
        eprintln!(
            "skipping short-name test: no 8.3 alias for {}",
            long.display()
        );
        return;
    }
    let plan = long.join("plan.md");
    std::fs::write(&plan, "# Plan\n").expect("write plan.md");
    let other = long.join("other.md");
    std::fs::write(&other, "# Other\n").expect("write other.md");

    let mut app = start(&fixture, None);
    app.wait_for("id:welcome-open-folder").expect("the welcome");
    // One drop per file: the column mounts only the active document, so
    // plan.md's body is gone once the later drop makes other.md active.
    app.drop_files("id:shell", vec![file_uri(&plan)])
        .expect("drop plan.md");
    support::wait_for_marker(
        &mut app,
        "plan.md is the active tab",
        Duration::from_secs(20),
        |screen| active_title(screen).as_deref() == Some("plan.md"),
    );
    app.drop_files("id:shell", vec![file_uri(&other)])
        .expect("drop other.md");
    support::wait_for_marker(
        &mut app,
        "other.md is the active tab",
        Duration::from_secs(20),
        |screen| active_title(screen).as_deref() == Some("other.md"),
    );
    assert_eq!(open_tabs(&app), 2, "each document is one tab");

    // The plain file's 8.3 path must meet the long path its tab stores:
    // without `io::load`'s expansion this is a third tab for the same file.
    app.drop_files("id:shell", vec![file_uri(&short.join("plan.md"))])
        .expect("drop plan.md through its 8.3 path");
    support::wait_for_marker(
        &mut app,
        "the existing plan.md tab becomes active",
        Duration::from_secs(20),
        |screen| active_title(screen).as_deref() == Some("plan.md"),
    );
    assert_eq!(
        open_tabs(&app),
        2,
        "a plain file's short name meets its long tab: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_superseded_drops_read_failure_publishes_no_notice() {
    let fixture = support::AppFixture::new();
    let first = tempfile::tempdir().expect("dropped dir");
    let other = tempfile::tempdir().expect("picked folder");
    let doc = first.path().join("slow.md");
    let release = fixture.config().join("release-failing-drop-read");
    std::fs::write(&doc, "# Slow\n").expect("write slow.md");
    std::fs::write(other.path().join("other.md"), "# Other\n").expect("write other.md");

    let mut app = start(&fixture, None);
    app.wait_for("id:welcome-open-folder").expect("the welcome");

    // The drop's read parks, then fails once released — after folder B was
    // opened, so the older drop no longer owns any notice.
    mt_core::test_probe::fail_next_read(&doc);
    mt_app::test_vault::gate_read(&doc, &release);
    app.drop_files("id:shell", vec![file_uri(&doc)])
        .expect("drop the slow document");
    support::wait_for_marker(
        &mut app,
        "the dropped read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&doc) >= 1,
    );

    app.on_pick_paths(vec![other.path().to_path_buf()])
        .expect("answer the picker");
    app.press("id:welcome-open-folder").expect("open folder B");
    app.wait_for("id:workspace-home-file >> text:other.md")
        .expect("B is the workspace");

    let before = mt_app::test_vault::drops_decided();
    std::fs::write(&release, b"").expect("let the failing read return");
    support::wait_for_marker(
        &mut app,
        "the superseded drop to finish deciding",
        Duration::from_secs(20),
        |_| mt_app::test_vault::drops_decided() > before,
    );
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Open failed")),
        "a superseded drop publishes no read failure: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_successful_mixed_drop_publishes_the_skipped_count() {
    let fixture = support::AppFixture::new();
    let dropped = tempfile::tempdir().expect("dropped folder");
    let document = dropped.path().join("plan.md");
    let picture = dropped.path().join("photo.png");
    std::fs::write(&document, "# Plan\n").expect("write plan.md");
    std::fs::write(&picture, b"\x89PNG").expect("write photo.png");

    let mut app = start(&fixture, None);
    app.wait_for("id:welcome-open-folder").expect("the welcome");

    // The folder becomes the workspace; the picture is skipped. The drop's
    // own folder open advances the request counter, which must not make the
    // drop look superseded by itself.
    app.drop_files(
        "id:shell",
        vec![
            file_uri(&document),
            file_uri(&picture),
            folder_uri(dropped.path()),
        ],
    )
    .expect("drop the mixed set");

    app.wait_for("text:# Plan")
        .expect("the dropped document opened");
    app.wait_for("text:Skipped 1 file that can't be opened")
        .expect("a successful folder drop still reports what it skipped");
    app.wait_for("id:sidebar-file >> text:plan.md")
        .expect("the dropped folder is the workspace");
}

#[test]
fn a_file_dropped_twice_opens_one_tab() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let path = directory.path().join("notes.md");
    let release = fixture.config().join("release-double-drop");
    std::fs::write(&path, "# Notes\n").expect("write notes.md");

    let mut app = start(&fixture, None);
    app.wait_for("id:welcome-open-folder").expect("the welcome");

    // Two drops of one slow file: both reads are in flight before either
    // commits.
    mt_app::test_vault::gate_reads(&path, [release.clone(), release.clone()]);
    let before = mt_app::test_vault::drops_decided();
    app.drop_files("id:shell", vec![file_uri(&path)])
        .expect("first drop");
    app.drop_files("id:shell", vec![file_uri(&path)])
        .expect("second drop");
    support::wait_for_marker(
        &mut app,
        "both dropped reads to reach their gates",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&path) >= 2,
    );

    std::fs::write(&release, b"").expect("let both reads finish");
    app.wait_for("text:# Notes").expect("the document opened");
    support::wait_for_marker(
        &mut app,
        "both drops to finish deciding",
        Duration::from_secs(20),
        |_| mt_app::test_vault::drops_decided() >= before + 2,
    );
    app.wait_for("text:notes.md")
        .expect("the dropped document's tab");
    assert_eq!(
        open_tabs(&app),
        1,
        "one file is one tab: {:?}",
        app.screen().texts()
    );
}
