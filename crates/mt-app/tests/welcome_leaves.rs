//! Opening a workspace replaces the welcome: the folder picker's choice, Open
//! sample, and a directory given on the command line (`MARKTURBO_OPEN`) each
//! leave the column showing the workspace, whose files open from it.

use std::time::Duration;

mod support;

const GONE: Duration = Duration::from_secs(5);

#[test]
fn opening_a_workspace_replaces_the_welcome() {
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::write(workspace.path().join("readme.md"), "# Readme\n").expect("write a document");

    // The folder picker's choice.
    let fixture = support::AppFixture::new();
    let mut app = fixture.start();
    app.wait_for("id:welcome-open-folder")
        .expect("the welcome's next action");
    app.on_pick_paths(vec![workspace.path().to_path_buf()])
        .expect("answer the folder picker");
    app.press("id:welcome-open-folder").expect("open a folder");
    app.wait_for_gone("id:welcome", GONE)
        .expect("the picked folder replaces the welcome");
    app.wait_for("id:workspace-home")
        .expect("the workspace in the column");
    let home_file = "id:workspace-home >> role:button[readme.md]";
    app.wait_for(home_file)
        .expect("the workspace home's document, ready to open");
    app.press(home_file)
        .expect("open the document from the home");
    app.wait_for("label:Markdown source")
        .expect("the document's editor");
    drop(app);
    drop(fixture);

    // Open sample.
    let fixture = support::AppFixture::new();
    let mut app = fixture.start();
    app.wait_for("id:welcome-open-sample")
        .expect("the welcome's Open sample");
    app.press("id:welcome-open-sample")
        .expect("open the sample");
    app.wait_for_gone("id:welcome", GONE)
        .expect("the sample replaces the welcome");
    app.wait_for("id:workspace-home")
        .expect("the sample workspace in the column");
    drop(app);
    drop(fixture);

    // A directory on the command line never shows the welcome.
    let fixture = support::AppFixture::new();
    let mut app = fixture.start_with(support::Start::new().open(workspace.path()));
    app.wait_for("id:workspace-home")
        .expect("the directory's workspace in the column");
    assert_eq!(
        app.screen().count("id:welcome").expect("selector"),
        0,
        "no welcome under a directory argument: {:?}",
        app.screen().texts()
    );
    app.wait_for("id:workspace-home-file")
        .expect("the directory's document listed");
    assert_eq!(
        app.screen()
            .count("id:workspace-home-empty")
            .expect("selector"),
        0,
        "a folder with a document is not called empty"
    );
    drop(app);
    drop(fixture);

    // An empty folder says so, and lists nothing.
    let empty = tempfile::tempdir().expect("empty workspace");
    let fixture = support::AppFixture::new();
    let mut app = fixture.start_with(support::Start::new().open(empty.path()));
    app.wait_for("id:workspace-home-empty")
        .expect("the empty folder's line");
    assert_eq!(
        app.screen()
            .count("id:workspace-home-file")
            .expect("selector"),
        0,
        "no file rows in an empty folder"
    );
}
