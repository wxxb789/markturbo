//! External changes conflict: the banner and its resolution choices, the disk
//! comparison, and a comparison whose disk read fails.

use std::io::Write;
use std::time::Duration;

use nsh_engine::Points;
use nsh_testing::Headless;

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

/// Whether any text on screen holds `needle` (the panel draws one span per
/// word, so a phrase is not one text).
fn shows_anywhere(app: &Headless, needle: &str) -> bool {
    app.screen()
        .texts()
        .iter()
        .any(|text| text.contains(needle))
}

#[test]
fn a_second_conflict_reads_the_disk_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Original\n").expect("write fixture");

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // The first conflict: an external write, an edit, a refused save.
    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# Alpha disk\n").expect("replace the file");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("attempt the save");
    app.wait_for("id:conflict-banner")
        .expect("the conflict banner");

    // Compare reads the file: the first disk version is on screen, and the
    // control shows its open state with the selected underline.
    let closed_style = app
        .screen()
        .span_style("id:conflict-compare >> text:Compare")
        .expect("the closed Compare label");
    assert!(
        closed_style.decoration.is_none(),
        "the closed Compare is not underlined"
    );
    app.press("label:Compare").expect("compare");
    app.wait_for("id:conflict-compare")
        .expect("the compare panel");
    app.wait_for("text:Hide comparison")
        .expect("the control names its open state");
    let open_style = app
        .screen()
        .span_style("id:conflict-compare >> text:Hide comparison")
        .expect("the open Compare label");
    assert!(
        open_style.decoration.underline,
        "the open Compare shows its selected underline"
    );
    assert!(
        shows_anywhere(&app, "Alpha"),
        "the first disk version shows: {:?}",
        app.screen().texts()
    );

    // Escape alone closes the comparison.
    app.press_key("escape").expect("close the comparison");
    app.wait_for_gone("id:conflict-previous", Duration::from_secs(5))
        .expect("the comparison closes");
    app.press("label:Compare").expect("reopen the comparison");
    app.wait_for("id:conflict-previous")
        .expect("the comparison is open again");

    // Escape dismisses the topmost layer only: with the palette over the
    // comparison, it closes the palette and leaves the comparison.
    app.press_key("mod+p")
        .expect("open the palette over the comparison");
    app.wait_for("id:palette-input").expect("the palette");
    app.press_key("escape").expect("close the palette");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the palette closes");
    app.settle();
    assert!(
        app.screen()
            .matches("id:conflict-previous")
            .expect("selector"),
        "the comparison below stays open: {:?}",
        app.screen().texts()
    );

    // Escape then closes the comparison and returns the keyboard to the
    // editor: the next plain key types into the document.
    app.press_key("escape").expect("close the comparison");
    app.wait_for_gone("id:conflict-previous", Duration::from_secs(5))
        .expect("the comparison closes");
    app.press_key("x").expect("type without clicking");
    app.wait_for(r"id:source-editor >> text:/Local edit\.x/")
        .expect("the keystroke landed in the editor");

    // Keep mine opens the in-app overwrite guard; the comparison's read is
    // left behind.
    app.press("label:Keep mine").expect("keep mine");
    app.wait_for("id:guard-overwrite")
        .expect("the overwrite guard");
    app.press("id:guard-overwrite")
        .expect("confirm the overwrite");
    app.wait_for_gone("id:conflict-banner", Duration::from_secs(5))
        .expect("the conflict is resolved");
    assert!(
        std::fs::read_to_string(&path)
            .expect("read the overwritten file")
            .contains("Local edit.")
    );

    // A second external change, an edit, and another refused save: the same
    // document is in conflict again, and nothing was read for it yet.
    std::fs::write(&path, "# Beta disk\n").expect("replace the file again");
    app.type_text("label:Markdown source", "\nSecond local edit.")
        .expect("edit the buffer again");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save")
        .expect("attempt the save again");
    app.wait_for("id:conflict-banner")
        .expect("the conflict banner again");

    // The stale comparison must not open itself, and must not be on screen.
    assert!(
        !shows_anywhere(&app, "Difference"),
        "the panel stayed folded: {:?}",
        app.screen().texts()
    );
    assert!(
        !shows_anywhere(&app, "Alpha"),
        "the earlier disk version is gone: {:?}",
        app.screen().texts()
    );

    // Pressing Compare reads the file as it is now.
    app.press("label:Compare").expect("compare again");
    app.wait_for("id:conflict-compare")
        .expect("the compare panel again");
    assert!(
        shows_anywhere(&app, "Beta"),
        "the fresh disk version shows: {:?}",
        app.screen().texts()
    );
    assert!(
        !shows_anywhere(&app, "Alpha"),
        "the earlier disk version never shows: {:?}",
        app.screen().texts()
    );
}

/// The walk's N2: with Context open and the comparison open, the editor
/// column narrows. The banner's label keeps its longest word whole and
/// every action stays pressable at each width the walk crossed.
#[test]
fn a_narrow_conflict_banner_keeps_its_label_and_actions_whole() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Original\n").expect("write fixture");
    std::fs::write(dir.path().join("AGENTS.md"), "# Rules\n").expect("write a context source");

    let mut app = fixture.start_with(support::Start::new().viewport(1400.0, 900.0).open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // The walk's order: the conflict and its comparison first, then Context.
    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# Alpha disk\n").expect("replace the file");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("attempt the save");
    app.wait_for("id:conflict-banner")
        .expect("the conflict banner");
    app.press("label:Compare").expect("compare");
    app.wait_for("id:conflict-previous")
        .expect("the comparison panel");
    app.press("id:title-settings").expect("open the title menu");
    app.press("id:title-menu-context").expect("open Context");
    app.wait_for("id:context-field").expect("the context field");
    app.settle();

    let bounds = |app: &Headless, id: &str| {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("`{id}` on screen"))
            .bounds
    };
    for width in [1400.0_f32, 1280.0, 1100.0, 1040.0] {
        app.set_viewport(nsh_core::Size::new(Points(width), Points(900.0)))
            .expect("a width the walk crossed");
        app.settle();
        let label = bounds(&app, "conflict-label");
        assert!(
            label.size.width.0 >= mt_app::ui::tokens::CONFLICT_LABEL_MIN_W - 0.5,
            "at {width} the label crushed to {} wide",
            label.size.width.0
        );
        let column = bounds(&app, "column");
        let source = bounds(&app, "stage-source");
        let visible_left = column.origin.x.0.max(source.origin.x.0);
        let visible_top = column.origin.y.0.max(source.origin.y.0);
        let visible_right =
            (column.origin.x.0 + column.size.width.0).min(source.origin.x.0 + source.size.width.0);
        let visible_bottom = (column.origin.y.0 + column.size.height.0)
            .min(source.origin.y.0 + source.size.height.0);
        for (name, selector) in [
            ("conflict-compare", "label:Hide comparison"),
            ("conflict-keep-mine", "label:Keep mine"),
            ("conflict-use-disk", "label:Use disk version"),
            ("conflict-save-as", "label:Save As\u{2026}"),
        ] {
            let named = app.screen().id(selector).expect("the action");
            let target = app
                .screen()
                .press_target(selector)
                .expect("a valid selector");
            assert_eq!(
                target,
                Some(named),
                "{name} is not reachable under the label at {width}"
            );
            let action = bounds(&app, name);
            assert!(
                action.origin.x.0 >= visible_left - 0.5
                    && action.origin.x.0 + action.size.width.0 <= visible_right + 0.5
                    && action.origin.y.0 >= visible_top - 0.5
                    && action.origin.y.0 + action.size.height.0 <= visible_bottom + 0.5,
                "{name} lies outside the visible editor column at {width}: \
                 action={action:?}, column={column:?}, source={source:?}"
            );
        }
    }
}

#[test]
fn compare_reports_a_failed_disk_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Original\n").expect("write fixture");

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# External change\n").expect("replace the file");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("attempt the save");
    app.wait_for("id:conflict-banner")
        .expect("the conflict banner");

    // The file is gone; Compare must say the read failed and stay folded.
    std::fs::remove_file(&path).expect("remove the conflicted file");
    app.press("label:Compare").expect("compare");
    app.wait_until(
        "the failed read to be reported",
        Duration::from_secs(5),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|text| text.starts_with("Reload failed"))
        },
    )
    .expect("Compare reports the failed disk read");
    assert_eq!(
        app.screen()
            .count("id:conflict-previous")
            .expect("selector"),
        0,
        "a failed read opens no comparison: {:?}",
        app.screen().texts()
    );
    assert!(
        app.screen().matches("label:Compare").expect("selector"),
        "the button still offers Compare"
    );
}

/// Goal 21 lane 21-B: the comparison's diff region keeps one height, so
/// stepping `J`/`K` between a short and a long difference never moves the
/// document below the banner.
#[test]
fn stepping_a_comparison_never_moves_the_document() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("notes.md");
    let kept = (1..=12)
        .map(|n| format!("keep line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let opened = format!("# Alpha\n\nintro\n\n{kept}\n\ntail\n");
    let disk = format!(
        "# Disk\n\n{many}\n\n{kept}\n\ntail\n",
        many = (1..=16)
            .map(|n| format!("disk line {n}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    std::fs::write(&path, &opened).expect("write fixture");

    let mut app = fixture.start_with(support::Start::new().viewport(1400.0, 900.0).open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, &disk).expect("replace the file");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save").expect("attempt the save");
    app.wait_for("id:conflict-banner")
        .expect("the conflict banner");
    app.press("label:Compare").expect("compare");
    app.wait_for("text:Difference 1 of 2")
        .expect("the first difference");
    app.settle();

    let bounds = |app: &Headless, id: &str| {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("`{id}` on screen: {:?}", app.screen().texts()))
            .bounds
    };
    let lines = bounds(&app, "conflict-compare-lines").size.height.0;
    let panel = bounds(&app, "conflict-compare-slot").size.height.0;
    let document = bounds(&app, "tab-document-slot").origin.y.0;
    assert!(panel > lines, "the panel holds its header and summary too");

    // The long difference is cut to the same region and says how many lines
    // it hid; the short ones say nothing extra. Both keep every height.
    for (key, shown, tail) in [
        ("j", "Difference 2 of 2", Some("… 4 more lines")),
        ("k", "Difference 1 of 2", None),
    ] {
        app.press_key(key).expect("step the difference");
        app.wait_for(&format!("text:{shown}"))
            .expect("the stepped difference");
        app.settle();
        if let Some(tail) = tail {
            assert!(
                app.shows(tail),
                "the hidden lines are counted: {:?}",
                app.screen().texts()
            );
        }
        assert_eq!(
            bounds(&app, "conflict-compare-lines").size.height.0,
            lines,
            "the diff region keeps its height after `{key}`"
        );
        assert_eq!(
            bounds(&app, "conflict-compare-slot").size.height.0,
            panel,
            "the panel keeps its height after `{key}`"
        );
        assert_eq!(
            bounds(&app, "tab-document-slot").origin.y.0,
            document,
            "the document stays put after `{key}`"
        );
    }
}
