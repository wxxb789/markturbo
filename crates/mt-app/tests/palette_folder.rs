//! The palette with no folder names the next step instead of pretending a
//! search ran, Escape returns the keyboard to the editor, and a chosen file
//! takes it too.

use std::time::Duration;

mod support;

const HINT: &str = "Open a folder first to search its files.";

#[test]
fn the_palette_without_a_folder_says_so_and_escape_returns_focus() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("welcome");

    // The file list says there is no folder to search.
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input").expect("the palette");
    app.wait_for(&format!("text:{HINT}"))
        .expect("the palette names the missing folder");
    app.press_key("escape").expect("close the palette");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the palette closes");

    // A submitted search with no folder never marks itself as run: the line
    // still names the missing folder rather than `No matches.`.
    app.press_key("shift+mod+f").expect("open the search");
    app.wait_for("id:palette-input").expect("the search line");
    app.type_text("id:palette-input", "needle")
        .expect("type the query");
    app.submit("id:palette-input").expect("run the search");
    app.wait_for(&format!("text:{HINT}"))
        .expect("the search line still names the missing folder");
    assert!(
        !app.shows("No matches."),
        "an unrun search must not read as an empty result set: {:?}",
        app.screen().texts()
    );
    app.press_key("escape").expect("close the search");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the search closes");

    // With a document open, closing the palette returns the keyboard to the
    // editor: the next plain key types into the document.
    app.press("label:New file").expect("new draft");
    app.wait_for("label:Markdown source")
        .expect("the draft editor");
    app.type_text("label:Markdown source", "body")
        .expect("edit the draft");
    app.press_key("mod+p").expect("open the palette again");
    app.wait_for("id:palette-input").expect("the palette");
    app.press_key("escape").expect("close the palette");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the palette closes");
    app.press_key("x").expect("type without clicking");
    app.wait_until(
        "the keystroke to land in the editor",
        Duration::from_secs(5),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|text| *text == "bodyx" || *text == "xbody")
        },
    )
    .expect("the keystroke landed in the editor");
}

#[test]
fn an_open_title_menu_keeps_the_keyboard_from_a_finishing_load() {
    let work = tempfile::tempdir().expect("workspace");
    std::fs::write(work.path().join("plan.md"), "# Plan\n").expect("write plan");
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("the welcome page");
    app.on_pick_paths(vec![work.path().to_path_buf()])
        .expect("answer the folder picker");
    app.press("id:welcome-open-folder")
        .expect("open the folder");
    app.wait_for("id:workspace-home").expect("the workspace");

    // The menu is open when the not-yet-open file's load finishes: the
    // load's focus request must not hand the keyboard to the editor under
    // the menu.
    app.press("id:title-settings").expect("open the title menu");
    app.wait_for("id:title-menu").expect("the menu");
    app.press_key("mod+p")
        .expect("open the palette over the menu");
    app.wait_for("id:palette-input").expect("the palette");
    app.type_text("id:palette-input", "plan")
        .expect("filter to plan.md");
    app.submit("id:palette-input").expect("open plan.md");
    app.wait_for("text:# Plan").expect("the plan document");
    app.settle();

    app.press_key("x").expect("type at the open menu");
    assert!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the editor")
            .is_none_or(|text| !text.contains('x')),
        "a finishing load handed the keyboard to the editor under the menu: {:?}",
        app.screen().input_text("label:Markdown source")
    );
    assert!(
        app.screen().matches("id:title-menu").expect("selector"),
        "the load closed the menu: {:?}",
        app.screen().texts()
    );
}
