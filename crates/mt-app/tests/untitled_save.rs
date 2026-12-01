//! A new untitled document can be authored and saved through Save As.
//!
//! Afterglow: the welcome's New file starts the draft and the title row's
//! Save routes it through the Save As picker.

mod support;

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
