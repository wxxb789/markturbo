//! Destructive close, quit, reload, and overwrite confirmation card in the
//! shell's overlay layer.

use std::cell::RefCell;

use mt_core::settings::Language;
use nsh_core::{
    element::{KeyOptions, on_key_with},
    keymap::When,
    prelude::*,
};

use super::{S, s};
use crate::{
    state::{AppState, GuardChoice, GuardKind, GuardRequest, Tab},
    ui::{
        prims, room,
        tokens::{self, HAIRLINE, SPACE_2, SPACE_4, SPACE_5},
    },
};

/// The guard card's width: the consent card's widest, so its three controls
/// ([`tokens::CONSENT_BUTTON_W`] × 3 and the gaps) sit on one row inside the
/// padding.
const GUARD_CARD_W: f32 = tokens::CONSENT_CARD_MAX_W;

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
pub(super) fn names_line(names: &[String], language: Language) -> String {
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

/// One control of the guard card: 164×36, square and flat, never warm — a
/// local action is lit by ambient light only. `danger` is the destructive
/// control's ink, and `selected` draws the designed ring on the control the
/// keyboard is on. The frame itself belongs to [`prims::action`].
fn card_action(
    test_id: &str,
    label: &'static str,
    danger: bool,
    selected: impl IntoReactive<bool> + 'static,
    disabled: impl IntoReactive<bool> + 'static,
    reference: Option<&ElementRef>,
    on_press: impl Fn() + 'static,
) -> impl Interactive + ParentElement {
    prims::action(
        test_id,
        SharedString::from(label),
        if danger {
            prims::ActionTone::Danger
        } else {
            prims::ActionTone::Full
        },
        prims::ActionOptions {
            disabled: Some(disabled.into_reactive()),
            reference: reference.cloned(),
            framed: true,
            ring: Some(selected.into_reactive()),
            ..Default::default()
        },
        on_press,
    )
}
