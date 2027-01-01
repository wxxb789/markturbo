use std::{
    hash::{DefaultHasher, Hash, Hasher},
    time::{SystemTime, UNIX_EPOCH},
};

use mt_core::{recovery::RecoveredRecord, settings::Language};
use nsh_core::{element::AnimatedValue, prelude::*};

use super::view_model;
use crate::{
    i18n::{self, Key},
    state::{AppState, StatusSurface},
    ui::notices,
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Notices>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct StatusModel {
    /// `editor`, `review` or `settings`: the line that shows the notice.
    pub surface: String,
    pub text: String,
    pub count: String,
    pub error: bool,
    pub action: Option<String>,
    pub undo_max_editor: f32,
    pub undo_max_full: f32,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct RecoveryRow {
    pub key: String,
    pub label: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct RecoveryModel {
    pub rows: Vec<RecoveryRow>,
    pub enabled: bool,
    /// The first row's Restore carries the ring unless the conflict banner
    /// owns it.
    pub ring_first: bool,
    pub restore: String,
    pub restore_all: String,
    pub discard: String,
    pub discard_all: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ConflictModel {
    pub enabled: bool,
    pub missing: bool,
    pub label: String,
    pub compare: String,
    pub comparing: bool,
    pub keep_mine: String,
    pub use_disk: String,
    pub save_as: String,
    pub close: String,
    pub counter: String,
    pub more: Option<String>,
    pub previous: String,
    pub next: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct NoticeMetrics {
    pub conflict_label_min_w: f32,
}

#[module]
pub struct Notices;

#[module]
impl Notices {
    pub fn metrics() -> NoticeMetrics {
        NoticeMetrics {
            conflict_label_min_w: crate::ui::tokens::CONFLICT_LABEL_MIN_W,
        }
    }

    pub fn status(_cx: &mut ModuleCx) -> Memo<StatusModel> {
        let state = crate::host::state();
        view_model(move || status(&state))
    }

    pub fn status_opacity(_cx: &mut ModuleCx) -> AnimatedValue {
        notices::status_motion().0
    }

    pub fn status_rise(_cx: &mut ModuleCx) -> AnimatedValue {
        notices::status_motion().1
    }

    pub fn recovery(_cx: &mut ModuleCx) -> Memo<RecoveryModel> {
        let state = crate::host::state();
        view_model(move || recovery(&state))
    }

    pub fn conflict(_cx: &mut ModuleCx) -> Memo<ConflictModel> {
        let state = crate::host::state();
        view_model(move || conflict(&state))
    }

    pub fn undo(_cx: &mut ModuleCx) {
        crate::host::state().undo_last();
    }

    pub fn restore(key: String, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        if let Some(record) = listed(&key) {
            // The restored document's signals must be the app's: its row is
            // removed by the press itself.
            state.owned(|| state.restore_recovered(&record));
        }
    }

    pub fn discard(key: String, _cx: &mut ModuleCx) {
        if let Some(record) = listed(&key) {
            crate::host::state().discard_recovered(&record);
        }
    }

    pub fn restore_all(_cx: &mut ModuleCx) {
        crate::host::state().restore_all_recovered();
    }

    pub fn discard_all(_cx: &mut ModuleCx) {
        crate::host::state().discard_all_recovered();
    }

    pub fn toggle_compare(_cx: &mut ModuleCx) {
        notices::toggle_compare(&crate::host::state());
    }

    pub fn step_difference(delta: i32, _cx: &mut ModuleCx) {
        notices::step_difference(&crate::host::state(), delta as isize);
    }

    pub fn keep_mine(_cx: &mut ModuleCx) {
        crate::host::state().overwrite_active();
    }

    pub fn use_disk(_cx: &mut ModuleCx) {
        crate::host::state().reload_active();
    }

    pub fn save_as(_cx: &mut ModuleCx) {
        crate::host::state().save_as_active();
    }

    pub fn close_conflicted(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        if let Some(tab) = state.active_tab() {
            state.request_close_tab(tab.id);
        }
    }
}

fn status(state: &AppState) -> StatusModel {
    let language = state.settings.get().language;
    let message = state.status.get();
    let surface = match state.status_surface.get() {
        StatusSurface::Editor => "editor",
        StatusSurface::Review => "review",
        StatusSurface::Settings => "settings",
    };
    StatusModel {
        surface: surface.to_owned(),
        text: message.text_in(language).to_string(),
        count: message.count.clone().unwrap_or_default().to_string(),
        error: state.status_error.get(),
        action: message
            .action
            .as_ref()
            .map(|action| (action.label)(language).to_string()),
        undo_max_editor: notices::undo_max_width(StatusSurface::Editor),
        undo_max_full: notices::undo_max_width(StatusSurface::Settings),
    }
}

fn row_key(record: &RecoveredRecord) -> String {
    let mut hasher = DefaultHasher::new();
    record.record.key.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn listed(key: &str) -> Option<RecoveredRecord> {
    notices::listed_recoveries()
        .get_untracked()
        .0
        .into_iter()
        .find(|record| row_key(record) == key)
}

fn pick(language: Language, english: &'static str, chinese: &'static str) -> String {
    match language {
        Language::English => english,
        Language::Chinese => chinese,
    }
    .to_owned()
}

fn recovery(state: &AppState) -> RecoveryModel {
    let language = state.settings.get().language;
    RecoveryModel {
        rows: notices::listed_recoveries()
            .get()
            .0
            .iter()
            .map(|record| RecoveryRow {
                key: row_key(record),
                label: recovered_line(record, language),
            })
            .collect(),
        enabled: notices::has_recovery(state),
        ring_first: !notices::has_conflict(state),
        restore: pick(language, "Restore", "恢复"),
        restore_all: pick(language, "Restore all", "全部恢复"),
        discard: pick(language, "Discard", "丢弃"),
        discard_all: pick(language, "Discard all", "全部丢弃"),
    }
}

fn conflict(state: &AppState) -> ConflictModel {
    let language = state.settings.get().language;
    let missing = notices::disk_missing(state);
    let comparing = notices::compare_open(state).is_some();
    let (current, hidden) = notices::compared_summary();
    ConflictModel {
        enabled: notices::has_conflict(state),
        missing,
        label: if missing {
            pick(language, "Moved or deleted on disk", "已在磁盘上移动或删除")
        } else {
            pick(language, "Changed on disk", "磁盘上的文件已更改")
        },
        compare: if comparing {
            pick(language, "Hide comparison", "收起比较")
        } else {
            pick(language, "Compare", "比较")
        },
        comparing,
        keep_mine: pick(language, "Keep mine", "保留我的版本"),
        use_disk: pick(language, "Use disk version", "采用磁盘版本"),
        save_as: i18n::t(language, Key::SaveAsPicker).to_owned(),
        close: i18n::t(language, Key::Close).to_owned(),
        counter: current.map_or_else(String::new, |(index, total)| {
            let index = index + 1;
            match language {
                Language::English => format!("Difference {index} of {total}"),
                Language::Chinese => format!("第 {index} 个差异，共 {total} 个"),
            }
        }),
        more: (hidden > 0).then(|| match language {
            Language::English => format!("… {hidden} more lines"),
            Language::Chinese => format!("…… 另有 {hidden} 行"),
        }),
        previous: pick(language, "Previous", "上一个"),
        next: pick(language, "Next", "下一个"),
    }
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
        .unwrap_or(match language {
            Language::English => "Untitled draft",
            Language::Chinese => "未命名草稿",
        });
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
