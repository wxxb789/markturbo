//! Endpoint configuration, base-URL validation, and credential storage controls.

use mt_core::{
    model::{EndpointIdentity, EndpointIdentityError, Provider},
    settings::{Language, SettingsData},
};
use nsh_base::input;
use nsh_core::{Color, prelude::*};

use crate::{
    i18n::{self, Key},
    state::{AppState, CredentialStatus},
    ui::{
        prims,
        tokens::{
            self, FONT_INPUT, FONT_UI, HAIRLINE, MEASURE_NARROW, MEASURE_WIDE, SPACE_1, SPACE_3,
            TYPE_UI, TYPE_UI_LINE,
        },
    },
};

use super::{
    FIELD_BOX_H, NOTE_BOX_H, choice_row,
    copy::{S, s},
    field_row, section,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProviderChoice {
    Best,
    Wire(Provider),
    /// Hand-edited settings value unknown to this build; no choice is current.
    Unsupported,
}

pub(super) fn endpoint_section(state: AppState, language: Language) -> impl IntoElement {
    let base_change_state = state.clone();
    let base_blur_state = state.clone();
    let model_change_state = state.clone();
    let model_blur_state = state.clone();
    let snapshot = state.settings.get();
    section(
        s(S::Endpoint, language),
        view()
            .test_id("settings-endpoint")
            .flex_col()
            .gap(px(SPACE_3))
            .child(choice_row(
                "settings-provider",
                i18n::t(language, Key::Provider),
                &provider_choices(language),
                provider_choice,
                state.clone(),
                set_provider,
            ))
            .child(
                view()
                    .max_w(px(MEASURE_WIDE))
                    .min_h(px(2.0 * TYPE_UI_LINE))
                    .child(prims::faint(i18n::t(language, Key::ProviderHelp))),
            )
            .child(field_row(
                i18n::t(language, Key::BaseUrl),
                prims::text_field(
                    "settings-base-url",
                    i18n::t(language, Key::BaseUrl),
                    snapshot.model_base_url.clone(),
                    s(S::ProviderDefault, language),
                    move |value: &str| {
                        base_change_state
                            .settings
                            .update(|settings| settings.model_base_url = value.to_owned());
                    },
                    move || {
                        base_blur_state.save_settings_quietly();
                    },
                ),
                base_url_note_view(state.clone(), language),
            ))
            .child(field_row(
                i18n::t(language, Key::Model),
                view().pb(px(SPACE_1 - HAIRLINE)).child(prims::text_field(
                    "settings-model",
                    i18n::t(language, Key::Model),
                    snapshot.model_name.clone(),
                    s(S::ProviderDefault, language),
                    move |value: &str| {
                        model_change_state
                            .settings
                            .update(|settings| settings.model_name = value.to_owned());
                    },
                    move || {
                        model_blur_state.save_settings_quietly();
                    },
                )),
                view()
                    .min_h(px(2.0 * TYPE_UI_LINE))
                    .child(prims::faint(i18n::t(language, Key::ModelHelp))),
            )),
    )
}

pub(super) fn credential_section(state: AppState, language: Language) -> impl IntoElement {
    let value_state = state.clone();
    let change_state = state.clone();
    // Focus landing spot after Remove: the store control survives every status transition.
    let store_ref = element_ref();
    section(
        i18n::t(language, Key::Credential),
        view()
            .test_id("settings-credential")
            .flex_col()
            .gap(px(SPACE_3))
            .child(credential_status_line(state.clone(), language))
            .child(
                view()
                    .max_w(px(MEASURE_NARROW))
                    .flex_col()
                    .h(px(FIELD_BOX_H))
                    .pb(px(SPACE_1 - HAIRLINE))
                    .child(
                        input()
                            .test_id("api-key")
                            .label(i18n::t(language, Key::ApiKey))
                            .masked(true)
                            .value(move || value_state.settings_credential.get())
                            .placeholder(s(S::ReplacementKey, language))
                            .font_family(FONT_INPUT)
                            .text_size(px(TYPE_UI))
                            .bg(Color::TRANSPARENT)
                            .on_change(move |value: &str| {
                                change_state.settings_credential.set(value.to_owned());
                            })
                            .w_full(),
                    )
                    .child(prims::hairline()),
            )
            .child(credential_actions(state, language, store_ref)),
    )
}

fn provider_choices(language: Language) -> [(&'static str, &'static str, ProviderChoice); 4] {
    [
        (
            "settings-provider-best",
            i18n::t(language, Key::ProviderBestAvailable),
            ProviderChoice::Best,
        ),
        (
            "settings-provider-anthropic",
            Provider::AnthropicMessages.label(),
            ProviderChoice::Wire(Provider::AnthropicMessages),
        ),
        (
            "settings-provider-openai-chat",
            Provider::OpenAiChat.label(),
            ProviderChoice::Wire(Provider::OpenAiChat),
        ),
        (
            "settings-provider-openai-responses",
            Provider::OpenAiResponses.label(),
            ProviderChoice::Wire(Provider::OpenAiResponses),
        ),
    ]
}

pub(super) fn provider_choice(settings: &SettingsData) -> ProviderChoice {
    let key = settings.model_provider.trim();
    if key.is_empty() {
        ProviderChoice::Best
    } else {
        Provider::from_key(key).map_or(ProviderChoice::Unsupported, ProviderChoice::Wire)
    }
}

fn set_provider(state: &AppState, choice: ProviderChoice) {
    let key = match choice {
        ProviderChoice::Best => "",
        ProviderChoice::Wire(provider) => provider.key(),
        ProviderChoice::Unsupported => return,
    };
    state
        .settings
        .update(|settings| settings.model_provider = key.to_owned());
    state.save_settings_quietly();
}

/// Returns `(note, is_error)` for the reserved 2-line slot under Base URL.
pub(super) fn base_url_note(
    language: Language,
    provider: ProviderChoice,
    raw: &str,
) -> (SharedString, bool) {
    let raw = raw.trim();
    if raw.is_empty() {
        return (s(S::BaseUrlHint, language).into(), false);
    }
    // Mirror core's persist-safety check when no explicit wire format is set.
    let provider = match provider {
        ProviderChoice::Wire(provider) => provider,
        ProviderChoice::Best | ProviderChoice::Unsupported => Provider::OpenAiChat,
    };
    match EndpointIdentity::parse(provider, Some(raw)) {
        Ok(_) => (s(S::BaseUrlHint, language).into(), false),
        Err(error) => (endpoint_error_text(language, &error).into(), true),
    }
}

fn endpoint_error_text(language: Language, error: &EndpointIdentityError) -> &'static str {
    let key = match error {
        EndpointIdentityError::InvalidUrl(_) => Key::EndpointInvalidUrl,
        EndpointIdentityError::UnsupportedScheme => Key::EndpointUnsupportedScheme,
        EndpointIdentityError::MissingHost => Key::EndpointMissingHost,
        EndpointIdentityError::UserInfoNotAllowed => Key::EndpointUserInfoNotAllowed,
        EndpointIdentityError::QueryNotAllowed => Key::EndpointQueryNotAllowed,
        EndpointIdentityError::FragmentNotAllowed => Key::EndpointFragmentNotAllowed,
        EndpointIdentityError::InsecureRemoteTransport => Key::EndpointInsecureRemoteTransport,
    };
    i18n::t(language, key)
}

fn base_url_note_view(state: AppState, language: Language) -> impl IntoElement {
    let note = computed(move || {
        let settings = state.settings.get();
        base_url_note(
            language,
            provider_choice(&settings),
            &settings.model_base_url,
        )
    });
    text(move || note.get().0)
        .test_id("settings-base-url-note")
        .font_family(FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .text_color(move || {
            if note.with(|n| n.1) {
                tokens::palette().danger
            } else {
                tokens::palette().ink_caption
            }
        })
}

fn credential_status_line(state: AppState, language: Language) -> impl IntoElement {
    let colour_state = state.clone();
    let height_state = state.clone();
    text(move || credential_status_text(&state, language))
        .test_id("settings-credential-status")
        .font_family(FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .min_h(move || px(credential_status_height(&height_state)))
        .text_color(move || {
            if colour_state.credential_status_cached() == CredentialStatus::Unavailable {
                tokens::palette().danger
            } else {
                tokens::palette().ink_rest
            }
        })
}

fn credential_status_height(state: &AppState) -> f32 {
    match state.credential_status_cached() {
        CredentialStatus::Unconfigured | CredentialStatus::Unavailable => NOTE_BOX_H,
        CredentialStatus::Missing if !state.secure_store_supported() => NOTE_BOX_H,
        _ => TYPE_UI_LINE,
    }
}

pub(super) fn credential_status_text(state: &AppState, language: Language) -> SharedString {
    let settings = state.settings.get();
    match state.credential_status_cached() {
        CredentialStatus::Unconfigured => {
            let key = match provider_choice(&settings) {
                ProviderChoice::Best => Key::ChooseProviderForCredential,
                ProviderChoice::Unsupported => Key::UnsupportedProvider,
                ProviderChoice::Wire(_) => Key::CredentialEndpointInvalid,
            };
            SharedString::from(i18n::t(language, key))
        }
        CredentialStatus::Missing if !state.secure_store_supported() => {
            SharedString::from(i18n::t(language, Key::SecureStoreUnavailable))
        }
        CredentialStatus::Missing => s(S::NoKeySaved, language).into(),
        CredentialStatus::Session => s(S::KeySavedSession, language).into(),
        CredentialStatus::Stored => s(S::KeySavedStored, language).into(),
        CredentialStatus::Environment => s(S::KeyFromEnvironment, language).into(),
        CredentialStatus::Unavailable => {
            SharedString::from(i18n::t(language, Key::CredentialReadFailed))
        }
    }
}

fn credential_actions(
    state: AppState,
    language: Language,
    store_ref: ElementRef,
) -> impl IntoElement {
    let label_state = state.clone();
    let store_enabled_state = state.clone();
    let store_press_state = state.clone();
    let session_enabled_state = state.clone();
    let session_press_state = state.clone();
    let remove_condition = state.clone();
    let store_supported = state.secure_store_supported();
    view()
        .flex_row()
        .items_center()
        .gap(px(SPACE_3))
        .child(when(
            move || store_supported,
            move || {
                let label_state = label_state.clone();
                let store_enabled_state = store_enabled_state.clone();
                let store_press_state = store_press_state.clone();
                prims::action(
                    "settings-credential-store",
                    move || {
                        if label_state.credential_status_cached() == CredentialStatus::Stored {
                            SharedString::from(s(S::Replace, language))
                        } else {
                            SharedString::from(i18n::t(language, Key::StoreCredentialSecurely))
                        }
                    },
                    prims::ActionTone::Quiet,
                    prims::ActionOptions {
                        disabled: Some(
                            (move || {
                                store_enabled_state.credential_status_cached()
                                    == CredentialStatus::Unconfigured
                            })
                            .into_reactive(),
                        ),
                        reference: Some(store_ref),
                        ..Default::default()
                    },
                    move || store_key(&store_press_state, language, false),
                )
                .into_element()
            },
        ))
        .child(
            prims::quiet_action(
                "settings-credential-session",
                i18n::t(language, Key::UseCredentialForSession),
                move || store_key(&session_press_state, language, true),
            )
            .disabled(move || {
                session_enabled_state.credential_status_cached() == CredentialStatus::Unconfigured
            })
            .disabled_style(|style| style.opacity(0.45)),
        )
        .child(when(
            move || {
                matches!(
                    remove_condition.credential_status_cached(),
                    CredentialStatus::Stored | CredentialStatus::Session
                )
            },
            move || {
                let state = state.clone();
                prims::danger_action(
                    "settings-credential-remove",
                    s(S::Remove, language),
                    move || {
                        remove_key(&state, store_ref);
                    },
                )
                .into_element()
            },
        ))
}

fn store_key(state: &AppState, language: Language, session: bool) {
    let value = state.settings_credential.get();
    if value.trim().is_empty() {
        state.set_settings_notice(i18n::t(language, Key::CredentialRequired), false);
        return;
    }
    let result = if session {
        state.store_session_credential(&value)
    } else {
        state.store_persistent_credential(&value)
    };
    match result {
        Ok(()) => {
            state.settings_credential.set(String::new());
            state.settings_credential_revision.update(|n| *n += 1);
            let key = if session {
                Key::KeyStoredForSession
            } else {
                Key::KeyStoredSecurely
            };
            state.set_settings_notice(i18n::t(language, key), false);
        }
        Err(error) => state.set_settings_notice(error, true),
    }
}

fn remove_key(state: &AppState, focus_after: ElementRef) {
    match state.remove_credential() {
        Ok(()) => focus_after.focus(),
        Err(error) => state.set_settings_notice(error, true),
    }
}
