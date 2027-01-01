use std::{sync::Mutex, time::Duration};

use nsh_core::element::{Idiom, Os};
use nsh_engine::{EngineConfig, Points};
use nsh_testing::Headless;

const EDITOR: &str = "label:Markdown source";

/// Serializes the launches: each reads its directories from the environment.
static LAUNCH: Mutex<()> = Mutex::new(());

fn start(document: &std::path::Path, home: &std::path::Path) -> Headless {
    let _launch = LAUNCH.lock().unwrap_or_else(|held| held.into_inner());
    // SAFETY: `LAUNCH` is held until the app has read these.
    unsafe {
        std::env::set_var("MARKTURBO_CONFIG_DIR", home.join("config"));
        std::env::set_var("MARKTURBO_DATA_DIR", home.join("data"));
        std::env::set_var("MARKTURBO_OPEN", document);
    }
    let ui_sets = vec![nsh_base::registry(), mt_app::registry()];
    let entry = concat!(env!("CARGO_MANIFEST_DIR"), "/App.tsx");
    let bundle = nsh_testing::compile_tsx(entry, &ui_sets).expect("bundle App.tsx");
    let mut engine = EngineConfig {
        ui_sets,
        ..EngineConfig::new(bundle)
    };
    engine.environment.os = Os::Windows;
    engine.environment.idiom = Idiom::Desktop;
    engine.environment.reduce_motion = true;
    let mut app = Headless::start(engine).expect("start the app");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("viewport");
    app.wait_for(EDITOR).expect("the source editor");
    app.settle();
    app
}

fn shows(app: &mut Headless, selector: &str) {
    app.wait_for(selector)
        .unwrap_or_else(|why| panic!("{selector}: {why}"));
}

fn open_menu(app: &mut Headless) {
    app.press("id:title-settings").expect("the menu button");
    shows(app, "id:title-menu");
    app.settle();
}

fn menu_closes(app: &mut Headless) {
    app.wait_for_gone("id:title-menu", Duration::from_secs(5))
        .expect("the menu exit");
}

#[test]
fn the_tsx_root_drives_the_title_row() {
    let home = tempfile::tempdir().expect("a home");
    let document = home.path().join("note.md");
    std::fs::write(&document, "Original\n").expect("the document");
    let mut app = start(&document, home.path());

    for selector in [
        "id:title-row",
        "id:title-file",
        "id:title-file-name",
        "id:title-view",
        "id:title-view-glyph",
        "id:title-review",
        "id:title-menu-anchor",
        "id:title-settings",
        "label:Show agent context for note.md",
        "label:View: Edit — switch to Split",
        "label:Review",
        "label:Settings",
    ] {
        shows(&mut app, selector);
    }
    assert_eq!(app.screen().matches("id:title-dirty"), Ok(false));
    assert_eq!(app.screen().matches("id:title-menu"), Ok(false));

    app.type_text(EDITOR, "unsaved ").expect("type");
    shows(&mut app, "id:title-dirty");

    app.press("id:title-view").expect("the view switch");
    shows(&mut app, "label:View: Split — switch to Preview");
    app.press_key("ctrl+e").expect("the view shortcut");
    shows(&mut app, "label:View: Preview — switch to Edit");
    app.press_key("ctrl+e").expect("the view shortcut");
    shows(&mut app, "label:View: Edit — switch to Split");

    open_menu(&mut app);
    for id in [
        "open-folder",
        "new-file",
        "paste",
        "save",
        "save-as",
        "web",
        "fullscreen",
        "translate",
        "review-selection",
        "context",
        "settings",
        "quit",
        "divider >> nth=0",
    ] {
        shows(&mut app, &format!("id:title-menu-{id}"));
    }
    app.press_key("escape").expect("escape");
    menu_closes(&mut app);

    open_menu(&mut app);
    app.press("id:title-menu-scrim").expect("the scrim");
    menu_closes(&mut app);

    app.on_open_dialog(Vec::new()).expect("file dialogs");
    open_menu(&mut app);
    app.press_key("enter").expect("the focused first row");
    menu_closes(&mut app);
    assert!(
        !app.screen().file_requests().is_empty(),
        "opening the menu did not focus Open folder"
    );

    open_menu(&mut app);
    app.press("id:title-menu-new-file").expect("new file");
    shows(&mut app, "label:Show agent context for Untitled 1");

    open_menu(&mut app);
    app.press("id:title-menu-settings").expect("settings");
    shows(&mut app, "id:settings-page");
}

fn start_bare(home: &std::path::Path) -> Headless {
    let _launch = LAUNCH.lock().unwrap_or_else(|held| held.into_inner());
    // SAFETY: `LAUNCH` is held until the app has read these.
    unsafe {
        std::env::set_var("MARKTURBO_CONFIG_DIR", home.join("config"));
        std::env::set_var("MARKTURBO_DATA_DIR", home.join("data"));
        std::env::remove_var("MARKTURBO_OPEN");
    }
    let ui_sets = vec![nsh_base::registry(), mt_app::registry()];
    let entry = concat!(env!("CARGO_MANIFEST_DIR"), "/App.tsx");
    let bundle = nsh_testing::compile_tsx(entry, &ui_sets).expect("bundle App.tsx");
    let mut engine = EngineConfig {
        ui_sets,
        ..EngineConfig::new(bundle)
    };
    engine.environment.os = Os::Windows;
    engine.environment.idiom = Idiom::Desktop;
    engine.environment.reduce_motion = true;
    let mut app = Headless::start(engine).expect("start the app");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("viewport");
    app.wait_for("id:welcome").expect("the welcome");
    app.settle();
    app
}

fn gone(app: &mut Headless, selector: &str) {
    app.wait_for_gone(selector, Duration::from_secs(5))
        .unwrap_or_else(|why| panic!("{selector}: {why}"));
}

#[test]
fn the_tsx_root_drives_the_welcome_reading_and_agent_edit_surfaces() {
    let home = tempfile::tempdir().expect("a home");
    let folder = home.path().join("notes");
    std::fs::create_dir(&folder).expect("the folder");
    std::fs::write(folder.join("note.md"), "Original\n").expect("the document");

    let mut app = start_bare(home.path());
    for id in [
        "open-folder",
        "new-file",
        "paste",
        "open-sample",
        "local-only",
    ] {
        shows(&mut app, &format!("id:welcome-{id}"));
    }
    app.on_open_dialog(vec![folder.clone()])
        .expect("file dialogs");
    app.press("id:welcome-open-folder").expect("Open folder");
    for id in ["name", "file", "find"] {
        shows(&mut app, &format!("id:workspace-home-{id}"));
    }
    app.press("id:workspace-home-file").expect("the first file");
    shows(&mut app, EDITOR);

    app.press_key("ctrl+shift+r").expect("full-screen reading");
    shows(&mut app, "label:Exit full-screen reading");
    app.press("id:reading-exit").expect("exit reading");
    gone(&mut app, "id:reading-exit");
    app.press_key("ctrl+shift+r").expect("full-screen reading");
    shows(&mut app, "label:Edit this document");
    app.press("id:reading-edit").expect("edit from reading");
    gone(&mut app, "id:reading-edit");
    shows(&mut app, "label:View: Split — switch to Preview");

    app.press_key("ctrl+shift+e").expect("the agent field");
    for id in [
        "field",
        "close",
        "bar",
        "actions",
        "tighten",
        "rewrite",
        "translate",
        "context",
        "instruction",
        "run-row",
        "run",
        "scope-hint",
    ] {
        shows(&mut app, &format!("id:agent-edit-{id}"));
    }
    app.press("id:agent-edit-context")
        .expect("the section toggle");
    shows(&mut app, "label:Surrounding section: on");
    app.press("id:agent-edit-run")
        .expect("run with no selection");
    shows(&mut app, "id:agent-edit-status");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:agent-edit-field");
    drop(app);

    let mut app = start_bare(home.path());
    for id in ["recents", "recents-title", "recent-row", "recent"] {
        shows(&mut app, &format!("id:welcome-{id} >> nth=0"));
    }
    drop(app);

    std::fs::remove_dir_all(&folder).expect("remove the folder");
    let mut app = start_bare(home.path());
    app.press("id:welcome-recent-remove-0")
        .expect("remove a missing recent");
    gone(&mut app, "id:welcome-recent-remove-0");
}
