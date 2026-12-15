//! Copy local to the artifact surfaces.

use mt_core::{Origin, settings::Language};

#[derive(Clone, Copy)]
pub(super) enum S {
    Title,
    ExpandSkill,
    CollapseSkill,
}

pub(super) fn s(key: S, language: Language) -> &'static str {
    match (key, language) {
        (S::Title, Language::English) => "Instructions & skills",
        (S::Title, Language::Chinese) => "指令与技能",
        (S::ExpandSkill, Language::English) => "Expand skill",
        (S::ExpandSkill, Language::Chinese) => "展开技能",
        (S::CollapseSkill, Language::English) => "Collapse skill",
        (S::CollapseSkill, Language::Chinese) => "收起技能",
    }
}

pub(super) fn origin_label(origin: Origin, language: Language) -> &'static str {
    match (origin, language) {
        (Origin::Workspace, Language::English) => "Project",
        (Origin::Workspace, Language::Chinese) => "项目",
        (Origin::Global, Language::English) => "User",
        (Origin::Global, Language::Chinese) => "用户",
    }
}

pub(super) fn skill_toggle_label(expanded: bool, name: &str, language: Language) -> String {
    let verb = if expanded {
        s(S::CollapseSkill, language)
    } else {
        s(S::ExpandSkill, language)
    };
    format!("{verb} {name}")
}

pub(super) fn open_label(label: &str, origin: &str, harness: &str, language: Language) -> String {
    match language {
        Language::English => format!("Open {label} ({origin} \u{b7} {harness})"),
        Language::Chinese => format!("打开 {label}（{origin} · {harness}）"),
    }
}
