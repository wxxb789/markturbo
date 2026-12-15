//! The two-screen document stage: mounted source column, docked surface and
//! draggable divider.

use std::{cell::Cell, rc::Rc, time::Duration};

use mt_core::settings::Language;
use nsh_core::{Points, TouchEvent, TouchPhase, prelude::*};

use crate::{
    state::{AppState, FieldSurface, StatusSurface, View as DocumentView},
    ui::{
        context, document, motion, notices, preview, reading, review, revision, settings,
        shell::{
            banner_slot, client_width_now, copy_region, field_overlays_source, sidebar_width_now,
            stage_width, surface_pointer,
        },
        tokens::{self, Layout},
        welcome,
    },
};

fn reading_fullscreen(state: &AppState) -> bool {
    state.fullscreen_reading.get() && state.active.get().is_some()
}

fn preview_track(state: &AppState, layout: Layout) -> bool {
    if reading_fullscreen(state) {
        return false;
    }
    !layout.field_overlays()
        && state.active.get().is_some()
        && (state.bilingual_open()
            || matches!(state.surface(), FieldSurface::None | FieldSurface::Preview))
}

fn source_width(state: &AppState, layout: Layout) -> f32 {
    if reading_fullscreen(state) {
        0.0
    } else if state.bilingual_open() && state.active.get().is_some() {
        if state.bilingual_rendered_source() {
            0.0
        } else if layout.field_overlays() {
            layout.measure() + 2.0 * tokens::COLUMN_GAP
        } else {
            stage_width() * 0.5
        }
    } else if preview_track(state, layout) {
        stage_width() * state.view_track.get()
    } else if layout.field_overlays() || state.surface() == FieldSurface::None {
        layout.measure() + 2.0 * tokens::COLUMN_GAP
    } else {
        // Reserve the dock's minimum width plus right inset; a narrower stage
        // gives the deficit to the source instead of clipping the field.
        (stage_width() - tokens::FIELD_MIN_W - tokens::FIELD_RIGHT_INSET)
            .min(layout.measure() + 2.0 * tokens::COLUMN_GAP)
            .max(0.0)
    }
}

// Move banners and status to the reading screen only once it owns the whole
// document area. The source and its editor stay mounted.
fn preview_owns_chrome(state: &AppState, layout: Layout) -> bool {
    reading_fullscreen(state)
        || (state.shows_full_preview()
            && (layout.field_overlays() || state.view_track.get() == 0.0))
}

pub(super) fn stage(
    state: AppState,
    language: Memo<Language>,
    layout: Memo<Layout>,
    status: notices::StatusPresence,
) -> impl IntoElement {
    let dragging = signal(false);
    let layout_state = state.clone();
    let source_width = computed(move || source_width(&layout_state, layout.get()));
    // Both screens read the same owner decision, including during the last
    // frame of the slide, so a clipped source never retains banner controls.
    let dock_chrome = computed({
        let state = state.clone();
        move || preview_owns_chrome(&state, layout.get())
    });
    let source_state = state.clone();
    let source_visible = computed(move || {
        if reading_fullscreen(&source_state) {
            false
        } else if layout.get().field_overlays() {
            !source_state.shows_full_preview()
        } else {
            source_width.get() > 0.0
        }
    });
    let fullscreen_state = state.clone();
    let fullscreen = computed(move || reading_fullscreen(&fullscreen_state));
    let exit_state = state.clone();
    let overlay_open = state.sidebar_overlay;
    let divider_state = state.clone();
    let source_fade = screen_fade(&state, |state| (!state.shows_full_preview()).then_some(()));
    let dock_fade = screen_fade(&state, |state| match state.surface() {
        FieldSurface::None => None,
        FieldSurface::Preview => state.active_tab().map(|tab| {
            let pane = tab.pane.get();
            (
                FieldSurface::Preview,
                pane.view() == DocumentView::Preview,
                pane.web(),
            )
        }),
        field => Some((field, false, false)),
    });
    let column_state = state.clone();
    view()
        .test_id("stage")
        .relative()
        .flex_1()
        .min_w(px(0.0))
        .h(relative(1.0))
        .overflow_hidden()
        .bg(move || tokens::palette().column_ground)
        .opacity(move || {
            if !fullscreen.get() && layout.get().field_overlays() && overlay_open.get() {
                Layout::DIMMED
            } else {
                1.0
            }
        })
        .on_touch(divider_touch(state.clone(), layout, dragging))
        .child(
            view()
                .test_id("stage-source")
                .w(move || px(source_width.get()))
                .h(relative(1.0))
                .overflow_hidden()
                .pointer_events(move || surface_pointer(source_visible.get()))
                .bind_opacity(&source_fade)
                .child(
                    view()
                        .w_full()
                        .h(relative(1.0))
                        .opacity(move || {
                            if !source_visible.get() {
                                0.0
                            } else if layout.get().field_overlays()
                                && field_overlays_source(&column_state)
                            {
                                Layout::DIMMED
                            } else {
                                1.0
                            }
                        })
                        .child(column(state.clone(), language, layout, status, dock_chrome)),
                ),
        )
        .child(dock(
            state.clone(),
            language,
            layout,
            source_width,
            dock_fade,
            status,
            dock_chrome,
        ))
        .child(when(
            move || fullscreen.get(),
            move || {
                copy_region(exit_state.clone(), language, |state, language| {
                    reading::exit_control(state, language)
                })
            },
        ))
        .child(when(
            move || preview_track(&divider_state, layout.get()),
            move || divider(source_width, dragging, language),
        ))
}

/// A pointer owns the free ratio only while the same tab and its track are
/// available. The stage can disappear before that pointer reports its end.
fn divider_touch(
    state: AppState,
    layout: Memo<Layout>,
    dragging: Signal<bool>,
) -> impl Fn(&TouchEvent) {
    let captured = Rc::new(Cell::new(None::<(u64, u32, f32)>));
    let finish = {
        let captured = captured.clone();
        let state = state.clone();
        move || {
            let Some((tab, _, _)) = captured.take() else {
                return;
            };
            if untracked(|| state.active.try_get()) == Some(Some(tab)) {
                untracked(|| state.snap_view_track());
            }
        }
    };
    cleanup(finish.clone());
    effect({
        let state = state.clone();
        let captured = captured.clone();
        let finish = finish.clone();
        move || {
            let eligible = preview_track(&state, layout.get());
            let active = state.active.get();
            // Settings covers the stage and stops pointer moves/releases, so
            // snap any drag underway here.
            let covered = settings::is_open(&state);
            if let Some((tab, _, _)) = captured.get()
                && (covered || !eligible || active != Some(tab))
            {
                finish();
                dragging.set(false);
            }
        }
    });
    move |event| {
        if state.settings_open.get_untracked() {
            finish();
            dragging.set(false);
            return;
        }
        let active = state.active.get_untracked();
        if !untracked(|| preview_track(&state, layout.get_untracked()))
            || captured
                .get()
                .is_some_and(|(tab, _, _)| Some(tab) != active)
        {
            finish();
            dragging.set(false);
            return;
        }
        let Some((_, pointer, offset)) = captured.get() else {
            if event.phase == TouchPhase::Start
                && let Some(tab) = active
            {
                let ratio = state.view_track.get_untracked();
                let x = untracked(sidebar_width_now) + ratio * untracked(stage_width);
                if let Some(point) = event.points.iter().find(|point| {
                    point.changed && (point.page.x.0 - x).abs() <= tokens::DIVIDER_HIT_W / 2.0
                }) {
                    captured.set(Some((tab, point.id, point.page.x.0 - x)));
                    dragging.set(true);
                    state.set_view_track_now(ratio);
                }
            }
            return;
        };
        let Some(point) = event
            .points
            .iter()
            .find(|point| point.changed && point.id == pointer)
        else {
            return;
        };
        match event.phase {
            TouchPhase::Move => {
                let width = untracked(stage_width);
                let from = untracked(sidebar_width_now);
                state.set_view_track_now((point.page.x.0 - offset - from) / width.max(1.0));
            }
            TouchPhase::End | TouchPhase::Cancel => {
                finish();
                dragging.set(false);
                state.focus_editor();
            }
            TouchPhase::Start => {}
        }
    }
}

/// Spatial motion reveals each pane. In reduced motion the track snaps and
/// a change of the screen actually shown fades in at the destination.
fn screen_fade<T: Copy + PartialEq + 'static>(
    state: &AppState,
    screen: impl Fn(&AppState) -> Option<T> + 'static,
) -> AnimatedValue {
    let opacity = animated_value(1.0);
    let state = state.clone();
    let before = Cell::new(None);
    effect(move || {
        let id = state.active.get();
        let shown = screen(&state);
        let reduced = motion::reduced_motion();
        let previous = before.replace(Some((id, shown, reduced)));
        if previous == Some((id, shown, reduced)) {
            return;
        }
        opacity.set(1.0);
        if shown.is_some()
            && reduced
            && previous.is_some_and(|(tab, screen, was_reduced)| {
                tab == id && was_reduced && screen != shown
            })
        {
            opacity.set(0.0);
            opacity.timing(1.0, motion::REDUCED_CROSSFADE_MS, motion::EASE_OUT);
        }
    });
    opacity
}

fn divider(
    source_width: Memo<f32>,
    dragging: Signal<bool>,
    language: Memo<Language>,
) -> impl IntoElement {
    let hover = signal(false);
    let strong = move || dragging.get() || hover.get();
    view()
        .test_id("stage-divider")
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .left(move || px(source_width.get()))
        .ml(px(-tokens::DIVIDER_HIT_W / 2.0))
        .w(px(tokens::DIVIDER_HIT_W))
        .z_index(2)
        .role(AccessibilityRole::Button)
        .label(move || match language.get() {
            Language::English => "Resize the panes",
            Language::Chinese => "调整窗格大小",
        })
        .cursor(Cursor::ColResize)
        .flex_row()
        .items_center()
        .justify_center()
        .on_mouse_enter(move |_: &MouseEvent| hover.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hover.set(false))
        .child(view().w(px(tokens::HAIRLINE)).h_full().bg(move || {
            if strong() {
                tokens::palette().ink_faint
            } else {
                tokens::palette().hairline
            }
        }))
        .child(
            view()
                .absolute()
                .left(px((tokens::DIVIDER_HIT_W - tokens::DIVIDER_HANDLE_W) / 2.0))
                .w(px(tokens::DIVIDER_HANDLE_W))
                .h(move || {
                    px(if strong() {
                        tokens::SPACE_5
                    } else {
                        tokens::DIVIDER_HANDLE_H
                    })
                })
                .bg(move || {
                    if strong() {
                        tokens::palette().ink
                    } else {
                        tokens::palette().ink_faint
                    }
                }),
        )
}

fn column(
    state: AppState,
    language: Memo<Language>,
    layout: Memo<Layout>,
    status: notices::StatusPresence,
    dock_chrome: Memo<bool>,
) -> impl IntoElement {
    let active = state.active;
    let laid_out_tab = signal(active.get_untracked());
    let content_state = state.clone();
    let recovery_state = state.clone();
    let recovery_banner_state = state.clone();
    let recovery_open = computed({
        let was_open = Cell::new(false);
        move || {
            // Win32 cannot tween a new editor's first frame. Lay it out before collapsing.
            let open = notices::has_recovery(&recovery_state)
                || (was_open.get()
                    && active.get() != laid_out_tab.get()
                    && !motion::reduced_motion());
            was_open.set(open);
            open
        }
    });
    let snap_offset = signal(0.0);
    let recovery_deadline = Rc::new(Cell::new(None));
    let tab_deadline = Rc::new(Cell::new(None));
    effect({
        let recovery_deadline = recovery_deadline.clone();
        let tab_deadline = tab_deadline.clone();
        move || {
            if motion::reduced_motion()
                && recovery_deadline
                    .take()
                    .max(tab_deadline.take())
                    .is_some_and(|deadline| nsh_core::time::now() < deadline)
            {
                // Win32 ignores frames equal to an active tween's destination.
                // A layout round trip stops the tween without replacing the editor.
                snap_offset.set(1.0);
            }
        }
    });
    view()
        .test_id("column")
        .w_full()
        .max_w(move || px(layout.get().measure() + 2.0 * tokens::COLUMN_GAP))
        .h(relative(1.0))
        .flex_col()
        .px(px(tokens::COLUMN_GAP))
        .pt(move || Length::from(px(snap_offset.get())))
        .bg(move || tokens::palette().column_ground)
        .child(when(
            move || !dock_chrome.get(),
            move || {
                let state = recovery_banner_state.clone();
                banner_slot(
                    "recovery-banner-slot",
                    "banner-fade",
                    move || recovery_open.get(),
                    move || copy_region(state.clone(), language, notices::recovery_banner),
                    track_reflow(recovery_deadline.clone()),
                )
            },
        ))
        .child(
            view()
                .test_id("document-slot")
                .flex_1()
                .min_h(px(0.0))
                .ml(px(-tokens::COLUMN_GAP))
                .pl(px(tokens::COLUMN_GAP))
                .flex_col()
                .overflow_hidden()
                .pt(move || Length::from(px(snap_offset.get())))
                // Key on tab identity only: replacing this subtree discards the editor's undo history.
                .child(each(
                    move || vec![active.get()],
                    |key| *key,
                    move |tab, _| {
                        let tab = tab.get_untracked();
                        tab_deadline.set(None);
                        column_content(
                            content_state.clone(),
                            language,
                            dock_chrome,
                            move || {
                                laid_out_tab.set(tab);
                                if snap_offset.get_untracked() != 0.0 {
                                    snap_offset.set(0.0);
                                }
                            },
                            track_reflow(tab_deadline.clone()),
                        )
                    },
                )),
        )
        .child(
            view()
                .w_full()
                .max_w(move || {
                    let layout = layout.get();
                    px(if layout.field_overlays() {
                        (layout.column_width(client_width_now()).min(stage_width())
                            - tokens::COLUMN_GAP)
                            .max(0.0)
                    } else {
                        layout.measure()
                    })
                })
                .child(when(
                    move || !dock_chrome.get(),
                    move || {
                        copy_region(state.clone(), language, move |state, language| {
                            notices::status_line(state, language, status)
                        })
                    },
                )),
        )
}

fn track_reflow(deadline: Rc<Cell<Option<nsh_core::time::Instant>>>) -> impl Fn(f32) + Clone {
    move |ms| {
        let end = nsh_core::time::now() + Duration::from_secs_f32(ms / 1000.0);
        deadline.set(deadline.get().max(Some(end)));
    }
}

fn column_content(
    state: AppState,
    language: Memo<Language>,
    dock_chrome: Memo<bool>,
    on_layout: impl Fn() + 'static,
    on_reflow: impl Fn(f32) + Clone + 'static,
) -> [AnyElement; 2] {
    let document_state = state.clone();
    let conflict_state = state.clone();
    let conflict_banner_state = state.clone();
    [
        when(
            move || !dock_chrome.get(),
            move || {
                let test = conflict_state.clone();
                let draw = conflict_banner_state.clone();
                let content_reflow = on_reflow.clone();
                banner_slot(
                    "conflict-banner-slot",
                    "banner-fade",
                    move || notices::has_conflict(&test),
                    move || {
                        let content_reflow = content_reflow.clone();
                        // Stays mounted under Settings so comparison/focus survive;
                        // J/K/Escape are gated while Settings covers the room.
                        copy_region(draw.clone(), language, move |state, language| {
                            notices::conflict_banner(state, language, content_reflow.clone())
                        })
                    },
                    on_reflow.clone(),
                )
            },
        )
        .into_element(),
        view()
            .test_id("tab-document-slot")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .on_layout(move |_: &Bounds<Points>| on_layout())
            .child(
                when(move || document::has_document(&document_state), {
                    let state = state.clone();
                    move || document::column(state.clone()).into_element()
                })
                .otherwise(move || {
                    copy_region(state.clone(), language, |state, language| {
                        welcome::welcome(state, language).into_element()
                    })
                }),
            )
            .into_element(),
    ]
}

/// Narrow Preview uses the full reading column; Split and other docked surfaces
/// keep the right-hand overlay. Above the breakpoint, the source's trailing edge
/// is the dock's leading edge.
fn dock(
    state: AppState,
    language: Memo<Language>,
    layout: Memo<Layout>,
    source_width: Memo<f32>,
    opacity: AnimatedValue,
    status: notices::StatusPresence,
    dock_chrome: Memo<bool>,
) -> impl IntoElement {
    let fullscreen = computed({
        let state = state.clone();
        move || reading_fullscreen(&state)
    });
    let full_preview = computed({
        let state = state.clone();
        move || state.shows_full_preview()
    });
    let content_state = state.clone();
    let visible_state = state.clone();
    let left: Rc<dyn Fn() -> f32> = Rc::new({
        let state = state.clone();
        move || {
            if fullscreen.get() {
                return 0.0;
            }
            let layout = layout.get();
            if state.bilingual_open() && state.bilingual_rendered_source() {
                0.0
            } else if !layout.field_overlays() {
                source_width.get()
            } else if full_preview.get() {
                0.0
            } else {
                (layout.field_left(client_width_now()) - tokens::RAIL_W).max(0.0)
            }
        }
    });
    let left_for_visible = Rc::clone(&left);
    let visible = computed(move || {
        if fullscreen.get() || visible_state.bilingual_open() {
            return true;
        }
        let layout = layout.get();
        if layout.field_overlays() {
            visible_state.surface() != FieldSurface::None
        } else {
            left_for_visible() < stage_width()
                && (visible_state.surface() != FieldSurface::None
                    || preview_track(&visible_state, layout))
        }
    });
    let column_preview = move || layout.get().field_overlays() && full_preview.get();
    view()
        .test_id("stage-dock")
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .left({
            let left = Rc::clone(&left);
            move || px(left())
        })
        .w({
            let left = Rc::clone(&left);
            move || {
                px(if fullscreen.get() {
                    stage_width()
                } else if column_preview() {
                    stage_width().min(layout.get().measure() + 2.0 * tokens::COLUMN_GAP)
                } else {
                    (stage_width() - left()).max(0.0)
                })
            }
        })
        .pointer_events(move || surface_pointer(visible.get()))
        .overflow_hidden()
        .bind_opacity(&opacity)
        .child(when(
            // Unmount field shortcuts and any WebView while Settings covers the room.
            move || visible.get() && !settings::is_open(&content_state),
            move || {
                view()
                    .w_full()
                    .h(relative(1.0))
                    .style_when(fullscreen, |style| style.flex_col().items_center())
                    .bg(move || tokens::palette().room)
                    .pl(move || {
                        px(if fullscreen.get() {
                            tokens::SPACE_4
                        } else {
                            tokens::FIELD_GAP
                        })
                    })
                    .pr(move || {
                        px(if fullscreen.get() {
                            tokens::SPACE_4
                        } else if column_preview() {
                            tokens::COLUMN_GAP
                        } else {
                            tokens::FIELD_RIGHT_INSET
                        })
                    })
                    .child(
                        view()
                            .w_full()
                            .max_w(move || {
                                px(if fullscreen.get() {
                                    tokens::READING_MEASURE_W
                                } else if full_preview.get() {
                                    layout.get().measure()
                                } else {
                                    tokens::FIELD_READING_MAX_W
                                })
                            })
                            .h(relative(1.0))
                            .child({
                                let bilingual_state = state.clone();
                                when(move || bilingual_state.bilingual_open(), {
                                    let state = state.clone();
                                    move || {
                                        copy_region(
                                            state.clone(),
                                            language,
                                            crate::ui::bilingual::surface,
                                        )
                                    }
                                })
                                .otherwise({
                                    let state = state.clone();
                                    move || {
                                        field_surface(
                                            state.clone(),
                                            language,
                                            layout,
                                            status,
                                            dock_chrome,
                                        )
                                    }
                                })
                            }),
                    )
            },
        ))
}

fn field_surface(
    state: AppState,
    language: Memo<Language>,
    layout: Memo<Layout>,
    status: notices::StatusPresence,
    dock_chrome: Memo<bool>,
) -> impl IntoElement {
    let fullscreen_state = state.clone();
    let reading_opacity = animated_value(1.0);
    let reading_rise = animated_value(0.0);
    let reading_before = Cell::new(None::<(bool, bool)>);
    effect(move || {
        let fullscreen = fullscreen_state.fullscreen_reading.get();
        let reduced = motion::reduced_motion();
        let previous = reading_before.replace(Some((fullscreen, reduced)));
        if previous == Some((fullscreen, reduced)) {
            return;
        }
        let entered = fullscreen && previous.is_none_or(|(was, _)| !was);
        if fullscreen {
            reading_rise.set(0.0);
            if entered {
                let ms = if reduced {
                    motion::REDUCED_CROSSFADE_MS
                } else {
                    motion::ENTER_MS
                };
                reading_opacity.set(0.0);
                if !reduced {
                    reading_rise.set(motion::READING_RISE_PX);
                    reading_rise.timing(0.0, ms, motion::EASE_OUT);
                }
                reading_opacity.timing(1.0, ms, motion::EASE_OUT);
            } else if reduced {
                reading_opacity.set(1.0);
            }
        } else {
            reading_opacity.set(1.0);
            reading_rise.set(0.0);
        }
    });
    let normal_state = state.clone();
    let reduced_state = state;
    when(
        move || !motion::reduced_motion(),
        move || {
            field_body(
                normal_state.clone(),
                language,
                layout,
                status,
                dock_chrome,
                reading_opacity,
                Some(reading_rise),
            )
        },
    )
    .otherwise(move || {
        field_body(
            reduced_state.clone(),
            language,
            layout,
            status,
            dock_chrome,
            reading_opacity,
            None,
        )
    })
}

fn field_body(
    state: AppState,
    language: Memo<Language>,
    layout: Memo<Layout>,
    status: notices::StatusPresence,
    dock_chrome: Memo<bool>,
    reading_opacity: AnimatedValue,
    reading_rise: Option<AnimatedValue>,
) -> AnyElement {
    let notice = state.clone();
    let condition = state.clone();
    let mut field = view()
        .test_id("field")
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(when(
            move || {
                matches!(
                    condition.surface(),
                    FieldSurface::Review | FieldSurface::Revision
                )
            },
            move || {
                copy_region(notice.clone(), language, move |notice, language| {
                    notices::status_line_at(notice, language, status, StatusSurface::Review)
                })
            },
        ));
    for want in [
        FieldSurface::Revision,
        FieldSurface::Review,
        FieldSurface::Context,
    ] {
        let condition_state = state.clone();
        let draw_state = state.clone();
        field = field.child(when(
            move || condition_state.surface() == want,
            move || {
                copy_region(draw_state.clone(), language, move |state, language| {
                    draw_field(state, language, want)
                })
            },
        ));
    }
    let preview_state = state.clone();
    let field = field
        .child(when(move || dock_chrome.get(), {
            let state = state.clone();
            move || copy_region(state.clone(), language, preview_banners)
        }))
        .child(when(
            move || {
                preview_state.surface() == FieldSurface::Preview
                    || (preview_track(&preview_state, layout.get())
                        && preview_state.view_track.get() < 1.0)
            },
            {
                let state = state.clone();
                move || copy_region(state.clone(), language, preview::field)
            },
        ))
        .child(when(
            move || dock_chrome.get(),
            move || {
                copy_region(state.clone(), language, move |state, language| {
                    notices::status_line(state, language, status)
                })
            },
        ))
        .bind_opacity(&reading_opacity);
    if let Some(reading_rise) = reading_rise {
        field.bind_translate_y(&reading_rise).into_element()
    } else {
        field.into_element()
    }
}

fn preview_banners(state: AppState, language: Language) -> impl IntoElement {
    let recovery_open = state.clone();
    let recovery_draw = state.clone();
    let conflict_open = state.clone();
    view()
        .w_full()
        .flex_shrink_0()
        .flex_col()
        .child(banner_slot(
            "recovery-banner-slot",
            "banner-fade",
            move || notices::has_recovery(&recovery_open),
            move || notices::recovery_banner(recovery_draw.clone(), language),
            |_| {},
        ))
        .child(banner_slot(
            "conflict-banner-slot",
            "banner-fade",
            move || notices::has_conflict(&conflict_open),
            move || notices::conflict_banner(state.clone(), language, |_| {}),
            |_| {},
        ))
}

fn draw_field(state: AppState, language: Language, want: FieldSurface) -> AnyElement {
    match want {
        FieldSurface::Revision => revision::field(state, language).into_element(),
        FieldSurface::Review => review::field(state, language).into_element(),
        FieldSurface::Context => context::field(state, language).into_element(),
        FieldSurface::Preview | FieldSurface::None => unreachable!("not a docked field surface"),
    }
}
