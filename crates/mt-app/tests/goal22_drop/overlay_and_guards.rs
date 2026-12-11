use super::*;

#[test]
fn a_drop_opens_each_document_and_the_last_one_is_active() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let first = directory.path().join("a.md");
    let second = directory.path().join("b.md");
    std::fs::write(&first, "# A file\n").expect("write a.md");
    std::fs::write(&second, "# B file\n").expect("write b.md");

    let mut app = start(&fixture, None);
    app.drop_files("id:shell", vec![file_uri(&first), file_uri(&second)])
        .expect("drop both documents");

    app.wait_for("text:# B file")
        .expect("the last dropped document is the active one");
    app.wait_for("text:b.md").expect("the active tab's title");
    assert_eq!(
        open_tabs(&app),
        2,
        "each dropped document holds a tab: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_drop_with_no_position_opens_documents_too() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let path = directory.path().join("notes.md");
    std::fs::write(&path, "# No position\n").expect("write notes.md");

    let mut app = start(&fixture, None);
    // Windows sends `FileDrop(uris)` with no position; `Headless::drop_files`
    // sends the `FileDropAt` form.
    dispatch(
        &mut app,
        EventKind::FileDrop,
        EventPayload::FileDrop(vec![file_uri(&path)]),
    );

    app.wait_for("text:# No position")
        .expect("the dropped document opened");
    assert_eq!(open_tabs(&app), 1);
}

#[test]
fn a_folder_drop_opens_it_as_the_workspace_and_keeps_the_tabs() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace dir");
    let dropped = tempfile::tempdir().expect("dropped folder");
    let open_file = workspace.path().join("open.md");
    std::fs::write(&open_file, "# Already open\n").expect("write open.md");
    std::fs::write(dropped.path().join("inside.md"), "# Inside\n").expect("write inside.md");

    let mut app = start(&fixture, Some(&open_file));
    app.wait_for("text:# Already open")
        .expect("the file is open");

    app.drop_files("id:shell", vec![folder_uri(dropped.path())])
        .expect("drop the folder");

    // The dropped folder is the workspace: the palette lists its file.
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input")
        .expect("the palette's line");
    app.wait_for("text:inside.md")
        .expect("the dropped folder became the workspace");
    assert_eq!(
        open_tabs(&app),
        1,
        "the open tab stays open: {:?}",
        app.screen().texts()
    );
}

#[test]
fn an_unsupported_drop_shows_one_count_notice_and_names_no_path() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let picture = directory.path().join("photo.png");
    std::fs::write(&picture, b"\x89PNG\r\n\x1a\n").expect("write photo.png");

    let mut app = start(&fixture, None);
    app.drop_files("id:shell", vec![file_uri(&picture)])
        .expect("drop the picture");

    app.wait_for("text:Skipped 1 file that can't be opened")
        .expect("one count notice");
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("photo.png")),
        "the notice never names the skipped path: {:?}",
        app.screen().texts()
    );
    assert_eq!(open_tabs(&app), 0, "nothing opened for an unsupported file");
}

#[test]
fn the_drop_screen_follows_the_confirmed_and_unknown_cases() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let document = directory.path().join("plan.md");
    let second = directory.path().join("notes.md");
    std::fs::write(&document, "# plan\n").expect("write plan.md");
    std::fs::write(&second, "# notes\n").expect("write notes.md");

    let mut app = start(&fixture, None);

    drag_enter(&mut app, vec![file_uri(&document)]);
    app.wait_for("text:Open plan.md")
        .expect("one confirmed document is named");
    drag_leave(&mut app);
    app.wait_for_gone("id:drop-screen", Duration::from_secs(5))
        .expect("a leave clears the screen");

    drag_enter(&mut app, vec![file_uri(&document), file_uri(&second)]);
    app.wait_for("text:Open 2 files")
        .expect("several confirmed documents are counted");
    drag_leave(&mut app);
    app.wait_for_gone("id:drop-screen", Duration::from_secs(5))
        .expect("a leave clears the screen");

    // No extension and no document name: it might be a folder the event did
    // not type.
    drag_enter(&mut app, vec!["file:///tmp/binary-blob".to_owned()]);
    app.wait_for("text:Drop to open")
        .expect("an unconfirmed name offers the plain line");
    drag_leave(&mut app);
    app.wait_for_gone("id:drop-screen", Duration::from_secs(5))
        .expect("a leave clears the screen");

    // The hover reads names and types only: a folder named like a file,
    // without a trailing slash and without a type, is not confirmed here
    // (the drop's own metadata settles it), and is never called
    // unsupported.
    let folder = directory.path().join("archive.v1");
    std::fs::create_dir(&folder).expect("create archive.v1");
    let folder_uri = folder_uri(&folder);
    drag_enter(&mut app, vec![folder_uri.trim_end_matches('/').to_owned()]);
    app.wait_for("text:Drop to open")
        .expect("a folder named like a file stays unconfirmed while it hovers");
    drag_leave(&mut app);
    app.wait_for_gone("id:drop-screen", Duration::from_secs(5))
        .expect("a leave clears the screen");

    // The event's trailing slash is what marks the item as a folder.
    drag_enter(&mut app, vec![folder_uri]);
    app.wait_for("text:Open archive.v1")
        .expect("a folder the event marked is openable");
    drag_leave(&mut app);
    app.wait_for_gone("id:drop-screen", Duration::from_secs(5))
        .expect("a leave clears the screen");

    let picture = directory.path().join("photo.png");
    std::fs::write(&picture, b"\x89PNG\r\n\x1a\n").expect("write photo.png");
    drag_enter(&mut app, vec![file_uri(&picture)]);
    app.wait_for("text:Drop to open")
        .expect("an inferred image type proves nothing about the item being a file");
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Can't open")),
        "an inferred type never reads as unsupported: {:?}",
        app.screen().texts()
    );
}

#[test]
fn the_drop_screen_slides_in_from_the_right_edge_unless_motion_is_reduced() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let document = directory.path().join("plan.md");
    std::fs::write(&document, "# plan\n").expect("write plan.md");
    let uri = file_uri(&document);

    let mut app = start(&fixture, None);
    let seen = ScreenBindings::observe(&mut app);
    drag_enter(&mut app, vec![uri.clone()]);
    app.wait_for("id:drop-screen").expect("the screen is up");
    let screen = node_id(&app, "drop-screen");
    drag_leave(&mut app);
    app.wait_for_gone("id:drop-screen", Duration::from_secs(5))
        .expect("the screen leaves");

    let seen = seen.lock().unwrap();
    let translate = seen
        .translate_of(screen)
        .expect("the screen binds a translation");
    assert!(
        seen.offsets(translate).contains(&320.0),
        "the first frame starts behind the right edge: {:?}",
        seen.offsets(translate)
    );
    assert!(
        seen.starts_to(translate).contains(&0.0),
        "the screen moves to the edge: {:?}",
        seen.starts_to(translate)
    );
}

#[test]
fn under_reduced_motion_the_drop_screen_fades_without_translating() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let document = directory.path().join("plan.md");
    std::fs::write(&document, "# plan\n").expect("write plan.md");

    let mut app = fixture.start_with(
        support::Start::new()
            .os(Os::Windows)
            .idiom(Idiom::Desktop)
            .reduce_motion(),
    );

    let seen = ScreenBindings::observe(&mut app);
    drag_enter(&mut app, vec![file_uri(&document)]);
    app.wait_for("text:Open plan.md")
        .expect("the screen is up with its title");
    let screen = node_id(&app, "drop-screen");

    let seen = seen.lock().unwrap();
    let translate = seen
        .translate_of(screen)
        .expect("the screen binds a translation");
    assert!(
        seen.offsets(translate).iter().all(|offset| *offset == 0.0),
        "reduced motion never moves the screen: {:?}",
        seen.offsets(translate)
    );
    assert!(
        seen.starts_to(translate).is_empty(),
        "reduced motion starts no translation: {:?}",
        seen.starts_to(translate)
    );
    assert!(
        seen.opacity_of(screen).is_some(),
        "the screen still fades in: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_drop_behind_a_card_changes_nothing() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let open_path = directory.path().join("open.md");
    std::fs::write(&open_path, "# Open\n").expect("write open.md");
    let dropped = directory.path().join("dropped.md");
    std::fs::write(&dropped, "# Dropped\n").expect("write dropped.md");

    let mut app = start(&fixture, Some(&open_path));
    app.wait_for("text:# Open").expect("the document");
    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&open_path, "# External\n").expect("external write");
    app.wait_for_within("text:Changed on disk", Duration::from_secs(20))
        .expect("the conflict banner");

    // The reload guard is up: it owns the interaction.
    app.press("id:conflict-use-disk")
        .expect("ask for the disk version");
    app.wait_for("id:guard-reload").expect("the guard card");

    let before = mt_app::test_vault::blocked_drags();
    drag_enter(&mut app, vec![file_uri(&dropped)]);
    support::wait_for_marker(
        &mut app,
        "the drag behind the card to be refused",
        Duration::from_secs(20),
        |_| mt_app::test_vault::blocked_drags() > before,
    );
    assert_eq!(
        app.screen().count("id:drop-screen").expect("selector"),
        0,
        "no drop screen behind the card: {:?}",
        app.screen().texts()
    );

    let before = mt_app::test_vault::blocked_drops();
    app.drop_files("id:shell", vec![file_uri(&dropped)])
        .expect("drop behind the card");
    support::wait_for_marker(
        &mut app,
        "the drop behind the card to be refused",
        Duration::from_secs(20),
        |_| mt_app::test_vault::blocked_drops() > before,
    );
    assert_eq!(
        open_tabs(&app),
        1,
        "no tab opens behind the card: {:?}",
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
fn a_drop_that_lands_behind_settings_does_not_open() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let dropped = directory.path().join("slow.md");
    let release = fixture.config().join("release-drop-read");
    std::fs::write(&dropped, "# Slow\n").expect("write slow.md");

    let mut app = start(&fixture, None);
    app.wait_for("id:welcome-open-folder").expect("the welcome");

    // The drop is accepted while nothing blocks it; its read parks.
    mt_app::test_vault::gate_read(&dropped, &release);
    app.drop_files("id:shell", vec![file_uri(&dropped)])
        .expect("drop the slow document");
    support::wait_for_marker(
        &mut app,
        "the dropped read to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&dropped) >= 1,
    );

    // Settings opens while the read is in flight, before the commit.
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.wait_for("id:title-menu-settings")
        .expect("the Settings item");
    app.press("id:title-menu-settings").expect("open Settings");

    let before = mt_app::test_vault::blocked_drops();
    std::fs::write(&release, b"").expect("let the read finish");
    support::wait_for_marker(
        &mut app,
        "the drop's commit to be refused behind Settings",
        Duration::from_secs(20),
        |_| mt_app::test_vault::blocked_drops() > before,
    );
    app.press_key("escape").expect("close Settings");
    app.wait_for("id:welcome-open-folder")
        .expect("the drop opened nothing: the welcome is back");
    assert_eq!(
        open_tabs(&app),
        0,
        "the drop commits nothing behind Settings: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_folder_scan_that_lands_behind_settings_does_not_open() {
    let fixture = support::AppFixture::new();
    let dropped = tempfile::tempdir().expect("dropped folder");
    std::fs::write(dropped.path().join("inside.md"), "# Inside\n").expect("write inside.md");
    let release = fixture.config().join("release-folder-scan");
    let scan_path = std::path::absolute(dropped.path()).expect("absolute scan path");

    let mut app = start(&fixture, None);
    app.wait_for("id:welcome-open-folder").expect("the welcome");

    // The drop is accepted while nothing blocks it; its folder scan parks.
    mt_app::test_vault::gate_read(&scan_path, &release);
    app.drop_files("id:shell", vec![folder_uri(dropped.path())])
        .expect("drop the folder");
    support::wait_for_marker(
        &mut app,
        "the folder scan to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&scan_path) >= 1,
    );

    // Settings opens while the scan is in flight, before the commit.
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.wait_for("id:title-menu-settings")
        .expect("the Settings item");
    app.press("id:title-menu-settings").expect("open Settings");

    let before = mt_app::test_vault::blocked_drops();
    std::fs::write(&release, b"").expect("let the scan finish");
    support::wait_for_marker(
        &mut app,
        "the folder drop's commit to be refused behind Settings",
        Duration::from_secs(20),
        |_| mt_app::test_vault::blocked_drops() > before,
    );
    app.press_key("escape").expect("close Settings");
    app.wait_for("id:welcome-open-folder")
        .expect("the workspace stayed closed: the welcome is back");
    assert_eq!(
        app.screen()
            .count("id:workspace-home-file")
            .expect("selector"),
        0,
        "the dismissed scan never becomes the workspace: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_folder_drop_blocked_by_a_card_clears_its_opening_notice() {
    let fixture = support::AppFixture::new();
    let work = tempfile::tempdir().expect("workspace");
    let dropped = tempfile::tempdir().expect("dropped folder");
    let path = work.path().join("plan.md");
    std::fs::write(&path, "# Original\n").expect("write plan.md");
    std::fs::write(dropped.path().join("inside.md"), "# Inside\n").expect("write inside.md");
    let release = fixture.config().join("release-folder-scan");
    let scan_path = std::path::absolute(dropped.path()).expect("absolute scan path");

    let mut app = start(&fixture, Some(&path));
    app.wait_for("text:# Original").expect("the document");
    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# External\n").expect("external write");
    app.wait_for_within("text:Changed on disk", Duration::from_secs(20))
        .expect("the conflict banner");

    // The drop is accepted while nothing blocks it; its folder scan parks.
    mt_app::test_vault::gate_read(&scan_path, &release);
    app.drop_files("id:shell", vec![folder_uri(dropped.path())])
        .expect("drop the folder");
    support::wait_for_marker(
        &mut app,
        "the folder scan to reach its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&scan_path) >= 1,
    );
    app.wait_for("text:Opening folder…")
        .expect("the drop announces the folder open");

    // A card opens while the scan is in flight: the scan commits nothing,
    // and the held line belongs to the cancelled open, not to the card.
    app.press("id:conflict-use-disk")
        .expect("ask for the disk version");
    app.wait_for("id:guard-reload").expect("the reload guard");
    let before = mt_app::test_vault::blocked_drops();
    std::fs::write(&release, b"").expect("let the scan finish");
    support::wait_for_marker(
        &mut app,
        "the blocked folder drop to clear its notice",
        Duration::from_secs(20),
        |_| mt_app::test_vault::blocked_drops() > before,
    );
    // The marker is counted before the held line is cleared, so the clear
    // itself is what this waits for.
    support::wait_for_marker(
        &mut app,
        "a blocked folder drop to clear its held notice",
        Duration::from_secs(20),
        |screen| {
            !screen
                .texts()
                .iter()
                .any(|text| text.contains("Opening folder"))
        },
    );
}
