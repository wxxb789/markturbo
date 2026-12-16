use mt_core::{
    model::ModelCallError, review::provider::RevisionError, settings::Language,
    translate::provider::TranslationError,
};

use crate::keys::shortcut;

pub(crate) enum S {
    ReviewUnavailable,
    ReviewRequestRejected,
    ContextSelectionRejected,
    ContextRequestRejected,
    ReviewConsentRejected,
    RevisionReady,
    RevisionUnavailable,
    RevisionAnswersRejected,
    RevisionRequestRejected,
    RevisionConsentRejected,
    RevisionFailed,
    RevisionTaskFailed,
    RevisionOtherTab,
    ReviewWaitingElsewhere,
    RevisionWaitingElsewhere,
    RevisionUnknownChange,
    RevisionCannotApply,
    RevisionCannotUndo,
    RevisionApplied,
    RevisionNoChanges,
    TranslationNoText,
    TranslationUnavailable,
    TranslationFailed,
    CancelledNothingApplied,
    ReviewSkillWhole,
    ReviewSelectionNeeded,
    AgentEditSelectionNeeded,
    AgentEditWholeFile,
    AgentEditUnavailable,
    AgentEditPreparing,
    AgentEditPrepareFailed,
    AgentEditReady,
    AgentEditNoChange,
    AgentEditStale,
    AgentEditDiskChanged,
    AgentEditApplied,
    AgentEditCancelled,
    AgentEditConsentRejected,
    AgentEditBusy,
    AgentEditOtherTab,
    AgentEditCannotApply,
    AgentEditFailed,
}

impl S {
    pub(crate) fn text(self, language: Language) -> &'static str {
        match (self, language) {
            (S::ReviewUnavailable, Language::English) => "Review is unavailable",
            (S::ReviewUnavailable, Language::Chinese) => "审查不可用",
            (S::ReviewRequestRejected, Language::English) => "The review request was rejected",
            (S::ReviewRequestRejected, Language::Chinese) => "审查请求被拒绝",
            (S::ContextSelectionRejected, Language::English) => {
                "The Agent Context selection was rejected"
            }
            (S::ContextSelectionRejected, Language::Chinese) => "智能体上下文选择被拒绝",
            (S::ContextRequestRejected, Language::English) => {
                "The Agent Context could not join the review"
            }
            (S::ContextRequestRejected, Language::Chinese) => "智能体上下文无法加入审查",
            (S::ReviewConsentRejected, Language::English) => "The review consent was rejected",
            (S::ReviewConsentRejected, Language::Chinese) => "审查授权被拒绝",
            (S::RevisionReady, Language::English) => {
                "Revision ready. Each accepted change enters the buffer at once; nothing is saved."
            }
            (S::RevisionReady, Language::Chinese) => {
                "修订已就绪。接受的修改会立即写入缓冲区；不会自动保存。"
            }
            (S::RevisionUnavailable, Language::English) => {
                "Run Review first, then prepare a revision."
            }
            (S::RevisionUnavailable, Language::Chinese) => "请先运行审查，再准备修订。",
            (S::RevisionAnswersRejected, Language::English) => "Answers rejected",
            (S::RevisionAnswersRejected, Language::Chinese) => "回答被拒绝",
            (S::RevisionRequestRejected, Language::English) => "The revision request was rejected",
            (S::RevisionRequestRejected, Language::Chinese) => "修订请求被拒绝",
            (S::RevisionConsentRejected, Language::English) => "The revision consent was rejected",
            (S::RevisionConsentRejected, Language::Chinese) => "修订授权被拒绝",
            (S::RevisionFailed, Language::English) => "Revision request failed",
            (S::RevisionFailed, Language::Chinese) => "修订请求失败",
            (S::RevisionTaskFailed, Language::English) => "The revision could not be completed",
            (S::RevisionTaskFailed, Language::Chinese) => "修订未能完成",
            (S::RevisionOtherTab, Language::English) => {
                "This revision belongs to another tab. Switch back to that tab to accept or reject changes."
            }
            (S::RevisionOtherTab, Language::Chinese) => {
                "此修订属于另一个标签页。请切回该标签页以接受或拒绝修改。"
            }
            (S::ReviewWaitingElsewhere, Language::English) => {
                "Waiting for Review on another document."
            }
            (S::ReviewWaitingElsewhere, Language::Chinese) => "正在等待另一个文档的审查。",
            (S::RevisionWaitingElsewhere, Language::English) => {
                "Waiting for Revision on another document."
            }
            (S::RevisionWaitingElsewhere, Language::Chinese) => "正在等待另一个文档的修订。",
            (S::RevisionUnknownChange, Language::English) => {
                "This change is not part of the revision."
            }
            (S::RevisionUnknownChange, Language::Chinese) => "此修改不属于该修订。",
            (S::RevisionCannotApply, Language::English) => {
                "Can't apply — this section was edited since the review."
            }
            (S::RevisionCannotApply, Language::Chinese) => "无法应用——此段落自审查后已被修改。",
            (S::RevisionCannotUndo, Language::English) => {
                "Can't undo — this section was edited after the change was accepted."
            }
            (S::RevisionCannotUndo, Language::Chinese) => {
                "无法撤销——此段落在接受修订后又被修改过。"
            }
            (S::RevisionApplied, Language::English) => {
                "Approved changes applied to the document — press {mod+S} to save to disk."
            }
            (S::RevisionApplied, Language::Chinese) => {
                "已批准的修改已写入文档——按 {mod+S} 保存到磁盘。"
            }
            (S::RevisionNoChanges, Language::English) => {
                "No changes were approved — the document is unchanged."
            }
            (S::RevisionNoChanges, Language::Chinese) => "未批准任何修改——文档保持不变。",
            (S::TranslationNoText, Language::English) => "No translatable text in this document.",
            (S::TranslationNoText, Language::Chinese) => "此文档中没有可翻译的文本。",
            (S::TranslationUnavailable, Language::English) => "Translation is unavailable",
            (S::TranslationUnavailable, Language::Chinese) => "翻译不可用",
            (S::TranslationFailed, Language::English) => "Translation failed",
            (S::TranslationFailed, Language::Chinese) => "翻译失败",
            (S::CancelledNothingApplied, Language::English) => {
                "Cancelled — nothing will be applied."
            }
            (S::CancelledNothingApplied, Language::Chinese) => "已取消——不会应用任何内容。",
            (S::ReviewSkillWhole, Language::English) => {
                "An Agent Skill is reviewed as one package: use Review."
            }
            (S::ReviewSkillWhole, Language::Chinese) => {
                "智能体技能（Agent Skill）以整包审查：请使用“审查”。"
            }
            (S::ReviewSelectionNeeded, Language::English) => {
                "Select text in the source to review a selection."
            }
            (S::ReviewSelectionNeeded, Language::Chinese) => "请在源文中选择要审查的文本。",
            (S::AgentEditSelectionNeeded, Language::English) => {
                "Select the text to edit with the local agent."
            }
            (S::AgentEditSelectionNeeded, Language::Chinese) => "请选择要由本地智能体编辑的文本。",
            (S::AgentEditWholeFile, Language::English) => {
                "Inline agent editing is selection-scoped: it never replaces a whole document."
            }
            (S::AgentEditWholeFile, Language::Chinese) => {
                "内联智能体编辑仅针对选区：绝不会替换整个文档。"
            }
            (S::AgentEditUnavailable, Language::English) => {
                "No verified local coding agent is available. Check the model and API key in Settings."
            }
            (S::AgentEditUnavailable, Language::Chinese) => {
                "没有可用的已验证本地编程智能体。请在设置中检查模型和 API 密钥。"
            }
            (S::AgentEditPreparing, Language::English) => {
                "Verifying the local agent and freezing the selection…"
            }
            (S::AgentEditPreparing, Language::Chinese) => "正在验证本地智能体并冻结选区…",
            (S::AgentEditPrepareFailed, Language::English) => {
                "The inline agent edit could not be prepared"
            }
            (S::AgentEditPrepareFailed, Language::Chinese) => "无法准备内联智能体编辑",
            (S::AgentEditReady, Language::English) => {
                "Proposed change ready — accept it into the buffer or reject it. Nothing is saved."
            }
            (S::AgentEditReady, Language::Chinese) => {
                "建议的修改已就绪——接受写入缓冲区或拒绝。不会自动保存。"
            }
            (S::AgentEditNoChange, Language::English) => "The local agent proposed no change.",
            (S::AgentEditNoChange, Language::Chinese) => "本地智能体未提出任何修改。",
            (S::AgentEditStale, Language::English) => {
                "The document changed while the local agent ran — nothing was applied."
            }
            (S::AgentEditStale, Language::Chinese) => {
                "本地智能体运行期间文档已更改——未应用任何内容。"
            }
            (S::AgentEditDiskChanged, Language::English) => {
                "The file changed on disk while the local agent ran — nothing was applied."
            }
            (S::AgentEditDiskChanged, Language::Chinese) => {
                "本地智能体运行期间磁盘上的文件已更改——未应用任何内容。"
            }
            (S::AgentEditApplied, Language::English) => {
                "The proposed text replaced the selection — press {mod+S} to save to disk."
            }
            (S::AgentEditApplied, Language::Chinese) => {
                "建议文本已替换选区——按 {mod+S} 保存到磁盘。"
            }
            (S::AgentEditCancelled, Language::English) => "Cancelled — nothing was applied.",
            (S::AgentEditCancelled, Language::Chinese) => "已取消——未应用任何内容。",
            (S::AgentEditConsentRejected, Language::English) => {
                "The inline agent edit consent was rejected"
            }
            (S::AgentEditConsentRejected, Language::Chinese) => "内联智能体编辑授权被拒绝",
            (S::AgentEditBusy, Language::English) => "An inline agent edit is already running.",
            (S::AgentEditBusy, Language::Chinese) => "已有内联智能体编辑正在运行。",
            (S::AgentEditOtherTab, Language::English) => {
                "This inline agent edit belongs to another document."
            }
            (S::AgentEditOtherTab, Language::Chinese) => "此内联智能体编辑属于另一个文档。",
            (S::AgentEditCannotApply, Language::English) => {
                "Can't apply — this selection was edited since the proposal."
            }
            (S::AgentEditCannotApply, Language::Chinese) => {
                "无法应用——此选区在生成建议后已被修改。"
            }
            (S::AgentEditFailed, Language::English) => "The inline agent edit failed",
            (S::AgentEditFailed, Language::Chinese) => "内联智能体编辑失败",
        }
    }
}

/// The localized label, with the app's own English detail in the English
/// line only: the detail is provider or parser text the app itself produces,
/// so the Chinese line states the outcome and the next step instead of
/// splicing it (a provider's English is not the operating system's text; see
/// the contract's Chinese error scope).
pub(crate) fn failed(s: S, language: Language, error: &dyn std::fmt::Display) -> String {
    let label = s.text(language);
    match language {
        Language::English => format!("{label} ({error})."),
        Language::Chinese => format!("{label}。"),
    }
}

// A Revision that could not be prepared because the model or its credential
// is not set up: the outcome and the next step, in both languages, with no
// provider or platform detail.
pub(crate) fn revision_unavailable(language: Language) -> String {
    match language {
        Language::English => {
            "Revision is unavailable. Check the model and API key in Settings.".to_owned()
        }
        Language::Chinese => "修订不可用。请在设置中检查模型和 API 密钥。".to_owned(),
    }
}

// A Translation that could not be prepared because the model or its
// credential is not set up: the outcome and the next step, in both
// languages, with no provider or platform detail.
pub(crate) fn translation_unavailable(language: Language) -> String {
    match language {
        Language::English => {
            "Translation is unavailable. Check the model and API key in Settings.".to_owned()
        }
        Language::Chinese => "翻译不可用。请在设置中检查模型和 API 密钥。".to_owned(),
    }
}

fn request_next_step(hint: Option<&str>) -> &'static str {
    match hint {
        Some(hint) if hint.contains("authentication") => "请更换或核对凭据后重试。",
        Some(hint) if hint.contains("rate-limited") => "请求已被限流，请等待后重试。",
        _ => "请重试。",
    }
}

pub(crate) fn translation_request_hint(error: &TranslationError) -> Option<&'static str> {
    match error {
        TranslationError::Call {
            error: ModelCallError::RequestFailed { hint },
            ..
        } => Some(hint),
        _ => None,
    }
}

pub(crate) fn revision_failed(language: Language, error: &RevisionError) -> String {
    let label = S::RevisionFailed.text(language);
    match language {
        Language::English => {
            format!("{label} ({error}). Your answers are kept — try again.")
        }
        Language::Chinese => {
            let hint = match error {
                RevisionError::Call(ModelCallError::RequestFailed { hint }) => Some(*hint),
                _ => None,
            };
            format!("{label}。你的回答已保留——{}", request_next_step(hint))
        }
    }
}

pub(crate) fn revision_task_failed(language: Language, error: &dyn std::fmt::Display) -> String {
    let label = S::RevisionTaskFailed.text(language);
    match language {
        Language::English => {
            format!("{label} ({error}). Your answers are kept — try again.")
        }
        Language::Chinese => format!("{label}。你的回答已保留——请重试。"),
    }
}

/// Why a translation failed, with what happened to the document. Every
/// `TranslationError` is the app's own English, so the Chinese line states
/// the outcome without splicing it; only the operating system's text may keep
/// its language.
pub(crate) fn translation_failed(
    language: Language,
    error: &dyn std::fmt::Display,
    hint: Option<&str>,
) -> String {
    let label = S::TranslationFailed.text(language);
    match language {
        Language::English => {
            format!("{label} ({error}). The document was not changed — try again.")
        }
        Language::Chinese => format!("{label}。文档未做任何更改——{}", request_next_step(hint)),
    }
}

pub(crate) fn translation_done(language: Language, segments: usize, target: &str) -> String {
    match language {
        Language::English => {
            format!("Translated {segments} segments into {target}. The document was not changed.")
        }
        Language::Chinese => {
            format!("已将 {segments} 个段落翻译为 {target}。文档未作任何更改。")
        }
    }
}

pub(crate) fn translation_from_cache(language: Language, blocks: usize) -> String {
    match language {
        Language::English => format!(
            "Translated {blocks} blocks from the local cache. The document was not changed."
        ),
        Language::Chinese => format!("已从本地缓存读取 {blocks} 个翻译块。文档未作任何更改。"),
    }
}

pub(crate) fn revision_applied(language: Language) -> String {
    with_save_shortcut(S::RevisionApplied, language)
}

pub(crate) fn agent_edit_applied(language: Language) -> String {
    with_save_shortcut(S::AgentEditApplied, language)
}

fn with_save_shortcut(copy: S, language: Language) -> String {
    let shortcut = shortcut(false, "S");
    copy.text(language).replace("{mod+S}", &shortcut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mt_core::{
        model::{EndpointIdentity, Provider},
        translate::provider::TranslationError,
    };

    #[test]
    fn waiting_elsewhere_names_the_kind_in_both_languages() {
        assert_eq!(
            S::ReviewWaitingElsewhere.text(Language::English),
            "Waiting for Review on another document."
        );
        assert_eq!(
            S::ReviewWaitingElsewhere.text(Language::Chinese),
            "正在等待另一个文档的审查。"
        );
        assert_eq!(
            S::RevisionWaitingElsewhere.text(Language::English),
            "Waiting for Revision on another document."
        );
        assert_eq!(
            S::RevisionWaitingElsewhere.text(Language::Chinese),
            "正在等待另一个文档的修订。"
        );
    }

    #[test]
    fn a_prepare_failure_says_the_next_step_in_both_languages() {
        assert_eq!(
            revision_unavailable(Language::English),
            "Revision is unavailable. Check the model and API key in Settings."
        );
        assert_eq!(
            revision_unavailable(Language::Chinese),
            "修订不可用。请在设置中检查模型和 API 密钥。"
        );
        assert_eq!(
            translation_unavailable(Language::English),
            "Translation is unavailable. Check the model and API key in Settings."
        );
        assert_eq!(
            translation_unavailable(Language::Chinese),
            "翻译不可用。请在设置中检查模型和 API 密钥。"
        );
        for message in [
            revision_unavailable(Language::Chinese),
            translation_unavailable(Language::Chinese),
        ] {
            assert!(
                !message.contains("OpenAI") && !message.contains("error"),
                "no provider or platform detail in the Chinese line: {message}"
            );
        }
    }

    #[test]
    fn a_chinese_translation_failure_omits_the_app_english() {
        let endpoint =
            EndpointIdentity::parse(Provider::OpenAiChat, None).expect("the default endpoint");
        let error = TranslationError::InvalidTranslationResponse {
            provider: Provider::OpenAiChat,
            endpoint,
        };
        let message = translation_failed(Language::Chinese, &error, None);
        assert!(
            !message.contains("invalid") && !message.contains("OpenAI"),
            "the app's English detail is not spliced: {message}"
        );
        assert!(message.contains("翻译失败"), "the localized label stays");
        assert!(message.contains("请重试"), "the next step stays");
    }

    #[test]
    fn a_revision_request_failure_names_credential_and_rate_limit_in_both_languages() {
        let authentication = RevisionError::Call(ModelCallError::RequestFailed {
            hint: "the endpoint rejected authentication; replace or verify the credential.",
        });
        let rate_limited = RevisionError::Call(ModelCallError::RequestFailed {
            hint: "the endpoint rate-limited the request; retry after the provider's stated delay.",
        });
        let english = revision_failed(Language::English, &authentication);
        assert!(
            english.contains("authentication") && english.contains("credential"),
            "{english}"
        );
        let english_rate = revision_failed(Language::English, &rate_limited);
        assert!(
            english_rate.contains("rate-limited") && english_rate.contains("retry after"),
            "{english_rate}"
        );

        let authentication_zh = revision_failed(Language::Chinese, &authentication);
        assert!(authentication_zh.contains("凭据"), "{authentication_zh}");
        assert!(!authentication_zh.contains("限流"), "{authentication_zh}");
        let rate_limited_zh = revision_failed(Language::Chinese, &rate_limited);
        assert!(rate_limited_zh.contains("限流"), "{rate_limited_zh}");
        assert!(!rate_limited_zh.contains("凭据"), "{rate_limited_zh}");
    }

    #[test]
    fn a_translation_request_failure_names_credential_and_rate_limit_in_both_languages() {
        let endpoint =
            EndpointIdentity::parse(Provider::OpenAiChat, None).expect("the default endpoint");
        let authentication = TranslationError::Call {
            provider: Provider::OpenAiChat,
            endpoint: endpoint.clone(),
            error: ModelCallError::RequestFailed {
                hint: "the endpoint rejected authentication; replace or verify the credential.",
            },
        };
        let rate_limited = TranslationError::Call {
            provider: Provider::OpenAiChat,
            endpoint,
            error: ModelCallError::RequestFailed {
                hint: "the endpoint rate-limited the request; retry after the provider's stated delay.",
            },
        };
        let english = translation_failed(
            Language::English,
            &authentication,
            translation_request_hint(&authentication),
        );
        assert!(
            english.contains("authentication") && english.contains("credential"),
            "{english}"
        );
        let english_rate = translation_failed(
            Language::English,
            &rate_limited,
            translation_request_hint(&rate_limited),
        );
        assert!(
            english_rate.contains("rate-limited") && english_rate.contains("retry after"),
            "{english_rate}"
        );

        let authentication_zh = translation_failed(
            Language::Chinese,
            &authentication,
            translation_request_hint(&authentication),
        );
        assert!(authentication_zh.contains("凭据"), "{authentication_zh}");
        assert!(!authentication_zh.contains("限流"), "{authentication_zh}");
        let rate_limited_zh = translation_failed(
            Language::Chinese,
            &rate_limited,
            translation_request_hint(&rate_limited),
        );
        assert!(rate_limited_zh.contains("限流"), "{rate_limited_zh}");
        assert!(!rate_limited_zh.contains("凭据"), "{rate_limited_zh}");
    }

    #[test]
    fn a_chinese_revision_failure_omits_the_provider_english() {
        let error = RevisionError::MalformedResponse;
        let message = revision_failed(Language::Chinese, &error);
        assert!(
            !message.contains("provider") && !message.contains("revision-v1"),
            "the provider's English is not spliced: {message}"
        );
        assert!(
            message.contains("修订请求失败"),
            "the localized label stays"
        );
        assert!(message.contains("你的回答已保留"), "the next step stays");
    }

    #[test]
    fn a_chinese_generic_failure_omits_the_app_english() {
        let error = "TranslationError::InvalidTranslationResponse";
        let message = failed(S::TranslationUnavailable, Language::Chinese, &error);
        assert!(
            !message.contains("TranslationError") && !message.contains("Invalid"),
            "the app's English is not spliced: {message}"
        );
        assert!(message.contains("翻译不可用"), "the localized label stays");
        // The English line keeps the detail.
        let english = failed(S::TranslationUnavailable, Language::English, &error);
        assert!(english.contains(error), "the English line keeps the detail");
    }
}
