use std::{
    cell::OnceCell,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use nsh_core::element::{Idiom, Os};
use nsh_engine::{EngineConfig, Points};
use nsh_testing::Headless;

const EDITOR: &str = "label:Markdown source";

fn start(document: &std::path::Path, home: &std::path::Path) -> Headless {
    static ENV: Mutex<()> = Mutex::new(());
    thread_local!(static HELD: OnceCell<MutexGuard<'static, ()>> = const { OnceCell::new() });
    HELD.with(|held| {
        held.get_or_init(|| ENV.lock().unwrap_or_else(PoisonError::into_inner));
    });
    // SAFETY: each test holds ENV for as long as its thread and app live.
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

#[test]
fn the_tsx_root_drives_settings_notices_and_the_guard() {
    let home = tempfile::tempdir().expect("a home");
    let document = home.path().join("note.md");
    std::fs::write(&document, "Original\n").expect("the document");
    let mut app = start(&document, home.path());
    let gone = |app: &mut Headless, selector: &str| {
        app.wait_for_gone(selector, Duration::from_secs(5))
            .unwrap_or_else(|why| panic!("{selector}: {why}"));
    };

    app.press_key("ctrl+,").expect("the settings shortcut");
    for id in [
        "settings-close",
        "settings-provider-best",
        "settings-base-url",
        "settings-model",
        "api-key",
        "settings-credential-session",
        "settings-target-language",
        "settings-language-chinese",
        "settings-theme-dark",
        "usage-toggle",
        "usage-clear",
    ] {
        shows(&mut app, &format!("id:{id}"));
    }
    app.press("id:settings-provider-anthropic")
        .expect("a provider");
    app.type_text("id:api-key", "test-key").expect("a key");
    app.press("id:settings-credential-session")
        .expect("a session key");
    shows(&mut app, "Key saved for this session only");
    app.press("id:settings-credential-remove")
        .expect("remove the key");
    gone(&mut app, "id:settings-credential-remove");
    shows(&mut app, "id:status-undo");
    app.press("id:usage-inspect").expect("the usage details");
    shows(&mut app, "Hide details");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:settings-close");

    app.type_text(EDITOR, "unsaved ").expect("type");
    app.press_key("ctrl+w").expect("close the tab");
    for id in ["guard-save", "guard-dont-save", "guard-cancel"] {
        shows(&mut app, &format!("id:{id}"));
    }
    app.settle();
    app.press_key("enter").expect("the selected Cancel");
    gone(&mut app, "id:guard-card");
    app.press_key("ctrl+w").expect("close the tab");
    shows(&mut app, "id:guard-cancel");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:guard-card");

    std::fs::write(&document, "Changed elsewhere\n").expect("an external change");
    shows(&mut app, "id:conflict-keep-mine");
    for id in ["conflict-use-disk", "conflict-save-as"] {
        shows(&mut app, &format!("id:{id}"));
    }
    app.press("id:conflict-compare >> nth=0")
        .expect("the comparison");
    shows(&mut app, "id:conflict-next");
    shows(&mut app, "Difference 1 of 1");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:conflict-next");
    app.press("id:conflict-keep-mine").expect("keep mine");
    shows(&mut app, "id:guard-overwrite");
    app.press("id:guard-overwrite").expect("overwrite");
    gone(&mut app, "id:conflict-keep-mine");
}
