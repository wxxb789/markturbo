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

#[test]
fn settings_actions_end_at_the_field_column() {
    let (fixture, codex_home) = settings_fixture();
    let app = start_settings(&fixture, &codex_home);
    let field = node(&app, "settings-model").bounds;
    let close = node(&app, "settings-close").bounds;
    let field_right = field.origin.x.0 + field.size.width.0;
    let action_right = close.origin.x.0 + close.size.width.0;
    assert!(
        (action_right - field_right).abs() <= 0.5,
        "the header action ends at field column x={field_right}: close={close:?}, field={field:?}"
    );
    assert!(
        !app.screen()
            .matches("id:settings-save")
            .expect("valid settings-save selector"),
        "auto-save leaves no Save control in the header"
    );
}

#[test]
fn settings_sections_stack_and_the_key_follows_its_status() {
    let (fixture, codex_home) = settings_fixture();
    let app = start_settings(&fixture, &codex_home);
    let section_bounds = |id: &str| node(&app, id).bounds;
    for (above, below) in [
        ("settings-provider", "settings-model"),
        ("settings-model", "api-key"),
        ("api-key", "settings-target-language"),
        ("settings-target-language", "settings-language"),
        ("settings-language", "settings-theme"),
        ("settings-theme", "settings-cjk-font"),
        ("settings-cjk-font", "usage-counters"),
    ] {
        let above = section_bounds(above);
        let below = section_bounds(below);
        assert!(
            below.origin.y.0 >= above.origin.y.0 + above.size.height.0 - 0.5,
            "`{below:?}` overlaps `{above:?}`"
        );
    }
    let status = section_bounds("settings-credential-status");
    let key = section_bounds("api-key");
    assert!(
        key.origin.y.0 >= status.origin.y.0 + status.size.height.0 - 0.5,
        "the API key row follows the credential status: status={status:?}, key={key:?}"
    );
}

#[test]
fn the_usage_disclosure_wraps_to_its_full_text() {
    let (fixture, codex_home) = settings_fixture();
    let app = start_settings(&fixture, &codex_home);
    let expected = mt_app::i18n::t(
        mt_core::settings::Language::English,
        mt_app::i18n::Key::UsageDisclosure,
    );
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == expected)
        })
        .expect("the usage disclosure's text");
    assert!(
        node.bounds.size.height.0 > mt_app::ui::tokens::TYPE_UI_LINE,
        "the usage disclosure wraps instead of clipping to one line: {:?}",
        node.bounds
    );
}

#[test]
fn the_unconfigured_credential_hint_wraps_at_a_640pt_window() {
    let (fixture, codex_home) = settings_fixture();
    let mut app = start_settings(&fixture, &codex_home);
    app.set_viewport(Size::new(Points(640.0), Points(900.0)))
        .expect("640pt window");
    app.settle();
    let expected = mt_app::i18n::t(
        mt_core::settings::Language::English,
        mt_app::i18n::Key::ChooseProviderForCredential,
    );
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == expected)
        })
        .expect("the Unconfigured credential hint");
    assert!(
        node.bounds.size.height.0 >= 2.0 * mt_app::ui::tokens::TYPE_UI_LINE,
        "the hint lays out at least two lines at 640pt: {:?}",
        node.bounds
    );
    assert!(app.screen().shows(expected), "the full hint is present");
}

#[test]
fn selected_theme_uses_an_ink_two_pixel_underline() {
    let (fixture, codex_home) = settings_fixture();
    let app = start_settings(&fixture, &codex_home);
    let selected = app
        .screen()
        .accessibility_state("id:settings-theme-system")
        .expect("theme selection state");
    assert!(selected.selected, "System is the selected theme");
    let style = app
        .screen()
        .span_style("id:settings-theme-system >> text:/^System$/")
        .expect("selected theme text");
    assert_eq!(style.color, mt_app::ui::tokens::LIGHT.ink);
    assert!(style.decoration.underline, "selected theme is underlined");
    assert_eq!(style.decoration_thickness, Some(Points(2.0)));
    assert_eq!(style.decoration_color, Some(mt_app::ui::tokens::LIGHT.ink));
}

#[test]
fn the_last_settings_section_is_reachable_by_scrolling() {
    let (fixture, codex_home) = settings_fixture();
    let mut app = start_settings(&fixture, &codex_home);
    let scroll = node(&app, "settings-scroll");
    let content_height = scroll.scroll.unwrap().content_size.unwrap().height.0;
    assert!(
        content_height > scroll.bounds.size.height.0,
        "settings content {content_height}px exceeds the {}px viewport",
        scroll.bounds.size.height.0
    );
    let usage_before = node(&app, "usage-counters").bounds;
    let scroll_bottom = scroll.bounds.origin.y.0 + scroll.bounds.size.height.0;
    let usage_before_bottom = usage_before.origin.y.0 + usage_before.size.height.0;
    assert!(
        usage_before_bottom > scroll_bottom + 0.5,
        "the last section initially extends below the viewport: usage={usage_before:?}, scroll={:?}",
        scroll.bounds
    );
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll settings to the last section");
    app.settle();
    let scroll = node(&app, "settings-scroll").bounds;
    let usage = node(&app, "usage-counters").bounds;
    let usage_bottom = usage.origin.y.0 + usage.size.height.0;
    let scroll_bottom = scroll.origin.y.0 + scroll.size.height.0;
    assert!(
        usage.origin.y.0 < usage_before.origin.y.0,
        "scrolling moves the last section into view: before={usage_before:?}, after={usage:?}"
    );
    assert!(
        usage.origin.y.0 >= scroll.origin.y.0 - 0.5 && usage_bottom <= scroll_bottom + 0.5,
        "last section is fully reachable inside the scroll viewport: usage={usage:?}, scroll={scroll:?}"
    );
}

#[test]
fn settings_notice_info_uses_neutral_ink() {
    let (fixture, codex_home) = settings_fixture();
    let mut app = start_settings(&fixture, &codex_home);
    app.press("text:OpenAI Chat Completions")
        .expect("configure a wire format");
    app.wait_for("text:No credential stored")
        .expect("configured status");
    app.press("id:settings-credential-session")
        .expect("empty credential reports an info notice");
    let info = "text:Enter a credential first.";
    app.wait_for(info).expect("info notice");
    assert_eq!(
        app.screen().span_style(info).expect("info notice").color,
        mt_app::ui::tokens::LIGHT.ink_rest
    );
}

#[test]
fn settings_notice_errors_use_danger_ink() {
    let (fixture, codex_home) = settings_fixture();
    let mut app = start_settings(&fixture, &codex_home);
    make_settings_file_unwritable(fixture.config());
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to usage settings");
    app.settle();
    app.press("id:usage-on")
        .expect("enable consent against the unwritable settings file");
    let error = "text:Could not save the preference. Recording is off for this session; try again before restarting.";
    app.wait_for(error)
        .expect("settings notice reports the persistence failure");
    assert_eq!(
        app.screen().span_style(error).expect("error notice").color,
        mt_app::ui::tokens::LIGHT.danger
    );
}

#[test]
fn settings_save_failure_uses_danger_status_on_the_settings_surface() {
    let (fixture, codex_home) = settings_fixture();
    let mut app = start_settings(&fixture, &codex_home);
    make_settings_file_unwritable(fixture.config());
    app.press("id:settings-theme-light")
        .expect("auto-save a theme choice against the unwritable settings file");
    let error = "id:status >> text:Could not save settings. Check that the settings file is writable, then try again.";
    app.wait_for(error)
        .expect("settings save failure on its surface");
    assert_eq!(
        app.screen()
            .span_style(error)
            .expect("settings status")
            .color,
        mt_app::ui::tokens::LIGHT.danger
    );
    let page = node(&app, "settings-page").bounds;
    let status = node(&app, "status").bounds;
    assert!(
        status.origin.y.0 >= page.origin.y.0 - 0.5
            && status.origin.y.0 + status.size.height.0
                <= page.origin.y.0 + page.size.height.0 + 0.5,
        "status remains beside Settings: page={page:?}, status={status:?}"
    );
}

#[test]
fn closing_settings_shows_the_save_receipt_in_the_editor() {
    let (fixture, codex_home) = settings_fixture();
    let mut app = start_settings(&fixture, &codex_home);
    app.press("id:settings-close").expect("save and close");
    app.wait_for("id:column >> id:status >> text:Settings saved.")
        .expect("Close shows the receipt in the returning editor column");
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

#[test]
fn escape_closes_settings_and_the_editor_takes_typing_again() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    app.set_viewport(Size::new(Points(2400.0), Points(1200.0)))
        .expect("a viewport tall enough for both status lines");
    app.press("id:welcome-new-file").expect("new document");
    app.wait_for(EDITOR).expect("the source editor");
    support::open_settings(&mut app);

    app.press_key("escape").expect("escape");
    app.wait_for_gone("id:settings-page", Duration::from_secs(5))
        .expect("Settings closes on Escape");
    app.wait_for(EDITOR).expect("the editor is back");
    app.settle();
    app.press_key("z")
        .expect("a character goes to the focused editor");
    app.wait_for("id:source-editor >> text:/^z$/")
        .expect("the character landed in the editor");
}

#[test]
fn escape_closes_the_title_menu_before_settings() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.press("id:title-settings").expect("open the title menu");
    app.wait_for("id:title-menu")
        .expect("the menu is disclosed");

    app.press_key("escape").expect("first Escape");
    app.wait_for_gone("id:title-menu", Duration::from_secs(5))
        .expect("the title menu closes first");
    assert!(
        app.screen()
            .matches("id:settings-page")
            .expect("valid settings-page selector"),
        "the first Escape closed Settings under the menu"
    );

    app.press_key("escape").expect("second Escape");
    app.wait_for_gone("id:settings-page", Duration::from_secs(5))
        .expect("the second Escape closes Settings");
}

#[test]
fn the_shortcut_toggles_settings() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    app.press_key("mod+,")
        .expect("open Settings with the shortcut");
    app.wait_for("id:settings-page").expect("Settings opens");
    app.press_key("mod+,")
        .expect("close Settings with the shortcut");
    app.wait_for_gone("id:settings-page", Duration::from_secs(5))
        .expect("Settings closes with the shortcut");
}

#[test]
fn settings_auto_save_without_the_save_control() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    assert!(
        !app.screen()
            .matches("id:settings-save")
            .expect("valid settings-save selector"),
        "auto-save leaves no Save control"
    );

    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    app.wait_for("text:No credential stored")
        .expect("configured status");
    assert!(
        !app.screen().shows("Settings saved."),
        "the choice press persisted without a receipt"
    );
    assert_eq!(
        persisted(&fixture).model_provider,
        "openai-chat",
        "the choice press persisted the wire format"
    );

    app.clear("id:settings-base-url").expect("clear the field");
    app.type_text("id:settings-base-url", "http://127.0.0.1:8000/v1")
        .expect("type a loopback URL");
    app.type_text("id:settings-model", "")
        .expect("blur the base URL");
    assert_eq!(
        persisted(&fixture).model_base_url,
        "http://127.0.0.1:8000/v1",
        "the blur saved the valid base URL"
    );
}

#[test]
fn an_invalid_base_url_keeps_the_last_valid_value_saved() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    app.wait_for("text:No credential stored")
        .expect("configured status");

    app.clear("id:settings-base-url").expect("clear the field");
    app.type_text("id:settings-base-url", "http://127.0.0.1:8000/v1")
        .expect("type a loopback URL");
    app.type_text("id:settings-model", "")
        .expect("blur the base URL");

    app.clear("id:settings-base-url").expect("clear the field");
    app.type_text("id:settings-base-url", "http://example.com/v1")
        .expect("type an invalid remote HTTP URL");
    app.type_text("id:settings-model", "")
        .expect("blur the invalid base URL");
    app.wait_for(
        "text:HTTPS is required for remote hosts. For a local server on this machine, use a numeric loopback address such as http://127.0.0.1:11434/v1.",
    )
    .expect("the inline error");
    assert_eq!(
        app.screen()
            .input_text("id:settings-base-url")
            .expect("read the field")
            .unwrap_or_default(),
        "http://example.com/v1",
        "the field keeps the invalid edit for correction"
    );
    assert_eq!(
        persisted(&fixture).model_base_url,
        "http://127.0.0.1:8000/v1",
        "the invalid edit never replaced the last valid value on disk"
    );
}

#[test]
fn an_endpoint_switch_during_a_credential_hold_leaves_the_other_key_alone() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    set_base_url(&mut app, "http://127.0.0.1:11441/v1");
    app.type_text("id:api-key", "synthetic-key-a")
        .expect("type a key");
    app.press("text:Store securely").expect("store key a");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("a is stored");

    set_base_url(&mut app, "http://127.0.0.1:11442/v1");
    app.type_text("id:api-key", "synthetic-key-b")
        .expect("type another key");
    app.press("text:Store securely").expect("store key b");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("b is stored");

    let (target_a, target_b) = (
        openai_target("http://127.0.0.1:11441/v1"),
        openai_target("http://127.0.0.1:11442/v1"),
    );
    assert_eq!(
        mt_app::test_vault::stored(&target_a).as_deref(),
        Some("synthetic-key-a")
    );
    assert_eq!(
        mt_app::test_vault::stored(&target_b).as_deref(),
        Some("synthetic-key-b")
    );

    app.press("text:Remove").expect("start b's credential hold");
    app.wait_for("text:No credential stored")
        .expect("b reads as removed during the hold");
    assert_eq!(
        mt_app::test_vault::stored(&target_b).as_deref(),
        Some("synthetic-key-b"),
        "the hold still keeps b's captured credential"
    );

    set_base_url(&mut app, "http://127.0.0.1:11441/v1");
    app.wait_for_within(
        "text:Credential stored securely for this endpoint",
        Duration::from_secs(1),
    )
    .expect("a still reads as stored while b's removal is pending");
    assert_eq!(
        mt_app::test_vault::stored(&target_b).as_deref(),
        Some("synthetic-key-b"),
        "b's hold was still open while a was read"
    );

    support::wait_for_marker(
        &mut app,
        "the credential hold to commit at its deadline",
        Duration::from_secs(20),
        |_| mt_app::test_vault::stored(&target_b).is_none(),
    );
    assert_eq!(
        mt_app::test_vault::stored(&target_a).as_deref(),
        Some("synthetic-key-a"),
        "the commit touched the endpoint that was on screen now"
    );
    assert_eq!(
        mt_app::test_vault::stored(&target_b),
        None,
        "the captured endpoint's credential never committed"
    );
}

#[test]
fn a_second_tier_two_action_commits_the_first_at_once() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    set_base_url(&mut app, "http://127.0.0.1:11443/v1");
    app.type_text("id:api-key", "synthetic-key-two")
        .expect("type a key");
    app.press("text:Store securely").expect("store the key");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("the key is stored");
    let target = openai_target("http://127.0.0.1:11443/v1");
    assert_eq!(
        mt_app::test_vault::stored(&target).as_deref(),
        Some("synthetic-key-two")
    );

    app.press("text:Remove").expect("start the first hold");
    app.wait_for("text:No credential stored")
        .expect("the removal is shown at once");
    assert_eq!(
        mt_app::test_vault::stored(&target).as_deref(),
        Some("synthetic-key-two"),
        "the first hold keeps its captured credential"
    );

    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to the usage counters");
    app.settle();
    app.press("id:usage-clear")
        .expect("start the second Tier 2 action");
    assert_eq!(
        mt_app::test_vault::stored(&target),
        None,
        "the newer Tier 2 action did not commit the older one at once"
    );

    app.press("id:status-undo").expect("undo the counts clear");
    assert_eq!(
        mt_app::test_vault::stored(&target),
        None,
        "the older action's Undo survived the newer one"
    );
}

#[test]
fn leaving_settings_keeps_the_credential_hold_running() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    set_base_url(&mut app, "http://127.0.0.1:11444/v1");
    app.type_text("id:api-key", "synthetic-key-three")
        .expect("type a key");
    app.press("text:Store securely").expect("store the key");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("the key is stored");
    let target = openai_target("http://127.0.0.1:11444/v1");

    app.press("text:Remove").expect("start the hold");
    app.wait_for("text:No credential stored")
        .expect("the removal is shown at once");

    app.press("id:settings-close").expect("leave settings");
    app.wait_for_gone("id:settings-page", Duration::from_secs(5))
        .expect("settings closed");
    assert_eq!(
        mt_app::test_vault::stored(&target).as_deref(),
        Some("synthetic-key-three"),
        "leaving settings committed the hold"
    );
    app.wait_for_within("id:status-undo", Duration::from_secs(1))
        .expect("the editor status line carries the pending Undo");

    support::wait_for_marker(
        &mut app,
        "the credential hold to commit at its deadline",
        Duration::from_secs(20),
        |_| mt_app::test_vault::stored(&target).is_none(),
    );
    assert_eq!(
        mt_app::test_vault::stored(&target),
        None,
        "the hold never committed at its deadline"
    );
}

#[test]
fn typing_alone_does_not_save_but_blur_does() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    let before = persisted(&fixture);

    app.clear("id:settings-base-url").expect("clear the field");
    app.type_text("id:settings-base-url", "http://127.0.0.1:11445/v1")
        .expect("type a URL");
    assert_eq!(
        persisted(&fixture).model_base_url,
        before.model_base_url,
        "typing alone saved the base URL"
    );

    app.type_text("id:settings-model", "")
        .expect("blur the base URL");
    assert_eq!(
        persisted(&fixture).model_base_url,
        "http://127.0.0.1:11445/v1",
        "the blur saved the base URL"
    );
}

#[test]
fn a_valid_model_saves_while_the_base_url_is_invalid() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    set_base_url(&mut app, "http://127.0.0.1:11446/v1");
    let valid = persisted(&fixture).model_base_url;
    assert_eq!(valid, "http://127.0.0.1:11446/v1");

    app.clear("id:settings-base-url").expect("clear the field");
    app.type_text("id:settings-base-url", "http://example.com/v1")
        .expect("type an invalid URL");
    app.clear("id:settings-model")
        .expect("clear the model field");
    app.type_text("id:settings-model", "valid-model")
        .expect("type a valid model");
    app.type_text("id:settings-target-language", "")
        .expect("blur the model");

    let saved = persisted(&fixture);
    assert_eq!(
        saved.model_name, "valid-model",
        "the valid model was blocked by the invalid base URL"
    );
    assert_eq!(
        saved.model_base_url, valid,
        "the invalid base URL replaced the last valid value on disk"
    );
}

#[test]
fn the_page_renders_the_wire_format_and_model_help() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.wait_for("text:Wire format")
        .expect("the provider row is renamed");
    app.wait_for("text:/Selects the API protocol/")
        .expect("the wire-format help");
    app.wait_for(
        "text:/Leave empty to use MARKTURBO_MODEL, then MARKTURBO_TRANSLATE_MODEL, then the wire format's default model/"
    )
    .expect("the model help");
}

#[test]
fn an_invalid_base_url_stays_out_of_settings_when_usage_is_toggled() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    set_base_url(&mut app, "http://127.0.0.1:11448/v1");
    assert_eq!(
        persisted(&fixture).model_base_url,
        "http://127.0.0.1:11448/v1"
    );

    app.clear("id:settings-base-url")
        .expect("clear the base URL");
    app.type_text("id:settings-base-url", "https://user:secret@example.com/v1")
        .expect("type a URL carrying userinfo");
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to the usage counters");
    app.settle();
    app.press("id:usage-on").expect("toggle the usage counters");
    app.wait_for("text:Usage-counter preference saved.")
        .expect("the consent persisted");

    assert_eq!(
        persisted(&fixture).model_base_url,
        "http://127.0.0.1:11448/v1",
        "the usage toggle saved the invalid base URL"
    );
    let settings =
        std::fs::read_to_string(fixture.config().join("settings.toml")).expect("the settings file");
    assert!(
        !settings.contains("secret"),
        "the invalid URL's userinfo reached the settings file"
    );
    assert_eq!(
        app.screen()
            .input_text("id:settings-base-url")
            .expect("read the field")
            .unwrap_or_default(),
        "https://user:secret@example.com/v1",
        "the usage toggle replaced the edit on screen"
    );
    app.wait_for("text:The endpoint URL cannot contain user information.")
        .expect("the usage toggle cleared the validation error");
}

#[test]
fn a_rejected_base_url_cannot_reach_disk_after_settings_closes() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    app.press("id:welcome-new-file").expect("new document");
    app.wait_for(EDITOR).expect("the source editor");
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    set_base_url(&mut app, "http://127.0.0.1:11451/v1");

    app.clear("id:settings-base-url").expect("clear the field");
    app.type_text(
        "id:settings-base-url",
        "https://user:secret@example.invalid:bad",
    )
    .expect("type a rejected URL");
    app.press("id:settings-close").expect("close settings");
    app.wait_for_gone("id:settings-page", Duration::from_secs(5))
        .expect("settings closed");

    app.press("id:title-view").expect("choose Split");
    app.press("id:title-view").expect("choose Preview");
    app.wait_for("id:preview-column")
        .expect("the preview pane is current");

    let settings =
        std::fs::read_to_string(fixture.config().join("settings.toml")).expect("the settings file");
    assert!(
        !settings.contains("user") && !settings.contains("secret"),
        "a rejected URL's userinfo reached the settings file: {settings}"
    );
    assert_eq!(
        persisted(&fixture).model_base_url,
        "http://127.0.0.1:11451/v1",
        "the pane switch replaced the last valid base URL"
    );
}

#[test]
fn a_pending_removal_blocks_the_review_from_using_the_credential() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    app.press("id:welcome-new-file").expect("new document");
    app.wait_for(EDITOR).expect("the source editor");
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    set_base_url(&mut app, "http://127.0.0.1:11449/v1");
    app.type_text("id:api-key", "synthetic-pending-key")
        .expect("type a key");
    app.press("text:Store securely").expect("store the key");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("the key is stored");

    app.press("text:Remove").expect("start the removal hold");
    app.wait_for("text:No credential stored")
        .expect("the removal is shown at once");
    assert_eq!(
        mt_app::test_vault::stored(&openai_target("http://127.0.0.1:11449/v1")).as_deref(),
        Some("synthetic-pending-key"),
        "the hold keeps the vault's copy"
    );

    app.press("id:settings-close").expect("leave settings");
    app.wait_for_gone("id:settings-page", Duration::from_secs(5))
        .expect("settings closed");
    app.press("id:title-review").expect("start a review");
    app.wait_for_within("id:review-unavailable", Duration::from_secs(20))
        .expect("the review says why it cannot run");
    app.wait_for("text:No model set up")
        .expect("the pending credential reads as missing");
    assert!(
        !app.screen().shows("Send for review?"),
        "the pending removal must not arm a credential request"
    );
}

#[test]
fn a_pending_undo_survives_closing_the_review_panel() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, true);
    app.press("id:welcome-new-file").expect("new document");
    app.wait_for(EDITOR).expect("the source editor");
    support::open_settings(&mut app);
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    set_base_url(&mut app, "http://127.0.0.1:11450/v1");
    app.type_text("id:api-key", "synthetic-key-review-undo")
        .expect("type a key");
    app.press("text:Store securely").expect("store the key");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("the key is stored");
    let target = openai_target("http://127.0.0.1:11450/v1");

    app.press("text:Remove").expect("start the removal hold");
    app.wait_for("text:No credential stored")
        .expect("the removal is shown at once");
    app.press("id:settings-close").expect("leave settings");
    app.wait_for_gone("id:settings-page", Duration::from_secs(5))
        .expect("settings closed");

    app.press("id:title-review").expect("start a review");
    app.wait_for_within("id:review-unavailable", Duration::from_secs(20))
        .expect("the review says why it cannot run");
    app.wait_for("text:No model set up")
        .expect("the pending credential reads as missing");
    app.wait_for_within("id:status-undo", Duration::from_secs(1))
        .expect("the review status line carries the pending Undo");

    app.press("id:review-close").expect("close the review");
    app.wait_for_gone("id:review-unavailable", Duration::from_secs(5))
        .expect("the review field closes");
    app.wait_for_within("id:status-undo", Duration::from_secs(1))
        .expect("the editor status line carries the pending Undo");

    app.press("id:status-undo").expect("undo the removal");
    app.run_for(Duration::from_millis(
        mt_app::ui::motion::UNDO_HOLD_MS + 500,
    ))
    .expect("the hold would have elapsed");
    assert_eq!(
        mt_app::test_vault::stored(&target).as_deref(),
        Some("synthetic-key-review-undo"),
        "the undone removal committed after Review closed"
    );
}

#[test]
fn credential_actions_wait_for_a_configured_endpoint() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.wait_for(
        "text:Choose a wire format above (not Best available) to configure its credential.",
    )
    .expect("unconfigured status");
    app.wait_for("text:Use for session")
        .expect("the session control exists");
    app.wait_for("text:Store securely")
        .expect("the store control exists");
    assert!(
        app.press("text:Use for session").is_err(),
        "the session action is disabled while unconfigured"
    );
    assert!(
        app.press("text:Store securely").is_err(),
        "the store action is disabled while unconfigured"
    );

    app.press("text:OpenAI Chat Completions")
        .expect("configure a wire format");
    app.wait_for("text:No credential stored")
        .expect("configured status");
    app.press("text:Use for session")
        .expect("the session action is enabled");
    app.wait_for("text:Enter a credential first.")
        .expect("the enabled action ran");
}

#[test]
fn the_usage_row_carries_its_accessible_label() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to usage settings");
    app.settle();
    assert!(
        app.screen()
            .matches("role:radiogroup[Local usage counters]")
            .expect("valid radiogroup selector"),
        "the usage toggle keeps its accessible label"
    );
    app.wait_for("text:Show details")
        .expect("the closed toggle label");
}

#[test]
fn clearing_a_corrupt_usage_file_deletes_it_at_once() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    let store = fixture.config().join("data").join("usage.json");
    std::fs::create_dir_all(store.parent().expect("the data directory"))
        .expect("the data directory");
    std::fs::write(&store, "PRIVATE-INPUT").expect("a corrupt store");
    support::open_settings(&mut app);
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to the usage counters");
    app.settle();
    app.press("id:usage-clear")
        .expect("clear the corrupt store");
    app.wait_for(
        "text:Local counts deleted. Recording preference and exported copies are unchanged.",
    )
    .expect("clear confirmation");
    assert!(!store.exists(), "the corrupt store was not deleted");
    app.wait_for("id:status-undo").expect("the Undo");
    app.press("id:status-undo").expect("undo the empty clear");
    assert!(!store.exists(), "Undo resurrected the corrupt file");
}

#[test]
fn a_failed_undo_keeps_the_counts_for_a_retry() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, true);
    let store = fixture.config().join("data").join("usage.json");
    let day = mt_core::usage::day_bucket(std::time::SystemTime::now());
    std::fs::create_dir_all(store.parent().expect("the data directory"))
        .expect("the data directory");
    std::fs::write(
        &store,
        format!(
            r#"{{"schema_version":1,"days":{{"{day}":{{"events":{{"artifact_opened":1}},"review_started":{{}},"review_durations":{{}},"accepted_hunks":0,"rejected_hunks":0}}}}}}"#
        ),
    )
    .expect("a seeded store");

    support::open_settings(&mut app);
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to the usage counters");
    app.settle();
    app.press("id:usage-clear").expect("clear the counts");
    app.wait_for(
        "text:Local counts deleted. Recording preference and exported copies are unchanged.",
    )
    .expect("clear confirmation");
    assert!(!store.exists(), "the clear left the store behind");

    // A directory at the store path makes every read of the store fail, so
    // the Undo's restore fails. It stands in for a held write lock.
    std::fs::create_dir(&store).expect("a decoy store");
    app.press("id:status-undo").expect("run the failing Undo");
    app.settle();
    assert!(
        !app.screen().shows("Undone."),
        "a failed restore still reported success"
    );
    app.wait_for(
        "text:Local usage counts could not be read or written. Editing and Review remain available.",
    )
    .expect("the failure notice");
    app.wait_for("id:status-undo")
        .expect("the failed Undo stayed live for a retry");

    std::fs::remove_dir(&store).expect("clear the decoy");
    app.press("id:status-undo").expect("retry the Undo");
    app.wait_for("text:Undone.").expect("the retry succeeded");
    assert!(
        !app.screen().shows(
            "Local usage counts could not be read or written. Editing and Review remain available."
        ),
        "the retry left the failure notice up after restoring the counts"
    );
    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&store).expect("the restored store"))
            .expect("valid JSON");
    let day_key = day.to_string();
    assert_eq!(
        json["days"][&day_key]["events"]["artifact_opened"], 1,
        "the retry did not restore the captured counts"
    );
}

#[test]
fn a_language_switch_clears_the_english_settings_notice() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    support::open_settings(&mut app);
    app.press("id:usage-on").expect("enable the usage counters");
    app.wait_for("text:Usage-counter preference saved.")
        .expect("the English notice");
    app.press("id:settings-language-chinese")
        .expect("switch the language");
    app.wait_for("text:界面语言").expect("the Chinese page");
    assert!(
        !app.shows("Usage-counter preference saved."),
        "the stale English notice survived the switch: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_language_switch_renames_a_live_undo() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    app.set_viewport(Size::new(Points(1400.0), Points(900.0)))
        .expect("the walk's viewport");
    support::open_settings(&mut app);
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to the usage counters");
    app.settle();
    app.press("id:usage-on").expect("enable the counters");
    app.press("id:usage-clear").expect("clear the counts");
    app.wait_for("id:settings-page >> id:status-undo")
        .expect("the Undo");
    app.scroll("id:settings-scroll", Points(-2_000.0))
        .expect("back to the language row");
    app.settle();

    app.press("id:settings-language-chinese")
        .expect("switch the language");
    app.wait_for("text:界面语言").expect("the Chinese page");
    app.wait_for("id:settings-page >> text:撤销清除计数")
        .expect("the Undo names its action in the new language");
    app.wait_for("text:已删除本地计数。记录偏好和已导出的副本不变。")
        .expect("the Undo's own result follows the language");
    assert!(
        !app.shows("Local counts deleted. Recording preference and exported copies are unchanged."),
        "the English result survived the switch: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.shows("设置已保存。") && !app.shows("Settings saved."),
        "the save notice replaced the live Undo's message: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        app.screen().count("id:status-action").expect("selector"),
        1,
        "the Undo stayed on exactly one status line"
    );
    app.press("id:status-action").expect("the Undo still works");
    app.wait_for_gone("id:status-action", Duration::from_secs(5))
        .expect("the Undo is spent");
}

#[test]
fn a_theme_switch_during_a_live_undo_shows_the_saves_own_text() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, true);
    app.set_viewport(Size::new(Points(1400.0), Points(900.0)))
        .expect("the walk's viewport");
    support::open_settings(&mut app);
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to the usage counters");
    app.settle();
    app.press("id:usage-on").expect("enable the counters");
    app.press("id:usage-clear").expect("clear the counts");
    app.wait_for("id:settings-page >> id:status-undo")
        .expect("the Undo");
    app.scroll("id:settings-scroll", Points(-10_000.0))
        .expect("back to the theme and language rows");
    app.settle();

    app.press("id:settings-theme-dark")
        .expect("switch the theme while the Undo is live");
    app.wait_for("text:Settings saved.")
        .expect("the save shows its own text");
    app.wait_for("id:settings-page >> text:Undo clear counts")
        .expect("the Undo names its action");

    app.press("id:settings-language-chinese")
        .expect("switch the language");
    app.wait_for("text:界面语言").expect("the Chinese page");
    app.wait_for("id:settings-page >> text:撤销清除计数")
        .expect("the Undo label in the new language");
    app.wait_for("text:Settings saved.")
        .expect("the newest message keeps its own text");
    assert_eq!(
        app.screen().count("id:status-action").expect("selector"),
        1,
        "the Undo stayed on exactly one status line"
    );
}

#[test]
fn a_slow_folder_shows_beside_the_named_undo() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, true);
    let slow = tempfile::tempdir().expect("slow workspace");
    let release = fixture.config().join("release-slow-scan");
    std::fs::write(slow.path().join("slow.md"), "# Slow\n").expect("slow file");
    let day = mt_core::usage::day_bucket(std::time::SystemTime::now());
    let store = fixture.config().join("data").join("usage.json");
    std::fs::create_dir_all(store.parent().expect("the data directory"))
        .expect("the data directory");
    std::fs::write(
        &store,
        format!(
            r#"{{"schema_version":1,"days":{{"{day}":{{"events":{{"artifact_opened":1}},"review_started":{{}},"review_durations":{{}},"accepted_hunks":0,"rejected_hunks":0}}}}}}"#
        ),
    )
    .expect("a seeded store");

    app.set_viewport(Size::new(Points(1400.0), Points(900.0)))
        .expect("the walk's viewport");
    support::open_settings(&mut app);
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to the usage counters");
    app.settle();
    app.wait_for(
        "text:Last 180 days: 1 day active · 0 Reviews · 0 revision decisions · 1 total event",
    )
    .expect("the seeded counts");
    app.press("id:usage-clear").expect("clear the counts");
    app.wait_for("id:settings-page >> id:status-action")
        .expect("the Undo");

    // The scan parks until the test releases it, so the open's notice owns
    // the line while the Undo is live.
    mt_app::test_vault::gate_read(slow.path(), &release);
    app.on_pick_paths(vec![slow.path().to_path_buf()])
        .expect("answer the folder picker");
    app.press("id:title-settings").expect("open the title menu");
    app.press("id:title-menu-open-folder")
        .expect("open the slow folder");
    app.wait_for("text:Opening folder…")
        .expect("the slow open announces itself");

    app.scroll("id:settings-scroll", Points(-10_000.0))
        .expect("back to the language row");
    app.settle();
    app.press("id:settings-language-chinese")
        .expect("switch the language");
    app.wait_for("text:界面语言").expect("the Chinese page");
    app.wait_for("id:settings-page >> text:撤销清除计数")
        .expect("the Undo names its action in the new language");
    assert!(
        app.screen()
            .matches("role:button[撤销清除计数]")
            .expect("the role selector"),
        "the Undo's accessible label follows the language"
    );
    app.wait_for("text:Opening folder…")
        .expect("the folder progress keeps its own text");
    assert_eq!(
        app.screen().count("id:status-action").expect("selector"),
        1,
        "the Undo stayed on exactly one status line"
    );

    std::fs::write(&release, "go").expect("release the slow scan");
    app.press("id:status-action").expect("undo the clear");
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("back to the usage counters");
    app.settle();
    app.wait_for("text:近 180 天：活跃 1 天 · 完成审查 0 次 · 修订决定 0 次 · 共 1 条记录")
        .expect("the Undo restores the captured counts");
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

#[test]
fn a_language_switch_keeps_the_settings_scroll_offset() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    app.set_viewport(Size::new(Points(1400.0), Points(900.0)))
        .expect("the walk's viewport");
    support::open_settings(&mut app);
    app.settle();
    let before = y_of(&app, "usage-counters");
    app.scroll("id:settings-scroll", Points(200.0))
        .expect("scroll down the page");
    app.settle();
    let scrolled = y_of(&app, "usage-counters");
    assert!(
        before - scrolled > 150.0,
        "the scroll did not move the page: {before} -> {scrolled}"
    );

    app.press("id:settings-language-chinese")
        .expect("switch the language");
    app.wait_for("text:界面语言").expect("the Chinese page");
    app.settle();
    let after = y_of(&app, "usage-counters");
    assert!(
        (after - scrolled).abs() < 80.0,
        "the language switch reset the scroll offset: {scrolled} -> {after}"
    );
}

#[test]
fn the_settings_status_line_clears_the_usage_actions() {
    let fixture = support::AppFixture::new();
    let mut app = start(&fixture, false);
    app.set_viewport(Size::new(Points(1400.0), Points(900.0)))
        .expect("the walk's viewport");
    support::open_settings(&mut app);
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll the usage actions into view");
    app.settle();

    fn node(app: &Headless, id: &str) -> nsh_core::geometry::Bounds<Points> {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("`{id}` on screen"))
            .bounds
    }
    fn actions_bottom(app: &Headless) -> f32 {
        ["usage-inspect", "usage-export", "usage-clear"]
            .iter()
            .map(|id| {
                let bounds = node(app, id);
                bounds.origin.y.0 + bounds.size.height.0
            })
            .fold(0.0_f32, f32::max)
    }
    let status = node(&app, "status");
    assert!(
        actions_bottom(&app) <= status.origin.y.0 + 0.5,
        "the status line overlaps the usage actions: actions end at {}, status starts at {}",
        actions_bottom(&app),
        status.origin.y.0
    );

    // Toggling the counters from the walk's bottom scroll posts the notice
    // without a scroll: the actions stay clear of it and of the status
    // line, and the first press lands.
    app.press("id:usage-on").expect("enable the counters");
    app.wait_for("text:Usage-counter preference saved.")
        .expect("the notice");
    app.settle();
    let bottom = actions_bottom(&app);
    let notice = node(&app, "settings-notice");
    assert!(
        bottom <= notice.origin.y.0 + 0.5,
        "the notice overlaps the usage actions: actions end at {bottom}, notice starts at {}",
        notice.origin.y.0
    );
    let status = node(&app, "status");
    assert!(
        bottom <= status.origin.y.0 + 0.5,
        "the status line overlaps the usage actions after the notice: actions end at {bottom}, status starts at {}",
        status.origin.y.0
    );

    app.press_at(
        "id:usage-inspect",
        nsh_core::geometry::Point {
            x: Points(8.0),
            y: Points(6.0),
        },
    )
    .expect("the first press reaches the action");
    app.wait_for("text:Hide details")
        .expect("the first Show details press registered");
}

#[test]
fn a_wrapped_settings_notice_grows_the_notice_line_and_keeps_the_undo_pressable() {
    let fixture = support::AppFixture::new();
    std::fs::create_dir(fixture.config().join("settings.toml"))
        .expect("a settings path that refuses the write");
    let mut app = start(&fixture, false);
    app.set_viewport(Size::new(
        Points(mt_app::ui::tokens::WINDOW_MIN_W),
        Points(mt_app::ui::tokens::WINDOW_MIN_H),
    ))
    .expect("the minimum viewport");
    support::open_settings(&mut app);
    app.scroll("id:settings-scroll", Points(10_000.0))
        .expect("scroll to the usage counters");
    app.settle();
    app.press("id:usage-clear").expect("clear the counts");
    app.wait_for("id:settings-page >> id:status-undo")
        .expect("the Undo");
    app.press("id:usage-on")
        .expect("save a preference that cannot persist");
    let notice = "Could not save the preference. Recording is off for this session; try again before restarting.";
    app.wait_for(&format!("text:{notice}"))
        .expect("the failed-save notice");
    app.settle();

    let text = text_bounds(&app, notice);
    assert!(
        text.size.height.0 >= 2.0 * mt_app::ui::tokens::TYPE_UI_LINE - 0.5,
        "the notice did not wrap at the minimum width: {text:?}"
    );
    let line = node_bounds(&app, "settings-notice");
    assert!(
        line.size.height.0 >= mt_app::ui::tokens::SPACE_3 + text.size.height.0 - 0.5,
        "the notice line did not grow for the wrapped notice: line {line:?}, text {text:?}"
    );
    let status = node_bounds(&app, "status");
    assert!(
        text.origin.y.0 + text.size.height.0 <= status.origin.y.0 + 0.5,
        "the wrapped notice overflows into the status row: notice ends at {}, status starts at {}",
        text.origin.y.0 + text.size.height.0,
        status.origin.y.0
    );

    let undo = node_bounds(&app, "status-undo");
    assert!(
        undo.origin.y.0 >= -0.5
            && undo.origin.y.0 + undo.size.height.0 <= mt_app::ui::tokens::WINDOW_MIN_H + 0.5,
        "the Undo left the minimum window under the wrapped notice: {undo:?}"
    );
    let undo_control = app.screen().id("id:status-undo").expect("the Undo control");
    assert_eq!(
        app.screen()
            .press_target("id:status-action")
            .expect("a valid selector"),
        Some(undo_control),
        "the Undo's own control does not hear the press under the wrapped notice"
    );
    app.press("id:status-undo").expect("press the Undo");
    app.wait_for("text:Undone.").expect("the Undo ran");
}

#[test]
fn language_switch_keeps_the_unsubmitted_credential() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:shell").expect("shell");
    // The settings page lives behind the title row's gear.
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-settings").expect("open settings");
    app.wait_for("id:api-key").expect("credential field");
    app.type_text("id:api-key", "synthetic-key")
        .expect("type credential");

    app.press("id:settings-language-chinese")
        .expect("switch language");
    app.wait_for("text:界面语言").expect("Chinese settings");
    let value = app
        .screen()
        .input_text("id:api-key")
        .expect("read credential field")
        .unwrap_or_default();
    assert_eq!(value, "synthetic-key");
}

#[test]
fn switching_language_relocalizes_the_live_shell() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("text:Open folder\u{2026}")
        .expect("English shell");

    // Settings live behind the glyph's menu: Open it, then the page.
    app.press("id:title-settings")
        .expect("open the glyph's menu");
    app.wait_for("id:title-menu-settings")
        .expect("the Settings row");
    app.press("id:title-menu-settings")
        .expect("open the settings page");
    app.wait_for("id:settings-page").expect("the settings page");
    app.wait_for("text:Settings").expect("English settings");
    app.wait_for("text:Language").expect("the language row");

    // The choice's test id sits on the wrapper; the press goes to the
    // button's own label inside it.
    app.press("label:简体中文").expect("switch language");
    app.wait_for("text:界面语言").expect("Chinese settings");
    app.wait_for("text:设置").expect("Chinese heading");
    assert!(!app.shows("Language"), "English settings copy remained");

    // The room behind the page is Chinese too, as soon as it is back.
    // The header's Close control: `关闭` is also the usage toggle's Off
    // choice, so the header scopes the control.
    app.press("id:settings-header >> label:关闭")
        .expect("close the settings page");
    app.wait_for("id:welcome").expect("the welcome surface");
    app.wait_for("text:打开文件夹\u{2026}")
        .expect("Chinese shell");
    app.wait_for("text:打开、编辑与搜索都在这台设备上完成。")
        .expect("Chinese welcome guidance");
    assert!(
        !app.shows("Open folder\u{2026}"),
        "English shell copy remained"
    );
    assert!(!app.shows("Settings"), "English shell copy remained");
}

#[test]
fn usage_metrics_consent_inspection_export_clear_and_localization() {
    let fixture = support::AppFixture::new();
    let export_dir = tempfile::tempdir().expect("export dir");
    let store = fixture.config().join("data/usage.json");
    let settings = fixture.config().join("settings.toml");
    let export = export_dir.path().join("chosen-summary.json");

    let mut app = fixture.start();
    support::open_settings(&mut app);
    app.wait_for("id:usage-counters").expect("usage section");
    app.wait_for("id:usage-summary").expect("readable summary");
    app.wait_for("id:usage-retention").expect("retention note");
    app.wait_for(
        "text:Last 180 days: 0 days active · 0 Reviews · 0 revision decisions · 0 total events",
    )
    .expect("empty summary");
    assert!(!mt_core::settings::SettingsData::load_from(&settings).usage_metrics_enabled);
    assert!(
        !store.exists(),
        "default-off startup and inspection wrote counts"
    );
    app.press("id:usage-on")
        .expect("explicitly enable recording");
    app.wait_for("text:Usage-counter preference saved.")
        .expect("consent persisted");
    assert!(mt_core::settings::SettingsData::load_from(&settings).usage_metrics_enabled);
    app.press("id:settings-close").expect("close settings");
    app.set_clipboard(Some("PRIVATE-PASTE-SENTINEL".to_owned()));
    // Paste is the welcome state's control: no document is open yet.
    app.press("id:welcome-paste").expect("paste an artifact");
    support::wait_for_file(
        &mut app,
        &store,
        |text| text.contains("artifact_pasted"),
        "count the paste",
        Duration::from_secs(5),
    );
    drop(app);

    mt_app::test_vault::reset_first_launch_check();
    let mut app = fixture.start();
    assert!(mt_core::settings::SettingsData::load_from(&settings).usage_metrics_enabled);
    support::open_settings(&mut app);
    app.press("id:usage-inspect").expect("inspect daily counts");
    app.wait_for("id:usage-details").expect("daily details");
    app.wait_for("text:Hide details")
        .expect("the toggle opened");
    app.press("id:usage-inspect").expect("hide daily counts");
    app.wait_for_gone("id:usage-details", Duration::from_secs(5))
        .expect("the toggle closes the details");
    app.wait_for("text:Show details")
        .expect("the toggle closed");
    app.press("id:usage-inspect")
        .expect("inspect daily counts again");
    app.wait_for("id:usage-details")
        .expect("daily details again");
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&store).unwrap()).unwrap();
    let day = json["days"].as_object().unwrap().values().next().unwrap();
    assert_eq!(day["events"]["artifact_pasted"], 1);
    assert_eq!(day["events"]["first_launch"], 1);
    app.on_pick_save_path(Some(export.clone()))
        .expect("choose export destination");
    app.press("id:usage-export").expect("deliberate export");
    support::wait_for_path(
        &mut app,
        &export,
        "export aggregate",
        Duration::from_secs(5),
    );
    let bytes = std::fs::read(&export).unwrap();
    let exported: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(exported.as_object().unwrap().len(), 3);
    assert_eq!(exported["schema_version"], 1);
    assert_eq!(exported["app_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(exported["days"], json["days"]);
    let raw_export = String::from_utf8(bytes.clone()).expect("the export is UTF-8");
    let raw_store = std::fs::read_to_string(&store).unwrap();
    for text in [&raw_export, &raw_store] {
        assert!(!text.contains("PRIVATE-PASTE-SENTINEL"));
        assert!(!text.contains("chosen-summary"));
    }
    let config_path = fixture.config().to_string_lossy().to_string();
    let excluded = [
        "PRIVATE-PASTE-SENTINEL",
        "chosen-summary",
        config_path.as_str(),
    ];
    let store_after_export: serde_json::Value =
        serde_json::from_str(&raw_store).expect("the store stays JSON");
    for value in [&exported, &store_after_export] {
        assert_no_string_contains(value, &excluded);
    }
    app.press("id:usage-off").expect("disable recording");
    app.wait_for("text:Usage-counter preference saved.")
        .expect("disable saved");
    assert!(!mt_core::settings::SettingsData::load_from(&settings).usage_metrics_enabled);
    let disabled_bytes = std::fs::read(&store).unwrap();
    app.press("id:settings-close").expect("close settings");
    app.set_clipboard(Some("ANOTHER-PRIVATE-PASTE".to_owned()));
    app.press("id:welcome-paste")
        .expect("local paste while disabled");
    app.wait_for("text:ANOTHER-PRIVATE-PASTE")
        .expect("paste completed");
    assert_eq!(std::fs::read(&store).unwrap(), disabled_bytes);
    drop(app);

    let mut app = fixture.start();
    assert!(!mt_core::settings::SettingsData::load_from(&settings).usage_metrics_enabled);
    assert_eq!(std::fs::read(&store).unwrap(), disabled_bytes);
    support::open_settings(&mut app);
    app.press("id:usage-on")
        .expect("enable recording for the clear tests");
    app.wait_for("text:Usage-counter preference saved.")
        .expect("recording enabled");
    app.press("id:usage-clear").expect("clear local aggregate");
    app.wait_for(
        "text:Local counts deleted. Recording preference and exported copies are unchanged.",
    )
    .expect("clear confirmation");
    app.wait_for(
        "text:Last 180 days: 0 days active · 0 Reviews · 0 revision decisions · 0 total events",
    )
    .expect("summary reflects Clear at once");
    assert!(!store.exists(), "Clear did not commit at press");
    app.press("id:status-undo").expect("undo the clear");
    app.wait_for(
        "text:Last 180 days: 1 day active · 0 Reviews · 0 revision decisions · 2 total events",
    )
    .expect("the summary is back");
    assert!(store.exists(), "Undo left the store deleted");
    app.press("id:usage-clear")
        .expect("clear the local aggregate again");
    app.wait_for(
        "text:Last 180 days: 0 days active · 0 Reviews · 0 revision decisions · 0 total events",
    )
    .expect("summary reflects the second Clear");
    app.set_clipboard(Some("HELD-PASTE-SENTINEL".to_owned()));
    app.press("id:title-settings")
        .expect("open the title menu over Settings");
    app.press("id:title-menu-paste")
        .expect("paste during the hold");
    app.wait_for(
        "text:Last 180 days: 1 day active · 0 Reviews · 0 revision decisions · 1 total event",
    )
    .expect("an event recorded during the hold belongs to the cleared state");
    app.press("id:usage-inspect")
        .expect("inspect the held counts");
    app.wait_for("id:usage-details").expect("daily details");
    let held_export = export_dir.path().join("held-summary.json");
    app.on_pick_save_path(Some(held_export.clone()))
        .expect("choose the export destination");
    app.press("id:usage-export")
        .expect("export the held counts");
    support::wait_for_path(
        &mut app,
        &held_export,
        "export the held state",
        Duration::from_secs(5),
    );
    let held: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&held_export).unwrap()).unwrap();
    assert_no_string_contains(&held, &excluded);
    let days = held["days"].as_object().expect("the exported days");
    assert_eq!(days.len(), 1, "the export carries one day");
    let day = days.values().next().unwrap();
    assert_eq!(
        day["events"].as_object().unwrap().len(),
        1,
        "the export matches the details: only the held event"
    );
    assert_eq!(day["events"]["artifact_pasted"], 1);
    assert!(
        !std::fs::read_to_string(&held_export)
            .unwrap()
            .contains("HELD-PASTE-SENTINEL")
    );
    app.press("id:usage-inspect")
        .expect("close the held details");
    app.wait_for_gone("id:status-undo", Duration::from_secs(10))
        .expect("the undo hold ends");
    support::wait_for_path(
        &mut app,
        &store,
        "the undo hold to commit",
        Duration::from_secs(10),
    );
    let committed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&store).unwrap()).unwrap();
    let days = committed["days"].as_object().expect("the committed days");
    assert_eq!(days.len(), 1, "the commit leaves one day");
    let day = days.values().next().unwrap();
    assert_eq!(
        day["events"].as_object().unwrap().len(),
        1,
        "the commit dropped the cleared counts"
    );
    assert_eq!(
        day["events"]["artifact_pasted"], 1,
        "the commit kept the event recorded during the hold"
    );
    app.press("id:usage-clear")
        .expect("clear the held counts again");
    app.wait_for(
        "text:Last 180 days: 0 days active · 0 Reviews · 0 revision decisions · 0 total events",
    )
    .expect("summary reflects the third Clear");
    app.set_clipboard(Some("HELD-AGAIN".to_owned()));
    app.press("id:title-settings")
        .expect("open the title menu over Settings");
    app.press("id:title-menu-paste")
        .expect("paste during the hold again");
    app.wait_for(
        "text:Last 180 days: 1 day active · 0 Reviews · 0 revision decisions · 1 total event",
    )
    .expect("the pasted event shows during the hold");
    app.press("id:status-undo")
        .expect("undo the cleared counts");
    app.wait_for(
        "text:Last 180 days: 1 day active · 0 Reviews · 0 revision decisions · 2 total events",
    )
    .expect("Undo restores the old counts plus the event recorded during the hold");
    app.press("id:usage-clear")
        .expect("clear the local aggregate for good");
    app.wait_for_gone("id:status-undo", Duration::from_secs(10))
        .expect("the undo hold ends");
    assert!(!store.exists(), "Clear never committed after the hold");
    assert!(export.exists(), "Clear deleted the user's exported copy");
    app.press("id:settings-language-chinese")
        .expect("switch settings language");
    app.wait_for("text:本地使用计数")
        .expect("localized section");
    app.wait_for("text:显示明细").expect("localized inspection");
    app.wait_for("text:导出计数…").expect("localized export");
    app.wait_for("text:清除计数").expect("localized Clear");
    app.wait_for("text:近 180 天：活跃 0 天 · 完成审查 0 次 · 修订决定 0 次 · 共 0 条记录")
        .expect("localized summary");
    app.wait_for("text:计数保留 180 天，过期自动清理。关闭即停止记录；“清除计数”仅删除本机记录，不影响已导出的文件。")
        .expect("localized retention policy");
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

/// The start gate refuses a `test-vault` build: the copy `cargo test` leaves
/// in `target/<profile>/` keeps keys in memory only, and must never pass for
/// the shipped app.
#[test]
fn the_binary_refuses_the_test_vault_feature() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_markturbo"))
        .output()
        .expect("run the built app");
    assert_eq!(output.status.code(), Some(2), "the gate exits 2");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("no secure credential store"),
        "the gate names the test vault: {stderr}"
    );
}

#[test]
fn a_key_stored_through_settings_lands_in_the_test_store() {
    let fixture = support::AppFixture::new();
    let base_url = "http://127.0.0.1:9/v1";
    // A custom endpoint with no environment identity: the status comes from
    // the store alone.
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!("model-provider = \"openai-chat\"\nmodel-base-url = \"{base_url}\"\n"),
    )
    .expect("write settings");
    let target = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint")
    .credential_target()
    .to_string();
    assert_eq!(mt_app::test_vault::stored(&target), None);

    let mut app = fixture.start();
    app.wait_for("id:shell").expect("shell");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-settings").expect("open settings");
    app.wait_for("id:api-key").expect("credential field");
    app.type_text("id:api-key", "synthetic-vault-key")
        .expect("type a key");
    app.press("text:Store securely").expect("store securely");
    app.wait_for("text:Key stored securely.")
        .expect("the store reports success");

    assert_eq!(
        mt_app::test_vault::stored(&target).as_deref(),
        Some("synthetic-vault-key"),
        "the key went somewhere other than the test store"
    );
}
