//! Copy, labels, and localized resolver diagnostic formatting for Agent Context.

use mt_core::{diagnostic::Diagnostic, settings::Language};

#[derive(Clone, Copy)]
pub(super) enum S {
    Context,
    OrderCaption,
    LaterOverrides,
    IncludeInReview,
    NotAppliedByCodex,
    NoSources,
    StatusPartial,
    StatusInvalid,
    StatusInventory,
    AppliesEverywhere,
    AppliesFromRoot,
    Empty,
    ContentUnavailable,
    ProjectRoot,
    ProfileRules,
}

pub(super) fn s(key: S, language: Language) -> &'static str {
    match (key, language) {
        (S::Context, Language::English) => "Agent Context",
        (S::Context, Language::Chinese) => "智能体上下文",
        (S::OrderCaption, Language::English) => "Applies to this file, in this order",
        (S::OrderCaption, Language::Chinese) => "按此顺序应用于此文件",
        (S::LaterOverrides, Language::English) => "Later overrides earlier",
        (S::LaterOverrides, Language::Chinese) => "后者覆盖前者",
        (S::IncludeInReview, Language::English) => "Include in review",
        (S::IncludeInReview, Language::Chinese) => "包含在审查中",
        (S::NotAppliedByCodex, Language::English) => "Not applied by Codex",
        (S::NotAppliedByCodex, Language::Chinese) => "Codex 未应用",
        (S::NoSources, Language::English) => "No AGENTS.md file applies to this file",
        (S::NoSources, Language::Chinese) => "没有 AGENTS.md 文件适用于此文件",
        (S::StatusPartial, Language::English) => {
            "Partially resolved — some project instruction files could not be read."
        }
        (S::StatusPartial, Language::Chinese) => "部分解析——部分项目指令文件无法读取。",
        (S::StatusInvalid, Language::English) => {
            "Could not resolve instructions for this file. Open a workspace folder and try Refresh."
        }
        (S::StatusInvalid, Language::Chinese) => {
            "无法解析此文件的指令。请打开工作区文件夹并点击“刷新”。"
        }
        (S::StatusInventory, Language::English) => {
            "Listed for information — Codex rules are not verified for this file."
        }
        (S::StatusInventory, Language::Chinese) => "仅供查看——尚未验证此文件的 Codex 规则。",
        (S::AppliesEverywhere, Language::English) => "Applies to every project",
        (S::AppliesEverywhere, Language::Chinese) => "适用于所有项目",
        (S::AppliesFromRoot, Language::English) => "Applies from the repository root",
        (S::AppliesFromRoot, Language::Chinese) => "从仓库根目录起适用",
        (S::Empty, Language::English) => "empty",
        (S::Empty, Language::Chinese) => "无内容",
        (S::ContentUnavailable, Language::English) => "content unavailable",
        (S::ContentUnavailable, Language::Chinese) => "内容不可用",
        (S::ProjectRoot, Language::English) => "Project root",
        (S::ProjectRoot, Language::Chinese) => "项目根目录",
        (S::ProfileRules, Language::English) => "Profile rules & assumptions",
        (S::ProfileRules, Language::Chinese) => "规则与假设说明",
    }
}

pub(super) fn scope_under(language: Language, directory: &str) -> String {
    let directory = directory.trim_end_matches('/');
    match language {
        Language::English => format!("Applies under {directory}/"),
        Language::Chinese => format!("适用于 {directory}/ 下的内容"),
    }
}

pub(super) fn open_label(language: Language, path: &str) -> String {
    match language {
        Language::English => format!("Open {path}"),
        Language::Chinese => format!("打开 {path}"),
    }
}

pub(super) fn show_text_label(language: Language, path: &str) -> String {
    match language {
        Language::English => format!("Show the text of {path}"),
        Language::Chinese => format!("显示 {path} 的文本"),
    }
}

pub(super) fn hide_text_label(language: Language, path: &str) -> String {
    match language {
        Language::English => format!("Hide the text of {path}"),
        Language::Chinese => format!("隐藏 {path} 的文本"),
    }
}

/// Renders resolver diagnostic codes as localized templates so English resolver
/// explanations never leak into Chinese UI; `{path}: {error}` preserves OS errors.
pub(super) fn diagnostic_message(diagnostic: &Diagnostic, language: Language) -> String {
    let raw = diagnostic.message.as_str();
    if language == Language::English {
        return match diagnostic.source.as_str() {
            "context.global-read" | "context.project-read" | "context.unsupported-remote" => {
                match raw.split_once(": ") {
                    Some((path, error)) => format!("Could not read {path}: {error}"),
                    None => raw.to_owned(),
                }
            }
            "context.project-unavailable" => {
                "Project instructions could not be read; their content is unavailable.".to_owned()
            }
            _ => raw.to_owned(),
        };
    }
    match diagnostic.source.as_str() {
        "context.duplicate-source" | "context.duplicate-directive" => {
            match raw.split_once(" duplicates ") {
                Some((path, previous)) => format!("{path} 与 {previous} 内容重复"),
                None => "重复的指令来源。".to_owned(),
            }
        }
        "context.global-read" | "context.project-read" => match raw.split_once(": ") {
            Some((path, error)) => format!("无法读取 {path}：{error}"),
            None => "无法读取指令文件。".to_owned(),
        },
        // Strip the resolver-authored English error suffix.
        "context.unsupported-remote" => match raw.split_once(": ") {
            Some((path, _)) => format!("无法访问远程指令文件：{path}"),
            None => "无法访问远程指令文件。".to_owned(),
        },
        "context.cyclic-discovery" => match raw.split_once(": ") {
            Some((path, error)) => format!("{path}：发现路径循环，无法继续读取（{error}）。"),
            None => "发现路径循环。".to_owned(),
        },
        "context.invalid-path" => {
            if let Some((name, error)) = raw.split_once(": ") {
                return format!("无法解析 {name} 路径：{error}");
            }
            if raw.ends_with("must be an absolute lexical path without parent traversal.") {
                return "路径必须是绝对路径，且不能包含上级目录。".to_owned();
            }
            if raw.ends_with("must name an existing directory.") {
                return "路径必须指向已存在的目录。".to_owned();
            }
            format!("无法解析此路径：{raw}")
        }
        "context.outside-workspace" => "目标文件与执行目录都必须位于已打开的工作区内。".to_owned(),
        "context.unsupported-configuration" => "指令文件名必须相对于其发现目录。".to_owned(),
        "context.unsupported-profile" => "仅冻结的 Codex 配置支持有效上下文解析。".to_owned(),
        "context.profile-snapshot" => "内置配置未建立冻结的解析规则，无法解析此文件。".to_owned(),
        "context.unsupported-metadata" => match raw.split_once(": ") {
            Some((path, _)) => {
                format!("{path}：元数据会作为普通指令文本，不会成为 Codex 适用规则。")
            }
            None => "元数据会作为普通指令文本，不会成为 Codex 适用规则。".to_owned(),
        },
        "context.unsupported-import" => match raw.split_once(": ") {
            Some((path, _)) => format!("{path}：不会跟随类似 import 的文本。"),
            None => "不会跟随类似 import 的文本。".to_owned(),
        },
        "context.unsupported-scope" => match raw.split_once(": ") {
            Some((path, _)) => {
                format!("{path}：类似作用域的文本不会改变 Codex 的发现适用范围。")
            }
            None => "类似作用域的文本不会改变 Codex 的发现适用范围。".to_owned(),
        },
        "context.malformed-metadata" => match raw.split_once(": ") {
            Some((path, _)) => {
                format!("{path}：未闭合的类元数据块仍作为普通指令文本。")
            }
            None => "未闭合的类元数据块仍作为普通指令文本。".to_owned(),
        },
        "context.project-unavailable" => "无法读取项目指令；其内容不可用。".to_owned(),
        _ => "无法解析此指令来源。请检查项目指令文件后重试。".to_owned(),
    }
}
