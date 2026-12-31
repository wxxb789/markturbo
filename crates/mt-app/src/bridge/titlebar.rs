use mt_core::settings::Language;
use nsh_core::prelude::*;

use super::view_model;
use crate::{
    app_paths,
    i18n::{self, Key},
    keys::shortcut,
    state::{AppState, View as DocumentView, flow_copy},
    ui::{room, shell, welcome},
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Titlebar>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct TitlebarModel {
    pub hidden: bool,
    pub has_document: bool,
    pub has_folder: bool,
    pub folder: String,
    pub title: String,
    pub dirty: bool,
    pub file_label: String,
    pub view_name: String,
    pub view_label: String,
    pub review_enabled: bool,
    pub review_waiting: bool,
    pub review_description: Option<String>,
    pub menu_open: bool,
    pub web_preview: bool,
    pub translating: bool,
    pub review_busy_elsewhere: bool,
    pub sample_available: bool,
    pub scrim_width: f32,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct TitlebarStrings {
    pub open_folder: String,
    pub open_folder_keys: String,
    pub new_file: String,
    pub new_file_keys: String,
    pub paste: String,
    pub open_sample: String,
    pub save: String,
    pub save_keys: String,
    pub save_as: String,
    pub save_as_keys: String,
    pub web_preview: String,
    pub on: String,
    pub off: String,
    pub fullscreen: String,
    pub fullscreen_keys: String,
    pub translate: String,
    pub review: String,
    pub review_selection: String,
    pub review_waiting: String,
    pub context: String,
    pub settings: String,
    pub quit: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, PropEnum)]
pub enum TitlebarCommand {
    #[default]
    OpenFolder,
    NewFile,
    Paste,
    OpenSample,
    Save,
    SaveAs,
    WebPreview,
    Fullscreen,
    Translate,
    ReviewSelection,
    Context,
    Settings,
    Quit,
}

#[module]
pub struct Titlebar;

#[module]
impl Titlebar {
    pub fn model(_cx: &mut ModuleCx) -> Memo<TitlebarModel> {
        let state = crate::host::state();
        let sample = app_paths::bundled_sample_available();
        view_model(move || model(&state, sample))
    }

    pub fn strings(_cx: &mut ModuleCx) -> Memo<TitlebarStrings> {
        let state = crate::host::state();
        view_model(move || strings(state.settings.get().language))
    }

    pub fn view_track(_cx: &mut ModuleCx) -> Signal<f32> {
        crate::host::state().view_track
    }

    pub fn show_context(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        state.toggle_context();
        state.focus_editor();
    }

    pub fn cycle_view(_cx: &mut ModuleCx) {
        room::cycle_view(&crate::host::state());
    }

    pub fn review(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        if review_enabled(&state) && !state.reopen_review() {
            // A newly opened consent card keeps the focus.
            state.start_review();
            state.focus_editor();
        }
    }

    pub fn toggle_menu(_cx: &mut ModuleCx) {
        crate::host::state()
            .title_menu_open
            .update(|open| *open = !*open);
    }

    pub fn close_menu(_cx: &mut ModuleCx) {
        crate::host::state().close_title_menu();
    }

    pub fn run(command: TitlebarCommand, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        state.title_menu_open.set(false);
        match command {
            TitlebarCommand::OpenFolder => welcome::choose_folder(state),
            TitlebarCommand::NewFile => state.new_document(),
            TitlebarCommand::Paste => state.new_from_clipboard(),
            TitlebarCommand::OpenSample => state.open_bundled_sample(),
            TitlebarCommand::Save => state.save_active(),
            TitlebarCommand::SaveAs => state.save_as_active(),
            TitlebarCommand::WebPreview => {
                state.set_web_compat(!state.active_tab().is_some_and(|tab| tab.web_compat()));
                state.focus_editor();
            }
            TitlebarCommand::Fullscreen => state.toggle_fullscreen_reading(),
            TitlebarCommand::Translate => state.translate_active(),
            TitlebarCommand::ReviewSelection => state.start_review_selection(),
            TitlebarCommand::Context => state.toggle_context(),
            TitlebarCommand::Settings => state.open_settings(),
            TitlebarCommand::Quit => state.request_quit(),
        }
    }
}

fn review_enabled(state: &AppState) -> bool {
    state.active.get().is_some()
        && state.revision_hunks.get().is_empty()
        && !state.review_start_waiting()
}

fn model(state: &AppState, sample_available: bool) -> TitlebarModel {
    let language = state.settings.get().language;
    let tab = state.active_tab();
    let view = state.active_view();
    let title = tab
        .as_ref()
        .map(|tab| tab.title.to_string())
        .unwrap_or_default();
    let folder = tab
        .as_ref()
        .filter(|tab| !tab.untitled)
        .and_then(|tab| tab.path.parent())
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        .map(|name| format!("{name} /"))
        .unwrap_or_default();
    let current = view_name(view, language);
    let next = view_name(view.next(), language);
    let review_waiting = state.review_start_waiting();
    let review_description = if review_waiting {
        Some(
            flow_copy::S::ReviewWaitingElsewhere
                .text(language)
                .to_owned(),
        )
    } else if !state.revision_hunks.get().is_empty() {
        Some(
            match language {
                Language::English => "Finish or close the current revision before running Review.",
                Language::Chinese => "请先完成或关闭当前修订，再运行审查。",
            }
            .to_owned(),
        )
    } else {
        None
    };
    TitlebarModel {
        hidden: state.fullscreen_reading.get(),
        has_document: state.active.get().is_some(),
        has_folder: state.root.with(Option::is_some),
        folder,
        file_label: match language {
            Language::English => format!("Show agent context for {title}"),
            Language::Chinese => format!("显示 {title} 的智能体上下文"),
        },
        title,
        dirty: tab.as_ref().is_some_and(|tab| tab.dirty.get()),
        view_name: current.to_owned(),
        view_label: match language {
            Language::English => format!("View: {current} — switch to {next}"),
            Language::Chinese => format!("视图：{current} — 切换到{next}"),
        },
        review_enabled: review_enabled(state),
        review_waiting,
        review_description,
        menu_open: state.title_menu_open.get(),
        web_preview: tab.as_ref().is_some_and(|tab| tab.web_compat()),
        translating: state.translation_busy(),
        review_busy_elsewhere: state.review_busy_elsewhere(),
        sample_available,
        scrim_width: shell::client_width_now(),
    }
}

fn view_name(view: DocumentView, language: Language) -> &'static str {
    match view {
        DocumentView::Edit => i18n::t(language, Key::ModeSource),
        DocumentView::Split => match language {
            Language::English => "Split",
            Language::Chinese => "分栏",
        },
        DocumentView::Preview => i18n::t(language, Key::ModeNative),
    }
}

fn strings(language: Language) -> TitlebarStrings {
    let pick = |english: &'static str, chinese: &'static str| {
        match language {
            Language::English => english,
            Language::Chinese => chinese,
        }
        .to_owned()
    };
    let t = |key| i18n::t(language, key).to_owned();
    let keys = |shift, key| shortcut(shift, key).to_string();
    TitlebarStrings {
        open_folder: pick("Open folder\u{2026}", "打开文件夹\u{2026}"),
        open_folder_keys: keys(false, "O"),
        new_file: pick("New file", "新建文件"),
        new_file_keys: keys(false, "N"),
        paste: pick("Paste as new document", "粘贴为新文档"),
        open_sample: pick("Open sample", "打开示例"),
        save: t(Key::Save),
        save_keys: keys(false, "S"),
        save_as: pick("Save As\u{2026}", "另存为\u{2026}"),
        save_as_keys: keys(true, "S"),
        web_preview: pick("Compatibility preview", "兼容预览"),
        on: pick("On", "开启"),
        off: pick("Off", "关闭"),
        fullscreen: pick("Full-screen reading", "全屏阅读"),
        fullscreen_keys: keys(true, "R"),
        translate: t(Key::Translate),
        review: t(Key::Review),
        review_selection: pick("Review selection", "审查选区"),
        review_waiting: flow_copy::S::ReviewWaitingElsewhere
            .text(language)
            .to_owned(),
        context: pick("Context", "上下文"),
        settings: t(Key::Settings),
        quit: t(Key::Quit),
    }
}
