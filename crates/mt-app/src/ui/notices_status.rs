//! The status line, its undo and the surfaces it watches.

use super::*;

/// A name two listed tabs share carries its parent folder (`drafts/plan.md`,
/// `archive/plan.md`).
pub(super) fn documents_line(state: &AppState, tab: Option<u64>, language: Language) -> String {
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

/// How far the narrow field's overlay eats into the column's content: a
/// banner inside the covered strip would sit under a preview and take no
/// press. Zero while the field is in the row or absent.
pub(super) fn field_overlay_inset(state: &AppState) -> f32 {
    let width = shell::client_width_now();
    let layout = tokens::Layout::of(width);
    if !layout.field_overlays() || !shell::field_overlays_source(state) {
        return 0.0;
    }
    let sidebar = shell::sidebar_width_now();
    let content_right = sidebar + tokens::COLUMN_GAP + layout.measure();
    (content_right - layout.field_left_at(width, sidebar)).max(0.0)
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
pub(super) fn card_action(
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

// ─── status line ──────────────────────────────────────────────────────────

pub(super) fn clear_status_if_current(state: &AppState, generation: crate::state::Ticket) {
    if state.status_generation.accepts(generation) {
        state.clear_status();
    }
}

/// Create under the app owner so its motion and timer survive workspace remounts.
#[derive(Clone, Copy)]
pub(crate) struct StatusPresence {
    pub(super) opacity: AnimatedValue,
    pub(super) rise: AnimatedValue,
}

impl StatusPresence {
    pub(crate) fn new(state: AppState) -> Self {
        let presence = Self {
            opacity: animated_value(0.0),
            rise: animated_value(motion::CARD_RISE_PX),
        };
        observe_status(state, presence);
        presence
    }
}

pub(crate) fn status_line(
    state: AppState,
    language: Language,
    presence: StatusPresence,
) -> impl IntoElement {
    status_line_at(
        state,
        language,
        presence,
        crate::state::StatusSurface::Editor,
    )
}

pub(crate) fn status_line_at(
    state: AppState,
    language: Language,
    presence: StatusPresence,
    surface: crate::state::StatusSurface,
) -> impl IntoElement {
    let error = state.status_error;
    let message = state.status;
    let owner = state.status_surface;
    let undo_state = state;
    let undo_message = message;
    let line = view()
        .w_full()
        .h(px(tokens::TYPE_UI_LINE))
        .bind_opacity(&presence.opacity);
    let line = if reduced_motion() {
        line
    } else {
        line.bind_translate_y(&presence.rise)
    };
    view().test_id("status").w_full().pt(px(SPACE_3)).child(
        line.flex_row()
            .justify_end()
            .items_center()
            .gap(px(SPACE_2))
            .child(
                text(move || {
                    if owner.get() != surface {
                        return SharedString::default();
                    }
                    message.get().text_in(language)
                })
                .font_family(tokens::FONT_UI)
                .text_size(px(tokens::TYPE_UI))
                .line_height(px(tokens::TYPE_UI_LINE))
                .number_of_lines(1)
                // A long notice ellipsizes instead of pushing its Undo off
                // the line: the action must stay reachable.
                .flex_1()
                .min_w(px(0.0))
                .text_overflow(EllipsizeMode::Tail)
                .text_color(move || {
                    if error.get() {
                        tokens::palette().danger
                    } else {
                        tokens::palette().ink_rest
                    }
                })
                .child(tokens::mono_count(text(move || {
                    if owner.get() == surface {
                        message.get().count.clone().unwrap_or_default()
                    } else {
                        SharedString::default()
                    }
                }))),
            )
            .child(when(
                move || owner.get() == surface && undo_message.get().action.is_some(),
                move || status_undo(undo_state.clone(), language, surface),
            )),
    )
}

fn status_undo(
    state: AppState,
    language: Language,
    surface: crate::state::StatusSurface,
) -> impl IntoElement {
    let duration = prims::press_color_duration();
    let label_state = state.clone();
    let press_state = state;
    view()
        .flex_row()
        .items_center()
        .gap(px(SPACE_2))
        .max_w(move || px(undo_max_width(surface)))
        .child(prims::faint("\u{00b7}"))
        .child(
            prims::press_feedback_with_duration(
                view()
                    .test_id("status-undo")
                    .role(AccessibilityRole::Button)
                    .optional_label({
                        let label_state = label_state.clone();
                        move || {
                            label_state
                                .status
                                .get()
                                .action
                                .map(|action| SharedString::from((action.label)(language)))
                        }
                    })
                    .window_drag(false)
                    .cursor_pointer()
                    .bg(Color::TRANSPARENT)
                    .group()
                    .flex_shrink(1.0)
                    .on_press(move |_: &PressEvent| press_state.undo_last()),
                duration,
            )
            .child(motion::ease_out(
                text(move || {
                    label_state
                        .status
                        .get()
                        .action
                        .map(|action| SharedString::from((action.label)(language)))
                        .unwrap_or_default()
                })
                .test_id("status-action")
                .font_family(tokens::FONT_UI)
                .text_size(px(tokens::TYPE_UI))
                .line_height(px(tokens::TYPE_UI_LINE))
                .number_of_lines(1)
                .text_overflow(EllipsizeMode::Tail)
                .text_color(move || tokens::palette().ink_rest)
                .transition_colors()
                .duration(move || duration.get())
                .group_hover(|s| s.text_color(|| tokens::palette().ink).underline())
                .group_focus_visible(|s| s.text_color(|| tokens::palette().ink).underline()),
            )),
        )
}

fn undo_max_width(surface: crate::state::StatusSurface) -> f32 {
    let width = shell::client_width_now();
    if surface == crate::state::StatusSurface::Editor {
        tokens::Layout::of(width)
            .column_width(width)
            .min(shell::stage_width())
    } else {
        width
    }
}

fn observe_status(watched: AppState, presence: StatusPresence) {
    // Effect reruns dispose their tasks; notice deadlines belong to the app owner.
    let owner = Owner::current();
    let active_fade = Cell::new(None::<Spawned<()>>);
    let entry_deadline = Cell::new(None::<nsh_core::time::Instant>);
    let exit_deadline = Rc::new(Cell::new(None::<nsh_core::time::Instant>));
    let previous = Cell::new(None::<(crate::state::Ticket, bool, bool)>);
    let opacity = presence.opacity;
    let rise = presence.rise;
    effect(move || {
        let message = watched.status.get();
        let generation = watched.status_generation.latest_tracked();
        // A live Undo on the line holds it open too: its deadline is the
        // hold's, not the message's fade.
        let held = watched.status_held.get_untracked() || message.action.is_some();
        let reduced = reduced_motion();
        let before = previous.replace(Some((generation, message.is_empty(), reduced)));
        let same_status = before.is_some_and(|(old_generation, was_empty, _)| {
            old_generation == generation && was_empty == message.is_empty()
        });
        if same_status {
            if before.is_some_and(|(_, _, was_reduced)| !was_reduced && reduced)
                && !message.is_empty()
            {
                rise.set(0.0);
                let now = nsh_core::time::now();
                let duration = Duration::from_secs_f32(motion::REDUCED_CROSSFADE_MS / 1000.0);
                let reduced_deadline = now + duration;
                if let Some(deadline) = exit_deadline.get() {
                    if deadline > reduced_deadline {
                        exit_deadline.set(Some(reduced_deadline));
                        if let Some(fade) = active_fade.take() {
                            fade.cancel();
                        }
                        let clearing = watched.clone();
                        let exit_deadline = Rc::clone(&exit_deadline);
                        active_fade.set(Some(owner.run(|| {
                            spawn(async move {
                                if opacity
                                    .timing(0.0, motion::REDUCED_CROSSFADE_MS, motion::EASE_OUT)
                                    .await
                                {
                                    exit_deadline.set(None);
                                    clear_status_if_current(&clearing, generation);
                                }
                            })
                        })));
                    }
                } else if entry_deadline
                    .get()
                    .is_some_and(|deadline| deadline > reduced_deadline)
                {
                    entry_deadline.set(Some(reduced_deadline));
                    opacity.timing(1.0, motion::REDUCED_CROSSFADE_MS, motion::EASE_OUT);
                }
            }
            return;
        }
        if let Some(fade) = active_fade.take() {
            fade.cancel();
        }
        entry_deadline.set(None);
        exit_deadline.set(None);
        opacity.stop();
        rise.stop();
        if message.is_empty() {
            if message.action.is_none() {
                opacity.set(0.0);
                rise.set(motion::CARD_RISE_PX);
            }
            return;
        }
        let enter_ms = if reduced {
            motion::REDUCED_CROSSFADE_MS
        } else {
            motion::ENTER_MS
        };
        let entry_end = nsh_core::time::now() + Duration::from_millis(enter_ms as u64);
        entry_deadline.set(Some(entry_end));
        if reduced {
            rise.set(0.0);
        } else {
            rise.timing(0.0, motion::ENTER_MS, motion::EASE_OUT);
        }
        opacity.timing(1.0, enter_ms, motion::EASE_OUT);
        if held {
            return;
        }
        let clearing = watched.clone();
        let exit_deadline = Rc::clone(&exit_deadline);
        let hold_deadline = entry_end + Duration::from_millis(motion::STATUS_HOLD_MS);
        active_fade.set(Some(owner.run(|| {
            spawn(async move {
                nsh_core::element::timer_until(hold_deadline).await;
                let reduced = untracked(reduced_motion);
                let exit_ms = if reduced {
                    motion::REDUCED_CROSSFADE_MS
                } else {
                    motion::EXIT_MS
                };
                exit_deadline.set(Some(
                    nsh_core::time::now() + Duration::from_secs_f32(exit_ms / 1000.0),
                ));
                if opacity.timing(0.0, exit_ms, motion::EASE_OUT).await {
                    exit_deadline.set(None);
                    clear_status_if_current(&clearing, generation);
                }
            })
        })));
    });
}
