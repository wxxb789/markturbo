use std::cell::{Cell, RefCell};

use mt_core::settings::Language;
use nsh_core::prelude::*;

use super::view_model;
use crate::{
    state::{AppState, GuardChoice, GuardKind, GuardRequest, Tab},
    ui::tokens,
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Guard>();
}

#[derive(Clone, PartialEq, Default, JsObject)]
pub struct GuardModel {
    pub open: bool,
    /// Counts the requests: Cancel takes the keyboard once for each.
    pub serial: u32,
    /// `close`, `quit`, `reload` or `overwrite`.
    pub kind: String,
    /// `save`, `discard`, `cancel` or `confirm`.
    pub choice: String,
    pub headline: String,
    pub detail: String,
    pub notice: Option<String>,
    /// The first control's label: Save, Save all, Reload or Overwrite.
    pub confirm: String,
    pub discard: String,
    pub cancel: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct GuardMetrics {
    pub button_w: f32,
    pub button_h: f32,
    pub focus_ring: f32,
    pub focus_ring_offset: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, PropEnum)]
pub enum GuardCommand {
    #[default]
    Cancel,
    Save,
    Discard,
    Reload,
    Overwrite,
}

#[module]
pub struct Guard;

#[module]
impl Guard {
    pub fn metrics() -> GuardMetrics {
        GuardMetrics {
            button_w: tokens::CONSENT_BUTTON_W,
            button_h: tokens::CONSENT_BUTTON_H,
            focus_ring: tokens::FOCUS_RING,
            focus_ring_offset: tokens::FOCUS_RING_OFFSET,
        }
    }

    pub fn model(_cx: &mut ModuleCx) -> Memo<GuardModel> {
        let state = crate::host::state();
        let serial = Cell::new(0);
        let seen = RefCell::new(None::<GuardRequest>);
        let last = RefCell::new(GuardModel::default());
        view_model(move || match state.guard.get() {
            Some(request) => {
                if seen.borrow().as_ref() != Some(&request) {
                    serial.set(serial.get() + 1);
                    *seen.borrow_mut() = Some(request.clone());
                }
                let model = model(&state, &request, serial.get());
                *last.borrow_mut() = model.clone();
                model
            }
            None => GuardModel {
                open: false,
                ..last.borrow().clone()
            },
        })
    }

    pub fn run(command: GuardCommand, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        let Some(request) = state.guard.get() else {
            return;
        };
        let busy = request.busy.get();
        let disk = matches!(
            request.kind,
            GuardKind::ReloadFromDisk(_) | GuardKind::OverwriteDisk(_)
        );
        match (command, request.kind) {
            (GuardCommand::Save, _) if !busy => state.guard_save(),
            (GuardCommand::Discard, _) if !busy => state.guard_discard(),
            (GuardCommand::Reload, GuardKind::ReloadFromDisk(id)) => state.guard_reload(id),
            (GuardCommand::Overwrite, GuardKind::OverwriteDisk(id)) => state.guard_overwrite(id),
            (GuardCommand::Cancel, _) if disk || !busy => state.guard_cancel(),
            _ => {}
        }
    }
}

fn model(state: &AppState, request: &GuardRequest, serial: u32) -> GuardModel {
    let language = state.settings.get().language;
    let pick = |english: &'static str, chinese: &'static str| {
        match language {
            Language::English => english,
            Language::Chinese => chinese,
        }
        .to_owned()
    };
    let (kind, headline, detail, confirm) = match request.kind {
        GuardKind::CloseTab(id) => (
            "close",
            pick("Close without saving?", "不保存就关闭？"),
            documents_line(state, Some(id), language),
            pick("Save", "保存"),
        ),
        GuardKind::QuitApp => (
            "quit",
            pick("Quit without saving?", "不保存就退出？"),
            documents_line(state, None, language),
            pick("Save all", "全部保存"),
        ),
        GuardKind::ReloadFromDisk(_) => (
            "reload",
            pick(
                "Discard your edits and reload from disk?",
                "放弃当前修改并从磁盘重新加载？",
            ),
            pick(
                "Your unsaved changes in this tab will be replaced by the file on disk.",
                "此标签页中未保存的更改将被磁盘上的文件替换。",
            ),
            pick("Reload", "重新加载"),
        ),
        GuardKind::OverwriteDisk(_) => (
            "overwrite",
            pick(
                "Overwrite external changes on disk?",
                "覆盖磁盘上的外部更改？",
            ),
            pick(
                "The file on disk changed since you opened it. Saving will replace those disk changes with your version.",
                "文件在打开后已被外部修改。保存将用你的版本覆盖磁盘上的更改。",
            ),
            pick("Overwrite", "覆盖"),
        ),
    };
    let choice = match request.choice.get() {
        GuardChoice::Save => "save",
        GuardChoice::Discard => "discard",
        GuardChoice::Cancel => "cancel",
        GuardChoice::Confirm => "confirm",
    };
    GuardModel {
        open: true,
        serial,
        kind: kind.to_owned(),
        choice: choice.to_owned(),
        headline,
        detail,
        notice: request.notice.get().map(|notice| notice.to_string()),
        confirm,
        discard: pick("Don't save", "不保存"),
        cancel: pick("Cancel", "取消"),
    }
}

/// A name two listed tabs share carries its parent folder (`drafts/plan.md`,
/// `archive/plan.md`).
fn documents_line(state: &AppState, tab: Option<u64>, language: Language) -> String {
    let tabs = state.tabs.get();
    let listed: Vec<&Tab> = match tab {
        Some(id) => tabs.iter().filter(|tab| tab.id == id).collect(),
        // Quitting covers whatever is dirty when the decision is made, so
        // the card lists exactly that, as it changes.
        None => tabs.iter().filter(|tab| tab.dirty.get()).collect(),
    };
    // A name is decorated against every open tab, not just the listed ones:
    // the single-tab close guard must not show a bare `plan.md` while a
    // second `plan.md` is open in another folder.
    let names: Vec<String> = listed.iter().map(|tab| listed_name(tab, &tabs)).collect();
    names_line(&names, language)
}

fn listed_name(tab: &Tab, open: &[Tab]) -> String {
    let name = tab.title.to_string();
    if tab.untitled {
        return name;
    }
    let shared = open.iter().filter(|other| other.title == tab.title).count();
    if shared > 1
        && let Some(folder) = tab.path.parent().and_then(|parent| parent.file_name())
    {
        return format!("{}/{name}", folder.to_string_lossy());
    }
    name
}

/// [`documents_line`]'s shape for a list of names.
fn names_line(names: &[String], language: Language) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        2 => names.join(", "),
        count => match language {
            Language::English => format!("{}, {} and {} more", names[0], names[1], count - 2),
            Language::Chinese => format!("{}、{} 等 {} 个文件", names[0], names[1], count),
        },
    }
}
