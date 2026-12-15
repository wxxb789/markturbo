use super::*;
use std::sync::Arc;

use mt_core::model::{EndpointIdentity, Provider};

use crate::ui::motion;

/// Runs the probe in an isolated child process so `MARKTURBO_*` env vars never
/// mutate the shared lib test binary process.
#[test]
fn the_settings_probe_runs_in_its_own_process() {
    if std::env::var_os(PROBE_CHILD).is_some() {
        return;
    }
    let config = tempfile::tempdir().expect("config dir");
    let child_test = format!(
        "{}::the_page_follows_the_endpoint_and_manages_the_keys",
        module_path!()
            .split_once("::")
            .map_or(module_path!(), |(_, rest)| rest)
    );
    let output = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", &child_test])
        .env_remove("MARKTURBO_OPEN")
        .env(PROBE_CHILD, "1")
        .env("MARKTURBO_CONFIG_DIR", config.path())
        .env("MARKTURBO_DATA_DIR", config.path().join("data"))
        .output()
        .expect("run the settings probe");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "the settings probe failed:\n{}{}",
        stdout,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn closing_settings_keeps_the_page_open_when_saving_fails() {
    if std::env::var_os(SAVE_FAILURE_PROBE_CHILD).is_none() {
        let child_test = format!(
            "{}::closing_settings_keeps_the_page_open_when_saving_fails",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, rest)| rest)
        );
        let output = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", &child_test])
            .env_remove("MARKTURBO_OPEN")
            .env(SAVE_FAILURE_PROBE_CHILD, "1")
            .output()
            .expect("run the settings save-failure probe");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "the save-failure probe failed:\n{}{}",
            stdout,
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let mut config = nsh_engine::EngineConfig::new(
        nsh_testing::windowed_root::<SettingsProbe>().tokens(tokens::theme()),
    );
    config.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
    let mut app = nsh_testing::Headless::start(config).expect("start Settings");
    app.set_viewport(nsh_core::Size::new(px(1440.0), px(900.0)))
        .expect("the Settings window");
    app.press("id:title-settings").expect("open the title menu");
    app.wait_for("id:title-menu-settings")
        .expect("the Settings menu item");
    app.press("id:title-menu-settings").expect("open Settings");
    app.wait_for("id:settings-page").expect("the Settings page");
    let settings_path = mt_core::settings::settings_path().expect("the hermetic settings path");
    std::fs::create_dir(&settings_path).expect("block the settings file with a directory");
    app.press("id:settings-close").expect("close Settings");
    app.wait_for("id:settings-page >> text:Could not save settings. Check that the settings file is writable, then try again.")
        .expect("the failed save is shown in Settings");
    assert!(
        app.screen()
            .matches("id:settings-page")
            .expect("Settings page"),
        "Settings stays open after a failed save"
    );
    assert_eq!(
        app.screen()
            .span_style("text:Could not save settings. Check that the settings file is writable, then try again.")
            .expect("the Settings save error")
            .color,
        tokens::LIGHT.danger
    );
}

#[test]
fn the_page_follows_the_endpoint_and_manages_the_keys() {
    if std::env::var_os(PROBE_CHILD).is_none() {
        return;
    }
    PROBE_STORE.set_fail_read(true);
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SettingsProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = nsh_testing::Headless::start(config).expect("start the app");
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1440.0),
        nsh_core::Points(900.0),
    ))
    .expect("viewport");
    app.press("id:title-settings").expect("open the menu");
    app.wait_for("id:title-menu-settings").expect("the menu");
    app.press("id:title-menu-settings").expect("open settings");
    app.wait_for("id:settings-page").expect("the page");
    app.wait_for(
        "text:The secure credential could not be read. Retry, or use \"Use for session\" or an environment variable.",
    )
    .expect("the failed read is shown");

    // Failed vault read must not stay cached: an unrelated edit triggers a fresh read.
    PROBE_STORE.set_fail_read(false);
    app.clear("id:settings-model")
        .expect("clear the model field");
    app.type_text("id:settings-model", "probe-model")
        .expect("type a model");
    app.wait_for("text:No credential stored")
        .expect("the status recovered");

    app.clear("id:settings-base-url").expect("clear the field");
    app.type_text("id:settings-base-url", "http://example.com/v1")
        .expect("type a base URL");
    app.wait_for("text:HTTPS is required for remote hosts. For a local server on this machine, use a numeric loopback address such as http://127.0.0.1:11434/v1.")
        .expect("validation error");

    app.clear("id:settings-base-url").expect("clear the field");
    app.type_text("id:settings-base-url", "http://127.0.0.1:8000/v1")
        .expect("type a loopback URL");
    app.wait_for_gone(
        "text:HTTPS is required for remote hosts. For a local server on this machine, use a numeric loopback address such as http://127.0.0.1:11434/v1.",
        std::time::Duration::from_secs(5),
    )
    .expect("validation error gone");

    app.press("text:Best available")
        .expect("choose best available");
    app.wait_for(
        "text:Choose a wire format above (not Best available) to configure its credential.",
    )
    .expect("unconfigured status");
    app.press("text:OpenAI Chat Completions")
        .expect("choose a wire format");
    app.wait_for("text:No credential stored")
        .expect("configured status");

    app.press("text:OpenAI Chat Completions")
        .expect("the current wire format is still a control");
    app.press("text:English")
        .expect("the current language is still a control");
    app.wait_for("text:No credential stored")
        .expect("unchanged status");
    assert!(
        !app.screen().shows("Settings saved."),
        "pressing the current choice saved the settings again"
    );

    let reads = PROBE_STORE.reads();
    app.clear("id:settings-model")
        .expect("clear the model field");
    app.type_text("id:settings-model", "reads-check")
        .expect("type a model");
    app.wait_for("text:reads-check").expect("the model landed");
    assert_eq!(
        PROBE_STORE.reads(),
        reads,
        "the status read the vault for a model edit"
    );
    app.clear("id:settings-target-language")
        .expect("clear the target language");
    app.type_text("id:settings-target-language", "ja")
        .expect("type a target language");
    app.wait_for("text:ja").expect("the target language landed");
    app.press("id:usage-on").expect("enable the local counters");
    app.wait_for("text:Usage-counter preference saved.")
        .expect("the counters were saved");
    assert_eq!(
        PROBE_STORE.reads(),
        reads,
        "the status read the vault for a preference change"
    );

    let target = EndpointIdentity::parse(Provider::OpenAiChat, Some("http://127.0.0.1:8000/v1"))
        .expect("the probe's endpoint")
        .credential_target()
        .as_str()
        .to_owned();
    app.type_text("id:api-key", "synthetic-probe-key")
        .expect("type a key");
    let reads_before = PROBE_STORE.reads();
    app.press("text:Store securely").expect("store securely");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("stored status");
    app.wait_for("text:Key stored securely.")
        .expect("store notice");
    assert!(
        PROBE_STORE.reads() > reads_before,
        "the stored status never read the vault"
    );
    assert_eq!(
        PROBE_STORE.stored(&target).as_deref(),
        Some("synthetic-probe-key"),
        "the key did not reach the vault"
    );
    assert_eq!(
        app.screen()
            .input_text("id:api-key")
            .expect("read the key field")
            .unwrap_or_default(),
        "",
        "the field keeps the key after storing it"
    );
    app.type_text("id:api-key", "synthetic-replacement-key")
        .expect("type a replacement");
    app.press("text:Replace")
        .expect("the same control, replaced");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("still stored");
    assert_eq!(
        PROBE_STORE.stored(&target).as_deref(),
        Some("synthetic-replacement-key"),
        "Replace did not write the new key"
    );
    assert_eq!(
        app.screen()
            .input_text("id:api-key")
            .expect("read the key field")
            .unwrap_or_default(),
        "",
        "the field keeps the key after replacing it"
    );
    app.press("text:Remove").expect("forget the stored key");
    app.wait_for("text:No credential stored")
        .expect("status after removal");
    assert_eq!(
        PROBE_STORE.stored(&target).as_deref(),
        Some("synthetic-replacement-key"),
        "Remove committed before its undo hold elapsed"
    );
    app.press("id:status-undo").expect("undo the removal");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("the stored status is back");
    assert_eq!(
        PROBE_STORE.stored(&target).as_deref(),
        Some("synthetic-replacement-key"),
        "Undo lost the credential"
    );
    app.press("text:Remove")
        .expect("forget the stored key for good");
    app.wait_for("text:No credential stored")
        .expect("status after the second removal");
    app.run_for(std::time::Duration::from_millis(motion::UNDO_HOLD_MS + 500))
        .expect("the hold elapses");
    assert_eq!(
        PROBE_STORE.stored(&target),
        None,
        "the delete never committed after the hold"
    );

    app.type_text("id:api-key", "synthetic-probe-key")
        .expect("type a key");
    app.press("text:Use for session")
        .expect("store for the session");
    app.wait_for("text:Key saved for this session only")
        .expect("session status");
    app.wait_for("text:Key stored for this session.")
        .expect("store notice");
    assert_eq!(
        PROBE_STORE.stored(&target),
        None,
        "the session key was written to the secure store"
    );
    app.press("text:Remove").expect("forget the key");
    app.wait_for("text:No credential stored")
        .expect("status after removal");

    app.press("text:Close").expect("close settings");
    app.wait_for_gone("id:settings-page", std::time::Duration::from_secs(5))
        .expect("the page closed");
    PROBE_STORE.insert(&target, "external-key");
    app.press("id:title-settings").expect("open the menu again");
    app.wait_for("id:title-menu-settings").expect("the menu");
    app.press("id:title-menu-settings")
        .expect("open settings again");
    app.wait_for("text:Credential stored securely for this endpoint")
        .expect("the status read the store afresh");
}

#[component]
fn FailedDeleteProbe() -> impl IntoElement {
    let store = Arc::new(FakeCredentialStore::new());
    let state = AppState::with_vault(mt_core::credentials::CredentialVault::with_test_store(
        store.clone(),
    ));
    state.settings.update(|settings| {
        settings.model_provider = "openai-chat".to_owned();
        settings.model_base_url = "http://127.0.0.1:11434/v1".to_owned();
    });
    state
        .store_persistent_credential("synthetic")
        .expect("the write succeeds");
    let remove_state = state.clone();
    view()
        .flex_1()
        .w_full()
        .h(relative(1.0))
        .child(prims::primary_action("probe-arm", "Arm", move || {
            store.set_fail_delete(true);
            remove_state
                .remove_credential()
                .expect("the capture succeeds");
            remove_state.open_settings();
            remove_state.close_settings();
        }))
        .child(crate::ui::shell::shell(
            state,
            Language::English,
            tokens::Layout::Wide,
        ))
}

#[test]
fn a_failed_commit_delete_reaches_the_status_line_after_settings_closes() {
    let mut config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FailedDeleteProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = nsh_testing::Headless::start(config).expect("start the probe");
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1440.0),
        nsh_engine::Points(900.0),
    ))
    .expect("viewport");
    app.wait_for("id:shell").expect("the shell");
    app.press("id:probe-arm").expect("arm the removal");
    app.wait_for_gone("id:settings-page", std::time::Duration::from_secs(5))
        .expect("the user left Settings");
    app.run_for(std::time::Duration::from_millis(
        motion::UNDO_HOLD_MS + 1_000,
    ))
    .expect("the undo hold elapses");
    app.wait_for(
        "text:Could not delete the stored credential. Try again, or remove it in your OS keychain.",
    )
    .expect("the failed delete reaches the editor status line");
}

#[component]
fn CompactSettingsProbe() -> impl IntoElement {
    crate::ui::fonts::register();
    let state = AppState::with_vault(mt_core::credentials::CredentialVault::with_test_store(
        Arc::new(FakeCredentialStore::new()),
    ));
    state.open_settings();
    view()
        .flex_1()
        .h(relative(1.0))
        .w_full()
        .flex_col()
        .bg(move || tokens::palette().room)
        .text_color(move || tokens::palette().ink)
        .font_family(FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .child(crate::ui::shell::shell(
            state,
            Language::English,
            tokens::Layout::of(720.0),
        ))
}

#[test]
fn provider_choice_row_wraps_without_overflow_at_720x480() {
    for scheme in [
        nsh_core::platform::ColorScheme::Light,
        nsh_core::platform::ColorScheme::Dark,
    ] {
        let mut config = nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<CompactSettingsProbe>().tokens(tokens::theme()),
        );
        config.environment.color_scheme = scheme;
        let mut app = nsh_testing::Headless::start(config).expect("start Settings");
        app.set_viewport(nsh_core::Size::new(px(720.0), px(480.0)))
            .expect("set 720x480 viewport");
        app.first_render().expect("first render");
        app.wait_for("id:settings-provider-openai-responses")
            .expect("wire format choices rendered");

        let nodes = app.screen().layout_nodes();
        let bounds = |test_id: &str| {
            nodes
                .iter()
                .find(|node| node.test_id.as_deref() == Some(test_id))
                .map(|node| node.bounds)
                .unwrap_or_else(|| panic!("missing {test_id} in {scheme:?}"))
        };
        let page = bounds("settings-page");
        let content = bounds("settings-content");
        let row = bounds("settings-provider");
        let best = bounds("settings-provider-best");
        let responses = bounds("settings-provider-openai-responses");
        let right = |b: nsh_core::Bounds<Points>| b.origin.x.0 + b.size.width.0;
        let bottom = |b: nsh_core::Bounds<Points>| b.origin.y.0 + b.size.height.0;
        let limit = (page.origin.x.0 + page.size.width.0).min(720.0);

        for id in [
            "settings-provider-best",
            "settings-provider-anthropic",
            "settings-provider-openai-chat",
            "settings-provider-openai-responses",
        ] {
            let chip = bounds(id);
            assert!(
                chip.size.width.0 > 0.0 && chip.size.height.0 > 0.0,
                "{scheme:?}: {id} has non-zero bounds: {chip:?}",
            );
            assert!(
                chip.origin.x.0 >= row.origin.x.0 - 1.0,
                "{scheme:?}: {id} left edge ({:.1}) precedes row ({:.1})",
                chip.origin.x.0,
                row.origin.x.0,
            );
            assert!(
                right(chip) <= right(content) + 1.0,
                "{scheme:?}: {id} right edge ({:.1}) exceeds settings-content ({:.1})",
                right(chip),
                right(content),
            );
            assert!(
                right(chip) <= limit + 1.0,
                "{scheme:?}: {id} right edge ({:.1}) overflows viewport ({:.1})",
                right(chip),
                limit,
            );
            assert!(
                bottom(chip) <= bottom(row) + 1.0,
                "{scheme:?}: {id} bottom edge ({:.1}) exceeds row ({:.1})",
                bottom(chip),
                bottom(row),
            );
        }
        assert!(
            responses.origin.y.0 >= bottom(best) - 1.0,
            "{scheme:?}: settings-provider-openai-responses ({:?}) should wrap onto a new line below settings-provider-best ({:?})",
            responses,
            best,
        );
        assert!(
            right(row) <= limit + 1.0,
            "{scheme:?}: settings-provider row right edge ({:.1}) overflows viewport ({:.1})",
            right(row),
            limit,
        );
    }
}
