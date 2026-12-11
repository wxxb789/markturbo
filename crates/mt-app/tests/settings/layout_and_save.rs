use super::*;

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
