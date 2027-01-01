use std::path::Path;

use mt_core::{
    settings::{Language, RecentTarget, RecentTargetKind},
    workspace::tree,
};
use nsh_core::prelude::*;

use super::view_model;
use crate::{
    app_paths,
    i18n::{self, Key},
    keys::shortcut,
    state::AppState,
    ui::{tokens, welcome},
};

const RECENTS: usize = 5;

const WORKSPACE_FILES: usize = 12;

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Welcome>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct WelcomeModel {
    pub has_workspace: bool,
    pub workspace_name: String,
    pub files: Vec<WelcomeFile>,
    pub recents: Vec<WelcomeRecent>,
    pub sample_available: bool,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct WelcomeFile {
    pub path: String,
    pub label: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct WelcomeRecent {
    pub path: String,
    pub kind: String,
    pub name: String,
    pub label: String,
    pub missing_label: String,
    pub missing: bool,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct WelcomeStrings {
    pub open_folder: String,
    pub new_file: String,
    pub paste: String,
    pub open_sample: String,
    pub recent: String,
    pub stays_on_this_device: String,
    pub missing_remove: String,
    pub no_files: String,
    pub find_a_file: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct WelcomeMetrics {
    pub space5: f32,
    pub space6: f32,
}

#[module]
pub struct Welcome;

#[module]
impl Welcome {
    pub fn metrics() -> WelcomeMetrics {
        WelcomeMetrics {
            space5: tokens::SPACE_5,
            space6: tokens::SPACE_6,
        }
    }

    pub fn model(_cx: &mut ModuleCx) -> Memo<WelcomeModel> {
        let state = crate::host::state();
        let sample = app_paths::bundled_sample_available();
        view_model(move || model(&state, sample))
    }

    pub fn strings(_cx: &mut ModuleCx) -> Memo<WelcomeStrings> {
        let state = crate::host::state();
        view_model(move || strings(state.settings.get().language))
    }

    pub fn choose_folder(_cx: &mut ModuleCx) {
        welcome::choose_folder(crate::host::state());
    }

    pub fn new_file(_cx: &mut ModuleCx) {
        crate::host::state().new_document();
    }

    pub fn paste(_cx: &mut ModuleCx) {
        crate::host::state().new_from_clipboard();
    }

    pub fn open_sample(_cx: &mut ModuleCx) {
        crate::host::state().open_bundled_sample();
    }

    pub fn open_file(path: String, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        let entry = state
            .entries
            .get_untracked()
            .into_iter()
            .find(|entry| entry.path.to_string_lossy() == path.as_str());
        if let Some(entry) = entry {
            state.open_file(entry.path);
        }
    }

    /// `false` when the target vanished after its row was drawn.
    pub fn open_recent(path: String, _cx: &mut ModuleCx) -> bool {
        let state = crate::host::state();
        let Some(target) = recent(&state, &path) else {
            return true;
        };
        let exists = target_exists(&target);
        if exists {
            state.open_recent(&target);
        }
        exists
    }

    pub fn remove_recent(path: String, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        if let Some(target) = recent(&state, &path) {
            state.remove_recent_target(&target.path);
        }
    }
}

fn recent(state: &AppState, path: &str) -> Option<RecentTarget> {
    state
        .settings
        .get_untracked()
        .recent_targets
        .into_iter()
        .find(|target| target.path.to_string_lossy() == path)
}

fn model(state: &AppState, sample_available: bool) -> WelcomeModel {
    let settings = state.settings.get();
    let language = settings.language;
    let root = state.root.get();
    let workspace_name = root
        .as_deref()
        .map(|root| {
            root.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.display().to_string())
        })
        .unwrap_or_default();
    let files = root
        .as_deref()
        .map(|root| workspace_files(state, root))
        .unwrap_or_default();
    let recents = if root.is_some() {
        Vec::new()
    } else {
        let targets = &settings.recent_targets;
        targets
            .iter()
            .take(RECENTS)
            .map(|target| recent_row(target, targets, language))
            .collect()
    };
    WelcomeModel {
        has_workspace: root.is_some(),
        workspace_name,
        files,
        recents,
        sample_available,
    }
}

fn workspace_files(state: &AppState, root: &Path) -> Vec<WelcomeFile> {
    state
        .entries
        .get()
        .into_iter()
        .filter(|entry| !entry.is_dir)
        .take(WORKSPACE_FILES)
        .map(|entry| WelcomeFile {
            label: tree::display_relative(root, &entry.path),
            path: entry.path.to_string_lossy().into_owned(),
        })
        .collect()
}

fn recent_row(
    target: &RecentTarget,
    entries: &[RecentTarget],
    language: Language,
) -> WelcomeRecent {
    let kind = match target.kind {
        RecentTargetKind::Workspace => i18n::t(language, Key::Workspace),
        RecentTargetKind::File => i18n::t(language, Key::File),
    };
    let name = recent_name(target, entries);
    let label = format!("{kind} {name}");
    let missing = match language {
        Language::English => "Missing",
        Language::Chinese => "已不存在",
    };
    WelcomeRecent {
        path: target.path.to_string_lossy().into_owned(),
        kind: kind.to_owned(),
        missing_label: format!("{label} \u{2014} {missing}"),
        label,
        name,
        missing: !target_exists(target),
    }
}

fn recent_name(target: &RecentTarget, entries: &[RecentTarget]) -> String {
    let shared = entries
        .iter()
        .filter(|other| other.display_name == target.display_name)
        .count();
    if shared > 1
        && let Some(folder) = target.path.parent().and_then(|parent| parent.file_name())
    {
        return format!("{}/{}", folder.to_string_lossy(), target.display_name);
    }
    target.display_name.clone()
}

fn target_exists(target: &RecentTarget) -> bool {
    match target.kind {
        RecentTargetKind::Workspace => target.path.is_dir(),
        RecentTargetKind::File => target.path.is_file(),
    }
}

fn strings(language: Language) -> WelcomeStrings {
    let pick = |english: &'static str, chinese: &'static str| {
        match language {
            Language::English => english,
            Language::Chinese => chinese,
        }
        .to_owned()
    };
    let keys = shortcut(false, "P");
    WelcomeStrings {
        open_folder: pick("Open folder\u{2026}", "打开文件夹\u{2026}"),
        new_file: pick("New file", "新建文件"),
        paste: pick("Paste as new document", "粘贴为新文档"),
        open_sample: pick("Open sample", "打开示例"),
        recent: i18n::t(language, Key::Recent).to_owned(),
        stays_on_this_device: pick(
            "Opening, editing and search stay on this device.",
            "打开、编辑与搜索都在这台设备上完成。",
        ),
        missing_remove: pick("Missing \u{00B7} Remove", "已不存在 \u{00B7} 移除"),
        no_files: pick("No files in this folder yet.", "这个文件夹里还没有文件。"),
        find_a_file: match language {
            Language::English => format!("{keys} finds any file in this folder."),
            Language::Chinese => format!("按 {keys} 查找此文件夹中的任意文件。"),
        },
    }
}
