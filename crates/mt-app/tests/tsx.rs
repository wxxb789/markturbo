use std::time::Duration;

use nsh_core::element::{Idiom, Os};
use nsh_engine::{EngineConfig, Points};
use nsh_testing::Headless;

const EDITOR: &str = "label:Markdown source";

fn start(document: &std::path::Path, home: &std::path::Path) -> Headless {
    // SAFETY: this test binary holds one test, and no app thread runs yet.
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
fn the_tsx_root_drives_the_sidebar_palette_and_context() {
    let home = tempfile::tempdir().expect("a home");
    let vault = home.path().join("vault");
    let skill = vault.join(".claude/skills/demo");
    std::fs::create_dir_all(&skill).expect("the skill");
    std::fs::create_dir_all(vault.join("docs")).expect("a folder");
    for (path, text) in [
        ("note.md", "Original\n"),
        ("other.md", "Other\n"),
        ("docs/deep.md", "Deep\n"),
        ("AGENTS.md", "# Rules\n\nKeep it small.\n"),
        (
            ".claude/skills/demo/SKILL.md",
            "---\nname: demo\ndescription: A demo.\n---\n",
        ),
        (".claude/skills/demo/guide.md", "Guide\n"),
    ] {
        std::fs::write(vault.join(path), text).expect("a file");
    }
    let mut app = start(&vault.join("note.md"), home.path());
    let gone = |app: &mut Headless, selector: &str| {
        app.wait_for_gone(selector, Duration::from_secs(5))
            .unwrap_or_else(|why| panic!("{selector}: {why}"));
    };

    for selector in [
        "id:sidebar",
        "id:sidebar-panel-clip",
        "id:sidebar-panel",
        "id:sidebar-tree",
        "id:sidebar-tree-open",
        "id:sidebar-file >> nth=0",
        "id:rail-close",
        "id:sidebar-artifacts",
        "id:artifact-origin >> nth=0",
        "id:artifact-row >> nth=0",
        "label:deep.md",
    ] {
        shows(&mut app, selector);
    }

    app.press("id:sidebar-folder >> nth=0").expect("a folder");
    app.settle();
    app.press("id:sidebar-folder >> nth=0").expect("a folder");
    app.settle();
    app.press("id:artifact-skill-toggle").expect("the skill");
    shows(&mut app, "label:Collapse skill demo");

    app.press("label:other.md").expect("a tree file");
    shows(&mut app, "label:Show agent context for other.md");

    app.press_key("ctrl+b").expect("fold the sidebar");
    gone(&mut app, "id:sidebar-panel");
    shows(&mut app, "id:sidebar-strip");
    shows(&mut app, "id:rail-file-row >> nth=0");
    app.press_key("ctrl+b").expect("unfold the sidebar");
    shows(&mut app, "id:sidebar-panel");

    app.press_key("ctrl+p").expect("the palette");
    shows(&mut app, "id:palette-line");
    app.type_text("id:palette-input", "zzz").expect("a query");
    shows(&mut app, "id:palette-notice");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:palette");
    app.press_key("ctrl+p").expect("the palette");
    app.type_text("id:palette-input", "deep").expect("a query");
    shows(&mut app, "id:palette-row");
    app.press_key("down").expect("step");
    app.press_key("enter").expect("open the row");
    gone(&mut app, "id:palette");
    shows(&mut app, "label:Show agent context for deep.md");

    app.press("label:other.md")
        .expect("a file beside AGENTS.md");
    shows(&mut app, "label:Show agent context for other.md");
    app.press("id:title-file").expect("the context field");
    for selector in [
        "id:context-field",
        "id:context-source-0",
        "id:context-include-0",
        "id:context-review",
        "id:context-refresh",
        "id:context-close",
    ] {
        shows(&mut app, selector);
    }
    app.press("label:Show the text of AGENTS.md")
        .expect("the source text");
    shows(&mut app, "id:context-open-0");
    app.press("id:context-close").expect("close");
    gone(&mut app, "id:context-field");
}
