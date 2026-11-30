//! Paste creates an editable document from clipboard text.
//!
//! Afterglow: the welcome's Paste choice turns the clipboard into an untitled
//! draft, with the editor holding the clipboard's bytes. CJK text and a
//! surrogate-pair emoji arrive unchanged: the draft saved as a file holds
//! exactly the clipboard's text.

use std::time::Duration;

mod support;

/// CJK text and a surrogate-pair emoji (U+1F980, two UTF-16 units).
const PASTED: &str = "# Pasted draft\n\n粘贴的中文 🦀 stays exact.\n";

#[test]
fn paste_creates_a_document() {
    let fixture = support::AppFixture::new();
    let destination = fixture.config().join("pasted.md");

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("welcome");
    app.wait_for("id:welcome-paste").expect("paste choice");

    app.set_clipboard(Some(PASTED.to_owned()));
    // The test id sits on the wrapper; the button inside hears the press, so
    // the press goes through the button's accessibility label.
    app.press("label:Paste as new document")
        .expect("paste into a new document");
    app.wait_for("label:Markdown source")
        .expect("pasted editor");
    app.wait_for("text:# Pasted draft")
        .expect("pasted text in the editor");

    // The editor itself shows the clipboard's bytes (a document opens in
    // Source, so no preview renders a copy).
    assert!(
        app.shows("# Pasted draft") && app.shows("粘贴的中文 🦀 stays exact."),
        "the editor holds the clipboard's lines: {:?}",
        app.screen().texts()
    );

    // Saved, the draft is the clipboard's text byte for byte.
    app.on_pick_save_path(Some(destination.clone()))
        .expect("register save path");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-save-as").expect("Save As");
    support::wait_for_path(
        &mut app,
        &destination,
        "Save As never wrote the draft",
        Duration::from_secs(20),
    );
    assert_eq!(
        std::fs::read(&destination).expect("read the saved draft"),
        PASTED.as_bytes(),
        "the pasted text round-trips exactly"
    );
}
