//! Owner lane: document.
//!
//! The text column's content: the source editor, and the routing between
//! source, preview and the web compatibility pane.
//!
//! Contract: [`column`] is what the shell puts inside the column box — the
//! measure, the ground, the 40px insets, the column's scroll behaviour and the
//! half-viewport top inset all belong to it, not to the shell. `glow`'s
//! decorations are applied to the editor here ([`glow::document_decorations`]),
//! so a finding's light moves with the text.
//!
//! Docked surfaces request source positioning through
//! [`AppState::focus_document_line`].

mod camera;
mod style;
#[cfg(test)]
mod tests;

use std::cell::Cell;

use nsh_base::editor::{Editor, EditorApi, EditorEvent, EditorScrollBeyond, editor};
use nsh_core::prelude::*;

use crate::{
    state::{AppState, Tab},
    ui::{agent_edit, glow, motion, notices, revision, settings, titlebar, tokens},
};

/// How far the new text arrives from on a clean reload ("about 6 px", Goal 22
/// decision 6).
const RELOAD_SLIP_PX: f32 = 6.0;
/// The ink the slip starts at before it fades back to full.
const RELOAD_SLIP_DIM: f32 = 0.35;

/// The text stage's source view. The shell keys the slot by tab identity;
/// changing the view track never replaces the mounted editor, and Settings
/// covers the stage instead of replacing it, so the active tab keeps its
/// caret, selection and scroll offset. Undo and redo are the tab's own
/// history (`state/undo.rs`), not the mounted editor's private stack, so a
/// tab switch keeps them too.
pub fn column(state: AppState) -> impl IntoElement {
    let active = state.clone();
    each(
        move || active.active_tab().into_iter().collect::<Vec<_>>(),
        |tab| tab.id,
        move |tab: ReadSignal<Tab>, _| source_document(state.clone(), tab.get_untracked()),
    )
}

/// Whether a document is open (the shell asks before it shows the column).
pub fn has_document(state: &AppState) -> bool {
    state.active_tab().is_some()
}

fn source_document(state: AppState, tab: Tab) -> impl IntoElement {
    let reference = element_ref();
    let document_tab = tab.id;
    state.attach_document_view(document_tab, reference);
    let focus_state = state.clone();
    #[cfg(test)]
    let reported_focus = state.clone();
    view()
        .test_id("document")
        .focusable(move || !focus_state.shows_full_preview())
        .element_ref(&reference)
        .on_focus(move || {
            #[cfg(test)]
            reported_focus
                .focus_last
                .set(Some(crate::state::FocusTarget::Document(document_tab)));
        })
        .flex_1()
        .h(relative(1.0))
        // Banners belong above the document, outside this inset.
        .pt(px(tokens::SPACE_5))
        .child(source(state, tab))
}

/// The source editor: plain-file Markdown, bytes preserved, findings drawn as
/// decorations on the live text.
fn source(state: AppState, tab: Tab) -> impl IntoElement {
    let change_state = state.clone();
    let edit_tab = tab.clone();
    let decorations_state = state.clone();
    let decorations_tab = tab.clone();
    let punctuation_tab = tab.clone();
    let numbers_state = state.clone();
    let read_only_state = state.clone();
    let scroll_state = state.clone();
    let editor_ref = component_ref::<Editor>();
    state.attach_source_editor(tab.id, editor_ref);

    let viewport = signal(0.0f32);
    let (glide, room) = camera::attach_camera(&state, tab.id, editor_ref, viewport);
    let styles = move || style::editor_styles(room.get(), numbers_state.docked_surfaces());

    // Punctuation ink is built once per text (and appearance), not per frame.
    let punctuation = computed(move || {
        style::punctuation_decorations(&punctuation_tab.text.get(), tokens::palette())
    });

    // `Ctrl+Enter` stays the app's from the editor: the editor re-binds its own
    // `mod+enter` on focus and the newest binding wins. Re-bind on both the
    // editor's `Focus` (alone it lost on Windows first launch) and the box's
    // `focus-in` (alone it lost ~1/4 headless runs); the later wins.
    let focuses = signal(0u64);
    let editor_box = element_ref();
    let focus_state = state.clone();
    #[cfg(test)]
    let box_focus_state = state.clone();
    editor_box.on_focus_in(move || {
        focuses.update(|count| *count += 1);
        focus_state.source_editor_focused.set(true);
        #[cfg(test)]
        box_focus_state
            .focus_last
            .set(Some(crate::state::FocusTarget::Editor));
    });
    let blur_state = state.clone();
    editor_box.on_focus_out(move || blur_state.source_editor_focused.set(false));
    let keys_state = state.clone();
    effect(move || {
        focuses.get();
        titlebar::bind_mod_enter(&keys_state);
    });

    let (slip_offset, slip_opacity) = attach_reload_slip(&state, tab.id);

    let mount_focus = state.clone();
    let tab_id = tab.id;
    let first_layout = Cell::new(true);
    view()
        .test_id("source")
        .flex_1()
        .min_h(px(0.0))
        .h(relative(1.0))
        .on_layout(move |frame: &Bounds<Points>| {
            viewport.set(frame.size.height.0);
            if first_layout.replace(false) {
                // Layout is delivered once the editor's native input exists.
                mount_focus.focus_on_document_mount(tab_id);
            }
        })
        .child({
            let slip_box = view()
                .test_id("source-editor")
                .element_ref(&editor_box)
                .bind_opacity(&slip_opacity);
            // Under reduced motion only the crossfade carries the marker, so
            // the box binds no transform.
            let slip_box = if motion::reduced_motion() {
                slip_box
            } else {
                slip_box.bind_translate_x(&slip_offset)
            };
            slip_box
                // Reach back over the column's left gap so the gutter fills it
                // and text starts at the measure.
                .ml(px(-tokens::COLUMN_GAP))
                .flex_1()
                .min_h(px(0.0))
                .h(relative(1.0))
                .child(
                    editor()
                        .component_ref(&editor_ref)
                        .value(move || Some(edit_tab.text.get()))
                        // Settings covers the room: keep editor state, block edits.
                        .read_only(move || settings::is_open(&read_only_state))
                        .language(None)
                        .accessibility_label(Some(SharedString::from("Markdown source")))
                        .font_family(tokens::FONT_SOURCE)
                        .font_size(px(tokens::TYPE_SOURCE))
                        .line_height(px(tokens::TYPE_SOURCE_LINE))
                        .gutter_decorations_width(px(2.0))
                        .soft_wrap(true)
                        // Always on so opening a reading pass never shifts text.
                        .line_numbers(true)
                        .active_line(false)
                        .indent_guides(false)
                        .folding(false)
                        .scroll_beyond_last_line(EditorScrollBeyond::Screen)
                        .on_scroll(move |event: &EditorEvent| {
                            if !matches!(event, EditorEvent::Scroll(..)) {
                                return;
                            }
                            let Some(api) = editor_ref.api::<EditorApi>() else {
                                return;
                            };
                            scroll_state
                                .sync_bilingual_editor_scroll(api.visible_range().start.line);
                        })
                        .styles(styles)
                        .decorations(move || {
                            let mut decorations = punctuation.get();
                            decorations.extend(glow::document_decorations(
                                &decorations_state,
                                &decorations_tab,
                            ));
                            decorations.extend(notices::conflict_decorations(
                                &decorations_state,
                                &decorations_tab,
                            ));
                            decorations.extend(revision::column_decorations(
                                &decorations_state,
                                &decorations_tab,
                            ));
                            decorations.extend(agent_edit::column_decorations(
                                &decorations_state,
                                &decorations_tab,
                            ));
                            decorations
                        })
                        .w_full()
                        .flex_1()
                        .on_focus({
                            #[cfg(test)]
                            let focus_state = state.clone();
                            move || {
                                focuses.update(|count| *count += 1);
                                #[cfg(test)]
                                focus_state
                                    .focus_last
                                    .set(Some(crate::state::FocusTarget::Editor));
                            }
                        })
                        .on_change(move |value: &SharedString| {
                            // nsh reports the bound value once on mount.
                            let before = edit_tab.text.get_untracked();
                            if before.as_str() == value.as_str() {
                                return;
                            }
                            change_state.record_edit(edit_tab.id, &before, value);
                            glide.stop();
                            edit_tab.text.set(value.clone());
                            edit_tab.dirty.set(true);
                            edit_tab.revision.update(|revision| *revision += 1);
                            change_state.note_edit(edit_tab.id);
                        }),
                )
        })
}

/// Clean-reload slip animation (Goal 22 decision 6): horizontal slide + ink
/// fade on successful adoption, crossfade-only under reduced motion, never
/// replayed on mount.
fn attach_reload_slip(state: &AppState, tab_id: u64) -> (AnimatedValue, AnimatedValue) {
    let slip_offset = animated_value(0.0);
    let slip_opacity = animated_value(1.0);
    let slip_state = state.clone();
    let seen_slip = Cell::new(state.reload_slip.get_untracked());
    effect(move || {
        let marker = slip_state.reload_slip.get();
        if seen_slip.replace(marker) == marker {
            return;
        }
        if !matches!(marker, Some((id, _)) if id == tab_id) {
            return;
        }
        if motion::reduced_motion() {
            slip_offset.set(0.0);
            slip_opacity.set(RELOAD_SLIP_DIM);
            slip_opacity.timing(1.0, motion::REDUCED_CROSSFADE_MS, motion::EASE_OUT);
        } else {
            slip_offset.set(RELOAD_SLIP_PX);
            slip_offset.timing(0.0, motion::ENTER_MS, motion::EASE_OUT);
            slip_opacity.set(RELOAD_SLIP_DIM);
            slip_opacity.timing(1.0, motion::ENTER_MS, motion::EASE_OUT);
        }
    });
    (slip_offset, slip_opacity)
}
