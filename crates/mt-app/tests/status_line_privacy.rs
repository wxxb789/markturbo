//! Opening a file names it on the status line by its file name, never by the
//! folder it sits in.

mod support;

#[test]
fn opening_a_file_shows_only_its_name_in_the_status_line() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Plan\n").expect("write fixture");

    let mut app = fixture.start_with(support::Start::new().open(&document));
    app.wait_for("label:Markdown source")
        .expect("the source editor");

    app.wait_for("id:status >> text:Opened plan.md")
        .expect("the status line is the file's name and nothing else");

    let shown = app.screen().texts().join("\n");
    assert!(
        !shown.contains(&*dir.path().to_string_lossy()),
        "a local directory path reached the screen: {shown}"
    );
}
