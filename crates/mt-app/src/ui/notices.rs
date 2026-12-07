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

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mt_core::{
    recovery::RecoveredRecord,
    settings::Language,
    text_diff::{Marked, differences, differing_lines, marked_lines, split_lines, word_marks},
};
use nsh_base::editor::{EditorDecoration, EditorPosition, EditorRange};
use nsh_core::{
    Color, DecorationStyle, EllipsizeMode, PropertyValue, StyleKey, TextDecoration,
    element::AnimatedValue,
    element::{KeyOptions, Style, on_key_with, untracked},
    keymap::When,
    prelude::*,
};

use crate::{
    i18n::{self, Key},
    state::{AppState, GuardChoice, GuardKind, GuardRequest, Tab},
    ui::{
        motion::{self, reduced_motion},
        prims, room, shell,
        tokens::{self, HAIRLINE, SPACE_2, SPACE_3, SPACE_4, SPACE_5},
    },
};
#[path = "notices_status.rs"]
mod notices_status;
pub(crate) use notices_status::*;
#[path = "notices_conflict.rs"]
mod notices_conflict;
pub(crate) use notices_conflict::*;

/// The guard card's width: the consent card's widest, so its three controls
/// ([`CONSENT_BUTTON_W`] × 3 and the gaps) sit on one row inside the padding.
const GUARD_CARD_W: f32 = tokens::CONSENT_CARD_MAX_W;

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
        .map(str::to_owned)
        .unwrap_or_else(|| s(S::UntitledDraft, language).to_owned());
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

// ─── conflict ─────────────────────────────────────────────────────────────

/// Whether the active tab's file is gone from disk: no disk version is left to
/// compare with or take.
fn disk_missing(state: &AppState) -> bool {
    state.active_tab().is_some_and(|tab| tab.disk_missing.get())
}

/// Whether the destructive close or quit guard is on screen.
pub fn guard_is_open(state: &AppState) -> bool {
    state.guard.get().is_some()
}

/// The destructive decision card, in the shell's overlay layer.
pub fn guard(state: AppState, language: Language) -> impl IntoElement {
    let request = signal(state.guard.get_untracked());
    effect({
        let state = state.clone();
        move || {
            if let Some(open) = state.guard.get() {
                request.set(Some(open));
            }
        }
    });
    // The card is the layer's focus handle: a layer above it closing hands
    // the keyboard back here; the Cancel control takes it on the open.
    let card = element_ref();
    state.attach_guard_view(card);
    dynamic(move || {
        request
            .get()
            .map(|request| guard_card(state.clone(), request, language, card))
    })
}

fn guard_card(
    state: AppState,
    request: GuardRequest,
    language: Language,
    card: ElementRef,
) -> AnyElement {
    // The card owns its keys: the source editor gives up the focus.
    state.blur_source_editor();
    effect({
        let state = state.clone();
        move || {
            if guard_is_open(&state) {
                bind_guard_keys(&state);
            }
        }
    });
    let names_state = state.clone();
    let save_state = state.clone();
    let discard_state = state.clone();
    let cancel_state = state.clone();
    let reload_state = state.clone();
    let overwrite_state = state.clone();
    let disabled_state = state.clone();
    let disabled = move || !guard_is_open(&disabled_state);
    let choice = request.choice;
    let busy = request.busy;
    let notice = request.notice;
    let kind = request.kind;
    let names = RefCell::new(String::new());
    let headline = match kind {
        GuardKind::CloseTab(_) => s(S::CloseWithoutSaving, language),
        GuardKind::QuitApp => s(S::QuitWithoutSaving, language),
        GuardKind::ReloadFromDisk(_) => s(S::ReloadTitle, language),
        GuardKind::OverwriteDisk(_) => s(S::OverwriteTitle, language),
    };
    let cancel_ref = element_ref();
    effect({
        let focus_state = state.clone();
        move || {
            if guard_is_open(&focus_state) {
                cancel_ref.focus();
            }
        }
    });
    let save_label = match kind {
        GuardKind::QuitApp => s(S::SaveAll, language),
        _ => s(S::Save, language),
    };
    let controls: Vec<AnyElement> = match kind {
        GuardKind::CloseTab(_) | GuardKind::QuitApp => vec![
            card_action(
                "guard-save",
                save_label,
                false,
                move || choice.get() == GuardChoice::Save,
                disabled.clone(),
                None,
                move || {
                    if !busy.get() {
                        save_state.guard_save();
                    }
                },
            )
            .into_element(),
            card_action(
                "guard-dont-save",
                s(S::DontSave, language),
                true,
                move || choice.get() == GuardChoice::Discard,
                disabled.clone(),
                None,
                move || {
                    if !busy.get() {
                        discard_state.guard_discard();
                    }
                },
            )
            .into_element(),
            card_action(
                "guard-cancel",
                s(S::Cancel, language),
                false,
                move || choice.get() == GuardChoice::Cancel,
                disabled.clone(),
                Some(&cancel_ref),
                move || {
                    if !busy.get() {
                        cancel_state.guard_cancel();
                    }
                },
            )
            .into_element(),
        ],
        GuardKind::ReloadFromDisk(id) => vec![
            card_action(
                "guard-reload",
                s(S::ReloadAction, language),
                false,
                move || choice.get() == GuardChoice::Confirm,
                disabled.clone(),
                None,
                move || reload_state.guard_reload(id),
            )
            .into_element(),
            card_action(
                "guard-cancel",
                s(S::Cancel, language),
                false,
                move || choice.get() == GuardChoice::Cancel,
                disabled.clone(),
                Some(&cancel_ref),
                move || cancel_state.guard_cancel(),
            )
            .into_element(),
        ],
        GuardKind::OverwriteDisk(id) => vec![
            card_action(
                "guard-overwrite",
                s(S::OverwriteAction, language),
                true,
                move || choice.get() == GuardChoice::Confirm,
                disabled.clone(),
                None,
                move || overwrite_state.guard_overwrite(id),
            )
            .into_element(),
            card_action(
                "guard-cancel",
                s(S::Cancel, language),
                false,
                move || choice.get() == GuardChoice::Cancel,
                disabled.clone(),
                Some(&cancel_ref),
                move || cancel_state.guard_cancel(),
            )
            .into_element(),
        ],
    };
    view()
        .test_id("guard-card")
        .focusable(true)
        .element_ref(&card)
        .w_full()
        .max_w(px(GUARD_CARD_W))
        .flex_col()
        .gap(px(SPACE_4))
        .p(px(SPACE_5))
        .bg(move || tokens::palette().column_ground)
        .border(px(HAIRLINE))
        .border_color(move || tokens::palette().hairline)
        .child(prims::ink(headline))
        .child(
            text(move || {
                if guard_is_open(&names_state) {
                    names.replace(match kind {
                        GuardKind::CloseTab(id) => documents_line(&names_state, Some(id), language),
                        GuardKind::QuitApp => documents_line(&names_state, None, language),
                        GuardKind::ReloadFromDisk(_) => s(S::ReloadBody, language).to_owned(),
                        GuardKind::OverwriteDisk(_) => s(S::OverwriteBody, language).to_owned(),
                    });
                }
                names.borrow().clone()
            })
            .font_family(tokens::FONT_UI)
            .text_size(px(tokens::TYPE_UI))
            .line_height(px(tokens::TYPE_UI_LINE))
            .text_color(move || tokens::palette().ink_rest),
        )
        .child(when(
            move || notice.get().is_some(),
            move || {
                text(move || notice.get().unwrap_or_default())
                    .font_family(tokens::FONT_UI)
                    .text_size(px(tokens::TYPE_UI))
                    .line_height(px(tokens::TYPE_UI_LINE))
                    .text_color(move || tokens::palette().danger)
            },
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap(px(SPACE_2))
                .children(controls),
        )
        .into_element()
}

fn bind_guard_keys(state: &AppState) {
    let escape = state.clone();
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        },
        move |_| {
            room::escape(&escape);
        },
    );
    for (key, activate) in [
        ("enter", true),
        ("shift+enter", false),
        ("space", false),
        ("shift+space", false),
    ] {
        let state = state.clone();
        on_key_with(
            key,
            KeyOptions {
                when: When::Always,
                // A pointer-opened guard can leave focus on a background button.
                for_focus: true,
                ..KeyOptions::default()
            },
            move |_| {
                if activate {
                    state.guard_activate();
                }
            },
        );
    }
    for (key, delta) in [
        ("left", -1isize),
        ("shift+tab", -1),
        ("right", 1),
        ("tab", 1),
    ] {
        let state = state.clone();
        on_key_with(
            key,
            KeyOptions {
                when: When::Always,
                ..KeyOptions::default()
            },
            move |_| state.guard_move(delta),
        );
    }
}

/// The hairline a banner uses to separate itself from the document.
pub fn banner_rule() -> impl IntoElement {
    view().w_full().pt(px(SPACE_4)).child(prims::hairline())
}

// ─── the comparison's keys ────────────────────────────────────────────────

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

/// 'Difference 2 of 5', one-based for the reader.
fn difference_text(index: usize, total: usize, language: Language) -> String {
    match language {
        Language::English => format!("Difference {index} of {total}"),
        Language::Chinese => format!("第 {index} 个差异，共 {total} 个"),
    }
}

/// '… 4 more lines' under a region the panel had to cut.
fn more_lines_text(hidden: usize, language: Language) -> String {
    match language {
        Language::English => format!("… {hidden} more lines"),
        Language::Chinese => format!("…… 另有 {hidden} 行"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_support::{press_and_catch_up, probe_file};
    use std::{
        cell::Cell,
        sync::mpsc,
        time::{Duration, SystemTime},
    };

    use nsh_engine::{EngineConfig, Environment, Points};
    use nsh_testing::Headless;

    #[derive(Clone, PartialEq, Props)]
    struct StatusProbeProps {
        content: Option<Renderer<bool>>,
    }

    #[component]
    fn StatusProbe(props: StatusProbeProps) -> impl IntoElement {
        props.content.unwrap().render("status-probe", true)
    }

    #[component]
    fn StatusClearProbe() -> impl IntoElement {
        let state = AppState::new();
        let clear_state = state.clone();
        view()
            .test_id("status-clear-trigger")
            .on_press(move |_: &PressEvent| {
                clear_state.notify("First status");
                let first = clear_state.status_generation.latest();
                clear_state.notify_held("Second status");
                clear_status_if_current(&clear_state, first);

                let second = clear_state.status_generation.latest();
                clear_state.notify_held("Second status");
                clear_status_if_current(&clear_state, second);
            })
            .child(prims::ink("Trigger status clear"))
            .child(text(move || state.status.get().text))
    }

    fn status_probe_content(samples: mpsc::Sender<f32>) -> impl IntoElement {
        let state = AppState::new();
        let start = state.clone();
        let takeover = state.clone();
        let presence = StatusPresence::new(state.clone());
        let opacity = presence.opacity;
        let read_task = Cell::new(None::<Spawned<()>>);
        view()
            .w(px(400.0))
            .h(px(120.0))
            .flex_col()
            .child(
                view()
                    .test_id("status-start")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| {
                        start.notify("First status");
                    })
                    .child(prims::ink("Start status")),
            )
            .child(
                view()
                    .test_id("status-takeover")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| {
                        takeover.notify_held("Second status");
                    })
                    .child(prims::ink("Take over")),
            )
            .child(
                view()
                    .test_id("status-opacity-read")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| {
                        let samples = samples.clone();
                        read_task.set(Some(spawn(async move {
                            let _ = samples.send(opacity.value().await);
                        })));
                    })
                    .child(prims::ink("Read opacity")),
            )
            .child(status_line(state, Language::English, presence))
    }

    fn set_reduced_motion_without_settling(app: &mut Headless, reduced: bool) {
        let environment = Environment {
            window: nsh_core::Size::new(Points(400.0), Points(120.0)),
            reduce_motion: reduced,
            ..Default::default()
        };
        let (sent, received) = mpsc::channel();
        {
            let engine = app.engine().control();
            engine.set_environment(environment);
            engine.flush(move |_| {
                let _ = sent.send(());
            });
        }
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        app.catch_up();
    }

    fn status_app(samples: mpsc::Sender<f32>) -> Headless {
        let root = nsh_testing::windowed_root_with::<StatusProbe>(move || {
            let samples = samples.clone();
            StatusProbeProps {
                content: Some(Renderer::new(move |_| {
                    status_probe_content(samples.clone())
                })),
            }
        });
        let mut config = EngineConfig::new(root);
        config.clock = nsh_core::time::Clock::manual(SystemTime::now());
        let mut app = Headless::start(config).expect("start the status harness");
        app.set_viewport(nsh_core::Size::new(Points(400.0), Points(120.0)))
            .expect("set the viewport");
        app.wait_for("id:status-start")
            .expect("the status harness mounts");
        app
    }

    fn status_opacity(app: &mut Headless, samples: &mpsc::Receiver<f32>) -> f32 {
        press_and_catch_up(app, "id:status-opacity-read");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            app.catch_up();
            match samples.recv_timeout(Duration::from_millis(10)) {
                Ok(values) => return values,
                Err(mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() < deadline => {}
                Err(error) => panic!("read status opacity: {error}"),
            }
        }
    }

    #[test]
    fn a_new_status_takes_over_during_the_previous_exit() {
        let (sent, samples) = mpsc::channel();
        let mut app = status_app(sent);
        press_and_catch_up(&mut app, "id:status-start");
        assert!(app.screen().shows("First status"));
        app.next_frame(Duration::from_millis(16))
            .expect("start the status timers");

        let before_old_clear =
            motion::STATUS_HOLD_MS + motion::ENTER_MS as u64 + motion::EXIT_MS as u64 / 2;
        app.wait(Duration::from_millis(before_old_clear))
            .expect("advance halfway through the old status exit");
        assert!(app.screen().shows("First status"));
        let old_opacity = status_opacity(&mut app, &samples);
        assert!(
            old_opacity > 0.0 && old_opacity < 1.0,
            "the old status must be partway through its exit, got {old_opacity}"
        );

        press_and_catch_up(&mut app, "id:status-takeover");
        assert!(app.screen().shows("Second status"));

        app.wait(Duration::from_millis(motion::ENTER_MS as u64 + 16))
            .expect("finish the replacement's enter animation");
        let opacity = status_opacity(&mut app, &samples);
        assert!(
            (opacity - 1.0).abs() < 0.001,
            "the replacement status opacity must reach 1, got {opacity}"
        );

        app.wait(Duration::from_millis(motion::EXIT_MS as u64 + 250))
            .expect("advance past the old status clear deadline");
        assert!(
            app.screen().shows("Second status"),
            "the old status timeout must not clear its replacement"
        );
    }

    #[test]
    fn a_held_status_stays_opaque_after_the_previous_hold_expires() {
        let (sent, samples) = mpsc::channel();
        let mut app = status_app(sent);
        press_and_catch_up(&mut app, "id:status-start");
        app.wait(Duration::from_millis(motion::ENTER_MS as u64 + 16))
            .expect("advance into the first status hold");
        press_and_catch_up(&mut app, "id:status-takeover");

        app.wait(Duration::from_millis(motion::STATUS_HOLD_MS))
            .expect("cross the old hold deadline");
        app.wait(Duration::from_millis(motion::EXIT_MS as u64 + 16))
            .expect("advance past the old fade");
        let opacity = status_opacity(&mut app, &samples);
        assert!(
            app.screen().shows("Second status") && (opacity - 1.0).abs() < 0.001,
            "the held replacement must stay fully visible, got opacity {opacity}"
        );
    }

    #[test]
    fn reduced_motion_does_not_restart_a_fading_status() {
        let (sent, samples) = mpsc::channel();
        let mut app = status_app(sent);
        press_and_catch_up(&mut app, "id:status-start");
        assert!(app.screen().shows("First status"));
        app.next_frame(Duration::from_millis(16))
            .expect("start the status timers");

        let until_mid_exit =
            motion::STATUS_HOLD_MS + motion::ENTER_MS as u64 + motion::EXIT_MS as u64 / 2 - 16;
        app.wait(Duration::from_millis(until_mid_exit))
            .expect("advance halfway through the status exit");
        let before = status_opacity(&mut app, &samples);
        assert!(
            before > 0.0 && before < 1.0,
            "the status must be partway through its exit, got {before}"
        );

        app.set_environment("setReducedMotion(true)", |environment| {
            environment.reduce_motion = true;
        })
        .expect("enable reduced motion");
        app.wait(Duration::from_millis(16))
            .expect("advance the existing status exit");
        let after = status_opacity(&mut app, &samples);
        let opacity_did_not_rise = after <= before;

        app.wait(Duration::from_millis(motion::EXIT_MS as u64 / 2))
            .expect("advance to the original status clear deadline");
        let cleared_on_time = !app.screen().shows("First status");
        assert!(
            opacity_did_not_rise && cleared_on_time,
            "changing motion settings must not restart a fading status: opacity {before} -> {after} (non-rising: {opacity_did_not_rise}); cleared by the original deadline: {cleared_on_time}"
        );
    }

    #[test]
    fn reduced_motion_mid_exit_caps_a_long_remaining_fade() {
        let (sent, samples) = mpsc::channel();
        let mut app = status_app(sent);
        press_and_catch_up(&mut app, "id:status-start");
        app.next_frame(Duration::from_millis(16))
            .expect("start the status timers");
        app.wait(Duration::from_millis(
            motion::STATUS_HOLD_MS + motion::ENTER_MS as u64 - 16,
        ))
        .expect("advance to the status exit timer");
        app.wait(Duration::from_millis(16))
            .expect("cross the status exit timer");
        app.wait(Duration::from_millis(16))
            .expect("advance into the status exit");
        let before = status_opacity(&mut app, &samples);
        assert!(
            before > 0.0 && before < 1.0,
            "the status exit must be in progress, got {before}"
        );

        set_reduced_motion_without_settling(&mut app, true);
        app.wait(Duration::from_millis(110))
            .expect("finish the reduced-motion exit");
        let after = status_opacity(&mut app, &samples);
        let hidden_within_cap = !app.screen().shows("First status");
        assert!(
            after.abs() < 0.001 && hidden_within_cap,
            "reduced motion must finish the in-progress exit within 100ms: opacity {after}; cleared: {hidden_within_cap}"
        );
    }

    #[test]
    fn reduced_motion_mid_entry_snaps_the_rise_without_replaying_or_restarting_the_hold() {
        use nsh_core::{
            MountItem,
            animation::{AnimationOp, Driver},
        };

        let (sent, _) = mpsc::channel();
        let mut app = status_app(sent);
        let (sent, batches) = mpsc::channel();
        app.observe(move |_, batch| {
            let _ = sent.send(batch.items.clone());
        });
        press_and_catch_up(&mut app, "id:status-start");
        app.wait(Duration::from_millis(64))
            .expect("advance partway through the status entry");
        let entry: Vec<_> = batches.try_iter().flatten().collect();
        let entry_node = |target| {
            entry.iter().find_map(|item| match item {
                MountItem::Animation(AnimationOp::Start {
                    node,
                    driver:
                        Driver::Timing {
                            to, duration_ms, ..
                        },
                    ..
                }) if *to == target && *duration_ms == motion::ENTER_MS => Some(*node),
                _ => None,
            })
        };
        let opacity = entry_node(1.0).expect("the notice starts fading in");
        let rise = entry_node(0.0).expect("the notice starts rising");

        set_reduced_motion_without_settling(&mut app, true);
        let interrupted: Vec<_> = batches.try_iter().flatten().collect();
        let snapped = interrupted.iter().any(|item| {
            matches!(
                item,
                MountItem::Animation(AnimationOp::Set { node, value: 0.0 }) if *node == rise
            )
        });
        let opacity_ops: Vec<_> = interrupted
            .iter()
            .filter_map(|item| match item {
                MountItem::Animation(
                    op @ (AnimationOp::Start { node, .. }
                    | AnimationOp::Set { node, .. }
                    | AnimationOp::Stop { node }),
                ) if *node == opacity => Some(op),
                _ => None,
            })
            .collect();
        assert!(
            snapped
                && matches!(
                    opacity_ops.as_slice(),
                    [AnimationOp::Start {
                        driver: Driver::Timing { to: 1.0, duration_ms, .. },
                        ..
                    }] if *duration_ms > 0.0 && *duration_ms <= motion::REDUCED_CROSSFADE_MS
                ),
            "reduced motion must snap the rise and retarget the live opacity within 100ms: {opacity_ops:?}"
        );

        let exit_started = || {
            batches.try_iter().flatten().any(|item| {
                matches!(
                    item,
                    MountItem::Animation(AnimationOp::Start {
                        node,
                        driver: Driver::Timing { to: 0.0, .. },
                        ..
                    }) if node == opacity
                )
            })
        };
        app.wait(Duration::from_millis(
            motion::STATUS_HOLD_MS + motion::ENTER_MS as u64 - 65,
        ))
        .expect("advance to just before the original status exit");
        assert!(
            !exit_started(),
            "reduced motion must not start exit before the original deadline"
        );
        app.wait(Duration::from_millis(49))
            .expect("cross the original status exit deadline");
        app.catch_up();
        assert!(
            exit_started(),
            "the reduced-motion change must not postpone the original exit"
        );
        app.wait(Duration::from_millis(
            motion::REDUCED_CROSSFADE_MS as u64 + 16,
        ))
        .expect("finish the reduced-motion status exit");
        assert!(!app.screen().shows("First status"));
    }

    #[test]
    fn reduced_motion_during_the_hold_shortens_status_exit_to_an_opacity_crossfade() {
        use nsh_core::{
            MountItem,
            animation::{AnimationOp, Driver},
        };

        let (sent, _) = mpsc::channel();
        let mut app = status_app(sent);
        let (batches_sent, batches) = mpsc::channel();
        app.observe(move |_, batch| {
            let _ = batches_sent.send(batch.items.clone());
        });

        press_and_catch_up(&mut app, "id:status-start");
        app.next_frame(Duration::from_millis(16))
            .expect("start the status timers");
        let opacity_node = batches
            .try_iter()
            .flatten()
            .find_map(|item| match item {
                MountItem::Animation(AnimationOp::Start {
                    node,
                    driver: Driver::Timing { to: 1.0, .. },
                    ..
                }) => Some(node),
                _ => None,
            })
            .expect("the status entry opacity animation");
        app.wait(Duration::from_millis(motion::ENTER_MS as u64 - 16))
            .expect("finish the normal-motion entry before the hold");
        app.set_environment("setReducedMotion(true)", |environment| {
            environment.reduce_motion = true;
        })
        .expect("enable reduced motion during the hold");
        app.catch_up();
        let _ = batches.try_iter().count();

        app.wait(Duration::from_millis(motion::STATUS_HOLD_MS + 16))
            .expect("advance to the status exit");
        app.catch_up();
        let exit_animations: Vec<_> = batches
            .try_iter()
            .flatten()
            .filter_map(|item| match item {
                MountItem::Animation(AnimationOp::Start { node, driver, .. }) => {
                    let duration = match driver {
                        Driver::Timing { duration_ms, .. } => duration_ms,
                        Driver::Spring { .. } | Driver::Decay { .. } => f32::INFINITY,
                    };
                    Some((node, duration))
                }
                _ => None,
            })
            .collect();
        assert!(
            exit_animations.len() == 1
                && exit_animations[0].0 == opacity_node
                && exit_animations[0].1 <= motion::REDUCED_CROSSFADE_MS,
            "the reduced-motion exit must animate only opacity for at most 100ms: {exit_animations:?}"
        );
    }

    #[test]
    fn an_old_status_clear_does_not_remove_a_newer_notice() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            StatusClearProbe,
        >()))
        .expect("start the status-clear probe");
        app.wait_for("id:status-clear-trigger")
            .expect("the status-clear control");
        press_and_catch_up(&mut app, "id:status-clear-trigger");
        assert!(
            app.screen().shows("Second status"),
            "an old clear must not remove a newer notice, even when its text repeats"
        );
    }

    #[test]
    fn the_clock_is_hh_mm() {
        assert_eq!(clock_hhmm(0), "00:00");
        assert_eq!(clock_hhmm(14 * 3600 + 2 * 60), "14:02");
        assert_eq!(clock_hhmm(-60), "23:59");
        assert_eq!(clock_hhmm(48 * 3600 + 30 * 60), "00:30");
    }

    #[test]
    fn a_checkpoint_time_applies_the_platform_offset_once() {
        let at = UNIX_EPOCH + Duration::from_secs(14 * 3600 + 2 * 60);
        assert_eq!(
            checkpoint_time(at),
            clock_hhmm(14 * 3600 + 2 * 60 + local_offset_seconds())
        );
    }

    #[test]
    fn the_guard_names_one_two_or_more_documents() {
        let one = vec!["notes.md".to_owned()];
        let two = vec!["notes.md".to_owned(), "draft.md".to_owned()];
        let four = vec![
            "notes.md".to_owned(),
            "draft.md".to_owned(),
            "spec.md".to_owned(),
            "plan.md".to_owned(),
        ];
        assert_eq!(names_line(&[], Language::English), "");
        assert_eq!(names_line(&one, Language::English), "notes.md");
        assert_eq!(names_line(&two, Language::English), "notes.md, draft.md");
        assert_eq!(
            names_line(&four, Language::English),
            "notes.md, draft.md and 2 more"
        );
        assert_eq!(
            names_line(&four, Language::Chinese),
            "notes.md、draft.md 等 4 个文件"
        );
    }

    #[component]
    fn StatusSurfacesProbe() -> impl IntoElement {
        let state = AppState::new();
        let presence = StatusPresence::new(state.clone());
        let notify_state = state.clone();
        let editor_state = state.clone();
        let review_state = state;
        view()
            .flex_col()
            .child(prims::primary_action("probe-notify", "Notify", move || {
                notify_state.notify_undo(
                    crate::state::StatusSurface::Editor,
                    |_| "Cleared the counts",
                    crate::state::UndoNotice {
                        label: |_| "Undo clear counts",
                        reverse: std::rc::Rc::new(|| Ok(())),
                        commit: std::rc::Rc::new(|| {}),
                    },
                );
            }))
            .child(view().test_id("probe-editor").child(status_line_at(
                editor_state,
                Language::English,
                presence,
                crate::state::StatusSurface::Editor,
            )))
            .child(view().test_id("probe-review").child(status_line_at(
                review_state,
                Language::English,
                presence,
                crate::state::StatusSurface::Review,
            )))
    }

    #[test]
    fn an_undo_renders_on_only_the_routed_surface() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            StatusSurfacesProbe,
        >()))
        .expect("start the probe");
        app.wait_for("id:probe-notify").expect("the probe");
        app.press("id:probe-notify").expect("offer the Undo");
        app.wait_for("id:probe-editor >> id:status-undo")
            .expect("the routed line carries the Undo");
        assert_eq!(
            app.screen()
                .count("id:status-undo")
                .expect("valid status-undo selector"),
            1,
            "the Undo appeared on both status lines"
        );
        assert!(
            !app.screen()
                .matches("id:probe-review >> id:status-undo")
                .expect("valid selector"),
            "the un-routed line carried the Undo"
        );
    }

    #[component]
    fn ConflictBannerProbe() -> impl IntoElement {
        let state = AppState::new();
        let open_state = state.clone();
        let missing_state = state.clone();
        let conflict_state = state.clone();
        let banner_state = state.clone();
        let tabs = state.tabs;
        view()
            .w(px(1_200.0))
            .h(px(800.0))
            .flex_col()
            .child(prims::primary_action(
                "probe-open-plan",
                "Open",
                move || {
                    open_state.open_file(probe_file("conflict-banner", "plan.md", || {
                        "# Plan\n".to_owned()
                    }));
                },
            ))
            .child(
                view()
                    .test_id("probe-mark-missing")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| {
                        if let Some(tab) = missing_state.active_tab() {
                            tab.disk_missing.set(true);
                        }
                    })
                    .child(prims::ink("Missing")),
            )
            .child(
                view()
                    .test_id("probe-mark-conflict")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| {
                        if let Some(tab) = conflict_state.active_tab() {
                            tab.conflict.set(true);
                        }
                    })
                    .child(prims::ink("Conflict")),
            )
            .child(text(move || format!("tabs:{}", tabs.get().len())))
            .child(when(
                move || has_conflict(&banner_state),
                move || conflict_banner(state.clone(), Language::English, |_| {}),
            ))
    }

    fn banner_actions(app: &Headless) -> Vec<&'static str> {
        [
            "conflict-compare",
            "conflict-keep-mine",
            "conflict-use-disk",
            "conflict-save-as",
            "conflict-close",
        ]
        .into_iter()
        .filter(|id| {
            app.screen()
                .count(&format!("id:{id}"))
                .expect("the action selector parses")
                > 0
        })
        .collect()
    }

    #[test]
    fn a_deleted_file_banner_offers_no_disk_version_actions() {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ConflictBannerProbe>());
        config.viewport = nsh_core::Size::new(Points(1_200.0), Points(800.0));
        let mut app = Headless::start(config).expect("start the conflict-banner probe");
        app.wait_for("id:probe-open-plan").expect("the probe");
        press_and_catch_up(&mut app, "id:probe-open-plan");
        app.wait_for("text:tabs:1").expect("the opened tab");

        // A file that is still there and differs: the full comparison set.
        press_and_catch_up(&mut app, "id:probe-mark-conflict");
        app.wait_for("id:conflict-banner")
            .expect("the changed-on-disk banner");
        assert_eq!(
            banner_actions(&app),
            [
                "conflict-compare",
                "conflict-keep-mine",
                "conflict-use-disk",
                "conflict-save-as"
            ],
            "a changed file keeps Compare and Use disk version"
        );

        // The file is gone: no disk version is left to compare with or take.
        press_and_catch_up(&mut app, "id:probe-mark-missing");
        app.wait_for("text:Moved or deleted on disk")
            .expect("the deleted-file label");
        assert_eq!(
            banner_actions(&app),
            ["conflict-keep-mine", "conflict-save-as", "conflict-close"],
            "a deleted file offers Save As, Keep mine and Close only"
        );
    }
}
