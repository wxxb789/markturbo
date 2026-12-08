//! Review panel strings and localized labels.

use mt_core::{
    model::{EndpointIdentity, Provider},
    review::{ArtifactLens, ClarificationPriority, provider::REVIEW_REQUEST_TIMEOUT},
    settings::Language,
};
use nsh_core::prelude::SharedString;

use crate::{
    i18n::{self, Key},
    state::{AppState, ReviewFindingView},
};

/// The field's own copy. New strings live here rather than in `i18n.rs` (a
/// merge hotspot): the match is exhaustive, so a missing translation is a
/// compile error.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum S {
    Lens,
    Understood,
    AllFields,
    WhyItMatters,
    Answer,
    Skip,
    Answered,
    Skipped,
    PrepareRevision,
    ReviewAgain,
    Close,
    Cancel,
    ReviewingWith,
    UsuallySeconds,
    Cancelled,
    Stale,
    NoModelSetUp,
    NoModelHint,
    OpenSettings,
    CouldNotPrepare,
    CouldNotPrepareHint,
    TryAgain,
    StatedInTheText,
    InferredLegend,
    WordsSwatch,
    TypeYourAnswer,
    StepThrough,
    StepFindings,
    StepFindingsBack,
    CouldNotRead,
    PartialHint,
    Empty,
}

pub(super) fn s(key: S, language: Language) -> &'static str {
    match language {
        Language::English => match key {
            S::Lens => "Lens",
            S::Understood => "Understood:",
            S::AllFields => "All fields",
            S::WhyItMatters => "Why it matters:",
            S::Answer => "Answer",
            S::Skip => "Skip",
            S::Answered => "Answered",
            S::Skipped => "Skipped",
            S::PrepareRevision => "Prepare revision",
            S::ReviewAgain => "Review again",
            S::Close => "Close",
            S::Cancel => "Cancel",
            S::ReviewingWith => "Reviewing with {host}…",
            S::UsuallySeconds => "Usually 10–30 seconds. Esc cancels.",
            S::Cancelled => "Cancelled — nothing changed.",
            S::Stale => "Text changed since this review",
            S::NoModelSetUp => "No model set up",
            S::NoModelHint => {
                "Choose a wire format and enter an API credential in Settings, then run Review again."
            }
            S::OpenSettings => "Open settings",
            S::CouldNotPrepare => "Couldn't prepare the request",
            S::CouldNotPrepareHint => {
                "This document and its context could not form a review request."
            }
            S::TryAgain => "Try again",
            S::StatedInTheText => "Stated in the text",
            S::InferredLegend => "Inferred",
            S::WordsSwatch => "words",
            S::TypeYourAnswer => "Type your answer",
            S::StepThrough => "to step through",
            S::StepFindings => "Next finding",
            S::StepFindingsBack => "Previous finding",
            S::CouldNotRead => {
                "The model returned an invalid response. Nothing was changed — try again."
            }
            S::PartialHint => {
                "A supporting file of the package was not sent; this result does not cover it."
            }
            S::Empty => "No review result yet. Run Review to inspect this document.",
        },
        Language::Chinese => match key {
            S::Lens => "视角",
            S::Understood => "理解：",
            S::AllFields => "全部字段",
            S::WhyItMatters => "为何重要：",
            S::Answer => "回答",
            S::Skip => "跳过",
            S::Answered => "已回答",
            S::Skipped => "已跳过",
            S::PrepareRevision => "准备修订",
            S::ReviewAgain => "重新审查",
            S::Close => "关闭",
            S::Cancel => "取消",
            S::ReviewingWith => "正在审查 · {host}…",
            S::UsuallySeconds => "通常需要 10–30 秒。按 Esc 取消。",
            S::Cancelled => "已取消——没有任何更改。",
            S::Stale => "审查后文本已更改",
            S::NoModelSetUp => "未配置模型",
            S::NoModelHint => "请在“设置”中选择协议格式并配置 API 凭据，然后重新运行审查。",
            S::OpenSettings => "打开设置",
            S::CouldNotPrepare => "无法准备请求",
            S::CouldNotPrepareHint => "此文档及其上下文无法构成审查请求。",
            S::TryAgain => "重试",
            S::StatedInTheText => "文本中陈述",
            S::InferredLegend => "推断",
            S::WordsSwatch => "词语",
            S::TypeYourAnswer => "输入回答",
            S::StepThrough => "切换",
            S::StepFindings => "下一个发现",
            S::StepFindingsBack => "上一个发现",
            S::CouldNotRead => "模型返回了无效响应，文档未做任何更改——请重试。",
            S::PartialHint => "包中有支持文件未发送；此结果未涵盖该文件。",
            S::Empty => "暂无审查结果。运行“审查”以检查此文档。",
        },
    }
}

/// `Reviewing with api.openai.com…`: the configured endpoint's host, as the
/// consent disclosure names it.
pub(super) fn reviewing_with(state: &AppState, language: Language) -> SharedString {
    let settings = state.settings.get();
    let host = Provider::from_key(settings.model_provider.trim())
        .and_then(|provider| {
            EndpointIdentity::parse(provider, Some(settings.model_base_url.as_str())).ok()
        })
        .map(|endpoint| endpoint.host().to_owned())
        .unwrap_or_else(|| settings.model_provider.clone());
    SharedString::from(s(S::ReviewingWith, language).replace("{host}", &host))
}

pub(super) fn step_hint(findings: usize, language: Language) -> String {
    match language {
        Language::English => match findings {
            0 => "No findings".to_owned(),
            1 => "1 finding".to_owned(),
            _ => format!("{findings} findings"),
        },
        Language::Chinese => match findings {
            0 => "没有发现".to_owned(),
            _ => format!("{findings} 个发现"),
        },
    }
}

/// `Timed out after 120 s`: the seconds are the core's own request timeout,
/// so the copy cannot drift from what actually happens. `Try again` is the
/// button under it, not a second invitation in the sentence.
pub(super) fn timed_out(language: Language) -> String {
    let seconds = REVIEW_REQUEST_TIMEOUT.as_secs();
    match language {
        Language::English => format!("Timed out after {seconds} s"),
        Language::Chinese => format!("{seconds} 秒后超时"),
    }
}

/// `lines 14–16`.
pub(super) fn lines_label(first: u64, last: u64) -> String {
    if first == last {
        format!("line {first}")
    } else {
        format!("lines {first}–{last}")
    }
}

/// The kind a finding's light says it has.
pub(super) fn finding_kind(finding: &ReviewFindingView, language: Language) -> &'static str {
    if finding.stated {
        s(S::StatedInTheText, language)
    } else {
        s(S::InferredLegend, language)
    }
}

/// The localized priority word (the i18n keys the old panel used).
pub(super) fn priority_label(priority: ClarificationPriority, language: Language) -> &'static str {
    match priority {
        ClarificationPriority::Critical => i18n::t(language, Key::ReviewPriorityCritical),
        ClarificationPriority::High => i18n::t(language, Key::ReviewPriorityHigh),
        ClarificationPriority::Medium => i18n::t(language, Key::ReviewPriorityMedium),
        ClarificationPriority::Low => i18n::t(language, Key::ReviewPriorityLow),
    }
}

/// The lens kind, as the existing labels name it.
pub(super) fn lens_label(lens: ArtifactLens, language: Language) -> &'static str {
    match lens {
        ArtifactLens::Prompt => i18n::t(language, Key::ReviewLensPrompt),
        ArtifactLens::Specification => i18n::t(language, Key::UsageLensSpecification),
        ArtifactLens::Plan => i18n::t(language, Key::UsageLensPlan),
        ArtifactLens::AgentInstructions => i18n::t(language, Key::ReviewLensAgentInstructions),
        ArtifactLens::AgentSkill => i18n::t(language, Key::ReviewLensAgentSkill),
    }
}

