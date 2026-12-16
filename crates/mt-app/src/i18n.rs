//! Interface strings.
//!
//! One enum of keys and one exhaustive table per language, rather than scattered
//! literals. Missing translations are compile errors.
//!
//! Deliberately not a general i18n framework. There is no pluralization, no
//! gender, no date formatting — this app's interface is a few dozen labels, and
//! the cost of a framework would exceed the strings it manages.

mod messages;

#[cfg(test)]
mod tests;

use mt_core::settings::Language;

pub use messages::{
    delete_model_credential_description, effective_context_choice_label,
    environment_credential_description, migrate_legacy_credential_description,
    model_endpoint_error, model_endpoint_status, model_request_disclosure,
    open_recent_target_label, remove_recent_target_label, replace_file_description,
    replace_file_title, save_as_path_already_open_message, save_as_snapshot_changed_message,
    usage_details, usage_summary,
};
pub(crate) use messages::{diagram_failure_label, file_name};

/// Every string the interface shows.
///
/// Adding a variant is a compile error in each language's `match`, which is the
/// point: a language that silently lost a string would be discovered by a user,
/// not by the build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    // Title bar and commands
    Workspace,
    Close,
    Quit,
    Refresh,
    SearchFiles,
    ShowingFirstResults,
    ResolvingInstructions,
    Revising,
    PreviewEmpty,
    PreviewLoading,
    PreviewTooLarge,
    DiagramCouldNotRender,
    SaveConflictDetail,
    Opened,
    Reloaded,
    OpenFailed,
    OpenFolderFailed,
    ReloadFailed,
    SaveFailed,
    SaveAsFailed,
    OverwriteFailed,
    SettingsSaved,
    SettingsSaveFailed,
    ReviewWithContext,
    File,
    Assumption,
    System,
    Light,
    Dark,
    ActionUndone,
    KeyStoredForSession,
    KeyStoredSecurely,
    ClipboardTextUnavailable,
    Translate,
    BilingualTranslation,
    BilingualSource,
    BilingualTranslated,
    BilingualCopy,
    BilingualCopied,
    BilingualClose,
    BilingualTranslating,
    BilingualFromCache,
    BilingualStale,
    Review,
    ReviewLensPrompt,
    ReviewLensAgentInstructions,
    ReviewLensAgentSkill,
    ReviewWaiting,
    ReviewStale,
    ReviewMalformed,
    ReviewFailed,
    ReviewReady,
    ReviewPartial,
    ReviewStatedGoal,
    ReviewContext,
    ReviewConstraints,
    ReviewNonGoals,
    ReviewDeliverable,
    ReviewSuccessEvidence,
    ReviewAssumptions,
    ReviewDecisions,
    ReviewPriorityCritical,
    ReviewPriorityHigh,
    ReviewPriorityMedium,
    ReviewPriorityLow,
    ReviewSourceStatement,
    ReviewInference,

    // Approved Revision workflow
    SendToModel,
    ModelRequestWaiting,
    ModelRequestDocumentClosed,
    ModelRequestDocumentChanged,
    Settings,
    Save,
    SaveAsPicker,
    SaveAsSnapshotChanged,
    Cancel,

    // Side panels
    SectionSkills,

    // Search
    Searching,
    NoMatches,

    // Tabs
    Untitled,

    // Empty states
    Recent,

    // Document view
    ModeSource,
    ModeNative,
    ModeWeb,
    WebPreviewFailed,

    // Inspector fields
    Saved,
    Open,

    // Settings pages
    Theme,
    Language_,
    Translation,
    TranslationCache,
    TranslationCacheHint,
    ClearTranslationCache,
    TranslationCacheCleared,
    TranslationCacheClearFailed,
    Provider,
    ProviderHelp,
    Model,
    ModelHelp,
    BaseUrl,
    TargetLanguage,
    ApiKey,
    Credential,
    ProviderBestAvailable,

    // Credential commands and status
    StoreCredentialSecurely,
    UseCredentialForSession,
    ChooseProviderForCredential,
    UnsupportedProvider,
    CredentialEndpointInvalid,
    CredentialDeleted,
    CredentialReadFailed,
    CredentialRequired,
    CredentialWriteFailed,
    CredentialDeleteFailed,
    SecureStoreUnavailable,

    // Endpoint validation
    EndpointInvalidUrl,
    EndpointUnsupportedScheme,
    EndpointMissingHost,
    EndpointUserInfoNotAllowed,
    EndpointQueryNotAllowed,
    EndpointFragmentNotAllowed,
    EndpointInsecureRemoteTransport,

    // Optional local usage counters
    UsageCounters,
    UsageDisclosure,
    UsageRetention,
    UsageOff,
    UsageOn,
    UsageInspect,
    UsageHideDetails,
    UsageExport,
    UsageClear,
    UsageExportFileName,
    UsageExportFormat,
    UsageConsentSaved,
    UsageConsentSaveFailed,
    UsageUnavailable,
    UsageExported,
    UsageExportFailed,
    UsageCleared,
    UsageFirstLaunch,
    UsageArtifactOpened,
    UsageArtifactPasted,
    UsageReviewStarted,
    UsageReviewCompleted,
    UsageClarificationAnswered,
    UsageClarificationDeferred,
    UsageClarificationRejected,
    UsageRevisionDecision,
    UsageRevisionApplied,
    UsageArtifactSaved,
    UsageArtifactCopied,
    UsageProviderFailure,
    UsageCredentialFailure,
    UsageStaleResultBlocked,
    UsageRecoveryRestored,
    UsageAcceptedHunks,
    UsageRejectedHunks,
    UsageScopeDocument,
    UsageScopeSelection,
    UsageLensSpecification,
    UsageLensPlan,
    UsageDurationUnderOne,
    UsageDurationOneToFive,
    UsageDurationFiveToFifteen,
    UsageDurationFifteenPlus,
    AgentEditTitle,
    AgentEditTighten,
    AgentEditRewrite,
    AgentEditTranslate,
    AgentEditInstruction,
    AgentEditInstructionHint,
    AgentEditRun,
    AgentEditIncludeContext,
    AgentEditAccept,
    AgentEditReject,
    AgentEditClose,
    AgentEditWaiting,
    AgentEditProposed,
    AgentEditSelected,
}

/// The string for `key` in the language the user picked.
pub fn t(language: Language, key: Key) -> &'static str {
    match language {
        Language::English => english(key),
        Language::Chinese => chinese(key),
    }
}

fn english(key: Key) -> &'static str {
    match key {
        Key::Workspace => "Workspace",
        Key::Close => "Close",
        Key::Quit => "Quit",
        Key::Refresh => "Refresh",
        Key::SearchFiles => "Search files",
        Key::ShowingFirstResults => "Showing the first results only.",
        Key::ResolvingInstructions => "Resolving instructions…",
        Key::Revising => "Revising…",
        Key::PreviewEmpty => "Nothing to preview yet.",
        Key::PreviewLoading => "Preparing preview…",
        Key::PreviewTooLarge => "This preview is too large to display.",
        Key::DiagramCouldNotRender => "could not render",
        Key::SaveConflictDetail => {
            "Save refused: the file changed on disk. Compare versions, keep yours, use the disk version, or choose Save As…."
        }
        Key::Opened => "Opened",
        Key::Reloaded => "Reloaded",
        Key::OpenFailed => "Open failed",
        Key::OpenFolderFailed => "Open folder failed",
        Key::ReloadFailed => "Reload failed",
        Key::SaveFailed => "Save failed",
        Key::SaveAsFailed => "Save As failed",
        Key::OverwriteFailed => "Overwrite failed",
        Key::SettingsSaved => "Settings saved.",
        Key::SettingsSaveFailed => {
            "Could not save settings. Check that the settings file is writable, then try again."
        }
        Key::ReviewWithContext => "Review with selected context",
        Key::File => "File",
        Key::Assumption => "Assumption",
        Key::System => "System",
        Key::Light => "Light",
        Key::Dark => "Dark",
        Key::ActionUndone => "Undone.",
        Key::KeyStoredForSession => "Key stored for this session.",
        Key::KeyStoredSecurely => "Key stored securely.",
        Key::ClipboardTextUnavailable => "Clipboard does not contain text or is unavailable.",
        Key::Translate => "Translate",
        Key::BilingualTranslation => "Bilingual translation",
        Key::BilingualSource => "Source",
        Key::BilingualTranslated => "Translation",
        Key::BilingualCopy => "Copy translated text",
        Key::BilingualCopied => "Translated text copied.",
        Key::BilingualClose => "Close bilingual view",
        Key::BilingualTranslating => "Translating uncached blocks…",
        Key::BilingualFromCache => "Served from the local cache.",
        Key::BilingualStale => "Source changed; this block's translation is stale.",
        Key::Review => "Review",
        Key::ReviewLensPrompt => "Prompt",
        Key::ReviewLensAgentInstructions => "Agent Instructions",
        Key::ReviewLensAgentSkill => "Agent Skill",
        Key::ReviewWaiting => "Waiting for review request approval…",
        Key::ReviewStale => "This review describes an older source revision and is stale.",
        Key::ReviewMalformed => {
            "The model returned malformed Review data; nothing was shown as trusted output."
        }
        Key::ReviewFailed => "Review failed. The source document was not changed.",
        Key::ReviewReady => "Review ready",
        Key::ReviewPartial => "Partial review",
        Key::ReviewStatedGoal => "Stated goal",
        Key::ReviewContext => "Relevant context and inputs",
        Key::ReviewConstraints => "Constraints and non-goals",
        Key::ReviewNonGoals => "Non-goals",
        Key::ReviewDeliverable => "Expected deliverable",
        Key::ReviewSuccessEvidence => "Success evidence",
        Key::ReviewAssumptions => "Inferred assumptions",
        Key::ReviewDecisions => "Unresolved or contradictory decisions",
        Key::ReviewPriorityCritical => "Critical",
        Key::ReviewPriorityHigh => "High",
        Key::ReviewPriorityMedium => "Medium",
        Key::ReviewPriorityLow => "Low",
        Key::ReviewSourceStatement => "Source statement",
        Key::ReviewInference => "Inference",

        Key::SendToModel => "Send",
        Key::ModelRequestWaiting => "Waiting for model request approval…",
        Key::ModelRequestDocumentClosed => "Model request cancelled because the document closed",
        Key::ModelRequestDocumentChanged => {
            "The document changed while approval was pending. Review the updated scope and try again."
        }
        Key::Settings => "Settings",
        Key::Save => "Save",
        Key::SaveAsPicker => "Save As\u{2026}",
        Key::SaveAsSnapshotChanged => {
            "The document changed while Save As was open. The pending close was cancelled."
        }
        Key::Cancel => "Cancel",

        Key::SectionSkills => "Skills",

        Key::Searching => "Searching…",
        Key::NoMatches => "No matches.",

        Key::Untitled => "Untitled",

        Key::Recent => "Recent",

        Key::ModeSource => "Edit",
        Key::ModeNative => "Preview",
        Key::ModeWeb => "Compatibility Preview",
        Key::WebPreviewFailed => "The Web preview could not be opened.",

        Key::Saved => "Saved",
        Key::Open => "Open",

        Key::Theme => "Theme",
        Key::Language_ => "Language",
        Key::Translation => "Translation",
        Key::TranslationCache => "Local translation cache",
        Key::TranslationCacheHint => "Reuses translated blocks locally. No extra network requests.",
        Key::ClearTranslationCache => "Clear translation cache",
        Key::TranslationCacheCleared => "Translation cache cleared.",
        Key::TranslationCacheClearFailed => "The translation cache could not be cleared.",
        Key::Provider => "Wire format",
        Key::ProviderHelp => {
            "Selects the API protocol. Choose a specific format to store its credential; \
             Best available automatically picks a configured format when Review starts."
        }
        Key::Model => "Model",
        Key::ModelHelp => {
            "Leave empty to use MARKTURBO_MODEL, then MARKTURBO_TRANSLATE_MODEL, then the wire \
             format's default model."
        }
        Key::BaseUrl => "Base URL",
        Key::TargetLanguage => "Target language",
        Key::ApiKey => "API key",
        Key::Credential => "Credential",
        Key::ProviderBestAvailable => "Best available",

        Key::StoreCredentialSecurely => "Store securely",
        Key::UseCredentialForSession => "Use for session",
        Key::ChooseProviderForCredential => {
            "Choose a wire format above (not Best available) to configure its credential."
        }
        Key::UnsupportedProvider => "The configured wire format is not supported.",
        Key::CredentialEndpointInvalid => "Fix the endpoint before configuring credentials.",
        Key::CredentialDeleted => "Credential deleted for this endpoint.",
        Key::CredentialReadFailed => {
            "The secure credential could not be read. Retry, or use \"Use for session\" or an \
             environment variable."
        }
        Key::CredentialRequired => "Enter a credential first.",
        Key::CredentialWriteFailed => {
            "Could not save to secure storage. Use \"Use for session\" instead, or check your \
             OS keychain permissions."
        }
        Key::CredentialDeleteFailed => {
            "Could not delete the stored credential. Try again, or remove it in your OS keychain."
        }
        Key::SecureStoreUnavailable => {
            "OS keychain storage is unavailable on this system. Use \"Use for session\" or set an \
             environment variable."
        }

        Key::EndpointInvalidUrl => "The endpoint URL is invalid.",
        Key::EndpointUnsupportedScheme => "The endpoint must use HTTP or HTTPS.",
        Key::EndpointMissingHost => "The endpoint URL is missing a host.",
        Key::EndpointUserInfoNotAllowed => "The endpoint URL cannot contain user information.",
        Key::EndpointQueryNotAllowed => "The endpoint URL cannot contain query parameters.",
        Key::EndpointFragmentNotAllowed => "The endpoint URL cannot contain a fragment.",
        Key::EndpointInsecureRemoteTransport => {
            "HTTPS is required for remote hosts. For a local server on this machine, use a numeric \
             loopback address such as http://127.0.0.1:11434/v1."
        }

        Key::UsageCounters => "Local usage counters",
        Key::UsageDisclosure => {
            "Optional local-only daily counts (opens, saves, Reviews, answers, revision decisions, \
             and errors). Never records document text, filenames, paths, credentials, or \
             timestamps. Stays on this device unless you export it."
        }
        Key::UsageRetention => {
            "Counts are kept for 180 days and pruned automatically. Turning this Off stops \
             recording; Clear counts deletes local history without affecting exported files."
        }
        Key::UsageOff => "Off",
        Key::UsageOn => "On",
        Key::UsageInspect => "Show details",
        Key::UsageHideDetails => "Hide details",
        Key::UsageExport => "Export counts…",
        Key::UsageClear => "Clear counts",
        Key::UsageExportFileName => "markturbo-usage.json",
        Key::UsageExportFormat => "JSON",
        Key::UsageConsentSaved => "Usage-counter preference saved.",
        Key::UsageConsentSaveFailed => {
            "Could not save the preference. Recording is off for this session; try again before restarting."
        }
        Key::UsageUnavailable => {
            "Local usage counts could not be read or written. Editing and Review remain available."
        }
        Key::UsageExported => "Aggregate counts exported. Nothing was uploaded.",
        Key::UsageExportFailed => {
            "Counts could not be exported. Choose a writable path that does not already exist."
        }
        Key::UsageCleared => {
            "Local counts deleted. Recording preference and exported copies are unchanged."
        }
        Key::UsageFirstLaunch => "First opted-in launch",
        Key::UsageArtifactOpened => "Artifacts opened",
        Key::UsageArtifactPasted => "Artifacts pasted",
        Key::UsageReviewStarted => "Reviews started",
        Key::UsageReviewCompleted => "Reviews completed",
        Key::UsageClarificationAnswered => "Clarification answers submitted",
        Key::UsageClarificationDeferred => "Clarifications deferred",
        Key::UsageClarificationRejected => "Clarifications rejected",
        Key::UsageRevisionDecision => "Revision decisions",
        Key::UsageRevisionApplied => "Revisions applied",
        Key::UsageArtifactSaved => "Artifacts saved",
        Key::UsageArtifactCopied => "Artifacts copied",
        Key::UsageProviderFailure => "Provider failures",
        Key::UsageCredentialFailure => "Credential failures",
        Key::UsageStaleResultBlocked => "Stale results blocked",
        Key::UsageRecoveryRestored => "Recovery restores",
        Key::UsageAcceptedHunks => "Accepted hunks",
        Key::UsageRejectedHunks => "Rejected hunks",
        Key::UsageScopeDocument => "Whole-artifact Review",
        Key::UsageScopeSelection => "Selection Review",
        Key::UsageLensSpecification => "Specification",
        Key::UsageLensPlan => "Plan",
        Key::UsageDurationUnderOne => "Review duration under 1 minute",
        Key::UsageDurationOneToFive => "Review duration 1–5 minutes",
        Key::UsageDurationFiveToFifteen => "Review duration 5–15 minutes",
        Key::UsageDurationFifteenPlus => "Review duration 15 minutes or more",
        Key::AgentEditTitle => "Inline agent edit",
        Key::AgentEditTighten => "Tighten",
        Key::AgentEditRewrite => "Rewrite",
        Key::AgentEditTranslate => "Translate",
        Key::AgentEditInstruction => "Instruction",
        Key::AgentEditInstructionHint => "e.g. make this one sentence",
        Key::AgentEditRun => "Run",
        Key::AgentEditIncludeContext => "Include the surrounding section",
        Key::AgentEditAccept => "Accept",
        Key::AgentEditReject => "Reject",
        Key::AgentEditClose => "Close inline agent edit",
        Key::AgentEditWaiting => "Running the local agent…",
        Key::AgentEditProposed => "Proposed text",
        Key::AgentEditSelected => "Selected text",
    }
}

/// Chinese strings.
///
/// Technical terms and file names stay in English — `SKILL.md` is a filename,
/// not a word. The exhaustive match requires a translation for every key.
fn chinese(key: Key) -> &'static str {
    match key {
        Key::Workspace => "工作区",
        Key::Close => "关闭",
        Key::Quit => "退出",
        Key::Refresh => "刷新",
        Key::SearchFiles => "搜索文件",
        Key::ShowingFirstResults => "仅显示前几条结果。",
        Key::ResolvingInstructions => "正在解析指令…",
        Key::Revising => "正在修订…",
        Key::PreviewEmpty => "暂无内容可预览。",
        Key::PreviewLoading => "正在准备预览…",
        Key::PreviewTooLarge => "预览内容过大，无法显示。",
        Key::DiagramCouldNotRender => "无法渲染",
        Key::SaveConflictDetail => {
            "保存被拒绝：磁盘上的文件已更改。请比较版本、保留你的版本、采用磁盘版本，或选择“另存为…”。"
        }
        Key::Opened => "已打开",
        Key::Reloaded => "已重新加载",
        Key::OpenFailed => "打开失败",
        Key::OpenFolderFailed => "打开文件夹失败",
        Key::ReloadFailed => "重新加载失败",
        Key::SaveFailed => "保存失败",
        Key::SaveAsFailed => "另存为失败",
        Key::OverwriteFailed => "覆盖失败",
        Key::SettingsSaved => "设置已保存。",
        Key::SettingsSaveFailed => "无法保存设置。请检查设置文件是否可写，然后重试。",
        Key::ReviewWithContext => "使用所选上下文审查",
        Key::File => "文件",
        Key::Assumption => "假设",
        Key::System => "跟随系统",
        Key::Light => "浅色",
        Key::Dark => "深色",
        Key::ActionUndone => "已撤销。",
        Key::KeyStoredForSession => "密钥已保存到当前会话。",
        Key::KeyStoredSecurely => "密钥已安全保存。",
        Key::ClipboardTextUnavailable => "剪贴板中没有文本，或剪贴板当前不可用。",
        Key::Translate => "翻译",
        Key::BilingualTranslation => "双语翻译",
        Key::BilingualSource => "原文",
        Key::BilingualTranslated => "译文",
        Key::BilingualCopy => "复制译文",
        Key::BilingualCopied => "已复制译文。",
        Key::BilingualClose => "关闭双语视图",
        Key::BilingualTranslating => "正在翻译未缓存的块…",
        Key::BilingualFromCache => "来自本地缓存。",
        Key::BilingualStale => "原文已修改，此块译文已过期。",
        Key::Review => "审查",
        Key::ReviewLensPrompt => "提示词",
        Key::ReviewLensAgentInstructions => "Agent Instructions",
        Key::ReviewLensAgentSkill => "Agent Skill",
        Key::ReviewWaiting => "正在等待审查请求授权…",
        Key::ReviewStale => "此审查描述的是较旧的源版本，已过期。",
        Key::ReviewMalformed => "模型返回的审查数据格式无效，未显示为可信结果。",
        Key::ReviewFailed => "审查失败，源文档未被修改。",
        Key::ReviewReady => "审查已就绪",
        Key::ReviewPartial => "部分审查",
        Key::ReviewStatedGoal => "明确目标",
        Key::ReviewContext => "相关上下文和输入",
        Key::ReviewConstraints => "约束与非目标",
        Key::ReviewNonGoals => "非目标",
        Key::ReviewDeliverable => "预期交付物",
        Key::ReviewSuccessEvidence => "成功证据",
        Key::ReviewAssumptions => "推断的假设",
        Key::ReviewDecisions => "未解决或相互矛盾的决策",
        Key::ReviewPriorityCritical => "关键",
        Key::ReviewPriorityHigh => "高",
        Key::ReviewPriorityMedium => "中",
        Key::ReviewPriorityLow => "低",
        Key::ReviewSourceStatement => "源文本陈述",
        Key::ReviewInference => "推断",

        Key::SendToModel => "发送",
        Key::ModelRequestWaiting => "正在等待模型请求授权…",
        Key::ModelRequestDocumentClosed => "文档已关闭，模型请求已取消",
        Key::ModelRequestDocumentChanged => "等待授权期间文档已更改。请检查更新后的范围并重试。",
        Key::Settings => "设置",
        Key::Save => "保存",
        Key::SaveAsPicker => "另存为\u{2026}",
        Key::SaveAsSnapshotChanged => "另存为对话框打开期间文档已更改，待处理的关闭操作已取消。",
        Key::Cancel => "取消",

        Key::SectionSkills => "Skills",

        Key::Searching => "搜索中…",
        Key::NoMatches => "没有匹配项。",

        Key::Untitled => "未命名",

        Key::Recent => "最近打开",

        Key::ModeSource => "编辑",
        Key::ModeNative => "预览",
        Key::ModeWeb => "兼容预览",
        Key::WebPreviewFailed => "无法打开 Web 预览。",

        Key::Saved => "已保存",
        Key::Open => "打开",

        Key::Theme => "主题",
        Key::Language_ => "界面语言",
        Key::Translation => "翻译",
        Key::TranslationCache => "本地翻译缓存",
        Key::TranslationCacheHint => "在本地复用已翻译的块，不会产生额外网络请求。",
        Key::ClearTranslationCache => "清除翻译缓存",
        Key::TranslationCacheCleared => "翻译缓存已清除。",
        Key::TranslationCacheClearFailed => "无法清除翻译缓存。",
        Key::Provider => "协议格式",
        Key::ProviderHelp => {
            "选择 API 协议格式。指定具体格式后即可配置其凭据；“自动选择”会在审查开始时自动选用已配置凭据的格式。"
        }
        Key::Model => "模型",
        Key::ModelHelp => {
            "留空则依次使用 MARKTURBO_MODEL、MARKTURBO_TRANSLATE_MODEL，再使用该协议格式的默认模型。"
        }
        Key::BaseUrl => "接口地址",
        Key::TargetLanguage => "目标语言",
        Key::ApiKey => "API key",
        Key::Credential => "凭据",
        Key::ProviderBestAvailable => "自动选择",

        Key::StoreCredentialSecurely => "安全存储",
        Key::UseCredentialForSession => "仅本次会话使用",
        Key::ChooseProviderForCredential => {
            "请先在上方选择具体的协议格式（非“自动选择”），再配置其凭据。"
        }
        Key::UnsupportedProvider => "当前配置的协议格式不受支持。",
        Key::CredentialEndpointInvalid => "请先修正端点，再配置凭据。",
        Key::CredentialDeleted => "已删除此端点的凭据。",
        Key::CredentialReadFailed => {
            "无法读取安全存储的凭据。请重试，或改用“仅本次会话使用”或环境变量。"
        }
        Key::CredentialRequired => "请先输入凭据。",
        Key::CredentialWriteFailed => {
            "无法写入系统安全存储。请改用“仅本次会话使用”，或检查系统凭据管理器权限。"
        }
        Key::CredentialDeleteFailed => {
            "无法删除已存储的凭据。请重试，或在系统凭据管理器中手动删除。"
        }
        Key::SecureStoreUnavailable => {
            "当前系统不支持安全凭据存储。请点击“仅本次会话使用”或配置环境变量。"
        }

        Key::EndpointInvalidUrl => "端点 URL 无效。",
        Key::EndpointUnsupportedScheme => "端点必须使用 HTTP 或 HTTPS。",
        Key::EndpointMissingHost => "端点 URL 缺少主机。",
        Key::EndpointUserInfoNotAllowed => "端点 URL 不能包含用户信息。",
        Key::EndpointQueryNotAllowed => "端点 URL 不能包含查询参数。",
        Key::EndpointFragmentNotAllowed => "端点 URL 不能包含片段。",
        Key::EndpointInsecureRemoteTransport => {
            "远程主机必须使用 HTTPS。如果连接本机服务，请使用数字回环地址（例如 http://127.0.0.1:11434/v1）。"
        }

        Key::UsageCounters => "本地使用计数",
        Key::UsageDisclosure => {
            "可选的纯本地按日计数（打开、保存、审查、回答、修订决定及错误次数）。绝不记录文档正文、文件名、路径、凭据或时间戳。数据仅保存在本机，除非你主动导出。"
        }
        Key::UsageRetention => {
            "计数保留 180 天，过期自动清理。关闭即停止记录；“清除计数”仅删除本机记录，不影响已导出的文件。"
        }
        Key::UsageOff => "关闭",
        Key::UsageOn => "开启",
        Key::UsageInspect => "显示明细",
        Key::UsageHideDetails => "隐藏明细",
        Key::UsageExport => "导出计数…",
        Key::UsageClear => "清除计数",
        Key::UsageExportFileName => "markturbo-usage.json",
        Key::UsageExportFormat => "JSON",
        Key::UsageConsentSaved => "使用计数偏好已保存。",
        Key::UsageConsentSaveFailed => "无法保存偏好。本次会话已停止记录；请在重启前重试。",
        Key::UsageUnavailable => "无法读取或写入本地使用计数。编辑和审查仍然可用。",
        Key::UsageExported => "已导出汇总计数，未上传任何数据。",
        Key::UsageExportFailed => "无法导出计数。请选择可写且尚不存在的路径。",
        Key::UsageCleared => "已删除本地计数。记录偏好和已导出的副本不变。",
        Key::UsageFirstLaunch => "启用后的首次启动",
        Key::UsageArtifactOpened => "工件打开次数",
        Key::UsageArtifactPasted => "工件粘贴次数",
        Key::UsageReviewStarted => "审查开始次数",
        Key::UsageReviewCompleted => "审查完成次数",
        Key::UsageClarificationAnswered => "已提交的澄清回答数",
        Key::UsageClarificationDeferred => "暂缓的澄清数",
        Key::UsageClarificationRejected => "拒绝的澄清数",
        Key::UsageRevisionDecision => "修订决定次数",
        Key::UsageRevisionApplied => "修订应用次数",
        Key::UsageArtifactSaved => "工件保存次数",
        Key::UsageArtifactCopied => "工件复制次数",
        Key::UsageProviderFailure => "服务商失败次数",
        Key::UsageCredentialFailure => "凭据失败次数",
        Key::UsageStaleResultBlocked => "过期结果拦截次数",
        Key::UsageRecoveryRestored => "恢复操作次数",
        Key::UsageAcceptedHunks => "接受的修改块",
        Key::UsageRejectedHunks => "拒绝的修改块",
        Key::UsageScopeDocument => "完整工件审查",
        Key::UsageScopeSelection => "选区审查",
        Key::UsageLensSpecification => "规格",
        Key::UsageLensPlan => "计划",
        Key::UsageDurationUnderOne => "审查耗时不足 1 分钟",
        Key::UsageDurationOneToFive => "审查耗时 1–5 分钟",
        Key::UsageDurationFiveToFifteen => "审查耗时 5–15 分钟",
        Key::UsageDurationFifteenPlus => "审查耗时至少 15 分钟",
        Key::AgentEditTitle => "内联智能体编辑",
        Key::AgentEditTighten => "精简",
        Key::AgentEditRewrite => "重写",
        Key::AgentEditTranslate => "翻译",
        Key::AgentEditInstruction => "指令",
        Key::AgentEditInstructionHint => "例如：合并为一句",
        Key::AgentEditRun => "运行",
        Key::AgentEditIncludeContext => "包含周围段落",
        Key::AgentEditAccept => "接受",
        Key::AgentEditReject => "拒绝",
        Key::AgentEditClose => "关闭内联智能体编辑",
        Key::AgentEditWaiting => "正在运行本地智能体…",
        Key::AgentEditProposed => "建议文本",
        Key::AgentEditSelected => "选中的文本",
    }
}
