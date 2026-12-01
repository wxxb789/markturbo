//! Closing is guarded: the window and quit, a dirty tab, and untitled drafts
//! ask before anything is lost, and a guard names two shared files by their
//! folders.

use std::path::Path;
use std::time::{Duration, Instant};

use nsh_core::platform::{Idiom, Os};
use nsh_engine::Points;
use nsh_testing::{Headless, LayoutNode};

mod support;

const TIMEOUT: Duration = Duration::from_secs(20);

#[test]
fn cancelling_an_untitled_save_as_keeps_the_close_guard_open() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("welcome");
    app.press("label:New file").expect("new draft");
    app.wait_for("label:Markdown source")
        .expect("the draft editor");
    app.type_text("label:Markdown source", "Draft")
        .expect("edit the draft");
    app.wait_for("id:title-dirty").expect("the dirty mark");

    // Ctrl+W raises the close guard; its Save goes through the picker, which
    // the test cancels.
    app.type_text("label:Markdown source", "")
        .expect("focus the editor for Ctrl+W");
    app.press_key("mod+w").expect("press Ctrl+W");
    app.wait_for("id:guard-save").expect("the close guard");

    app.on_pick_save_path(None).expect("cancel the picker");
    app.press("id:guard-card >> label:Save")
        .expect("save through the picker");
    app.wait_for_within("text:Save cancelled — the document stays open.", TIMEOUT)
        .expect("the cancelled Save As keeps the guard, with its notice");
    assert!(
        app.screen().matches("id:guard-save").expect("selector"),
        "the guard stays open after the cancelled picker"
    );
    assert!(
        app.screen()
            .matches("id:source-editor >> text:/Draft/")
            .expect("selector"),
        "the draft is untouched: {:?}",
        app.screen().texts()
    );

    // Escape cancels the guard and returns the keyboard to the editor: the
    // next plain key types into the document.
    app.press_key("escape").expect("cancel the guard");
    app.wait_for_gone("id:guard-card", Duration::from_secs(5))
        .expect("the guard goes");
    app.press_key("x").expect("type without clicking");
    app.wait_for("id:source-editor >> text:/Draftx/")
        .expect("the keystroke landed in the editor");
}

#[test]
fn saving_an_untitled_close_guard_finishes_or_reports() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();

    let destination = dir.path().join("saved-draft.md");
    {
        let mut app = fixture.start();
        app.wait_for("id:welcome").expect("welcome");
        app.press("label:New file").expect("new draft");
        app.wait_for("label:Markdown source")
            .expect("the draft editor");
        app.type_text("label:Markdown source", "Close draft")
            .expect("edit the draft");
        app.wait_for("id:title-dirty").expect("the dirty mark");

        app.type_text("label:Markdown source", "")
            .expect("focus the editor for Ctrl+W");
        app.press_key("mod+w").expect("press Ctrl+W");
        app.wait_for("id:guard-save").expect("the close guard");

        app.on_pick_save_path(Some(destination.clone()))
            .expect("register the save path");
        app.press("id:guard-card >> label:Save")
            .expect("save through the picker");
        support::wait_for_file(
            &mut app,
            &destination,
            |text| text == "Close draft",
            "the close guard's Save As never wrote the draft",
            TIMEOUT,
        );

        // The saved tab is the new tab: the guard closes it, so the window
        // falls back to Welcome instead of staying on the old draft.
        app.wait_for_gone("id:guard-card", TIMEOUT)
            .expect("the guard closes after the save");
        app.wait_for("id:welcome")
            .expect("the saved draft's tab closed");
        assert!(
            !app.screen().matches("id:source-editor").expect("selector"),
            "the closed draft's editor is gone: {:?}",
            app.screen().texts()
        );
    }

    // A failure keeps the guard open with the reason that failed it.
    let open = dir.path().join("open.md");
    std::fs::write(&open, "# Open\n").expect("write the open file");
    let mut app = fixture.start_with(support::Start::new().open(&open));
    app.wait_for("label:Markdown source")
        .expect("the open file's editor");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-new-file").expect("new draft");
    app.type_text("label:Markdown source", "Draft")
        .expect("edit the draft");
    app.wait_for("id:title-dirty")
        .expect("the draft's dirty mark");
    app.press_key("mod+w").expect("press Ctrl+W");
    app.wait_for("id:guard-save").expect("the close guard");

    app.on_pick_save_path(Some(open.clone()))
        .expect("register the already-open path");
    app.press("id:guard-card >> label:Save")
        .expect("save into the open file's path");
    app.wait_for_within(
        "text:\u{201c}open.md\u{201d} is already open. Choose another Save As path.",
        TIMEOUT,
    )
    .expect("the guard shows the failed save's reason");
    assert!(
        app.screen().matches("id:guard-save").expect("selector"),
        "a failed Save As keeps the guard open"
    );
    assert_eq!(
        std::fs::read_to_string(&open).expect("read the open file"),
        "# Open\n",
        "the failed Save As wrote nothing"
    );

    // A write failure keeps the guard open with the I/O reason itself, not
    // only a generic notice on the status line.
    let missing = dir.path().join("missing-dir").join("draft.md");
    app.on_pick_save_path(Some(missing.clone()))
        .expect("register the unwritable destination");
    app.press("id:guard-card >> label:Save")
        .expect("save into a missing directory");
    app.wait_for_within("id:guard-card >> text:/\\(os error \\d+\\)/", TIMEOUT)
        .expect("the guard shows the write failure's real reason");
    assert!(
        app.screen().matches("id:guard-save").expect("selector"),
        "a failed Save As keeps the guard open"
    );
    assert!(!missing.exists(), "the failed Save As wrote nothing");

    // The same write failure with the interface in Chinese: the guard shows
    // the app's localized reason, never the library's `at path` wording or
    // the destination path (contract amendment 10).
    app.press("id:guard-cancel").expect("leave the guard");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-settings").expect("open Settings");
    app.wait_for("id:settings-page").expect("the settings page");
    app.press("label:简体中文").expect("switch the language");
    app.wait_for("text:设置")
        .expect("the Chinese settings page");
    app.press("id:settings-header >> label:关闭")
        .expect("close Settings");
    app.press_key("mod+w").expect("press Ctrl+W again");
    app.wait_for("id:guard-save")
        .expect("the Chinese close guard");

    let missing_zh = dir.path().join("missing-zh").join("draft.md");
    app.on_pick_save_path(Some(missing_zh.clone()))
        .expect("register the unwritable destination");
    app.press("id:guard-save")
        .expect("save into a missing directory");
    app.wait_for_within("id:guard-card >> text:/写入失败/", TIMEOUT)
        .expect("the guard shows the localized write failure");
    assert!(
        !app.screen().texts().iter().any(|text| {
            text.contains("at path")
                || text.contains(".markturbo-")
                || text.contains(&missing_zh.display().to_string())
        }),
        "the Chinese guard leaked the library's path wording: {:?}",
        app.screen().texts()
    );
    assert!(!missing_zh.exists(), "the failed Save As wrote nothing");
}

#[test]
fn quit_cancel_keeps_the_dirty_document_open() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Notes\n").expect("write fixture");

    let mut app = fixture.start_with(support::Start::new().open(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\nUnsaved edit.")
        .expect("edit the buffer");
    app.wait_for("id:title-dirty").expect("dirty mark");

    // Quit must raise the guard card, not close silently: the gear opens the
    // title menu, whose Quit row carries its own test id.
    app.press("label:Settings").expect("open the title menu");
    app.wait_for("id:title-menu").expect("the menu");
    app.press("id:title-menu-quit").expect("request quit");
    app.wait_for("id:guard-card").expect("quit guard");

    // Cancel is the guard's safe default; take it.
    app.press("id:guard-card >> label:Cancel")
        .expect("cancel the quit");
    app.wait_for_gone("id:guard-card", Duration::from_secs(5))
        .expect("the guard card goes");

    // Cancelled quit: the window (and the document) stays open, buffer intact.
    app.wait_for("label:Markdown source")
        .expect("cancelled quit keeps the window open");
    app.wait_for("id:title-dirty")
        .expect("the buffer is still dirty");
    let text = app
        .screen()
        .input_text("label:Markdown source")
        .expect("read editor text")
        .unwrap_or_default();
    assert!(text.contains("Unsaved edit."));

    // The guard is keyboard-complete: the card carries its own ring (Enter
    // with the initial selection is Cancel, which must change nothing), and
    // Right moves the ring to Save, whose Enter saves the buffer and quits.
    app.press("label:Settings")
        .expect("open the title menu again");
    app.wait_for("id:title-menu").expect("the menu again");
    app.press("id:title-menu-quit").expect("request quit again");
    app.wait_for("id:guard-card").expect("quit guard again");
    app.press_key("enter")
        .expect("Enter on the default selection");
    app.wait_for_gone("id:guard-card", Duration::from_secs(5))
        .expect("Enter on the default Cancel closes the card");
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap_or_default()
            .contains("Unsaved edit."),
        "Enter on the default Cancel must not write"
    );
    let text = app
        .screen()
        .input_text("label:Markdown source")
        .expect("the editor is still there")
        .unwrap_or_default();
    assert!(text.contains("Unsaved edit."), "nothing was discarded");

    app.press("label:Settings")
        .expect("open the title menu once more");
    app.wait_for("id:title-menu").expect("the menu once more");
    app.press("id:title-menu-quit")
        .expect("request quit once more");
    app.wait_for("id:guard-card").expect("quit guard once more");
    app.press_key("right").expect("move the ring to Save");
    app.press_key("enter").expect("Enter on Save");
    let deadline = Instant::now() + Duration::from_secs(15);
    while !std::fs::read_to_string(&path)
        .unwrap_or_default()
        .contains("Unsaved edit.")
    {
        assert!(
            Instant::now() < deadline,
            "Enter on Save never wrote the buffer: {:?}",
            app.screen().texts()
        );
        app.next_change(Duration::from_millis(25))
            .expect("settle while saving");
    }
}

#[test]
fn quit_save_all_saves_an_untitled_draft() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let destination = dir.path().join("quit-draft.md");

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("welcome");
    app.press("label:New file").expect("new draft");
    app.wait_for("label:Markdown source").expect("draft editor");
    app.type_text("label:Markdown source", "Quit draft")
        .expect("edit draft");
    app.wait_for("id:title-dirty").expect("dirty mark");

    app.on_pick_save_path(Some(destination.clone()))
        .expect("register save path");
    app.press("label:Settings").expect("open the title menu");
    app.wait_for("id:title-menu").expect("the menu");
    app.press("id:title-menu-quit").expect("quit");
    app.wait_for("id:guard-card").expect("quit guard");
    // Each control's id names the control itself — the element a press
    // reaches and UI Automation exposes as its AutomationId.
    for (id, label) in [
        ("guard-save", "Save all"),
        ("guard-dont-save", "Don't save"),
        ("guard-cancel", "Cancel"),
    ] {
        let control = app
            .screen()
            .press_target(&format!("id:guard-card >> role:button[{label}]"))
            .expect("selector");
        assert!(control.is_some(), "the {label} control");
        assert_eq!(
            app.screen()
                .press_target(&format!("id:{id}"))
                .expect("selector"),
            control,
            "`{id}` is the {label} control"
        );
    }
    app.press("id:guard-card >> label:Save all")
        .expect("save before quitting");

    // Quit saves the draft through Save As from a task: pump the app's frames
    // and answer for it instead of sleeping in this thread, which never
    // advances the app.
    let deadline = Instant::now() + Duration::from_secs(20);
    while std::fs::read_to_string(&destination).unwrap_or_default() != "Quit draft" {
        assert!(
            Instant::now() < deadline,
            "quit did not save the untitled draft: {:?}",
            app.screen().texts()
        );
        app.next_change(Duration::from_millis(25))
            .expect("settle while quitting");
    }
    assert_eq!(
        std::fs::read_to_string(&destination).expect("read saved draft"),
        "Quit draft"
    );
}

#[test]
fn quit_dont_save_exits_the_app_on_macos() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Notes\n").expect("write fixture");

    let mut app = fixture.start_with(
        support::Start::new()
            .os(Os::MacOs)
            .idiom(Idiom::Desktop)
            .open(&path),
    );
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\nUnsaved edit.")
        .expect("edit the buffer");
    app.wait_for("id:title-dirty").expect("dirty mark");

    app.press("label:Settings").expect("open the title menu");
    app.wait_for("id:title-menu").expect("the menu");
    app.press("id:title-menu-quit").expect("request quit");
    app.wait_for("id:guard-dont-save").expect("quit guard");
    app.press("id:guard-card >> label:Don't save")
        .expect("discard and quit");
    app.settle();
    assert!(
        app.quit(),
        "Don't save must end the app on macOS, not leave it in the Dock"
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("read file"),
        "# Notes\n",
        "Don't save writes nothing"
    );
}

const EDITOR: &str = "label:Markdown source";
const ORIGINAL: &str = "# Notes\n";

/// The one view with test id `id`, as layout placed it.
fn node(app: &Headless, id: &str) -> LayoutNode {
    let nodes = app.screen().layout_nodes();
    let mut matching = nodes
        .iter()
        .filter(|node| node.test_id.as_deref() == Some(id));
    let node = matching
        .next()
        .unwrap_or_else(|| panic!("no `{id}` on screen"))
        .clone();
    assert!(matching.next().is_none(), "one `{id}`");
    node
}

/// The bounds of the one view with test id `id`.
fn bounds(app: &Headless, id: &str) -> nsh_core::Bounds<Points> {
    node(app, id).bounds
}

/// Whether the close button lies inside the panel's clipping frame.
fn close_is_inside_panel(app: &Headless) -> bool {
    let panel = bounds(app, "sidebar-panel-clip");
    let close = bounds(app, "rail-close");
    panel.contains(&close.center())
}

/// Whether the source editor draws the edited line (typed at the start of
/// the file's first line).
fn editor_shows_edit(app: &Headless) -> bool {
    app.screen()
        .matches("id:source-editor >> text:Unsaved edit. # Notes")
        .expect("selector")
}

#[test]
fn a_dirty_tab_close_is_guarded_from_the_rail_and_from_ctrl_w() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, ORIGINAL).expect("write fixture");

    let mut app = fixture.start_with(
        support::Start::new()
            .os(Os::Windows)
            .idiom(Idiom::Desktop)
            .open(&path),
    );
    app.wait_for(EDITOR).expect("source editor");
    app.type_text(EDITOR, "Unsaved edit. ")
        .expect("edit the buffer");
    app.wait_for("id:title-dirty").expect("dirty mark");
    assert!(editor_shows_edit(&app), "{:?}", app.screen().texts());

    app.press_key("mod+b").expect("collapse the sidebar");
    app.wait_for_gone("id:sidebar-panel", Duration::from_secs(5))
        .expect("the panel closes");
    assert!(
        !app.screen().matches("id:rail-close").unwrap(),
        "the strip has no close button"
    );
    app.press_key("mod+b").expect("expand the sidebar");
    app.wait_until("panel expanded", Duration::from_secs(5), |screen| {
        screen.layout_nodes().iter().any(|node| {
            node.test_id.as_deref() == Some("sidebar")
                && node.bounds.size.width.0 == mt_app::ui::tokens::SIDEBAR_W
        })
    })
    .expect("the panel opens");
    assert!(
        node(&app, "sidebar-panel-clip").clips,
        "the panel is clipped to its track"
    );
    assert!(
        close_is_inside_panel(&app),
        "the tab's close button is in the panel"
    );
    let close_opacity = |app: &Headless| {
        app.screen()
            .view_style("id:rail-close")
            .expect("select the close control's style")
            .expect("the close control is mounted")
            .effective_opacity
    };
    assert_eq!(
        close_opacity(&app),
        0.0,
        "the close control is hidden at rest"
    );

    // The panel's close raises the guard; Cancel keeps everything.
    app.hover("id:sidebar-panel >> role:button[notes.md]")
        .expect("reveal the close control");
    app.settle();
    assert!(close_opacity(&app) > 0.0, "hover reveals the close control");
    app.press("id:rail-close").expect("close the tab");
    app.wait_for("id:guard-cancel")
        .expect("the close raises the guard");
    app.press("id:guard-card >> label:Cancel")
        .expect("cancel the close");
    app.wait_for_gone("id:guard-cancel", Duration::from_secs(5))
        .expect("the guard goes");
    assert!(editor_shows_edit(&app), "Cancel keeps the text");
    app.wait_for("id:title-dirty")
        .expect("Cancel keeps the dirty mark");
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        1,
        "Cancel keeps the tab"
    );

    // Ctrl+W from the focused editor: the same guard; Don't save closes the
    // tab without writing.
    app.type_text(EDITOR, "").expect("focus the editor");
    app.press_key("mod+w").expect("press Ctrl+W");
    app.wait_for("id:guard-dont-save")
        .expect("Ctrl+W raises the guard");
    app.press("id:guard-card >> label:Don't save")
        .expect("discard");
    app.wait_for_gone(EDITOR, Duration::from_secs(5))
        .expect("Don't save closes the tab");
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        0,
        "no tab is left"
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("read file"),
        ORIGINAL,
        "Don't save writes nothing"
    );
}

/// Starts the app as the Windows desktop runs it (so the main window exists),
/// opening `open` when given.
fn start(fixture: &support::AppFixture, open: Option<&Path>) -> Headless {
    let start = match open {
        Some(path) => support::Start::new().open(path),
        None => support::Start::new().clear_open(),
    };
    fixture.start_with(start.os(Os::Windows).idiom(Idiom::Desktop))
}

fn visible(app: &mut Headless) -> bool {
    app.window_state("main")
        .expect("the desktop has a main window")
        .is_some_and(|state| state.visible)
}

fn editor_text(app: &mut Headless) -> String {
    app.screen()
        .input_text("label:Markdown source")
        .expect("read editor text")
        .unwrap_or_default()
        .to_owned()
}

fn dirty_file(
    fixture: &support::AppFixture,
    dir: &Path,
    name: &str,
) -> (Headless, std::path::PathBuf) {
    let path = dir.join(name);
    std::fs::write(&path, "# Notes\n").expect("write fixture");
    let mut app = start(fixture, Some(&path));
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.type_text("label:Markdown source", "\nUnsaved edit.")
        .expect("edit the buffer");
    app.wait_for("id:title-dirty").expect("dirty mark");
    (app, path)
}

#[test]
fn the_window_close_button_is_guarded_like_quit() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();

    // A clean window closes at once, with no guard.
    {
        let path = dir.path().join("clean.md");
        std::fs::write(&path, "# Clean\n").expect("write fixture");
        let mut app = start(&fixture, Some(&path));
        app.wait_for("label:Markdown source")
            .expect("source editor");
        assert!(visible(&mut app), "the window starts visible");
        app.press_window_close("main").expect("press close");
        app.settle();
        assert!(!visible(&mut app), "a clean window closes at once");
    }

    // Dirty: the guard comes up and the window stays; Cancel keeps the text;
    // Don't save closes without writing.
    {
        let (mut app, path) = dirty_file(&fixture, dir.path(), "cancel.md");
        app.press_window_close("main").expect("press close");
        app.wait_for("id:guard-cancel")
            .expect("the close button raises the guard");
        assert!(visible(&mut app), "the guard keeps the window open");
        app.press("id:guard-card >> label:Cancel")
            .expect("cancel the close");
        app.wait_for_gone("id:guard-cancel", Duration::from_secs(5))
            .expect("the guard goes");
        app.settle();
        assert!(visible(&mut app), "Cancel keeps the window open");
        assert!(editor_text(&mut app).contains("Unsaved edit."));
        app.wait_for("id:title-dirty")
            .expect("the buffer is still dirty");

        app.press_window_close("main").expect("press close again");
        app.wait_for("id:guard-dont-save").expect("the guard again");
        app.press("id:guard-card >> label:Don't save")
            .expect("discard");
        app.settle();
        assert!(!visible(&mut app), "Don't save closes the window");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read file"),
            "# Notes\n",
            "Don't save writes nothing"
        );
    }

    // Dirty: Save writes the file, then the window closes.
    {
        let (mut app, path) = dirty_file(&fixture, dir.path(), "save.md");
        app.press_window_close("main").expect("press close");
        app.wait_for("id:guard-save").expect("the guard");
        app.press("id:guard-card >> label:Save all")
            .expect("save and close");
        support::wait_for_file(
            &mut app,
            &path,
            |text| text.contains("Unsaved edit."),
            "Save never wrote the buffer",
            TIMEOUT,
        );
        let deadline = std::time::Instant::now() + TIMEOUT;
        while visible(&mut app) {
            assert!(
                std::time::Instant::now() < deadline,
                "Save wrote the file but the window stayed open"
            );
            app.next_change(Duration::from_millis(25)).expect("settle");
        }
    }

    // Dirty, and the file changed on disk: the save is refused as a conflict,
    // so the window stays open with the text.
    {
        let (mut app, path) = dirty_file(&fixture, dir.path(), "conflict.md");
        std::fs::write(&path, "# Changed elsewhere\n").expect("external edit");
        app.press_window_close("main").expect("press close");
        app.wait_for("id:guard-save").expect("the guard");
        app.press("id:guard-card >> label:Save all")
            .expect("try to save");
        app.wait_for("text:Could not save this document, so it stays open. Check file permissions or try Save As….")
            .expect("the guard says the save failed");
        app.settle();
        assert!(visible(&mut app), "a failed save keeps the window open");
        assert!(editor_text(&mut app).contains("Unsaved edit."));
        assert_eq!(
            std::fs::read_to_string(&path).expect("read file"),
            "# Changed elsewhere\n",
            "the other writer's text is not overwritten"
        );
    }

    // Untitled and dirty: a cancelled Save As picker keeps the window open;
    // a chosen path saves the draft, then the window closes.
    {
        let destination = dir.path().join("draft.md");
        let mut app = start(&fixture, None);
        app.wait_for("id:welcome").expect("welcome");
        app.press("label:New file").expect("new draft");
        app.wait_for("label:Markdown source").expect("draft editor");
        app.type_text("label:Markdown source", "Close draft")
            .expect("edit draft");
        app.wait_for("id:title-dirty").expect("dirty mark");

        app.on_pick_save_path(None).expect("cancel the picker");
        app.press_window_close("main").expect("press close");
        app.wait_for("id:guard-save").expect("the guard");
        app.press("id:guard-card >> label:Save all")
            .expect("save through the picker");
        app.wait_for("text:Save cancelled — the document stays open.")
            .expect("a cancelled picker leaves the guard up");
        assert!(visible(&mut app), "a cancelled picker keeps the window");
        assert!(!destination.exists());
        app.press("id:guard-card >> label:Cancel")
            .expect("cancel the close");
        app.wait_for_gone("id:guard-cancel", Duration::from_secs(5))
            .expect("the guard goes");
        assert_eq!(editor_text(&mut app), "Close draft");

        app.on_pick_save_path(Some(destination.clone()))
            .expect("register save path");
        app.press_window_close("main").expect("press close again");
        app.wait_for("id:guard-save").expect("the guard again");
        app.press("id:guard-card >> label:Save all")
            .expect("save through the picker");
        support::wait_for_file(
            &mut app,
            &destination,
            |text| text == "Close draft",
            "the close guard never saved the draft",
            TIMEOUT,
        );
        let deadline = std::time::Instant::now() + TIMEOUT;
        while visible(&mut app) {
            assert!(
                std::time::Instant::now() < deadline,
                "the draft was saved but the window stayed open"
            );
            app.next_change(Duration::from_millis(25)).expect("settle");
        }
    }
}

#[test]
fn discarding_an_untitled_draft_records_no_recent() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:welcome-paste").expect("paste choice");

    app.set_clipboard(Some("# Pasted draft\n".to_owned()));
    app.press("label:Paste as new document")
        .expect("paste into a new document");
    app.wait_for("label:Markdown source")
        .expect("the pasted draft's editor");

    // Ctrl+W from the focused editor asks first.
    app.type_text("label:Markdown source", "")
        .expect("focus the editor");
    app.press_key("mod+w").expect("press Ctrl+W");
    app.wait_for("id:guard-card")
        .expect("Ctrl+W raises the guard for the draft");
    app.press("id:guard-dont-save").expect("discard the draft");
    app.wait_for("id:welcome-open-folder")
        .expect("the welcome is back");
    app.wait_for_gone("id:guard-card", Duration::from_secs(5))
        .expect("the guard goes");

    assert_eq!(
        app.screen().count("id:welcome-recent").expect("selector"),
        0,
        "a discarded draft is no recent target: {:?}",
        app.screen().texts()
    );
    let settings =
        std::fs::read_to_string(fixture.config().join("settings.toml")).unwrap_or_default();
    assert!(
        !settings.contains("[[recent-targets]]"),
        "a discarded draft records no recent target"
    );
    assert!(
        !app.screen()
            .file_requests()
            .iter()
            .any(|request| matches!(request, nsh_core::file_dialog::FileRequest::SaveDialog(_))),
        "Don't save never asks where to write the draft"
    );
}

#[test]
fn new_document_saves_with_save_as() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let destination = dir.path().join("notes.md");

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("welcome");
    app.press("label:New file")
        .expect("create untitled document");
    app.wait_for("label:Markdown source")
        .expect("untitled editor");
    app.type_text("label:Markdown source", "# Draft")
        .expect("type draft");

    app.on_pick_save_path(Some(destination.clone()))
        .expect("register the save path");
    app.wait_for("id:title-settings")
        .expect("the settings glyph");
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-save")
        .expect("Save As for untitled");
    app.wait_for("text:notes.md").expect("saved tab title");
    assert_eq!(
        std::fs::read_to_string(&destination).expect("read saved file"),
        "# Draft"
    );
}

fn open_workspace(fixture: &support::AppFixture, workspace: &std::path::Path) -> Headless {
    let mut app = fixture.start();
    app.wait_for("id:welcome-open-folder")
        .expect("the welcome's next action");
    app.on_pick_paths(vec![workspace.to_path_buf()])
        .expect("answer the folder picker");
    app.press("id:welcome-open-folder").expect("open a folder");
    app.wait_for("id:workspace-home")
        .expect("the workspace in the column");
    app
}

#[test]
fn shared_open_filenames_carry_their_parent_folders_in_the_guard() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let drafts = workspace.path().join("drafts");
    let archive = workspace.path().join("archive");
    std::fs::create_dir(&drafts).expect("drafts dir");
    std::fs::create_dir(&archive).expect("archive dir");
    std::fs::write(drafts.join("plan.md"), "# Drafts plan\n").expect("write drafts");
    std::fs::write(archive.join("plan.md"), "# Archive plan\n").expect("write archive");

    let mut app = open_workspace(&fixture, workspace.path());

    // Open and dirty both same-named documents, one from each folder.
    for (needle, heading) in [("drafts", "# Drafts plan"), ("archive", "# Archive plan")] {
        app.press_key("mod+p").expect("open the palette");
        app.wait_for("id:palette-input").expect("the palette");
        app.type_text("id:palette-input", needle).expect("filter");
        app.submit("id:palette-input").expect("open the file");
        app.wait_for(&format!("id:source-editor >> text:{heading}"))
            .expect("the document's editor");
        app.type_text("label:Markdown source", " edited")
            .expect("dirty the document");
    }

    app.press("id:title-settings").expect("open the title menu");
    app.press("id:title-menu-quit").expect("request quit");
    app.wait_for("id:guard-card").expect("the quit guard");
    app.wait_for_within(
        "text:drafts/plan.md, archive/plan.md",
        Duration::from_secs(20),
    )
    .expect("the guard names both files by their folders");
}

#[test]
fn a_single_close_guard_names_a_shared_filename_with_its_folder() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let drafts = workspace.path().join("drafts");
    let archive = workspace.path().join("archive");
    std::fs::create_dir(&drafts).expect("drafts dir");
    std::fs::create_dir(&archive).expect("archive dir");
    std::fs::write(drafts.join("plan.md"), "# Drafts plan\n").expect("write drafts");
    std::fs::write(archive.join("plan.md"), "# Archive plan\n").expect("write archive");

    let mut app = open_workspace(&fixture, workspace.path());

    for (needle, heading) in [("drafts", "# Drafts plan"), ("archive", "# Archive plan")] {
        app.press_key("mod+p").expect("open the palette");
        app.wait_for("id:palette-input").expect("the palette");
        app.type_text("id:palette-input", needle).expect("filter");
        app.submit("id:palette-input").expect("open the file");
        app.wait_for(&format!("id:source-editor >> text:{heading}"))
            .expect("the document's editor");
    }

    // Only the second document is dirty; its close guard must still tell it
    // apart from the first by its folder.
    app.type_text("label:Markdown source", " edited")
        .expect("dirty the archive document");
    app.press_key("mod+w").expect("close the dirty tab");
    app.wait_for("id:guard-card").expect("the close guard");
    app.wait_for_within(
        "id:guard-card >> text:archive/plan.md",
        Duration::from_secs(20),
    )
    .expect("the guard names the file with its parent folder");
}
