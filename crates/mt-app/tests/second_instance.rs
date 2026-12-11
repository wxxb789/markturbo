//! Later launches reach the running window: the single-instance command
//! line (`nsh.json` `singleInstance`) and the files the system opens the app
//! with (`fileTypes`) go through the same folder-and-document logic the
//! first launch uses.

use std::path::Path;
use std::time::Duration;

use nsh_core::{EventKind, PayloadValue, ROOT_ID, single_instance::SecondInstance, url_scheme};
use nsh_testing::Headless;

mod support;

const TIMEOUT: Duration = Duration::from_secs(20);

/// Hands the running app a later launch's command line, as the platform's
/// `WM_COPYDATA` path does.
fn forward_launch(app: &Headless, path: &Path) {
    app.engine().control().dispatch_event(
        ROOT_ID,
        EventKind::SecondInstance,
        SecondInstance::new(vec![path.display().to_string()], "").to_payload(),
    );
}

/// Hands the running app a file the system opened it with, as every platform
/// reports one (`nsh_core::file_type`).
fn forward_file(app: &Headless, path: &Path) {
    let url = url::Url::from_file_path(path).expect("a file URL");
    app.engine().control().dispatch_event(
        ROOT_ID,
        EventKind::UrlScheme,
        nsh_core::EventPayload::Map(vec![(url_scheme::URL, PayloadValue::Str(url.to_string()))]),
    );
}

/// Waits until a status line reports a failed open, in either form the
/// folder scan and the document read use.
fn wait_for_open_failure(app: &mut Headless) {
    let reported = |screen: &nsh_testing::Screen| {
        screen.texts().iter().any(|text| {
            let line = text.trim_start_matches("status:");
            line.contains("Open") && line.contains("failed")
        })
    };
    support::wait_for_marker(app, "the failed open to be reported", TIMEOUT, reported);
}

/// Waits until the title row names `want` as the active document.
fn wait_for_title(app: &mut Headless, want: &str) {
    app.wait_until(
        &format!("the title row to read {want}"),
        TIMEOUT,
        |screen| {
            screen.layout_nodes().iter().any(|node| {
                node.test_id.as_deref() == Some("title-file-name")
                    && node
                        .text
                        .as_ref()
                        .is_some_and(|text| text.text.text == want)
            })
        },
    )
    .unwrap_or_else(|why| panic!("{why}: on screen {:?}", app.screen().texts()));
}

#[test]
fn a_second_launch_opens_the_document_it_names() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let plan = workspace.path().join("plan.md");
    std::fs::write(&plan, "# Forwarded plan\n").expect("write plan.md");
    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("the welcome page");

    forward_launch(&app, &plan);
    wait_for_title(&mut app, "plan.md");
    app.wait_for("id:source-editor >> text:# Forwarded plan")
        .expect("the forwarded document is the one loaded");
    app.wait_for("role:button[plan.md]")
        .expect("the forwarded document's folder became the workspace");
}

#[test]
fn a_second_launch_of_an_open_document_focuses_its_tab() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let first = workspace.path().join("first.md");
    let second = workspace.path().join("second.md");
    std::fs::write(&first, "# First document\n").expect("write first.md");
    std::fs::write(&second, "# Second document\n").expect("write second.md");
    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("the welcome page");

    forward_launch(&app, &first);
    app.wait_for("id:source-editor >> text:# First document")
        .expect("the first document opens");
    forward_launch(&app, &second);
    app.wait_for("id:source-editor >> text:# Second document")
        .expect("the second document opens");
    forward_launch(&app, &first);
    app.wait_for("id:source-editor >> text:# First document")
        .expect("the open tab is activated, not opened again");
    assert!(
        !mt_app::test_vault::duplicate_open_focused(&first),
        "a path already open is activated without another read"
    );
    assert!(
        !app.screen()
            .matches("text:# Second document")
            .expect("selector"),
        "the other document is no longer the shown one"
    );
}

#[test]
fn the_files_the_system_opens_reach_the_running_window() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let note = workspace.path().join("system-note.md");
    std::fs::write(&note, "# Opened by the system\n").expect("write note");
    // The root a native host runs: the app's own, which claims the `file`
    // scheme the system's files arrive as.
    let mut app = fixture.start_root(support::Start::new(), mt_app::launch::root());
    app.wait_for("id:welcome").expect("the welcome page");

    forward_file(&app, &note);
    app.wait_for("id:source-editor >> text:# Opened by the system")
        .expect("the file the system opened is loaded");
    wait_for_title(&mut app, "system-note.md");
}

#[test]
fn a_second_launch_of_a_missing_document_reports_it_without_opening_a_tab() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let missing = workspace.path().join("deleted.md");
    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("the welcome page");

    forward_launch(&app, &missing);
    wait_for_open_failure(&mut app);
    app.wait_for("id:workspace-home")
        .expect("its folder became the workspace and no document opened");
    assert!(
        !app.screen().matches("id:source-editor").expect("selector"),
        "no document opened for the missing path: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("deleted.md") && !text.contains("failed")),
        "the missing path opened no document: {:?}",
        app.screen().texts()
    );
}
