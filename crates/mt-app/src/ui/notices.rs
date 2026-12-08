//! Owner lane: notices.
//!
//! Everything the app says when things are not calm: the recovery banner for a
//! checkpointed buffer, the external-change conflict with its disk comparison,
//! the destructive close and quit guard, and the quiet status line at the foot
//! of the column.
//!
//! Contract: the shell asks `has_*` before it places a banner, draws
//! [`recovery_banner`] and [`conflict_banner`] at the top of the column and
//! [`status_line`] at its foot, and puts [`guard`] in the overlay layer when
//! [`guard_is_open`] says so.
//!
//! Afterglow: none of this emits light — a notice is local, so it is ambient
//! ink text, hairlines and the designed ring on the one default action. The
//! single warm-grey mark is the conflict's dashed underline, which means "this
//! differs from the file", never "this is the model's".
//!
//! The guard card asks through the state's [`crate::state::GuardRequest`]
//! instead of the platform's dialog, so a close or a quit is decided inside
//! the room: Save, Don't save or Cancel, with Cancel selected first. The card
//! keeps its own selection ring: Left/Right (or Tab/Shift+Tab) move it,
//! Enter takes the selected control's decision, and Escape always cancels.
//! Every control carries an accessibility label.

use std::time::{SystemTime, UNIX_EPOCH};

use mt_core::{recovery::RecoveredRecord, settings::Language};
use nsh_core::prelude::*;

use crate::{
    state::AppState,
    ui::{
        prims,
        tokens::{SPACE_3, SPACE_4},
    },
};

mod guard;
#[path = "notices_conflict.rs"]
mod notices_conflict;
#[path = "notices_status.rs"]
mod notices_status;

pub use guard::{guard, guard_is_open};
pub use notices_conflict::{
    conflict_banner, conflict_decorations, conflict_focus_line, has_conflict,
};
#[cfg(test)]
use notices_status::clear_status_if_current;
use notices_status::field_overlay_inset;
pub(crate) use notices_status::{StatusPresence, status_line, status_line_at};

/// Whether a recovered checkpoint is waiting.
pub fn has_recovery(state: &AppState) -> bool {
    !state.recovery_records.get().is_empty()
}

/// The recovery banner: unsaved work that survived a crash or a quick quit.
/// One row per checkpoint, each with its own Restore and Discard.
pub fn recovery_banner(state: AppState, language: Language) -> impl IntoElement {
    let rows = signal_with(state.recovery_records.get_untracked(), SignalEquals::Never);
    effect({
        let state = state.clone();
        move || {
            let records = state.recovery_records.get();
            if !records.is_empty() {
                rows.set(records);
            }
        }
    });
    let inset_state = state.clone();
    view()
        .test_id("recovery-banner")
        .w_full()
        .flex_col()
        .pt(px(SPACE_4))
        .pr(move || px(field_overlay_inset(&inset_state)))
        .child(when(move || rows.get().len() > 1, {
            let restore_all_state = state.clone();
            let discard_all_state = state.clone();
            move || {
                let restore = restore_all_state.clone();
                let discard = discard_all_state.clone();
                view()
                    .test_id("recovery-actions")
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(SPACE_3))
                    .pb(px(SPACE_3))
                    .child(prims::primary_action(
                        "recovery-restore-all",
                        s(S::RestoreAll, language),
                        move || restore.restore_all_recovered(),
                    ))
                    .child(prims::quiet_action(
                        "recovery-discard-all",
                        s(S::DiscardAll, language),
                        move || discard.discard_all_recovered(),
                    ))
                    .into_element()
            }
        }))
        .child(each(
            move || rows.get(),
            |record: &RecoveredRecord| record.record.key.clone(),
            move |record: ReadSignal<RecoveredRecord>, index: ReadSignal<usize>| {
                let record = record.get();
                let index = index.get();
                let label = recovered_line(&record, language);
                let restore_state = state.clone();
                let discard_state = state.clone();
                let ring_state = state.clone();
                let enabled_state = state.clone();
                let disabled = move || !has_recovery(&enabled_state);
                let restored = record.clone();
                let discarded = record;
                let restore_id = format!("recovery-restore-{index}");
                let discard_id = format!("recovery-discard-{index}");
                let restore = move || {
                    // The restored document's signals must be the app's: this
                    // row is removed by the press itself.
                    restore_state.owned(|| restore_state.restore_recovered(&restored));
                };
                let mut row = view()
                    .test_id(&format!("recovery-row-{index}"))
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(SPACE_3))
                    .pb(px(SPACE_3))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(prims::ink(label).truncate()),
                    );
                // One ringed action at a time: the first record's Restore,
                // unless the conflict banner owns the ring.
                if index == 0 {
                    let ringed = restore.clone();
                    let ringed_id = restore_id.clone();
                    let ring_disabled = disabled.clone();
                    let quiet_disabled = disabled.clone();
                    row = row.child(
                        when(
                            move || !has_conflict(&ring_state),
                            move || {
                                prims::primary_action(
                                    &ringed_id,
                                    s(S::Restore, language),
                                    ringed.clone(),
                                )
                                .disabled(ring_disabled.clone())
                                .into_element()
                            },
                        )
                        .otherwise(move || {
                            prims::quiet_action(
                                &restore_id,
                                s(S::Restore, language),
                                restore.clone(),
                            )
                            .disabled(quiet_disabled.clone())
                            .into_element()
                        }),
                    );
                } else {
                    row = row.child(
                        prims::quiet_action(&restore_id, s(S::Restore, language), restore)
                            .disabled(disabled.clone()),
                    );
                }
                row.child(
                    prims::quiet_action(&discard_id, s(S::Discard, language), move || {
                        discard_state.discard_recovered(&discarded)
                    })
                    .disabled(disabled),
                )
                .into_element()
            },
        ))
        .child(banner_rule())
}

/// 'Recovered unsaved changes from 14:02 · notes.md': what was recovered and
/// when, at the file's own name (a draft has none).
fn recovered_line(record: &RecoveredRecord, language: Language) -> String {
    let time = checkpoint_time(record.record.checkpointed_at);
    let name = record
        .record
        .metadata
        .source_path
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or_else(|| s(S::UntitledDraft, language));
    match language {
        Language::English => format!("Recovered unsaved changes from {time} · {name}"),
        Language::Chinese => format!("已恢复 {time} 的未保存更改 · {name}"),
    }
}

/// The checkpoint's clock time, local, as `HH:MM`. std has no local-time
/// conversion, so the offset comes from the platform (see
/// [`local_offset_seconds`]); the `HH:MM` arithmetic itself is
/// [`clock_hhmm`].
fn checkpoint_time(at: SystemTime) -> String {
    let seconds = at
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0);
    clock_hhmm(seconds.saturating_add(local_offset_seconds()))
}

/// `HH:MM` of a Unix-second count, at whatever offset was already applied.
fn clock_hhmm(seconds: i64) -> String {
    let day = seconds.rem_euclid(86_400);
    format!("{:02}:{:02}", day / 3600, (day % 3600) / 60)
}

/// The local time's offset from UTC, in seconds.
///
/// Windows: `GetTimeZoneInformation` reports the zone's bias and whether
/// daylight time is in force (the process already imports kernel32 through
/// std, so no crate is needed). Elsewhere the offset is UTC's: the Linux and
/// macOS builds are compatibility coverage, and the app's public-quality
/// target is Windows.
#[cfg(windows)]
fn local_offset_seconds() -> i64 {
    /// `TIME_ZONE_ID_DAYLIGHT`.
    const DAYLIGHT: u32 = 2;

    /// `SYSTEMTIME`: the eight fields `TIME_ZONE_INFORMATION` lays out for its
    /// transition dates (their values are unused here).
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct SysTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }

    /// `TIME_ZONE_INFORMATION`: the current zone's bias and daylight rules.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: SysTime,
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: SysTime,
        daylight_bias: i32,
    }

    // SAFETY: the declaration matches `TimeZoneInformation` (all integer
    // fields), which is what the API writes into the buffer.
    unsafe extern "system" {
        fn GetTimeZoneInformation(info: *mut TimeZoneInformation) -> u32;
    }

    // SAFETY: a plain integer struct, and the API fails without writing when
    // it cannot answer.
    let mut info: TimeZoneInformation = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a live, aligned, writable buffer of the declared type.
    let state = unsafe { GetTimeZoneInformation(&mut info) };
    // UTC = local + bias: the conversion back to local negates the sum. A
    // failed call (`TIME_ZONE_ID_INVALID`) leaves the bias at zero, so the
    // time shows as UTC rather than not at all.
    let bias = i64::from(info.bias)
        + if state == DAYLIGHT {
            i64::from(info.daylight_bias)
        } else {
            0
        };
    -bias * 60
}

#[cfg(not(windows))]
fn local_offset_seconds() -> i64 {
    0
}

/// The hairline a banner uses to separate itself from the document.
pub fn banner_rule() -> impl IntoElement {
    view().w_full().pt(px(SPACE_4)).child(prims::hairline())
}

// ─── notices copy ─────────────────────────────────────────────────────────

/// The notices' copy. New strings live here rather than in `i18n.rs` (a merge
/// hotspot): the match is exhaustive, so a missing translation is a compile
/// error.
#[derive(Clone, Copy)]
enum S {
    UntitledDraft,
    Restore,
    RestoreAll,
    Discard,
    DiscardAll,
    ChangedOnDisk,
    MovedOrDeleted,
    Compare,
    HideComparison,
    KeepMine,
    UseDiskVersion,
    Previous,
    Next,
    CloseWithoutSaving,
    QuitWithoutSaving,
    ReloadTitle,
    ReloadBody,
    ReloadAction,
    OverwriteTitle,
    OverwriteBody,
    OverwriteAction,
    Save,
    SaveAll,
    DontSave,
    Cancel,
}

fn s(key: S, language: Language) -> &'static str {
    match language {
        Language::English => match key {
            S::UntitledDraft => "Untitled draft",
            S::Restore => "Restore",
            S::RestoreAll => "Restore all",
            S::Discard => "Discard",
            S::DiscardAll => "Discard all",
            S::ChangedOnDisk => "Changed on disk",
            S::MovedOrDeleted => "Moved or deleted on disk",
            S::Compare => "Compare",
            S::HideComparison => "Hide comparison",
            S::KeepMine => "Keep mine",
            S::UseDiskVersion => "Use disk version",
            S::Previous => "Previous",
            S::Next => "Next",
            S::CloseWithoutSaving => "Close without saving?",
            S::QuitWithoutSaving => "Quit without saving?",
            S::ReloadTitle => "Discard your edits and reload from disk?",
            S::ReloadBody => {
                "Your unsaved changes in this tab will be replaced by the file on disk."
            }
            S::ReloadAction => "Reload",
            S::OverwriteTitle => "Overwrite external changes on disk?",
            S::OverwriteBody => {
                "The file on disk changed since you opened it. Saving will replace those disk changes with your version."
            }
            S::OverwriteAction => "Overwrite",
            S::Save => "Save",
            S::SaveAll => "Save all",
            S::DontSave => "Don't save",
            S::Cancel => "Cancel",
        },
        Language::Chinese => match key {
            S::UntitledDraft => "未命名草稿",
            S::Restore => "恢复",
            S::RestoreAll => "全部恢复",
            S::Discard => "丢弃",
            S::DiscardAll => "全部丢弃",
            S::ChangedOnDisk => "磁盘上的文件已更改",
            S::MovedOrDeleted => "已在磁盘上移动或删除",
            S::Compare => "比较",
            S::HideComparison => "收起比较",
            S::KeepMine => "保留我的版本",
            S::UseDiskVersion => "采用磁盘版本",
            S::Previous => "上一个",
            S::Next => "下一个",
            S::CloseWithoutSaving => "不保存就关闭？",
            S::QuitWithoutSaving => "不保存就退出？",
            S::ReloadTitle => "放弃当前修改并从磁盘重新加载？",
            S::ReloadBody => "此标签页中未保存的更改将被磁盘上的文件替换。",
            S::ReloadAction => "重新加载",
            S::OverwriteTitle => "覆盖磁盘上的外部更改？",
            S::OverwriteBody => "文件在打开后已被外部修改。保存将用你的版本覆盖磁盘上的更改。",
            S::OverwriteAction => "覆盖",
            S::Save => "保存",
            S::SaveAll => "全部保存",
            S::DontSave => "不保存",
            S::Cancel => "取消",
        },
    }
}

#[cfg(test)]
mod tests;
