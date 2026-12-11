//! The settings surface: the page's layout and notices, the credential
//! form's save and hold behaviour, the language switch over a live form, the
//! usage consent row, and the in-memory credential store the test builds use.

use std::time::Duration;

use mt_core::model::{EndpointIdentity, Provider};
use nsh_core::{
    Size,
    element::{Idiom, Os},
};
use nsh_engine::Points;
use nsh_testing::{Headless, LayoutNode};

mod support;

fn node(app: &Headless, test_id: &str) -> LayoutNode {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("`{test_id}` is on screen"))
}

fn start_settings(fixture: &support::AppFixture, codex_home: &tempfile::TempDir) -> Headless {
    fixture.remove_var("OPENAI_API_KEY");
    fixture.set_var("CODEX_HOME", codex_home.path());
    let mut app = fixture.start_with(
        support::Start::new()
            .os(Os::Windows)
            .idiom(Idiom::Desktop)
            .light()
            .viewport(1280.0, 900.0),
    );
    app.wait_for("id:shell").expect("shell");
    // The declared window opens at 1280x800; `setViewport` resizes the
    // window the app shows, which is what runs these tests at Goal 17's
    // 1280x900.
    app.set_viewport(Size::new(Points(1280.0), Points(900.0)))
        .expect("900px window");
    assert_eq!(
        app.window_state("main")
            .expect("the desktop has the main window")
            .expect("the main window is open")
            .content_bounds
            .size
            .height
            .0,
        900.0,
        "the settings tests run in Goal 17's 900pt window"
    );
    app.press("id:title-settings").expect("open title menu");
    app.press("id:title-menu-settings").expect("open settings");
    app.wait_for("id:settings-page").expect("settings page");
    app.settle();
    app
}

fn make_settings_file_unwritable(config: &std::path::Path) {
    std::fs::create_dir(config.join("settings.toml")).expect("block settings file");
}

fn settings_fixture() -> (support::AppFixture, tempfile::TempDir) {
    let fixture = support::AppFixture::new();
    let codex_home = tempfile::tempdir().expect("Codex home");
    (fixture, codex_home)
}

const EDITOR: &str = "label:Markdown source";

/// The app on the fixture's config tree; `manual_clock` puts its Undo holds
/// under the test's control.
fn start(fixture: &support::AppFixture, manual_clock: bool) -> Headless {
    let codex_home = fixture.config().join("codex-home");
    std::fs::create_dir_all(&codex_home).expect("Codex home");
    fixture.remove_var("OPENAI_API_KEY");
    fixture.set_var("CODEX_HOME", &codex_home);
    let mut start = support::Start::new()
        .os(Os::Windows)
        .idiom(Idiom::Desktop)
        .light()
        .viewport(1280.0, 900.0);
    if manual_clock {
        start = start.manual_clock();
    }
    let mut app = fixture.start_with(start);
    app.wait_for("id:shell").expect("shell");
    app
}

fn persisted(fixture: &support::AppFixture) -> mt_core::settings::SettingsData {
    mt_core::settings::SettingsData::load_from(&fixture.config().join("settings.toml"))
}

fn openai_target(base_url: &str) -> String {
    EndpointIdentity::parse(Provider::OpenAiChat, Some(base_url))
        .expect("the endpoint parses")
        .credential_target()
        .to_string()
}

fn set_base_url(app: &mut Headless, url: &str) {
    app.clear("id:settings-base-url")
        .expect("clear the base URL");
    app.type_text("id:settings-base-url", url)
        .expect("type the base URL");
    app.type_text("id:settings-model", "")
        .expect("blur the base URL");
}

fn node_bounds(app: &Headless, id: &str) -> nsh_core::geometry::Bounds<Points> {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("`{id}` on screen"))
        .bounds
}

fn text_bounds(app: &Headless, content: &str) -> nsh_core::geometry::Bounds<Points> {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == content)
        })
        .unwrap_or_else(|| panic!("`{content}` on screen"))
        .bounds
}

fn y_of(app: &Headless, id: &str) -> f32 {
    node_bounds(app, id).origin.y.0
}

/// No string in `value`, and no object key, carries one of `needles`.
fn assert_no_string_contains(value: &serde_json::Value, needles: &[&str]) {
    match value {
        serde_json::Value::String(text) => {
            for needle in needles {
                assert!(
                    !text.contains(needle),
                    "a JSON string carries {needle:?}: {text:?}"
                );
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                assert_no_string_contains(item, needles);
            }
        }
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                for needle in needles {
                    assert!(
                        !key.contains(needle),
                        "a JSON key carries {needle:?}: {key:?}"
                    );
                }
                assert_no_string_contains(item, needles);
            }
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

#[path = "settings/layout_and_save.rs"]
mod layout_and_save;
#[path = "settings/usage_and_locale.rs"]
mod usage_and_locale;
