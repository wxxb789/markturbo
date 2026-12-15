//! Appearance, translation target, companion CJK font, and local usage sections.

use mt_core::{
    companion_font,
    settings::{Language, SettingsData, ThemePreference},
};
use nsh_core::{Color, prelude::*};

use crate::{
    companion::{Companion, CompanionAction, CompanionFailure, CompanionStatus},
    i18n::{self, Key},
    state::AppState,
    ui::{
        prims,
        tokens::{self, HAIRLINE, MEASURE_WIDE, SPACE_1, SPACE_2, SPACE_3},
    },
};

use super::{
    choice_row,
    copy::{S, s},
    field_row, section,
};

pub(super) fn translation_section(state: AppState, language: Language) -> impl IntoElement {
    let change_state = state.clone();
    let blur_state = state.clone();
    let choice_state = state.clone();
    let clear_state = state.clone();
    let snapshot = state.settings.get();
    section(
        i18n::t(language, Key::Translation),
        view()
            .test_id("settings-translation")
            .flex_col()
            .gap(px(SPACE_3))
            .child(field_row(
                i18n::t(language, Key::TargetLanguage),
                view().pb(px(SPACE_1 - HAIRLINE)).child(prims::text_field(
                    "settings-target-language",
                    i18n::t(language, Key::TargetLanguage),
                    snapshot.translate_to.clone(),
                    s(S::TargetLanguagePlaceholder, language),
                    move |value: &str| {
                        change_state
                            .settings
                            .update(|settings| settings.translate_to = value.to_owned());
                    },
                    move || {
                        blur_state.save_settings_quietly();
                    },
                )),
                prims::faint(s(S::TargetLanguageHint, language)),
            ))
            .child(
                view()
                    .test_id("settings-translation-cache")
                    .flex_col()
                    .gap(px(SPACE_2))
                    .child(prims::rest(i18n::t(language, Key::TranslationCache)))
                    .child(choice_row(
                        "settings-translation-cache-toggle",
                        "",
                        &[
                            (
                                "settings-translation-cache-on",
                                i18n::t(language, Key::UsageOn),
                                true,
                            ),
                            (
                                "settings-translation-cache-off",
                                i18n::t(language, Key::UsageOff),
                                false,
                            ),
                        ],
                        |settings: &SettingsData| settings.translation_cache_enabled,
                        choice_state,
                        |state, value| state.set_translation_cache_enabled(value),
                    ))
                    .child(prims::faint(i18n::t(language, Key::TranslationCacheHint)))
                    .child(prims::quiet_action(
                        "settings-translation-cache-clear",
                        i18n::t(language, Key::ClearTranslationCache),
                        move || {
                            clear_state.clear_translation_cache();
                        },
                    )),
            ),
    )
}

pub(super) fn theme_row(state: AppState, language: Language) -> impl IntoElement {
    let mut row = view()
        .test_id("settings-theme")
        .flex_row()
        .items_center()
        .gap(px(SPACE_3))
        .child(prims::rest(i18n::t(language, Key::Theme)));
    for (id, name, choice) in [
        (
            "settings-theme-system",
            i18n::t(language, Key::System),
            ThemePreference::System,
        ),
        (
            "settings-theme-light",
            i18n::t(language, Key::Light),
            ThemePreference::Light,
        ),
        (
            "settings-theme-dark",
            i18n::t(language, Key::Dark),
            ThemePreference::Dark,
        ),
    ] {
        let read_state = state.clone();
        let press_state = state.clone();
        row = row.child(
            view()
                .flex_row()
                .items_center()
                .gap(px(SPACE_2))
                .child(swatch(choice))
                .child(prims::action(
                    id,
                    name,
                    prims::ActionTone::Quiet,
                    prims::ActionOptions {
                        chosen: Some(
                            (move || read_state.settings.get().theme == choice).into_reactive(),
                        ),
                        line_height: Some(prims::UI_TEXT_BOX_H),
                        ..Default::default()
                    },
                    move || {
                        if press_state.settings.get().theme != choice {
                            press_state.set_theme(choice);
                        }
                    },
                )),
        );
    }
    row
}

fn swatch(theme: ThemePreference) -> impl IntoElement {
    let mut row = view().accessible(false).flex_row();
    match theme {
        ThemePreference::System => row = row.child(swatch_plate(false)).child(swatch_plate(true)),
        ThemePreference::Light => row = row.child(swatch_plate(false)),
        ThemePreference::Dark => row = row.child(swatch_plate(true)),
    }
    row
}

fn swatch_plate(dark: bool) -> impl IntoElement {
    let palette = if dark { tokens::DARK } else { tokens::LIGHT };
    view()
        .h(px(16.0))
        .w(px(20.0))
        .bg(palette.room)
        .border(px(HAIRLINE))
        .border_color(palette.hairline)
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .child(ink_bar(palette.ink))
        .child(ink_bar(palette.ink_rest))
        .child(ink_bar(palette.ink_faint))
}

fn ink_bar(color: Color) -> impl IntoElement {
    view().w(px(2.0)).h(px(8.0)).bg(color)
}

pub(crate) fn cjk_font_section(companion: Companion, language: Language) -> impl IntoElement {
    let status = companion.status;
    let total = companion.size();
    let offers = |action| {
        let companion = companion.clone();
        move || companion.offers(action)
    };
    let disclosure = companion.clone();
    let (download, retry, cancel, remove) = (
        companion.clone(),
        companion.clone(),
        companion.clone(),
        companion.clone(),
    );
    section(
        s(S::ChineseFont, language),
        view()
            .test_id("settings-cjk-font")
            .flex_col()
            .gap(px(SPACE_3))
            .child(
                view()
                    .test_id("settings-cjk-font-status")
                    .child(prims::ink(move || {
                        cjk_font_status_text(status.get(), total, language)
                    })),
            )
            .child(when(
                move || {
                    // Keep disclosure mounted while downloading so the action row
                    // does not jump under the pointer that started it.
                    matches!(
                        disclosure.action(),
                        Some(CompanionAction::Download | CompanionAction::Retry)
                    ) || matches!(
                        status.get(),
                        CompanionStatus::Downloading(_) | CompanionStatus::Applying
                    )
                },
                move || {
                    view()
                        .test_id("settings-cjk-font-disclosure")
                        .max_w(px(MEASURE_WIDE))
                        .child(prims::faint(cjk_font_disclosure(language)))
                        .into_element()
                },
            ))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(SPACE_3))
                    .child(when(offers(CompanionAction::Download), move || {
                        let companion = download.clone();
                        prims::primary_action(
                            "settings-cjk-font-download",
                            s(S::DownloadAndApply, language),
                            move || companion.download(),
                        )
                        .into_element()
                    }))
                    .child(when(offers(CompanionAction::Retry), move || {
                        let companion = retry.clone();
                        prims::primary_action(
                            "settings-cjk-font-retry",
                            s(S::Retry, language),
                            move || companion.download(),
                        )
                        .into_element()
                    }))
                    .child(when(offers(CompanionAction::Cancel), move || {
                        let companion = cancel.clone();
                        prims::quiet_action(
                            "settings-cjk-font-cancel",
                            i18n::t(language, Key::Cancel),
                            move || companion.cancel(),
                        )
                        .into_element()
                    }))
                    .child(when(offers(CompanionAction::Remove), move || {
                        let companion = remove.clone();
                        prims::quiet_action(
                            "settings-cjk-font-remove",
                            s(S::Remove, language),
                            move || companion.remove(),
                        )
                        .into_element()
                    })),
            ),
    )
}

fn cjk_font_status_text(status: CompanionStatus, total: u64, language: Language) -> SharedString {
    let key = match status {
        CompanionStatus::Downloading(received) => {
            let megabytes = |bytes: u64| bytes as f64 / 1_000_000.0;
            return format!(
                "{} {:.1} / {:.1} MB",
                s(S::FontDownloading, language),
                megabytes(received),
                megabytes(total)
            )
            .into();
        }
        CompanionStatus::Applying => S::FontApplying,
        CompanionStatus::Absent => S::FontAbsent,
        CompanionStatus::Installed => S::FontInstalled,
        CompanionStatus::Removing => S::FontRemoving,
        CompanionStatus::Removed => S::FontRemoved,
        CompanionStatus::Failed(CompanionFailure::Network) => S::FontFailedNetwork,
        CompanionStatus::Failed(CompanionFailure::Verification) => S::FontFailedVerification,
        CompanionStatus::Failed(CompanionFailure::Disk) => S::FontFailedDisk,
        CompanionStatus::Failed(CompanionFailure::Registration) => S::FontFailedRegistration,
        CompanionStatus::Failed(CompanionFailure::Removal) => S::FontFailedRemoval,
    };
    s(key, language).into()
}

fn cjk_font_disclosure(language: Language) -> SharedString {
    let megabytes = companion_font::SIZE as f64 / 1_000_000.0;
    let (host, license) = (companion_font::HOST, companion_font::LICENSE);
    match language {
        Language::English => format!(
            "Source Han Sans CN by Adobe pairs Chinese text with the app's own type. \
             Downloading it fetches about {megabytes:.1} MB from {host} ({license}) once, \
             and keeps it in MarkTurbo's own data folder; nothing is installed for the \
             rest of the system. No document content is sent."
        ),
        Language::Chinese => format!(
            "Adobe 思源黑体 CN 让中文与应用自带字体更协调。下载时会从 {host} 获取约 \
             {megabytes:.1} MB（{license}），仅保存在 MarkTurbo 自己的数据目录中，\
             不会安装到系统。不会发送任何文档内容。"
        ),
    }
    .into()
}

pub(super) fn usage_section(state: AppState, language: Language) -> impl IntoElement {
    let counts = state.usage_counts;
    let inspection_state = state.clone();
    let inspect_state = state.clone();
    let export_state = state.clone();
    let clear_state = state.clone();
    view()
        .test_id("usage-counters")
        .flex_col()
        .gap(px(SPACE_3))
        .child(
            view()
                .max_w(px(MEASURE_WIDE))
                .child(prims::faint(i18n::t(language, Key::UsageDisclosure))),
        )
        .child(choice_row(
            "usage-toggle",
            i18n::t(language, Key::UsageCounters),
            &[
                ("usage-off", i18n::t(language, Key::UsageOff), false),
                ("usage-on", i18n::t(language, Key::UsageOn), true),
            ],
            |settings: &SettingsData| settings.usage_metrics_enabled,
            state.clone(),
            |state, enabled| state.set_usage_enabled(enabled),
        ))
        .child(view().test_id("usage-summary").child(prims::ink(move || {
            SharedString::from(i18n::usage_summary(language, &counts.get()))
        })))
        .child(
            view()
                .test_id("usage-retention")
                .child(prims::faint(i18n::t(language, Key::UsageRetention))),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(SPACE_3))
                .child(prims::action(
                    "usage-inspect",
                    move || {
                        if inspection_state.usage_inspection_open.get() {
                            SharedString::from(i18n::t(language, Key::UsageHideDetails))
                        } else {
                            SharedString::from(i18n::t(language, Key::UsageInspect))
                        }
                    },
                    prims::ActionTone::Quiet,
                    prims::ActionOptions::default(),
                    move || inspect_state.inspect_usage(),
                ))
                .child(prims::quiet_action(
                    "usage-export",
                    i18n::t(language, Key::UsageExport),
                    move || export_state.export_usage(),
                ))
                .child(prims::danger_action(
                    "usage-clear",
                    i18n::t(language, Key::UsageClear),
                    move || clear_state.clear_usage(),
                )),
        )
        .child(when(
            move || inspection_state.usage_inspection_open.get(),
            move || {
                view()
                    .test_id("usage-details")
                    .flex_col()
                    .child(each(
                        move || {
                            i18n::usage_details(language, &counts.get())
                                .lines()
                                .map(str::to_owned)
                                .collect::<Vec<String>>()
                        },
                        |line: &String| line.clone(),
                        |line: ReadSignal<String>, _| {
                            prims::rest(move || SharedString::from(line.get()))
                        },
                    ))
                    .into_element()
            },
        ))
}
