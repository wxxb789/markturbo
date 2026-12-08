use super::*;
use std::sync::{Arc, Mutex};

use mt_core::{model::Provider, settings::SettingsData};
use nsh_core::MountItem;

use crate::ui::{
    motion,
    settings::{
        copy::{S, s},
        endpoint::{ProviderChoice, base_url_note, credential_status_text, provider_choice},
        preferences::theme_row,
    },
};

#[component]
fn ChoiceHarness() -> impl IntoElement {
    let presses = signal(0u32);
    view()
        .flex_col()
        .child(prims::action(
            "harness-choice",
            "Light",
            prims::ActionTone::Quiet,
            prims::ActionOptions {
                chosen: Some((|| true).into_reactive()),
                ..Default::default()
            },
            move || presses.update(|n| *n += 1),
        ))
        .child(view().test_id("harness-presses").child(prims::ink(move || {
            SharedString::from(format!("{} presses", presses.get()))
        })))
}

#[component]
fn MountedTransitionProbe() -> impl IntoElement {
    let shown = signal(false);
    view()
        .flex_col()
        .child(prims::primary_action("probe-show", "Show", move || {
            shown.set(true)
        }))
        .child(when(
            move || shown.get(),
            move || {
                view()
                    .flex_col()
                    .child(prims::quiet_action("probe-quiet", "Quiet", || {}))
                    .child(prims::action(
                        "probe-choice",
                        "Choice",
                        prims::ActionTone::Quiet,
                        prims::ActionOptions {
                            chosen: Some((|| true).into_reactive()),
                            ..Default::default()
                        },
                        || {},
                    ))
                    .into_element()
            },
        ))
}

#[component]
fn ChoiceLineHeightProbe() -> impl IntoElement {
    let state = AppState::new();
    view()
        .flex_col()
        .child(theme_row(state.clone(), Language::English))
        .child(choice_row(
            "probe-choice-row",
            "Probe",
            &[
                ("probe-choice-one", "One", 1u8),
                ("probe-choice-two", "Two", 2u8),
            ],
            |_| 1u8,
            state.clone(),
            |_, _| {},
        ))
}

#[test]
fn settings_choices_keep_their_text_box_line() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ChoiceLineHeightProbe,
        >()))
        .expect("start the probe");
    app.wait_for("id:settings-theme").expect("the theme row");
    for selector in [
        "id:settings-theme-system >> text:/^System$/",
        "id:probe-choice-one >> text:/^One$/",
        "id:probe-choice-two >> text:/^Two$/",
    ] {
        assert_eq!(
            app.screen()
                .span_style(selector)
                .expect(selector)
                .line_height,
            px(prims::UI_TEXT_BOX_H),
            "{selector}"
        );
    }
}

#[test]
fn an_actions_label_colour_transition_uses_the_ease_out_curve() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            MountedTransitionProbe,
        >()))
        .expect("start the harness");
    app.wait_for("id:probe-show").expect("the harness");
    let batches = Arc::new(Mutex::new(Vec::<MountItem>::new()));
    app.observe({
        let batches = batches.clone();
        move |_, batch| {
            batches
                .lock()
                .expect("lock the batch record")
                .extend(batch.items.iter().cloned());
        }
    });
    app.press("id:probe-show").expect("mount the labels");
    app.wait_for("id:probe-choice").expect("the choice");
    let batches = batches.lock().expect("lock the batch record");
    for text in ["Quiet", "Choice"] {
        let label = batches
            .iter()
            .find_map(|item| match item {
                MountItem::Text {
                    id, text: content, ..
                } if content.text == text => Some(*id),
                _ => None,
            })
            .unwrap_or_else(|| panic!("the {text} label's text node"));
        let transition = batches
            .iter()
            .find_map(|item| match item {
                MountItem::ViewStyle { id, style } if *id == label => style.transition,
                _ => None,
            })
            .unwrap_or_else(|| panic!("the {text} label's colour transition"));
        assert_eq!(
            transition.easing,
            [0.23, 1.0, 0.32, 1.0],
            "{text} must ease out, not ride nsh's default curve"
        );
        assert_eq!(transition.duration, motion::HOVER_MS, "{text} hover timing");
    }
}

#[test]
fn a_choices_test_id_is_on_the_button_itself() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ChoiceHarness,
        >()))
        .expect("start the harness");
    app.wait_for("id:harness-presses").expect("the harness");
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("harness-choice"))
        .expect("the choice")
        .id;
    for selector in ["id:harness-choice", "role:button[Light]"] {
        assert_eq!(
            app.screen().press_target(selector).expect("selector"),
            Some(node),
            "`{selector}` is the control carrying the id"
        );
    }
    app.press("id:harness-choice").expect("press the choice");
    app.wait_for("text:1 presses").expect("the press heard");
}

#[component]
fn CredentialErrorProbe() -> impl IntoElement {
    let configure = |state: &AppState| {
        state.settings.update(|settings| {
            settings.model_provider = "openai-chat".to_owned();
            settings.model_base_url = "http://127.0.0.1:11434/v1".to_owned();
        });
    };
    let unsupported = AppState::with_vault(mt_core::credentials::CredentialVault::with_test_store(
        Arc::new(crate::test_vault::NoStore),
    ));
    configure(&unsupported);
    let unsupported_status = credential_status_text(&unsupported, Language::English);
    let unsupported_status_chinese = credential_status_text(&unsupported, Language::Chinese);
    let unsupported_error = unsupported
        .store_persistent_credential("synthetic")
        .expect_err("an unsupported store refuses a secure write");
    unsupported
        .settings
        .update(|settings| settings.language = Language::Chinese);
    let unsupported_error_chinese = unsupported
        .store_persistent_credential("synthetic")
        .expect_err("an unsupported store refuses a secure write in Chinese");

    let failing = Arc::new(FakeCredentialStore::new());
    failing.set_fail_write(true);
    let failing_state = AppState::with_vault(
        mt_core::credentials::CredentialVault::with_test_store(failing),
    );
    configure(&failing_state);
    let write_error = failing_state
        .store_persistent_credential("synthetic")
        .expect_err("a failing store reports the write refusal");
    failing_state
        .settings
        .update(|settings| settings.language = Language::Chinese);
    let write_error_chinese = failing_state
        .store_persistent_credential("synthetic")
        .expect_err("a failing store reports the write refusal in Chinese");

    let unreadable = Arc::new(FakeCredentialStore::new());
    unreadable.set_fail_read(true);
    let unreadable_state = AppState::with_vault(
        mt_core::credentials::CredentialVault::with_test_store(unreadable),
    );
    configure(&unreadable_state);
    let read_error = credential_status_text(&unreadable_state, Language::English);
    let read_error_chinese = credential_status_text(&unreadable_state, Language::Chinese);

    view()
        .test_id("credential-errors")
        .child(prims::ink(SharedString::from(format!(
            "A:{unsupported_status}|B:{unsupported_error}|C:{write_error}\
             |D:{unsupported_status_chinese}|E:{unsupported_error_chinese}|F:{write_error_chinese}\
             |G:{read_error}|H:{read_error_chinese}"
        ))))
}

#[test]
fn credential_failures_are_localized_with_a_next_step() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            CredentialErrorProbe,
        >()))
        .expect("start the probe");
    app.wait_for("id:credential-errors")
        .expect("the probe's line");
    let summary = app
        .screen()
        .texts()
        .into_iter()
        .find(|text| text.starts_with("A:"))
        .expect("the probe's line");
    assert_eq!(
        summary,
        "A:OS keychain storage is unavailable on this system. Use \"Use for session\" or set an environment variable.\
         |B:OS keychain storage is unavailable on this system. Use \"Use for session\" or set an environment variable.\
         |C:Could not save to secure storage. Use \"Use for session\" instead, or check your OS keychain permissions.\
         |D:当前系统不支持安全凭据存储。请点击“仅本次会话使用”或配置环境变量。\
         |E:当前系统不支持安全凭据存储。请点击“仅本次会话使用”或配置环境变量。\
         |F:无法写入系统安全存储。请改用“仅本次会话使用”，或检查系统凭据管理器权限。\
         |G:The secure credential could not be read. Retry, or use \"Use for session\" or an environment variable.\
         |H:无法读取安全存储的凭据。请重试，或改用“仅本次会话使用”或环境变量。"
    );
    assert!(
        !summary.contains("synthetic"),
        "a credential error echoed the key: {summary}"
    );
}

#[test]
fn an_empty_base_url_uses_the_provider_default() {
    let (note, error) = base_url_note(Language::English, ProviderChoice::Best, "  ");
    assert_eq!(
        note,
        SharedString::from(s(S::BaseUrlHint, Language::English))
    );
    assert!(!error);
}

#[test]
fn a_usable_base_url_shows_the_hint() {
    for url in [
        "https://api.openai.com/v1",
        "http://127.0.0.1:11434/v1",
        "https://localhost:8443/v1/",
    ] {
        let (_, error) = base_url_note(Language::English, ProviderChoice::Best, url);
        assert!(!error, "{url} was rejected");
    }
}

#[test]
fn plain_http_to_a_named_host_is_rejected() {
    let (_, error) = base_url_note(
        Language::English,
        ProviderChoice::Best,
        "http://localhost:8000/v1",
    );
    assert!(error);
}

#[test]
fn an_unusable_base_url_shows_the_parse_error() {
    let (note, error) = base_url_note(
        Language::English,
        ProviderChoice::Wire(Provider::OpenAiChat),
        "http://example.com/v1",
    );
    assert!(error);
    assert_eq!(
        note,
        SharedString::from(i18n::t(
            Language::English,
            Key::EndpointInsecureRemoteTransport
        ))
    );

    let (note, error) = base_url_note(Language::Chinese, ProviderChoice::Best, "not a url");
    assert!(error);
    assert_eq!(
        note,
        SharedString::from(i18n::t(Language::Chinese, Key::EndpointInvalidUrl))
    );
}

#[test]
fn the_wire_format_choice_follows_the_settings() {
    let mut settings = SettingsData::default();
    assert_eq!(provider_choice(&settings), ProviderChoice::Best);
    settings.model_provider = "openai-responses".into();
    assert_eq!(
        provider_choice(&settings),
        ProviderChoice::Wire(Provider::OpenAiResponses)
    );
    settings.model_provider = "not-a-wire-format".into();
    assert_eq!(provider_choice(&settings), ProviderChoice::Unsupported);
}
