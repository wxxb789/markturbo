//! The title row's menu starts documents: a new file, and the clipboard as
//! one, from the welcome and from an open document alike.

use std::time::Duration;

mod support;

#[test]
fn the_menu_starts_a_new_file_and_a_pasted_document() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("the welcome page");

    // The glyph's menu carries both, with no document on screen.
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.wait_for("id:title-menu-new-file")
        .expect("New file in the menu");
    app.wait_for("id:title-menu-paste")
        .expect("Paste as new document in the menu");
    app.wait_for("id:title-menu-open-sample")
        .expect("Open sample in the menu");
    assert_eq!(
        app.screen()
            .count("id:title-menu-context")
            .expect("selector"),
        0,
        "Context is hidden on an empty welcome"
    );
    app.wait_for("text:New file").expect("its copy");
    app.wait_for("text:Paste as new document")
        .expect("its copy");

    app.press("id:title-menu-new-file")
        .expect("start a new file");
    app.wait_for("label:Markdown source")
        .expect("the new document's editor");
    app.wait_for_gone("id:welcome", std::time::Duration::from_secs(5))
        .expect("the welcome leaves");
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        1,
        "the new document is the one tab"
    );

    // With a document open, the same menu offers Context and the sample.
    app.press("id:title-settings")
        .expect("reopen the glyph's menu");
    app.wait_for("id:title-menu-context")
        .expect("Context with a document open");
    app.wait_for("id:title-menu-open-sample")
        .expect("the sample stays reachable from a workspace");
    app.press("id:title-settings")
        .expect("close the glyph's menu");

    // The key reaches it too, with a document already open.
    app.press_key("mod+n").expect("Ctrl+N");
    app.wait_until(
        "a second tab",
        std::time::Duration::from_secs(5),
        |screen| screen.count("id:rail-close").unwrap_or(0) == 2,
    )
    .expect("Ctrl+N starts another document");

    // The clipboard becomes its own document, from the same menu.
    app.set_clipboard(Some("# Pasted from the menu\n".to_owned()));
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.press("id:title-menu-paste")
        .expect("paste as a new document");
    app.wait_for("text:# Pasted from the menu")
        .expect("the pasted text in the editor");
    assert!(
        app.shows("# Pasted from the menu"),
        "the editor holds the clipboard's bytes: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        3,
        "the pasted document is a third tab"
    );
}

#[test]
fn the_welcome_menu_collapses_empty_groups() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("the welcome page");
    app.press("id:title-settings").expect("open the menu");
    app.wait_for("id:title-menu").expect("the menu");
    app.settle();

    // The empty welcome: the document and context groups collapse, so one
    // divider separates the start rows from Settings and Quit.
    assert_eq!(
        app.screen()
            .count("id:title-menu-divider")
            .expect("selector"),
        1,
        "the welcome menu shows exactly one divider: {:?}",
        app.screen().texts()
    );

    // With a document, the two groups exist and both dividers separate
    // content.
    app.press("id:title-menu-new-file")
        .expect("start a new file");
    app.wait_for("label:Markdown source").expect("the editor");
    app.press("id:title-settings").expect("reopen the menu");
    app.wait_for("id:title-menu").expect("the menu");
    app.settle();
    assert_eq!(
        app.screen()
            .count("id:title-menu-divider")
            .expect("selector"),
        2,
        "the document menu shows two dividers: {:?}",
        app.screen().texts()
    );
    let dividers: Vec<f32> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter(|node| node.test_id.as_deref() == Some("title-menu-divider"))
        .map(|node| node.bounds.origin.y.0)
        .collect();
    let save = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("title-menu-save"))
        .expect("the Save row")
        .bounds
        .origin
        .y
        .0;
    assert!(
        dividers[0] < save && save < dividers[1],
        "the dividers must have content between them: {dividers:?}, save at {save}"
    );
    app.press_key("escape").expect("close the menu");
    app.wait_for_gone("id:title-menu", Duration::from_secs(5))
        .expect("the menu closes");
}

#[test]
fn the_menu_folder_picker_survives_the_menu_and_opens_the_folder() {
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::write(workspace.path().join("readme.md"), "# Readme\n").expect("write a document");
    let gate = tempfile::tempdir().expect("a gate dir");
    let release = gate.path().join("release-folder");

    let fixture = support::AppFixture::new();
    fixture.set_var("MARKTURBO_TEST_PICKER_GATE", &release);
    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("the welcome page");
    app.on_pick_paths(vec![workspace.path().to_path_buf()])
        .expect("answer the folder picker");
    let before = mt_app::test_vault::picker_focus_returns();

    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.wait_for("id:title-menu-open-folder")
        .expect("Open folder in the menu");
    app.press("id:title-menu-open-folder")
        .expect("choose Open folder");
    app.wait_for_gone("id:title-menu", Duration::from_secs(5))
        .expect("the menu unmounts while the picker waits");

    std::fs::write(&release, "go").expect("release the picker");

    app.wait_for_gone("id:welcome", Duration::from_secs(5))
        .expect("the picked folder replaces the welcome");
    app.wait_for("id:workspace-home")
        .expect("the workspace in the column");
    support::wait_for_marker(
        &mut app,
        "the picker to hand the keyboard back",
        Duration::from_secs(10),
        |_| mt_app::test_vault::picker_focus_returns() > before,
    );
}
