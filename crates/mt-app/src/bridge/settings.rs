use mt_core::{
    companion_font,
    model::{EndpointIdentity, EndpointIdentityError, Provider},
    settings::{Language, SettingsData, ThemePreference},
};
use nsh_core::{Color, prelude::*};

use super::view_model;
use crate::{
    companion::{CompanionAction, CompanionFailure, CompanionStatus},
    i18n::{self, Key},
    state::{AppState, CredentialStatus},
    ui::{settings::CredentialField, tokens},
};

mod copy;
use copy::{S, s};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Settings>();
    registry.register::<CredentialField>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct Swatch {
    pub room: String,
    pub hairline: String,
    pub ink: String,
    pub ink_rest: String,
    pub ink_faint: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct SettingsMetrics {
    pub space5: f32,
    pub header_h: f32,
    pub field_box_h: f32,
    pub measure_narrow: f32,
    pub measure_wide: f32,
    pub type_preview: f32,
    pub type_preview_line: f32,
    pub selection_underline: f32,
    pub light: Swatch,
    pub dark: Swatch,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct SettingsModel {
    pub provider: String,
    pub base_url: String,
    pub model_name: String,
    pub translate_to: String,
    pub base_url_note: String,
    pub base_url_error: bool,
    pub credential_status: String,
    pub credential_tall: bool,
    pub credential_failed: bool,
    pub store_supported: bool,
    pub credential_ready: bool,
    pub credential_stored: bool,
    pub credential_removable: bool,
    pub cache_enabled: bool,
    pub language: String,
    pub theme: String,
    pub font_status: String,
    pub font_disclosure: Option<String>,
    pub font_download: bool,
    pub font_retry: bool,
    pub font_cancel: bool,
    pub font_remove: bool,
    pub usage_enabled: bool,
    pub usage_summary: String,
    pub usage_open: bool,
    pub usage_lines: Vec<String>,
    pub notice: String,
    pub notice_error: bool,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct SettingsStrings {
    pub title: String,
    pub close: String,
    pub endpoint: String,
    pub provider: String,
    pub provider_best: String,
    pub provider_anthropic: String,
    pub provider_open_ai_chat: String,
    pub provider_open_ai_responses: String,
    pub provider_help: String,
    pub base_url: String,
    pub wire_default: String,
    pub model: String,
    pub model_help: String,
    pub credential: String,
    pub store: String,
    pub replace: String,
    pub session: String,
    pub remove: String,
    pub translation: String,
    pub target_language: String,
    pub target_placeholder: String,
    pub target_hint: String,
    pub cache: String,
    pub cache_hint: String,
    pub cache_clear: String,
    pub on: String,
    pub off: String,
    pub language: String,
    pub theme: String,
    pub system: String,
    pub light: String,
    pub dark: String,
    pub chinese_font: String,
    pub download: String,
    pub retry: String,
    pub cancel: String,
    pub usage_disclosure: String,
    pub usage_counters: String,
    pub usage_retention: String,
    pub usage_inspect: String,
    pub usage_hide: String,
    pub usage_export: String,
    pub usage_clear: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, PropEnum)]
pub enum SettingsCommand {
    #[default]
    Close,
    Save,
    ProviderBest,
    ProviderAnthropic,
    ProviderOpenAiChat,
    ProviderOpenAiResponses,
    CacheOn,
    CacheOff,
    ClearCache,
    English,
    Chinese,
    ThemeSystem,
    ThemeLight,
    ThemeDark,
    FontDownload,
    FontCancel,
    FontRemove,
    UsageOff,
    UsageOn,
    UsageInspect,
    UsageExport,
    UsageClear,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, PropEnum)]
pub enum SettingsField {
    #[default]
    BaseUrl,
    Model,
    TargetLanguage,
}

#[module]
pub struct Settings;

#[module]
impl Settings {
    pub fn metrics() -> SettingsMetrics {
        SettingsMetrics {
            space5: tokens::SPACE_5,
            header_h: tokens::SETTINGS_HEADER_H,
            field_box_h: crate::ui::settings::FIELD_BOX_H,
            measure_narrow: tokens::MEASURE_NARROW,
            measure_wide: tokens::MEASURE_WIDE,
            type_preview: tokens::TYPE_PREVIEW,
            type_preview_line: tokens::TYPE_PREVIEW_LINE,
            selection_underline: tokens::SELECTION_UNDERLINE,
            light: swatch(&tokens::LIGHT),
            dark: swatch(&tokens::DARK),
        }
    }

    pub fn model(_cx: &mut ModuleCx) -> Memo<SettingsModel> {
        let state = crate::host::state();
        view_model(move || model(&state))
    }

    pub fn strings(_cx: &mut ModuleCx) -> Memo<SettingsStrings> {
        let state = crate::host::state();
        view_model(move || strings(state.settings.get().language))
    }

    pub fn edit(field: SettingsField, value: String, _cx: &mut ModuleCx) {
        crate::host::state()
            .settings
            .update(|settings| match field {
                SettingsField::BaseUrl => settings.model_base_url = value,
                SettingsField::Model => settings.model_name = value,
                SettingsField::TargetLanguage => settings.translate_to = value,
            });
    }

    pub fn store_credential(session: bool, _cx: &mut ModuleCx) {
        store_credential(&crate::host::state(), session);
    }

    /// Whether the credential went.
    pub fn remove_credential(_cx: &mut ModuleCx) -> bool {
        let state = crate::host::state();
        match state.remove_credential() {
            Ok(()) => true,
            Err(error) => {
                state.set_settings_notice(error, true);
                false
            }
        }
    }

    pub fn run(command: SettingsCommand, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        match command {
            SettingsCommand::Close => state.close_settings(),
            SettingsCommand::Save => {
                state.save_settings_quietly();
            }
            SettingsCommand::ProviderBest => set_provider(&state, ""),
            SettingsCommand::ProviderAnthropic => {
                set_provider(&state, Provider::AnthropicMessages.key())
            }
            SettingsCommand::ProviderOpenAiChat => set_provider(&state, Provider::OpenAiChat.key()),
            SettingsCommand::ProviderOpenAiResponses => {
                set_provider(&state, Provider::OpenAiResponses.key())
            }
            SettingsCommand::CacheOn | SettingsCommand::CacheOff => {
                let enabled = command == SettingsCommand::CacheOn;
                if state.settings.get().translation_cache_enabled != enabled {
                    state.set_translation_cache_enabled(enabled);
                }
            }
            SettingsCommand::ClearCache => {
                state.clear_translation_cache();
            }
            SettingsCommand::English | SettingsCommand::Chinese => {
                let language = if command == SettingsCommand::English {
                    Language::English
                } else {
                    Language::Chinese
                };
                if state.settings.get().language != language {
                    state.set_language(language);
                }
            }
            SettingsCommand::ThemeSystem
            | SettingsCommand::ThemeLight
            | SettingsCommand::ThemeDark => {
                let theme = match command {
                    SettingsCommand::ThemeLight => ThemePreference::Light,
                    SettingsCommand::ThemeDark => ThemePreference::Dark,
                    _ => ThemePreference::System,
                };
                if state.settings.get().theme != theme {
                    state.set_theme(theme);
                }
            }
            SettingsCommand::FontDownload => state.companion_font.download(),
            SettingsCommand::FontCancel => state.companion_font.cancel(),
            SettingsCommand::FontRemove => state.companion_font.remove(),
            SettingsCommand::UsageOff | SettingsCommand::UsageOn => {
                let enabled = command == SettingsCommand::UsageOn;
                if state.settings.get().usage_metrics_enabled != enabled {
                    state.set_usage_enabled(enabled);
                }
            }
            SettingsCommand::UsageInspect => state.inspect_usage(),
            SettingsCommand::UsageExport => state.export_usage(),
            SettingsCommand::UsageClear => state.clear_usage(),
        }
    }
}

fn swatch(palette: &tokens::Palette) -> Swatch {
    let css = |color: Color| {
        let (r, g, b, a) = color.to_f64();
        let byte = |channel: f64| (channel * 255.0).round() as u8;
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            byte(r),
            byte(g),
            byte(b),
            byte(a)
        )
    };
    Swatch {
        room: css(palette.room),
        hairline: css(palette.hairline),
        ink: css(palette.ink),
        ink_rest: css(palette.ink_rest),
        ink_faint: css(palette.ink_faint),
    }
}

fn set_provider(state: &AppState, key: &'static str) {
    if provider_id(&state.settings.get()) == key {
        return;
    }
    state
        .settings
        .update(|settings| settings.model_provider = key.to_owned());
    state.save_settings_quietly();
}

/// The stored provider's key, empty for "best available". A hand-edited value
/// unknown to this build matches no choice.
fn provider_id(settings: &SettingsData) -> &str {
    let key = settings.model_provider.trim();
    Provider::from_key(key).map_or(key, |provider| provider.key())
}

fn store_credential(state: &AppState, session: bool) {
    let language = state.settings.get().language;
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

/// Returns `(note, is_error)` for the reserved 2-line slot under Base URL.
fn base_url_note(language: Language, settings: &SettingsData) -> (&'static str, bool) {
    let raw = settings.model_base_url.trim();
    if raw.is_empty() {
        return (s(S::BaseUrlHint, language), false);
    }
    // Mirror core's persist-safety check when no explicit wire format is set.
    let provider =
        Provider::from_key(settings.model_provider.trim()).unwrap_or(Provider::OpenAiChat);
    match EndpointIdentity::parse(provider, Some(raw)) {
        Ok(_) => (s(S::BaseUrlHint, language), false),
        Err(error) => (endpoint_error_text(language, &error), true),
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

fn credential_status_text(
    state: &AppState,
    settings: &SettingsData,
    status: CredentialStatus,
) -> &'static str {
    let language = settings.language;
    match status {
        CredentialStatus::Unconfigured => {
            let provider = settings.model_provider.trim();
            let key = if provider.is_empty() {
                Key::ChooseProviderForCredential
            } else if Provider::from_key(provider).is_none() {
                Key::UnsupportedProvider
            } else {
                Key::CredentialEndpointInvalid
            };
            i18n::t(language, key)
        }
        CredentialStatus::Missing if !state.secure_store_supported() => {
            i18n::t(language, Key::SecureStoreUnavailable)
        }
        CredentialStatus::Missing => s(S::NoKeySaved, language),
        CredentialStatus::Session => s(S::KeySavedSession, language),
        CredentialStatus::Stored => s(S::KeySavedStored, language),
        CredentialStatus::Environment => s(S::KeyFromEnvironment, language),
        CredentialStatus::Unavailable => i18n::t(language, Key::CredentialReadFailed),
    }
}

fn font_status_text(status: CompanionStatus, total: u64, language: Language) -> String {
    let key = match status {
        CompanionStatus::Downloading(received) => {
            let megabytes = |bytes: u64| bytes as f64 / 1_000_000.0;
            return format!(
                "{} {:.1} / {:.1} MB",
                s(S::FontDownloading, language),
                megabytes(received),
                megabytes(total)
            );
        }
        CompanionStatus::Applying => S::FontApplying,
        CompanionStatus::Absent => S::FontAbsent,
        CompanionStatus::Installed => S::FontInstalled,
        CompanionStatus::Removing => S::FontRemoving,
        CompanionStatus::Removed => S::FontRemoved,
        CompanionStatus::Failed(CompanionFailure::Network) => S::FontFailedNetwork,
        CompanionStatus::Failed(CompanionFailure::Verification) => S::FontFailedVerification,
        CompanionStatus::Failed(CompanionFailure::Disk) => S::FontFailedDisk,
        CompanionStatus::Failed(CompanionFailure::Registration) => S::FontFailedRegistration,
        CompanionStatus::Failed(CompanionFailure::Removal) => S::FontFailedRemoval,
    };
    s(key, language).to_owned()
}

fn font_disclosure(language: Language) -> String {
    let megabytes = companion_font::SIZE as f64 / 1_000_000.0;
    let (host, license) = (companion_font::HOST, companion_font::LICENSE);
    match language {
        Language::English => format!(
            "Source Han Sans CN by Adobe pairs Chinese text with the app's own type. \
             Downloading it fetches about {megabytes:.1} MB from {host} ({license}) once, \
             and keeps it in MarkTurbo's own data folder; nothing is installed for the \
             rest of the system. No document content is sent."
        ),
        Language::Chinese => format!(
            "Adobe 思源黑体 CN 让中文与应用自带字体更协调。下载时会从 {host} 获取约 \
             {megabytes:.1} MB（{license}），仅保存在 MarkTurbo 自己的数据目录中，\
             不会安装到系统。不会发送任何文档内容。"
        ),
    }
}

fn model(state: &AppState) -> SettingsModel {
    let settings = state.settings.get();
    let language = settings.language;
    // The secure store is read only while the page is up.
    let status = state
        .settings_open
        .get()
        .then(|| state.credential_status_cached());
    let (note, note_error) = base_url_note(language, &settings);
    let companion = &state.companion_font;
    let font = companion.status.get();
    // The disclosure stays while downloading, so the action row does not jump
    // under the pointer that started it.
    let disclose = matches!(
        companion.action(),
        Some(CompanionAction::Download | CompanionAction::Retry)
    ) || matches!(
        font,
        CompanionStatus::Downloading(_) | CompanionStatus::Applying
    );
    let counts = state.usage_counts.get();
    let usage_open = state.usage_inspection_open.get();
    SettingsModel {
        provider: provider_id(&settings).to_owned(),
        base_url: settings.model_base_url.clone(),
        model_name: settings.model_name.clone(),
        translate_to: settings.translate_to.clone(),
        base_url_note: note.to_owned(),
        base_url_error: note_error,
        credential_status: status
            .map(|status| credential_status_text(state, &settings, status).to_owned())
            .unwrap_or_default(),
        credential_tall: match status {
            Some(CredentialStatus::Unconfigured | CredentialStatus::Unavailable) => true,
            Some(CredentialStatus::Missing) => !state.secure_store_supported(),
            _ => false,
        },
        credential_failed: status == Some(CredentialStatus::Unavailable),
        store_supported: state.secure_store_supported(),
        credential_ready: status != Some(CredentialStatus::Unconfigured),
        credential_stored: status == Some(CredentialStatus::Stored),
        credential_removable: matches!(
            status,
            Some(CredentialStatus::Stored | CredentialStatus::Session)
        ),
        cache_enabled: settings.translation_cache_enabled,
        language: match language {
            Language::English => "en",
            Language::Chinese => "zh",
        }
        .to_owned(),
        theme: match settings.theme {
            ThemePreference::System => "system",
            ThemePreference::Light => "light",
            ThemePreference::Dark => "dark",
        }
        .to_owned(),
        font_status: font_status_text(font, companion.size(), language),
        font_disclosure: disclose.then(|| font_disclosure(language)),
        font_download: companion.offers(CompanionAction::Download),
        font_retry: companion.offers(CompanionAction::Retry),
        font_cancel: companion.offers(CompanionAction::Cancel),
        font_remove: companion.offers(CompanionAction::Remove),
        usage_enabled: settings.usage_metrics_enabled,
        usage_summary: i18n::usage_summary(language, &counts).to_string(),
        usage_open,
        usage_lines: if usage_open {
            i18n::usage_details(language, &counts)
                .lines()
                .map(str::to_owned)
                .collect()
        } else {
            Vec::new()
        },
        notice: state.settings_notice.get().to_string(),
        notice_error: state.settings_notice_error.get(),
    }
}

fn strings(language: Language) -> SettingsStrings {
    let t = |key| i18n::t(language, key).to_owned();
    let c = |key| s(key, language).to_owned();
    SettingsStrings {
        title: t(Key::Settings),
        close: t(Key::Close),
        endpoint: c(S::Endpoint),
        provider: t(Key::Provider),
        provider_best: t(Key::ProviderBestAvailable),
        provider_anthropic: Provider::AnthropicMessages.label().to_owned(),
        provider_open_ai_chat: Provider::OpenAiChat.label().to_owned(),
        provider_open_ai_responses: Provider::OpenAiResponses.label().to_owned(),
        provider_help: t(Key::ProviderHelp),
        base_url: t(Key::BaseUrl),
        wire_default: c(S::ProviderDefault),
        model: t(Key::Model),
        model_help: t(Key::ModelHelp),
        credential: t(Key::Credential),
        store: t(Key::StoreCredentialSecurely),
        replace: c(S::Replace),
        session: t(Key::UseCredentialForSession),
        remove: c(S::Remove),
        translation: t(Key::Translation),
        target_language: t(Key::TargetLanguage),
        target_placeholder: c(S::TargetLanguagePlaceholder),
        target_hint: c(S::TargetLanguageHint),
        cache: t(Key::TranslationCache),
        cache_hint: t(Key::TranslationCacheHint),
        cache_clear: t(Key::ClearTranslationCache),
        on: t(Key::UsageOn),
        off: t(Key::UsageOff),
        language: t(Key::Language_),
        theme: t(Key::Theme),
        system: t(Key::System),
        light: t(Key::Light),
        dark: t(Key::Dark),
        chinese_font: c(S::ChineseFont),
        download: c(S::DownloadAndApply),
        retry: c(S::Retry),
        cancel: t(Key::Cancel),
        usage_disclosure: t(Key::UsageDisclosure),
        usage_counters: t(Key::UsageCounters),
        usage_retention: t(Key::UsageRetention),
        usage_inspect: t(Key::UsageInspect),
        usage_hide: t(Key::UsageHideDetails),
        usage_export: t(Key::UsageExport),
        usage_clear: t(Key::UsageClear),
    }
}
