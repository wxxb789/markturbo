//! Rail copy table. Kept local to `ui::rail` rather than `i18n.rs` so an
//! exhaustive match enforces translation coverage without churn in `i18n.rs`.

use mt_core::settings::Language;

#[derive(Clone, Copy)]
pub(super) enum S {
    FindFile,
    Close,
    NoFolder,
    OutsideFolder,
    UnlistedFiles,
}

pub(super) fn s(key: S, language: Language) -> &'static str {
    match language {
        Language::English => match key {
            S::FindFile => "Find a file",
            S::Close => "Close",
            S::NoFolder => "Open a folder first to search its files.",
            S::OutsideFolder => "Outside folder",
            S::UnlistedFiles => "Open files not in the tree",
        },
        Language::Chinese => match key {
            S::FindFile => "查找文件",
            S::Close => "关闭",
            S::NoFolder => "请先打开文件夹以搜索其中的文件。",
            S::OutsideFolder => "文件夹外",
            S::UnlistedFiles => "未列在树中的打开文件",
        },
    }
}
