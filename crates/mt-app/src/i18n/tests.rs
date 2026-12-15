use mt_core::model::{EndpointIdentity, ModelOperation, ModelRequestDisclosure};
use mt_core::settings::Language;

use super::messages::civil_date;
use super::*;

/// Every key the enum defines, so the coverage tests cannot silently miss one
/// that was added later.
const EVERY_KEY: &[Key] = &[
    Key::Workspace,
    Key::Close,
    Key::Quit,
    Key::Refresh,
    Key::SearchFiles,
    Key::ShowingFirstResults,
    Key::ResolvingInstructions,
    Key::Revising,
    Key::PreviewEmpty,
    Key::PreviewLoading,
    Key::PreviewTooLarge,
    Key::DiagramCouldNotRender,
    Key::SaveConflictDetail,
    Key::Opened,
    Key::Reloaded,
    Key::OpenFailed,
    Key::OpenFolderFailed,
    Key::ReloadFailed,
    Key::SaveFailed,
    Key::SaveAsFailed,
    Key::OverwriteFailed,
    Key::SettingsSaved,
    Key::SettingsSaveFailed,
    Key::ReviewWithContext,
    Key::File,
    Key::Assumption,
    Key::System,
    Key::Light,
    Key::Dark,
    Key::ActionUndone,
    Key::KeyStoredForSession,
    Key::KeyStoredSecurely,
    Key::ClipboardTextUnavailable,
    Key::Translate,
    Key::BilingualTranslation,
    Key::BilingualSource,
    Key::BilingualTranslated,
    Key::BilingualCopy,
    Key::BilingualCopied,
    Key::BilingualClose,
    Key::BilingualTranslating,
    Key::BilingualFromCache,
    Key::Review,
    Key::ReviewLensPrompt,
    Key::ReviewLensAgentInstructions,
    Key::ReviewLensAgentSkill,
    Key::ReviewWaiting,
    Key::ReviewStale,
    Key::ReviewMalformed,
    Key::ReviewFailed,
    Key::ReviewReady,
    Key::ReviewPartial,
    Key::ReviewStatedGoal,
    Key::ReviewContext,
    Key::ReviewConstraints,
    Key::ReviewNonGoals,
    Key::ReviewDeliverable,
    Key::ReviewSuccessEvidence,
    Key::ReviewAssumptions,
    Key::ReviewDecisions,
    Key::ReviewPriorityCritical,
    Key::ReviewPriorityHigh,
    Key::ReviewPriorityMedium,
    Key::ReviewPriorityLow,
    Key::ReviewSourceStatement,
    Key::ReviewInference,
    Key::SendToModel,
    Key::ModelRequestWaiting,
    Key::ModelRequestDocumentClosed,
    Key::ModelRequestDocumentChanged,
    Key::Settings,
    Key::Save,
    Key::SaveAsPicker,
    Key::SaveAsSnapshotChanged,
    Key::Cancel,
    Key::SectionSkills,
    Key::Searching,
    Key::NoMatches,
    Key::Untitled,
    Key::Recent,
    Key::ModeSource,
    Key::ModeNative,
    Key::ModeWeb,
    Key::WebPreviewFailed,
    Key::Saved,
    Key::Open,
    Key::Theme,
    Key::Language_,
    Key::Translation,
    Key::TranslationCache,
    Key::TranslationCacheHint,
    Key::ClearTranslationCache,
    Key::TranslationCacheCleared,
    Key::TranslationCacheClearFailed,
    Key::Provider,
    Key::ProviderHelp,
    Key::Model,
    Key::ModelHelp,
    Key::BaseUrl,
    Key::TargetLanguage,
    Key::ApiKey,
    Key::Credential,
    Key::ProviderBestAvailable,
    Key::StoreCredentialSecurely,
    Key::UseCredentialForSession,
    Key::ChooseProviderForCredential,
    Key::UnsupportedProvider,
    Key::CredentialEndpointInvalid,
    Key::CredentialDeleted,
    Key::CredentialReadFailed,
    Key::CredentialRequired,
    Key::CredentialWriteFailed,
    Key::CredentialDeleteFailed,
    Key::SecureStoreUnavailable,
    Key::EndpointInvalidUrl,
    Key::EndpointUnsupportedScheme,
    Key::EndpointMissingHost,
    Key::EndpointUserInfoNotAllowed,
    Key::EndpointQueryNotAllowed,
    Key::EndpointFragmentNotAllowed,
    Key::EndpointInsecureRemoteTransport,
    Key::UsageCounters,
    Key::UsageDisclosure,
    Key::UsageRetention,
    Key::UsageOff,
    Key::UsageOn,
    Key::UsageInspect,
    Key::UsageHideDetails,
    Key::UsageExport,
    Key::UsageClear,
    Key::UsageExportFileName,
    Key::UsageExportFormat,
    Key::UsageConsentSaved,
    Key::UsageConsentSaveFailed,
    Key::UsageUnavailable,
    Key::UsageExported,
    Key::UsageExportFailed,
    Key::UsageCleared,
    Key::UsageFirstLaunch,
    Key::UsageArtifactOpened,
    Key::UsageArtifactPasted,
    Key::UsageReviewStarted,
    Key::UsageReviewCompleted,
    Key::UsageClarificationAnswered,
    Key::UsageClarificationDeferred,
    Key::UsageClarificationRejected,
    Key::UsageRevisionDecision,
    Key::UsageRevisionApplied,
    Key::UsageArtifactSaved,
    Key::UsageArtifactCopied,
    Key::UsageProviderFailure,
    Key::UsageCredentialFailure,
    Key::UsageStaleResultBlocked,
    Key::UsageRecoveryRestored,
    Key::UsageAcceptedHunks,
    Key::UsageRejectedHunks,
    Key::UsageScopeDocument,
    Key::UsageScopeSelection,
    Key::UsageLensSpecification,
    Key::UsageLensPlan,
    Key::UsageDurationUnderOne,
    Key::UsageDurationOneToFive,
    Key::UsageDurationFiveToFifteen,
    Key::UsageDurationFifteenPlus,
];

#[test]
fn every_key_has_a_string_in_every_language() {
    for &key in EVERY_KEY {
        for language in Language::ALL {
            let value = t(language, key);
            assert!(
                !value.is_empty(),
                "{key:?} is empty in {}",
                language.label()
            );
        }
    }
}

#[test]
fn chinese_covers_every_key() {
    for &key in EVERY_KEY {
        assert!(
            !chinese(key).is_empty(),
            "{key:?} has no Chinese translation"
        );
    }
}

#[test]
fn chinese_preserves_shared_english_labels() {
    // A shared technical label remains readable, not an enum variant name.
    assert_eq!(t(Language::Chinese, Key::ModeWeb), "兼容预览");
    assert!(!t(Language::Chinese, Key::ModeWeb).contains("Key::"));
}

#[test]
fn usage_day_keys_render_as_dates() {
    for (day, expected) in [
        (0, "1970-01-01"),
        (58, "1970-02-28"),
        (59, "1970-03-01"),
        (11_017, "2000-03-01"),
        (20_410, "2025-11-18"),
        (100_000, "2243-10-17"),
    ] {
        assert_eq!(civil_date(day), expected, "day {day}");
    }
}

#[test]
fn usage_details_render_dates_not_day_numbers() {
    let aggregate: mt_core::usage::UsageAggregate = serde_json::from_str(
        r#"{"schema_version":1,"days":{"20410":{"events":{"artifact_pasted":1},"review_started":{},"review_durations":{},"accepted_hunks":0,"rejected_hunks":0}}}"#,
    )
    .expect("the aggregate parses");
    let details = usage_details(Language::English, &aggregate);
    assert!(
        details.lines().any(|line| line == "2025-11-18"),
        "{details}"
    );
    assert!(!details.contains("20410"), "{details}");
}

#[test]
fn usage_summary_uses_singulars_for_one() {
    let one_event: mt_core::usage::UsageAggregate = serde_json::from_str(
        r#"{"schema_version":1,"days":{"20410":{"events":{"artifact_opened":1},"review_started":{},"review_durations":{},"accepted_hunks":0,"rejected_hunks":0}}}"#,
    )
    .expect("the aggregate parses");
    let summary = usage_summary(Language::English, &one_event);
    assert!(summary.contains("1 day active ·"), "{summary}");
    assert!(summary.contains("1 total event"), "{summary}");

    let one_each: mt_core::usage::UsageAggregate = serde_json::from_str(
        r#"{"schema_version":1,"days":{"20410":{"events":{"review_completed":1,"revision_decision":1},"review_started":{},"review_durations":{},"accepted_hunks":0,"rejected_hunks":0}}}"#,
    )
    .expect("the aggregate parses");
    let summary = usage_summary(Language::English, &one_each);
    assert!(summary.contains("1 Review ·"), "{summary}");
    assert!(summary.contains("1 revision decision ·"), "{summary}");
}

#[test]
fn usage_summary_keeps_plurals_for_many() {
    let aggregate: mt_core::usage::UsageAggregate = serde_json::from_str(
        r#"{"schema_version":1,"days":{"20410":{"events":{"review_completed":2,"revision_decision":2},"review_started":{},"review_durations":{},"accepted_hunks":0,"rejected_hunks":0},"20411":{"events":{},"review_started":{},"review_durations":{},"accepted_hunks":0,"rejected_hunks":0}}}"#,
    )
    .expect("the aggregate parses");
    let summary = usage_summary(Language::English, &aggregate);
    assert!(summary.contains("2 days active ·"), "{summary}");
    assert!(summary.contains("2 Reviews ·"), "{summary}");
    assert!(summary.contains("2 revision decisions ·"), "{summary}");
    assert!(summary.contains("4 total events"), "{summary}");
}

#[test]
fn the_prompt_lens_is_localized() {
    assert_eq!(t(Language::English, Key::ReviewLensPrompt), "Prompt");
    assert_eq!(t(Language::Chinese, Key::ReviewLensPrompt), "提示词");
}

#[test]
fn languages_are_listed_under_their_own_names() {
    // A picker that says "Chinese" in English is unreadable to the person
    // who needs it.
    assert_eq!(Language::Chinese.label(), "简体中文");
    assert_eq!(Language::English.label(), "English");
}

#[test]
fn language_keys_round_trip_and_are_bcp47() {
    for language in Language::ALL {
        assert_eq!(Language::from_key(language.key()), language);
        assert!(language.key().contains('-'), "{}", language.key());
    }
    // Case-insensitive, since a hand-edited settings file may say `zh-CN`.
    assert_eq!(Language::from_key("zh-CN"), Language::Chinese);
    // Unknown falls back rather than panicking.
    assert_eq!(Language::from_key("kl-GL"), Language::default());
}

#[test]
fn picker_commands_use_the_platform_ellipsis_convention() {
    for key in [Key::SaveAsPicker] {
        for language in Language::ALL {
            let label = t(language, key);
            assert!(label.ends_with('\u{2026}'), "{key:?}: {label}");
            assert!(!label.ends_with("..."), "{key:?}: {label}");
        }
    }
}

#[test]
fn destructive_and_recent_labels_name_the_exact_path() {
    let path = std::path::Path::new("C:/work/notes.md");
    for language in Language::ALL {
        assert!(replace_file_title(language, path).contains("notes.md"));
        assert!(replace_file_description(language, path).contains("C:/work/notes.md"));
        assert!(open_recent_target_label(language, path).contains("C:/work/notes.md"));
        assert!(remove_recent_target_label(language, path).contains("C:/work/notes.md"));
    }
}

#[test]
fn model_request_disclosure_is_complete_in_each_interface_language() {
    use mt_core::model::{
        AgentSkillRequest, AgentSkillRequestEntry, OutboundScope, RevisionDisclosureDetails,
        RevisionRequestBinding,
    };

    let endpoint = EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiResponses,
        Some("http://127.0.0.1:8080/custom/v1/"),
    )
    .unwrap();
    let disclosure = ModelRequestDisclosure::new(
        ModelOperation::Translation,
        endpoint.clone(),
        OutboundScope::block(37),
    );

    let english = model_request_disclosure(Language::English, &disclosure);
    for expected in [
        "Operation: Translation",
        "Endpoint: local",
        "Wire format: OpenAI Responses",
        "Identity: http://127.0.0.1:8080/custom/v1/",
        "Transport: unencrypted; proxy disabled",
        "Scope: current block, 37 UTF-8 content bytes",
        "Protocol framing crosses this boundary.\nThe disclosed source content also crosses it.",
    ] {
        assert!(
            english.contains(expected),
            "missing {expected:?} in {english:?}"
        );
    }

    let chinese = model_request_disclosure(Language::Chinese, &disclosure);
    for expected in [
        "操作：翻译",
        "端点：本地",
        "协议格式：OpenAI Responses",
        "端点标识：http://127.0.0.1:8080/custom/v1/",
        "传输：未加密；已禁用代理",
        "范围：当前块，37 UTF-8 内容字节",
        "协议封装会跨越此边界。\n上述源内容也会跨越此边界发送。",
    ] {
        assert!(
            chinese.contains(expected),
            "missing {expected:?} in {chinese:?}"
        );
    }

    let revision = ModelRequestDisclosure::revision_with_details(
        endpoint.clone(),
        OutboundScope::document(37),
        RevisionRequestBinding::new([0x03; 32], 7, 11, [0x04; 32], [0x01; 32], [0x02; 32]),
        RevisionDisclosureDetails::new(123, 45, 2),
    );
    let revision_english = model_request_disclosure(Language::English, &revision);
    for expected in [
        "Operation: Revision",
        "Scope: document, 37 UTF-8 content bytes",
        "Source scope is frozen for this Revision.",
        "Source SHA-256: 030303",
        "Source revision: 7",
        "Source generation: 11",
        "Artifact lens digest: 040404",
        "Review context digest: 010101",
        "Answers digest: 020202",
        "Review context: 123 UTF-8 JSON bytes.",
        "Answers: 2 states, 45 UTF-8 JSON bytes.",
    ] {
        assert!(
            revision_english.contains(expected),
            "missing {expected:?} in {revision_english:?}"
        );
    }

    let revision_chinese = model_request_disclosure(Language::Chinese, &revision);
    for expected in [
        "操作：修订",
        "范围：文档，37 UTF-8 内容字节",
        "此修订的源范围已冻结。",
        "源 SHA-256：030303",
        "源修订：7",
        "源代次：11",
        "工件 lens 摘要：040404",
        "审查上下文摘要：010101",
        "答案摘要：020202",
        "审查上下文：123 UTF-8 JSON 字节。",
        "答案：2 个状态，共 45 UTF-8 JSON 字节。",
    ] {
        assert!(
            revision_chinese.contains(expected),
            "missing {expected:?} in {revision_chinese:?}"
        );
    }

    let context = ModelRequestDisclosure::new(
        ModelOperation::Review,
        endpoint.clone(),
        OutboundScope::document_with_effective_agent_context(
            12,
            ["workspace AGENTS.md", "project CONTEXT.md"],
        )
        .unwrap(),
    );
    for language in Language::ALL {
        let message = model_request_disclosure(language, &context);
        assert!(message.contains("workspace AGENTS.md"));
        assert!(message.contains("project CONTEXT.md"));
    }

    let package = AgentSkillRequest::new(
        vec![
            AgentSkillRequestEntry::new("SKILL.md", "entrypoint", b"root".to_vec()).unwrap(),
            AgentSkillRequestEntry::new(
                "references/guide.md",
                "referenced support",
                b"guide".to_vec(),
            )
            .unwrap(),
        ],
        vec![
            mt_core::model::AgentSkillOmission::new("references/private.md", "excluded by policy")
                .unwrap(),
        ],
    )
    .unwrap();
    let package = package.disclosure(ModelOperation::Review, endpoint);
    for language in Language::ALL {
        let message = model_request_disclosure(language, &package);
        for expected in [
            "SKILL.md (4 bytes): entrypoint",
            "references/guide.md (5 bytes): referenced support",
        ] {
            assert!(
                message.contains(expected),
                "missing {expected:?} in {message:?}"
            );
        }
    }
    assert!(model_request_disclosure(Language::English, &package).contains("partial"));
    assert!(model_request_disclosure(Language::Chinese, &package).contains("部分"));
}

#[test]
fn local_https_status_discloses_encryption_and_disabled_proxy_in_both_languages() {
    let endpoint = EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some("https://127.0.0.1:8443/v1/"),
    )
    .unwrap();

    let english = model_endpoint_status(Language::English, &endpoint);
    assert!(english.contains("Transport is encrypted"), "{english}");
    assert!(english.contains("proxy is disabled"), "{english}");

    let chinese = model_endpoint_status(Language::Chinese, &endpoint);
    assert!(chinese.contains("传输已加密"), "{chinese}");
    assert!(chinese.contains("已禁用代理"), "{chinese}");
}

#[test]
fn english_is_the_default() {
    // Not because it is the better language, but because it is the one this
    // app's own strings are authored in, so it is the only one guaranteed
    // complete.
    assert_eq!(Language::default(), Language::English);
}

#[test]
fn credential_settings_strings_are_translated_and_content_free() {
    for language in Language::ALL {
        for key in [
            Key::Credential,
            Key::StoreCredentialSecurely,
            Key::UseCredentialForSession,
            Key::CredentialDeleted,
        ] {
            let value = t(language, key);
            assert!(!value.is_empty(), "{key:?} in {language:?}");
            assert!(!value.contains("sentinel-secret"));
        }
    }

    assert_ne!(
        t(Language::English, Key::StoreCredentialSecurely),
        t(Language::Chinese, Key::StoreCredentialSecurely)
    );
}
