//! User-visible copy for the state workflows, beside the flows that use it.

use mt_core::{document::io::ConcurrentCommitOutcome, settings::Language};

use super::SaveError;

pub(super) fn opening_folder(language: Language) -> &'static str {
    match language {
        Language::English => "Opening folder…",
        Language::Chinese => "正在打开文件夹…",
    }
}

/// A clean document was replaced from disk (decision 4).
pub(super) fn updated_from_disk(language: Language) -> &'static str {
    match language {
        Language::English => "Updated from disk",
        Language::Chinese => "已从磁盘更新",
    }
}

/// The one notice a drop leaves for what it could not open: a count,
/// never a path.
pub(super) fn skipped_files(language: Language, count: usize) -> String {
    match (language, count) {
        (Language::English, 1) => "Skipped 1 file that can't be opened".to_owned(),
        (Language::English, count) => format!("Skipped {count} files that can't be opened"),
        (Language::Chinese, count) => format!("已跳过 {count} 个无法打开的文件"),
    }
}

pub(super) fn search_needs_folder(language: Language) -> &'static str {
    match language {
        Language::English => "Open a folder first to search its files.",
        Language::Chinese => "请先打开文件夹以搜索其中的文件。",
    }
}

pub(super) fn untitled(language: Language, number: u64) -> String {
    match language {
        Language::English => format!("Untitled {number}"),
        Language::Chinese => format!("未命名 {number}"),
    }
}

pub(super) fn discarded_draft(language: Language) -> &'static str {
    match language {
        Language::English => "Discarded recovered draft",
        Language::Chinese => "已丢弃恢复的草稿",
    }
}

pub(super) fn undo_discard(language: Language) -> &'static str {
    match language {
        Language::English => "Undo discard",
        Language::Chinese => "撤销丢弃",
    }
}

pub(super) fn undo_discard_all(language: Language) -> &'static str {
    match language {
        Language::English => "Undo discard all",
        Language::Chinese => "撤销全部丢弃",
    }
}

pub(super) fn undo_clear_counts(language: Language) -> &'static str {
    match language {
        Language::English => "Undo clear counts",
        Language::Chinese => "撤销清除计数",
    }
}

pub(super) fn undo_remove_key(language: Language) -> &'static str {
    match language {
        Language::English => "Undo remove key",
        Language::Chinese => "撤销移除密钥",
    }
}

pub(super) fn save_cancelled(language: Language) -> &'static str {
    match language {
        Language::English => "Save cancelled — the document stays open.",
        Language::Chinese => "已取消保存——文档保持打开。",
    }
}

/// `guard_save_failed` with the write's own reason embedded, in the
/// contract's `{error}` position (contract amendment 10). The app's own
/// refusals are localized; an OS I/O error keeps the OS's wording.
pub(super) fn save_as_write_failed(language: Language, error: &SaveError) -> String {
    let reason = save_refusal(language, error);
    match language {
        Language::English => format!(
            "Could not save this document ({reason}), so it stays open. Check file permissions or try Save As…."
        ),
        Language::Chinese => {
            format!("文档未能保存（{reason}），已保持打开。请检查文件权限或尝试“另存为…”。")
        }
    }
}

/// Why the write failed, in the user's language. Only the OS's own I/O
/// text is passed through unchanged (contract amendment 10): a wrapped
/// library error keeps neither its English nor the path it names.
fn save_refusal(language: Language, error: &SaveError) -> String {
    if matches!(language, Language::English) {
        return error.to_string();
    }
    match error {
        SaveError::Io(error) => match error.raw_os_error() {
            Some(code) => std::io::Error::from_raw_os_error(code).to_string(),
            None => "写入失败".to_owned(),
        },
        SaveError::Conflict => {
            "文件在打开后已在磁盘上更改。请比较版本、保留你的版本、采用磁盘版本，或选择“另存为…”。"
                .to_owned()
        }
        SaveError::DestinationExists => "目标位置已存在同名文件；请选择是否替换。".to_owned(),
        SaveError::Missing => "源文件路径已不存在；请重新创建或另存副本。".to_owned(),
        SaveError::SourceIdentityChanged => {
            "源文件路径或其符号链接目标已更改；请另存副本。".to_owned()
        }
        SaveError::DecodeLoss => "原始字节无法精确解码；请转换为 UTF-8 或另存副本。".to_owned(),
        SaveError::Unrepresentable { encoding } => {
            format!("文本无法以 {encoding} 表示；请转换为 UTF-8 或另存副本。")
        }
        SaveError::ConcurrentCommit { outcome, .. } => match outcome {
            ConcurrentCommitOutcome::ExternalVersionRestored => {
                "并发写入已恢复到原始目标位置；请检查保留的副本并另存。".to_owned()
            }
            ConcurrentCommitOutcome::Indeterminate => {
                "并发写入导致保存结果不确定；请检查保留的文件并另存。".to_owned()
            }
        },
    }
}

pub(super) fn guard_save_failed(language: Language) -> &'static str {
    match language {
        Language::English => {
            "Could not save this document, so it stays open. Check file permissions or try Save As…."
        }
        Language::Chinese => "文档未能保存，已保持打开。请检查文件权限或尝试“另存为…”。",
    }
}

pub(super) fn quit_save_failed(language: Language) -> &'static str {
    match language {
        Language::English => {
            "Quit cancelled: a document could not be saved. Check the open tabs and try again."
        }
        Language::Chinese => "已取消退出：有文档未能保存。请检查打开的标签页后重试。",
    }
}

pub(super) fn recovered_conflict(language: Language) -> &'static str {
    match language {
        Language::English => {
            "Recovered draft differs from the file on disk. Compare versions, keep yours, use the disk version, or choose Save As…."
        }
        Language::Chinese => {
            "恢复的草稿与磁盘文件不同。请比较版本、保留你的版本、采用磁盘版本，或选择“另存为…”。"
        }
    }
}

pub(super) fn untitled_save_first(language: Language) -> &'static str {
    match language {
        Language::English => "This draft has no file yet. Choose Save As… to save it.",
        Language::Chinese => "此草稿尚未关联文件，请使用“另存为…”保存。",
    }
}

pub(super) fn sample_unavailable(language: Language, error: &dyn std::fmt::Display) -> String {
    match language {
        Language::English => format!("Could not open the bundled sample: {error}."),
        Language::Chinese => format!("无法打开内置示例：{error}。"),
    }
}

pub(super) fn save_as_picker_failed(language: Language, error: &dyn std::fmt::Display) -> String {
    match language {
        Language::English => format!("Could not open the Save As dialog: {error}. Try again."),
        Language::Chinese => format!("无法打开“另存为”对话框：{error}。请重试。"),
    }
}

pub(super) fn checkpoint_failed(language: Language, error: &dyn std::fmt::Display) -> String {
    match language {
        Language::English => format!(
            "Automatic recovery backup failed ({error}). Your edits are still in this window; save the file to disk soon."
        ),
        Language::Chinese => {
            format!("自动恢复备份失败（{error}）。你的编辑仍在此窗口中，请尽快保存文件。")
        }
    }
}

/// The startup recovery scan found unreadable records; only the count is
/// named, never a path.
pub(super) fn recovery_records_unread(language: Language, count: usize) -> String {
    match language {
        Language::English => format!("{count} recovery record(s) could not be read."),
        Language::Chinese => format!("有 {count} 条恢复记录无法读取。"),
    }
}

pub(super) fn recovery_scan_failed(language: Language, error: &dyn std::fmt::Display) -> String {
    match language {
        Language::English => format!("Recovery scan failed: {error}"),
        Language::Chinese => format!("恢复扫描失败：{error}"),
    }
}

pub(super) fn recovery_unavailable(language: Language, error: &dyn std::fmt::Display) -> String {
    match language {
        Language::English => format!("Recovery unavailable: {error}"),
        Language::Chinese => format!("恢复不可用：{error}"),
    }
}

/// The Effective Agent Context needs a folder root to resolve against.
pub(super) fn context_needs_folder(language: Language) -> &'static str {
    match language {
        Language::English => "Open a folder first.",
        Language::Chinese => "请先打开文件夹。",
    }
}

pub(super) fn context_resolution_failed(
    language: Language,
    error: &dyn std::fmt::Display,
) -> String {
    match language {
        Language::English => format!("Context resolution failed ({error})."),
        Language::Chinese => format!("上下文解析失败（{error}）。"),
    }
}

pub(super) fn search_failed(language: Language, error: &dyn std::fmt::Display) -> String {
    match language {
        Language::English => format!("Search failed: {error}"),
        Language::Chinese => format!("搜索失败：{error}"),
    }
}
