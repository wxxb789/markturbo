//! Title menu popover: animated presence, scrim, snapshot retention during exit,
//! and menu rows.

use std::{cell::Cell, time::Duration};

use mt_core::settings::Language;
use nsh_core::{AccessibilityState, Checked, Color, element::AnimatedValue, prelude::*};

use crate::{
    app_paths,
    i18n::{self, Key},
    keys::shortcut,
    state::{AppState, flow_copy},
    ui::{
        motion, prims, shell,
        tokens::{self, HAIRLINE, SPACE_2, SPACE_3, TITLE_ROW_H, TYPE_UI, TYPE_UI_LINE},
        welcome,
    },
};

use super::row_action;

/// Menu panel width so every row and its shortcut stay on one line.
pub(super) const MENU_W: f32 = 240.0;

#[derive(Clone, Copy)]
pub(super) struct MenuMotion {
    open: Signal<bool>,
    visible: Signal<bool>,
    opacity: AnimatedValue,
    scale: AnimatedValue,
}

impl MenuMotion {
    pub(super) fn new(open: Signal<bool>) -> Self {
        let visible = signal(false);
        let opacity = animated_value(0.0);
        let reduced = motion::reduced_motion();
        let scale = animated_value(if reduced { 1.0 } else { motion::MENU_SCALE });
        let hide_task = Cell::new(None::<Spawned<()>>);
        let timer_owner = Owner::current();
        let previous = Cell::new(false);
        let previous_reduced = Cell::new(reduced);

        effect(move || {
            let cancel_hide = || {
                if let Some(hide) = hide_task.take() {
                    hide.cancel();
                }
            };
            let schedule_hide = |duration: f32| {
                cancel_hide();
                hide_task.set(Some(timer_owner.run(|| {
                    set_timeout(Duration::from_millis(duration as u64), move || {
                        visible.set(false);
                    })
                })));
            };
            let is_open = open.get();
            let reduced = motion::reduced_motion();
            let open_changed = previous.replace(is_open) != is_open;
            let motion_changed = previous_reduced.replace(reduced) != reduced;
            if !open_changed {
                if motion_changed && reduced {
                    opacity.timing(
                        if is_open { 1.0 } else { 0.0 },
                        motion::REDUCED_CROSSFADE_MS,
                        motion::EASE_OUT,
                    );
                    scale.stop();
                    scale.set(1.0);
                    if !is_open && visible.get_untracked() {
                        schedule_hide(motion::REDUCED_CROSSFADE_MS);
                    }
                }
                return;
            }

            if is_open {
                cancel_hide();
                let was_visible = visible.get_untracked();
                visible.set(true);
                opacity.timing(
                    1.0,
                    if reduced {
                        motion::REDUCED_CROSSFADE_MS
                    } else {
                        motion::MENU_ENTER_MS
                    },
                    motion::EASE_OUT,
                );
                if reduced {
                    scale.set(1.0);
                } else {
                    if !was_visible {
                        scale.set(motion::MENU_SCALE);
                    }
                    scale.timing(1.0, motion::MENU_ENTER_MS, motion::EASE_OUT);
                }
            } else {
                let duration = if reduced {
                    motion::REDUCED_CROSSFADE_MS
                } else {
                    motion::MENU_EXIT_MS
                };
                opacity.timing(0.0, duration, motion::EASE_OUT);
                scale.stop();
                if reduced {
                    scale.set(1.0);
                }
                schedule_hide(duration);
            }
        });

        Self {
            open,
            visible,
            opacity,
            scale,
        }
    }

    pub(super) fn is_open(self) -> bool {
        self.open.get()
    }

    pub(super) fn is_visible(self) -> bool {
        self.visible.get()
    }

    pub(super) fn toggle(self) {
        self.open.update(|open| *open = !*open);
    }

    pub(super) fn close(self) {
        self.open.set(false);
    }

    #[cfg(test)]
    pub(super) async fn sample_values(self) -> (f32, f32) {
        (self.opacity.value().await, self.scale.value().await)
    }
}

pub(super) fn menu_anchor(
    state: AppState,
    language: Language,
    menu: MenuMotion,
) -> impl IntoElement {
    let panel_state = state;
    view()
        .test_id("title-menu-anchor")
        .relative()
        .child(
            row_action(
                "title-settings",
                i18n::t(language, Key::Settings),
                false,
                || true,
                move || {
                    menu.toggle();
                },
            )
            .accessibility_state(move || AccessibilityState {
                expanded: Some(menu.is_open()),
                has_popup: true,
                ..AccessibilityState::default()
            }),
        )
        .child(when(
            // Keep panel rows and focus handles alive across an enter/exit reversal.
            move || menu.is_visible(),
            move || menu_panel(panel_state.clone(), language, menu).into_element(),
        ))
}

/// Backdrop click-catcher mounted as the title row's first child so title-row
/// controls stay pressable above it while pointer clicks elsewhere dismiss.
pub(super) fn menu_scrim(state: AppState, menu: MenuMotion) -> impl IntoElement {
    view()
        .test_id("title-menu-scrim")
        .focusable(false)
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .w(move || px(shell::client_width_now()))
        .h(move || px(window().height.0))
        .pointer_events(move || {
            if menu.is_open() {
                PointerEvents::Auto
            } else {
                PointerEvents::None
            }
        })
        .on_press(move || state.close_title_menu())
}

fn menu_panel(state: AppState, language: Language, menu: MenuMotion) -> impl IntoElement {
    let document_rows = signal(state.active.get_untracked().is_some());
    let has_root = signal(state.root.with_untracked(Option::is_some));
    let web = signal(untracked(|| {
        state.active_tab().is_some_and(|tab| tab.web_compat())
    }));
    let document_state = state.clone();
    // Freeze the menu's workspace/document/web snapshot while fading out so
    // closing via an action or concurrent folder scan does not mutate rows mid-exit.
    effect(move || {
        if menu.is_open() {
            document_rows.set(document_state.active.get().is_some());
            has_root.set(document_state.root.with(Option::is_some));
            web.set(
                document_state
                    .active_tab()
                    .is_some_and(|tab| tab.web_compat()),
            );
        }
    });
    let document = move || document_rows.get();
    let has_context_group = move || has_root.get() || document_rows.get();
    menu_panel_frame(menu, "title-menu")
        .child({
            let open_state = state.clone();
            let first = element_ref();
            effect(move || {
                if menu.is_open() {
                    first.focus();
                }
            });
            menu_row(
                menu,
                "title-menu-open-folder",
                s(S::OpenFolder, language),
                Some(shortcut(false, "O")),
                || true,
                move || {
                    menu.close();
                    welcome::choose_folder(open_state.clone());
                },
            )
            .element_ref(&first)
        })
        .child(menu_item(
            &state,
            menu,
            "title-menu-new-file",
            s(S::NewFile, language),
            Some(shortcut(false, "N")),
            AppState::new_document,
        ))
        .child(menu_item(
            &state,
            menu,
            "title-menu-paste",
            s(S::PasteAsNew, language),
            None,
            AppState::new_from_clipboard,
        ))
        .child(when(app_paths::bundled_sample_available, {
            let sample_state = state.clone();
            move || {
                menu_item(
                    &sample_state,
                    menu,
                    "title-menu-open-sample",
                    s(S::OpenSample, language),
                    None,
                    AppState::open_bundled_sample,
                )
                .into_element()
            }
        }))
        .child(menu_divider())
        .child(when(document, {
            let state = state.clone();
            move || document_menu_group(state.clone(), language, menu, web)
        }))
        .child(when(has_context_group, {
            let context_state = state.clone();
            move || {
                menu_item(
                    &context_state,
                    menu,
                    "title-menu-context",
                    s(S::Context, language),
                    None,
                    AppState::toggle_context,
                )
                .into_element()
            }
        }))
        .child(when(has_context_group, menu_divider))
        .child(menu_item(
            &state,
            menu,
            "title-menu-settings",
            i18n::t(language, Key::Settings),
            None,
            AppState::open_settings,
        ))
        .child(menu_item(
            &state,
            menu,
            "title-menu-quit",
            i18n::t(language, Key::Quit),
            None,
            AppState::request_quit,
        ))
}

fn document_menu_group(
    state: AppState,
    language: Language,
    menu: MenuMotion,
    web: Signal<bool>,
) -> impl IntoElement {
    view()
        .child(menu_item(
            &state,
            menu,
            "title-menu-save",
            i18n::t(language, Key::Save),
            Some(shortcut(false, "S")),
            AppState::save_active,
        ))
        .child(menu_item(
            &state,
            menu,
            "title-menu-save-as",
            s(S::SaveAs, language),
            Some(shortcut(true, "S")),
            AppState::save_as_active,
        ))
        .child(web_row(&state, language, menu, web))
        .child(menu_item(
            &state,
            menu,
            "title-menu-fullscreen",
            s(S::FullscreenReading, language),
            Some(shortcut(true, "R")),
            AppState::toggle_fullscreen_reading,
        ))
        .child({
            let translate_state = state.clone();
            let translate_enabled = state.clone();
            menu_row(
                menu,
                "title-menu-translate",
                i18n::t(language, Key::Translate),
                None,
                move || !translate_enabled.translation_busy(),
                move || {
                    menu.close();
                    translate_state.translate_active();
                },
            )
            .into_element()
        })
        .child({
            let enabled_state = state.clone();
            let waiting_state = state.clone();
            let review_state = state.clone();
            menu_row(
                menu,
                "title-menu-review-selection",
                s(S::ReviewSelection, language),
                None,
                move || !enabled_state.review_busy_elsewhere(),
                move || {
                    menu.close();
                    review_state.start_review_selection();
                },
            )
            .optional_accessibility_description(move || {
                waiting_state.review_busy_elsewhere().then(|| {
                    SharedString::from(flow_copy::S::ReviewWaitingElsewhere.text(language))
                })
            })
            .into_element()
        })
        .child({
            let hint_state = state.clone();
            when(
                move || hint_state.review_busy_elsewhere(),
                move || {
                    view()
                        .test_id("title-menu-review-wait")
                        .w_full()
                        .px(px(SPACE_3))
                        .pb(px(SPACE_2))
                        .child(prims::faint(move || {
                            flow_copy::S::ReviewWaitingElsewhere.text(language)
                        }))
                },
            )
        })
}

fn menu_divider() -> impl IntoElement {
    view()
        .test_id("title-menu-divider")
        .px(px(SPACE_3))
        .py(px(SPACE_2))
        .child(prims::hairline())
}

pub(super) fn menu_panel_frame(menu: MenuMotion, test_id: &str) -> View {
    view()
        .test_id(test_id)
        .absolute()
        .top(px(TITLE_ROW_H))
        .right(px(0.0))
        .w(px(MENU_W))
        .flex_col()
        .py(px(SPACE_2))
        .bg(move || tokens::palette().room)
        .border(px(HAIRLINE))
        .border_color(move || tokens::palette().hairline)
        .origin_top_right()
        .bind_opacity(&menu.opacity)
        .bind_scale(&menu.scale)
        .pointer_events(move || {
            if menu.is_open() {
                PointerEvents::Auto
            } else {
                PointerEvents::None
            }
        })
        .focusable(false)
}

fn menu_item(
    state: &AppState,
    menu: MenuMotion,
    test_id: &'static str,
    label: &'static str,
    hint: Option<SharedString>,
    run: fn(&AppState),
) -> impl IntoElement {
    let state = state.clone();
    menu_row(
        menu,
        test_id,
        label,
        hint,
        || true,
        move || {
            menu.close();
            run(&state);
        },
    )
}

fn web_row(state: &AppState, language: Language, menu: MenuMotion, web: Signal<bool>) -> View {
    let state = state.clone();
    menu_row(
        menu,
        "title-menu-web",
        s(S::WebPreview, language),
        None,
        || true,
        move || {
            menu.close();
            state.set_web_compat(!web.get_untracked());
            state.focus_editor();
        },
    )
    .role(AccessibilityRole::Switch)
    .accessibility_state(move || AccessibilityState {
        checked: Some(if web.get() {
            Checked::True
        } else {
            Checked::False
        }),
        ..AccessibilityState::default()
    })
    .child(
        prims::faint(move || s(if web.get() { S::On } else { S::Off }, language)).flex_shrink_0(),
    )
}

fn menu_row(
    menu: MenuMotion,
    test_id: &'static str,
    label: &'static str,
    hint: Option<SharedString>,
    enabled: impl Fn() -> bool + Clone + 'static,
    on_press: impl Fn() + 'static,
) -> View {
    let duration = prims::press_color_duration();
    let label_opacity = enabled.clone();
    prims::press_feedback_with_duration(
        view()
            .test_id(test_id)
            .w_full()
            .role(AccessibilityRole::Button)
            .optional_label(Some(SharedString::from(label)))
            .window_drag(false)
            .cursor_pointer()
            .bg(Color::TRANSPARENT)
            .flex_row()
            .items_center()
            .gap(px(SPACE_3))
            .px(px(SPACE_3))
            .py(px(SPACE_2))
            .group()
            .disabled(move || !menu.is_open() || !enabled())
            .focusable(move || menu.is_open())
            .on_press(on_press),
        duration,
    )
    .child(motion::ease_out(
        text(label)
            .font_family(tokens::FONT_UI)
            .text_size(px(TYPE_UI))
            .line_height(px(TYPE_UI_LINE))
            .text_color(move || {
                if label_opacity() {
                    tokens::palette().ink_rest
                } else {
                    tokens::with_alpha(tokens::palette().ink_rest, 0.45)
                }
            })
            .flex_1()
            .min_w(px(0.0))
            .truncate()
            .transition_colors()
            .duration(move || duration.get())
            .group_hover(|s| s.text_color(|| tokens::palette().ink).underline())
            .group_focus_visible(|s| s.text_color(|| tokens::palette().ink).underline()),
    ))
    .children(hint.map(|hint| {
        text(hint)
            .font_family(tokens::FONT_UI)
            .text_size(px(TYPE_UI))
            .line_height(px(TYPE_UI_LINE))
            .text_color(|| tokens::palette().ink_caption)
            .flex_shrink_0()
            .into_element()
    }))
}

#[derive(Clone, Copy)]
enum S {
    OpenFolder,
    NewFile,
    PasteAsNew,
    OpenSample,
    SaveAs,
    WebPreview,
    On,
    Off,
    Context,
    ReviewSelection,
    FullscreenReading,
}

fn s(key: S, language: Language) -> &'static str {
    match language {
        Language::English => match key {
            S::OpenFolder => "Open folder\u{2026}",
            S::NewFile => "New file",
            S::PasteAsNew => "Paste as new document",
            S::OpenSample => "Open sample",
            S::SaveAs => "Save As\u{2026}",
            S::WebPreview => "Compatibility preview",
            S::On => "On",
            S::Off => "Off",
            S::Context => "Context",
            S::ReviewSelection => "Review selection",
            S::FullscreenReading => "Full-screen reading",
        },
        Language::Chinese => match key {
            S::OpenFolder => "打开文件夹\u{2026}",
            S::NewFile => "新建文件",
            S::PasteAsNew => "粘贴为新文档",
            S::OpenSample => "打开示例",
            S::SaveAs => "另存为\u{2026}",
            S::WebPreview => "兼容预览",
            S::On => "开启",
            S::Off => "关闭",
            S::Context => "上下文",
            S::ReviewSelection => "审查选区",
            S::FullscreenReading => "全屏阅读",
        },
    }
}
