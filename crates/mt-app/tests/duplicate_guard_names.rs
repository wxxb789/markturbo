//! Two open files with the same name are told apart by their parent folders,
//! in the quit guard and in the single-tab close guard.

use std::time::Duration;

use nsh_testing::Headless;

mod support;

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
