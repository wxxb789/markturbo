//! Parameterized interface messages that format domain values into localized
//! copy: local usage summaries, file/recent labels, model request disclosures,
//! and endpoint/credential descriptions.

use std::fmt::Write as _;
use std::path::Path;

use mt_core::model::{
    EndpointIdentity, EndpointIdentityError, EndpointLocation, ModelOperation,
    ModelRequestDisclosure, OutboundScopeKind, ProxyDisclosure, TransportEncryption,
};
use mt_core::settings::Language;

use super::{Key, t};

pub(crate) fn diagram_failure_label(language: Language, kind: &str) -> String {
    format!("{kind} {}.", t(language, Key::DiagramCouldNotRender))
}

pub fn usage_summary(language: Language, counts: &mt_core::usage::UsageAggregate) -> String {
    use mt_core::usage::UsageEventKind;

    let total = |kind| {
        counts.days().values().fold(0_u64, |sum, day| {
            sum.saturating_add(day.events.get(&kind).copied().unwrap_or_default())
        })
    };
    let days = counts.days().len();
    let reviews = total(UsageEventKind::ReviewCompleted);
    let decisions = total(UsageEventKind::RevisionDecision);
    let events = counts
        .days()
        .values()
        .flat_map(|day| day.events.values())
        .fold(0_u64, |sum, count| sum.saturating_add(*count));

    match language {
        Language::English => {
            let plural = |count: u64, one: &'static str, many: &'static str| {
                if count == 1 { one } else { many }
            };
            let day = plural(days as u64, "day", "days");
            let review = plural(reviews, "Review", "Reviews");
            let decision = plural(decisions, "revision decision", "revision decisions");
            let event = plural(events, "total event", "total events");
            format!(
                "Last 180 days: {days} {day} active · {reviews} {review} · {decisions} {decision} · {events} {event}"
            )
        }
        Language::Chinese => format!(
            "近 180 天：活跃 {days} 天 · 完成审查 {reviews} 次 · 修订决定 {decisions} 次 · 共 {events} 条记录"
        ),
    }
}

pub fn usage_details(language: Language, counts: &mt_core::usage::UsageAggregate) -> String {
    use mt_core::{
        review::ArtifactLens,
        usage::{ReviewDurationBucket, UsageEventKind, UsageReviewScope},
    };

    let mut lines = Vec::new();
    for (day, counts) in counts.days() {
        lines.push(civil_date(*day));
        for (kind, count) in &counts.events {
            let key = match kind {
                UsageEventKind::FirstLaunch => Key::UsageFirstLaunch,
                UsageEventKind::ArtifactOpened => Key::UsageArtifactOpened,
                UsageEventKind::ArtifactPasted => Key::UsageArtifactPasted,
                UsageEventKind::ReviewStarted => Key::UsageReviewStarted,
                UsageEventKind::ReviewCompleted => Key::UsageReviewCompleted,
                UsageEventKind::ClarificationAnswered => Key::UsageClarificationAnswered,
                UsageEventKind::ClarificationDeferred => Key::UsageClarificationDeferred,
                UsageEventKind::ClarificationRejected => Key::UsageClarificationRejected,
                UsageEventKind::RevisionDecision => Key::UsageRevisionDecision,
                UsageEventKind::RevisionApplied => Key::UsageRevisionApplied,
                UsageEventKind::ArtifactSaved => Key::UsageArtifactSaved,
                UsageEventKind::ArtifactCopied => Key::UsageArtifactCopied,
                UsageEventKind::ProviderFailure => Key::UsageProviderFailure,
                UsageEventKind::CredentialFailure => Key::UsageCredentialFailure,
                UsageEventKind::StaleResultBlocked => Key::UsageStaleResultBlocked,
                UsageEventKind::RecoveryRestored => Key::UsageRecoveryRestored,
            };
            lines.push(format!("{}: {count}", t(language, key)));
        }
        for (scope, lenses) in &counts.review_started {
            let scope = match scope {
                UsageReviewScope::Document => Key::UsageScopeDocument,
                UsageReviewScope::Selection => Key::UsageScopeSelection,
            };
            for (lens, count) in lenses {
                let lens = match lens {
                    ArtifactLens::Prompt => Key::ReviewLensPrompt,
                    ArtifactLens::Specification => Key::UsageLensSpecification,
                    ArtifactLens::Plan => Key::UsageLensPlan,
                    ArtifactLens::AgentInstructions => Key::ReviewLensAgentInstructions,
                    ArtifactLens::AgentSkill => Key::ReviewLensAgentSkill,
                };
                lines.push(format!(
                    "{} / {}: {count}",
                    t(language, scope),
                    t(language, lens)
                ));
            }
        }
        for (duration, count) in &counts.review_durations {
            let key = match duration {
                ReviewDurationBucket::UnderOneMinute => Key::UsageDurationUnderOne,
                ReviewDurationBucket::OneToFiveMinutes => Key::UsageDurationOneToFive,
                ReviewDurationBucket::FiveToFifteenMinutes => Key::UsageDurationFiveToFifteen,
                ReviewDurationBucket::FifteenMinutesOrMore => Key::UsageDurationFifteenPlus,
            };
            lines.push(format!("{}: {count}", t(language, key)));
        }
        lines.push(format!(
            "{}: {} · {}: {}",
            t(language, Key::UsageAcceptedHunks),
            counts.accepted_hunks,
            t(language, Key::UsageRejectedHunks),
            counts.rejected_hunks
        ));
    }
    lines.join("\n")
}

pub(super) fn civil_date(days_since_epoch: u64) -> String {
    let z = days_since_epoch as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

fn quoted_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| quoted_path(path))
}

pub fn replace_file_title(language: Language, path: &Path) -> String {
    let name = file_name(path);
    match language {
        Language::English => format!("Replace \u{201c}{name}\u{201d}?"),
        Language::Chinese => format!("替换\u{201c}{name}\u{201d}？"),
    }
}

pub fn replace_file_description(language: Language, path: &Path) -> String {
    let path = quoted_path(path);
    match language {
        Language::English => {
            format!("This will replace \u{201c}{path}\u{201d} with the current editor text.")
        }
        Language::Chinese => format!("当前编辑器文本将替换\u{201c}{path}\u{201d}。"),
    }
}

pub fn open_recent_target_label(language: Language, path: &Path) -> String {
    recent_target_label_in(language, path, true)
}

pub fn remove_recent_target_label(language: Language, path: &Path) -> String {
    recent_target_label_in(language, path, false)
}

pub fn save_as_snapshot_changed_message(language: Language) -> &'static str {
    t(language, Key::SaveAsSnapshotChanged)
}

pub fn save_as_path_already_open_message(language: Language, path: &Path) -> String {
    let path = quoted_path(path);
    match language {
        Language::English => {
            format!("\u{201c}{path}\u{201d} is already open. Choose another Save As path.")
        }
        Language::Chinese => format!("\u{201c}{path}\u{201d}已打开。请选择其他另存为路径。"),
    }
}

fn recent_target_label_in(language: Language, path: &Path, open: bool) -> String {
    let path = quoted_path(path);
    match (language, open) {
        (Language::English, true) => format!("Open \u{201c}{path}\u{201d}"),
        (Language::English, false) => format!("Remove \u{201c}{path}\u{201d} from Recent"),
        (Language::Chinese, true) => format!("打开\u{201c}{path}\u{201d}"),
        (Language::Chinese, false) => format!("从最近打开中移除\u{201c}{path}\u{201d}"),
    }
}

pub fn model_endpoint_status(language: Language, endpoint: &EndpointIdentity) -> String {
    let base_url = endpoint.base_url();
    match (
        language,
        endpoint.location(),
        endpoint.transport().is_encrypted(),
        endpoint.transport().uses_proxy(),
    ) {
        (Language::English, EndpointLocation::Local, false, false) => {
            format!("{base_url} is local HTTP. Transport is unencrypted and the proxy is disabled.")
        }
        (Language::Chinese, EndpointLocation::Local, false, false) => {
            format!("{base_url} 是本地 HTTP。传输未加密，且已禁用代理。")
        }
        (Language::English, EndpointLocation::Local, true, false) => {
            format!("{base_url} is local HTTPS. Transport is encrypted and the proxy is disabled.")
        }
        (Language::Chinese, EndpointLocation::Local, true, false) => {
            format!("{base_url} 是本地 HTTPS。传输已加密，且已禁用代理。")
        }
        (Language::English, EndpointLocation::Remote, true, true) => format!(
            "{base_url} is remote HTTPS. Transport is encrypted and may use the configured proxy."
        ),
        (Language::Chinese, EndpointLocation::Remote, true, true) => {
            format!("{base_url} 是远程 HTTPS。传输已加密，并可能使用已配置的代理。")
        }
        (Language::English, _, encrypted, proxy) => {
            format!("{base_url} is valid. Encrypted: {encrypted}. Configured proxy: {proxy}.")
        }
        (Language::Chinese, _, encrypted, proxy) => {
            format!("{base_url} 有效。加密：{encrypted}。配置代理：{proxy}。")
        }
    }
}

pub fn effective_context_choice_label(language: Language, selected: bool) -> &'static str {
    match (language, selected) {
        (Language::English, false) => "Include context source (unchecked)",
        (Language::English, true) => "Include context source (selected)",
        (Language::Chinese, false) => "包含智能体上下文来源（未选择）",
        (Language::Chinese, true) => "包含智能体上下文来源（已选择）",
    }
}

pub fn model_request_disclosure(language: Language, disclosure: &ModelRequestDisclosure) -> String {
    let endpoint = disclosure.endpoint();
    let (operation, location, encryption, proxy, suffix) = match language {
        Language::English => (
            match disclosure.operation() {
                ModelOperation::Review => "Review",
                ModelOperation::Revision => "Revision",
                ModelOperation::Translation => "Translation",
            },
            match endpoint.location() {
                EndpointLocation::Local => "local",
                EndpointLocation::Remote => "remote",
            },
            match endpoint.transport().encryption() {
                TransportEncryption::Encrypted => "encrypted with certificate validation",
                TransportEncryption::Unencrypted => "unencrypted",
            },
            match endpoint.transport().proxy() {
                ProxyDisclosure::MayUseConfiguredProxy => "may use the configured system proxy",
                ProxyDisclosure::Disabled => "proxy disabled",
            },
            "Protocol framing crosses this boundary.\nThe disclosed source content also crosses it.",
        ),
        Language::Chinese => (
            match disclosure.operation() {
                ModelOperation::Review => "审查",
                ModelOperation::Revision => "修订",
                ModelOperation::Translation => "翻译",
            },
            match endpoint.location() {
                EndpointLocation::Local => "本地",
                EndpointLocation::Remote => "远程",
            },
            match endpoint.transport().encryption() {
                TransportEncryption::Encrypted => "已加密并验证证书",
                TransportEncryption::Unencrypted => "未加密",
            },
            match endpoint.transport().proxy() {
                ProxyDisclosure::MayUseConfiguredProxy => "可能使用已配置的系统代理",
                ProxyDisclosure::Disabled => "已禁用代理",
            },
            "协议封装会跨越此边界。\n上述源内容也会跨越此边界发送。",
        ),
    };

    let scope = format_disclosure_scope(language, disclosure);
    let revision_details = format_revision_details(language, disclosure);

    match language {
        Language::English => format!(
            "Operation: {operation}\nEndpoint: {location}\nWire format: {}\nIdentity: {}\nTransport: {encryption}; {proxy}\n{scope}{revision_details}\n\n{suffix}",
            endpoint.provider().label(),
            endpoint.normalized_identity(),
        ),
        Language::Chinese => format!(
            "操作：{operation}\n端点：{location}\n协议格式：{}\n端点标识：{}\n传输：{encryption}；{proxy}\n{scope}{revision_details}\n\n{suffix}",
            endpoint.provider().label(),
            endpoint.normalized_identity(),
        ),
    }
}

fn format_bulleted_sources(sources: &[String]) -> String {
    let mut out = String::new();
    for (index, source) in sources.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let _ = write!(out, "- {source}");
    }
    out
}

fn format_disclosure_scope(language: Language, disclosure: &ModelRequestDisclosure) -> String {
    let scope = disclosure.scope();
    let bytes = scope.primary_content_byte_size();
    let mut formatted = match (language, scope.kind()) {
        (Language::English, OutboundScopeKind::Selection) => {
            format!("Scope: selection, {bytes} UTF-8 content bytes")
        }
        (Language::English, OutboundScopeKind::Block) => {
            format!("Scope: current block, {bytes} UTF-8 content bytes")
        }
        (Language::English, OutboundScopeKind::Document) => {
            format!("Scope: document, {bytes} UTF-8 content bytes")
        }
        (Language::Chinese, OutboundScopeKind::Selection) => {
            format!("范围：选区，{bytes} UTF-8 内容字节")
        }
        (Language::Chinese, OutboundScopeKind::Block) => {
            format!("范围：当前块，{bytes} UTF-8 内容字节")
        }
        (Language::Chinese, OutboundScopeKind::Document) => {
            format!("范围：文档，{bytes} UTF-8 内容字节")
        }
        (Language::English, OutboundScopeKind::DocumentWithEffectiveAgentContext) => format!(
            "Scope: document plus Effective Agent Context, {bytes} UTF-8 document bytes\nContext sources:\n{}",
            format_bulleted_sources(scope.effective_context_sources())
        ),
        (Language::Chinese, OutboundScopeKind::DocumentWithEffectiveAgentContext) => format!(
            "范围：文档及有效智能体上下文，{bytes} UTF-8 文档字节\n上下文来源：\n{}",
            format_bulleted_sources(scope.effective_context_sources())
        ),
        (language, OutboundScopeKind::AgentSkillPackage) => {
            let inventory = scope
                .agent_skill_inventory()
                .expect("an Agent Skill scope owns an inventory");
            let mut files = String::new();
            for (index, file) in inventory.files().iter().enumerate() {
                if index > 0 {
                    files.push('\n');
                }
                let _ = write!(
                    files,
                    "- {} ({} bytes): {}",
                    file.normalized_relative_path(),
                    file.byte_size(),
                    file.inclusion_reason()
                );
            }
            match language {
                Language::English => format!(
                    "Scope: Agent Skill package, {} bytes\nFiles:\n{files}\nCoverage: {}",
                    inventory.total_byte_size(),
                    if inventory.is_partial() {
                        "partial"
                    } else {
                        "complete"
                    }
                ),
                Language::Chinese => format!(
                    "范围：Agent Skill 包，共 {} 字节\n文件：\n{files}\n覆盖范围：{}",
                    inventory.total_byte_size(),
                    if inventory.is_partial() {
                        "部分"
                    } else {
                        "完整"
                    }
                ),
            }
        }
    };

    if scope.kind() == OutboundScopeKind::AgentSkillPackage
        && !scope.effective_context_sources().is_empty()
    {
        let heading = match language {
            Language::English => "\nEffective Agent Context sources:\n",
            Language::Chinese => "\n有效智能体上下文来源：\n",
        };
        formatted.push_str(heading);
        formatted.push_str(&format_bulleted_sources(scope.effective_context_sources()));
    }

    formatted
}

fn format_revision_details(language: Language, disclosure: &ModelRequestDisclosure) -> String {
    if disclosure.operation() != ModelOperation::Revision {
        return String::new();
    }
    let Some(binding) = disclosure.revision_binding() else {
        return match language {
            Language::English => "\nRevision binding is unavailable.".to_owned(),
            Language::Chinese => "\n修订绑定不可用。".to_owned(),
        };
    };

    let source_sha256 = mt_core::hex::encode(binding.source_sha256());
    let lens_digest = mt_core::hex::encode(binding.artifact_lens_digest());
    let review_context_digest = mt_core::hex::encode(binding.review_context_digest());
    let answers_digest = mt_core::hex::encode(binding.answers_digest());
    let source_revision = binding.source_revision();
    let source_generation = binding.source_generation();

    match language {
        Language::English => {
            let content = disclosure.revision_details().map_or_else(
                || "\nRevision content sizes are unavailable.".to_owned(),
                |details| {
                    format!(
                        "\nReview context: {} UTF-8 JSON bytes.\nAnswers: {} states, {} UTF-8 JSON bytes.",
                        details.review_context_bytes(),
                        details.answer_count(),
                        details.answers_bytes(),
                    )
                },
            );
            format!(
                "\nSource scope is frozen for this Revision.\nSource SHA-256: {source_sha256}\nSource revision: {source_revision}\nSource generation: {source_generation}\nArtifact lens digest: {lens_digest}\nReview context digest: {review_context_digest}\nAnswers digest: {answers_digest}{content}",
            )
        }
        Language::Chinese => {
            let content = disclosure.revision_details().map_or_else(
                || "\n修订内容大小不可用。".to_owned(),
                |details| {
                    format!(
                        "\n审查上下文：{} UTF-8 JSON 字节。\n答案：{} 个状态，共 {} UTF-8 JSON 字节。",
                        details.review_context_bytes(),
                        details.answer_count(),
                        details.answers_bytes(),
                    )
                },
            );
            format!(
                "\n此修订的源范围已冻结。\n源 SHA-256：{source_sha256}\n源修订：{source_revision}\n源代次：{source_generation}\n工件 lens 摘要：{lens_digest}\n审查上下文摘要：{review_context_digest}\n答案摘要：{answers_digest}{content}",
            )
        }
    }
}

pub fn model_endpoint_error(language: Language, error: &EndpointIdentityError) -> String {
    let key = match error {
        EndpointIdentityError::InvalidUrl(_) => Key::EndpointInvalidUrl,
        EndpointIdentityError::UnsupportedScheme => Key::EndpointUnsupportedScheme,
        EndpointIdentityError::MissingHost => Key::EndpointMissingHost,
        EndpointIdentityError::UserInfoNotAllowed => Key::EndpointUserInfoNotAllowed,
        EndpointIdentityError::QueryNotAllowed => Key::EndpointQueryNotAllowed,
        EndpointIdentityError::FragmentNotAllowed => Key::EndpointFragmentNotAllowed,
        EndpointIdentityError::InsecureRemoteTransport => Key::EndpointInsecureRemoteTransport,
    };
    t(language, key).into()
}

pub fn environment_credential_description(
    language: Language,
    variable: &str,
    endpoint: &EndpointIdentity,
) -> String {
    let base_url = endpoint.base_url();
    match language {
        Language::English => format!(
            "Allow {variable} only for {base_url}. Changing the provider or endpoint makes this authorization inactive."
        ),
        Language::Chinese => {
            format!("仅允许 {base_url} 使用 {variable}。更改服务商或端点后，此授权将失效。")
        }
    }
}

pub fn delete_model_credential_description(
    language: Language,
    endpoint: &EndpointIdentity,
) -> String {
    let provider = endpoint.provider().label();
    let base_url = endpoint.base_url();
    match language {
        Language::English => format!(
            "Delete the session and securely stored credential for {provider} at {base_url}? Credentials for other endpoint identities are unchanged."
        ),
        Language::Chinese => format!(
            "删除 {provider} 在 {base_url} 的会话凭据和安全存储凭据？其他端点身份不受影响。"
        ),
    }
}

pub fn migrate_legacy_credential_description(
    language: Language,
    endpoint: &EndpointIdentity,
) -> String {
    let provider = endpoint.provider().label();
    let base_url = endpoint.base_url();
    match language {
        Language::English => format!(
            "Move the legacy plaintext credential to secure storage for {provider} at {base_url}. The plaintext setting is removed only after the secure write is verified."
        ),
        Language::Chinese => format!(
            "将旧的明文凭据迁移到 {provider} 在 {base_url} 的安全存储。仅在安全写入验证成功后删除明文设置。"
        ),
    }
}
