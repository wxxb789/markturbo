//! On macOS the app must quit, not only close its window: neither the
//! platform's last-window policy nor the Quit menu is allowed to leave it in
//! the Dock after the guard's Don't save.

use nsh_core::platform::{Idiom, Os};

mod support;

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
