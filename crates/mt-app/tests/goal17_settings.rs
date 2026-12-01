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
