//! Owner lane: foundation.
//!
//! The window shell owns the opaque title row and native caption clearance,
//! the sidebar and two-screen stage below it, and the window's overlay layer.
//! Its client width sets the breakpoints (≥1280, 1040–1279, <1040). The stage
//! width is the client width minus the sidebar's drawn width (44–240 points).
//! The document track divides the stage between the mounted source and the
//! preview; the 16-point divider snaps to Edit, Split, or Preview.
//! Review, Revision and Context keep the measured column and the field's
//! 40/32-point insets. Below 1040 the field covers the right 46% and dims the
//! column beneath it. The shell routes these surfaces without drawing their
//! contents.

use mt_core::settings::Language;
use nsh_core::{
    Points,
    element::{IntoChild, Owner, create_root},
    prelude::*,
};

use crate::{
    state::{AppState, FieldSurface, View as DocumentView},
    ui::{
        consent, notices, rail, room, settings,
        tokens::{self, Layout},
    },
};

mod overlay;
mod stage;

pub(crate) use overlay::banner_slot;
use overlay::overlay_layer;

fn language_code(language: Language) -> u8 {
    match language {
        Language::English => 0,
        Language::Chinese => 1,
    }
}

/// `surface` built from `state` and the language now, and again when the
/// language changes: the copy that reads it is replaced, not its ancestors.
pub(super) fn copy_region<E: IntoElements>(
    state: AppState,
    language: Memo<Language>,
    surface: impl Fn(AppState, Language) -> E + 'static,
) -> impl IntoElement {
    each(
        move || vec![language.get()],
        |language: &Language| language_code(*language),
        move |key: ReadSignal<Language>, _| surface(state.clone(), key.get_untracked()),
    )
}

/// What two regions of the shell share. It belongs to no region, so a root
/// can place them in any order and replace one without losing the others.
#[derive(Clone, Copy)]
struct Shared {
    palette: rail::Palette,
    status: notices::StatusPresence,
}

fn shared(state: &AppState) -> Shared {
    let slot = global::<Option<Shared>>();
    if let Some(shared) = slot.get_untracked() {
        return shared;
    }
    let (_, shared) = Owner::detached().run(|| {
        create_root(|| Shared {
            palette: rail::Palette::new(state),
            status: notices::StatusPresence::new(state.clone()),
        })
    });
    slot.set(Some(shared));
    shared
}

fn language_of(state: &AppState) -> Memo<Language> {
    let state = state.clone();
    computed(move || state.settings.get().language)
}

/// The breakpoint is a value the mounted regions read ([`Layout::of`] of
/// [`client_width_now`]), never a key they are rebuilt by: the source editor
/// sits outside every breakpoint-keyed row, so caret, selection, scroll offset
/// and undo history survive crossing 1040 or 1280.
fn live_layout() -> Memo<Layout> {
    computed(move || Layout::of(client_width_now()))
}

/// The window's ground around its regions: measured width, file drops, the
/// room's shortcuts and the consent card's key capture.
pub(crate) fn frame<M>(state: AppState, regions: impl IntoChild<M>) -> impl IntoElement {
    let layout = live_layout();
    // Settings covers the room, so the shell owns clearing the narrow overlay
    // when a breakpoint changes with Settings still open.
    effect({
        let state = state.clone();
        move || {
            let layout = layout.get();
            log::debug!(
                "layout: {:?} at {} wide",
                layout,
                untracked(client_width_now)
            );
            if !layout.field_overlays() {
                state.sidebar_overlay.set(false);
            }
        }
    });
    let palette = shared(&state).palette;
    room::bind_room_keys(&state, room::RoomKeys::new(palette, layout));
    room::bind_editor_history(&state);
    let capture_state = state.clone();
    let drag_state = state.clone();
    let leave_state = state.clone();
    let drop_state = state;
    let shell = view()
        .test_id("shell")
        .flex_1()
        .h(relative(1.0))
        .w_full()
        .flex_col()
        // While a consent card is open, Enter and Space belong to it even if
        // focus wandered behind it.
        .capture_keys(move || {
            if consent::is_open(&capture_state) {
                consent::key_capture()
            } else {
                nsh_core::KeyCapture::None
            }
        })
        .on_layout(|frame: &Bounds<Points>| {
            // Measure self: on Windows `window()` keeps its opening size until
            // the next resize, so harnesses resizing before first frame need this.
            client_width().set(frame.size.width.0);
        })
        .on_file_drag_enter(move |event: &FileDragEvent| {
            drag_state.drop_hover(&event.uris, &event.mime_types);
        })
        .on_file_drag_leave(move |_: &()| leave_state.drop_leave())
        .on_file_drop(move |event: &FileDropEvent| {
            drop_state.drop_files(&event.uris);
        })
        .bg(move || tokens::palette().room)
        .text_color(move || tokens::palette().ink)
        .font_family(tokens::FONT_UI)
        .text_size(px(tokens::TYPE_UI))
        .line_height(px(tokens::TYPE_UI_LINE))
        .child(regions);
    view()
        .flex_1()
        .h(relative(1.0))
        .w_full()
        .bg(move || tokens::palette().room)
        .text_color(move || tokens::palette().ink)
        .child(shell)
}

// A region that is rebuilt (`copy_region`, `when`, `each`) has no view of its
// own, and nsh wraps a component rooted in one. The wrappers below are those
// views, styled to lay out and stack as their content would without them.

pub(crate) fn title_region<M>(state: AppState, row: impl IntoChild<M>) -> impl IntoElement {
    room::bind_title_keys(&state);
    view()
        .relative()
        .z_index(5)
        .w_full()
        .flex_shrink_0()
        .flex_col()
        .child(row)
}

/// A root without the UI bundle has no title row: only its height, which
/// still moves the window.
pub(crate) fn title_strip(state: AppState) -> impl IntoElement {
    view()
        .test_id("title-row")
        .style_when(
            move || state.fullscreen_reading.get(),
            |style| style.hidden(),
        )
        .h(px(tokens::TITLE_ROW_H))
        .w_full()
        .bg(move || tokens::palette().room)
        .window_drag(true)
}

pub(crate) fn room_region<M>(regions: impl IntoChild<M>) -> impl IntoElement {
    view()
        .test_id("room")
        .relative()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .child(regions)
}

/// Settings covers this instead of replacing it, so the mounted editor keeps
/// its native state.
pub(crate) fn workspace_region<M>(state: AppState, regions: impl IntoChild<M>) -> impl IntoElement {
    let open = move || settings::is_open(&state);
    view()
        .test_id("workspace")
        .flex_1()
        .w_full()
        .min_h(px(0.0))
        .flex_row()
        .disabled(open.clone())
        .accessibility_elements_hidden(open.clone())
        // `visibility: hidden` keeps frames (and the editor model) while
        // Win32's wheel latch and macOS's key view loop skip the subtree.
        .style_when(open.clone(), |style| style.invisible())
        .pointer_events(move || surface_pointer(!open()))
        .child(regions)
}

/// Only the rail re-keys, on the breakpoint or the language; the document
/// stage stays mounted.
pub(crate) fn rail_region(state: AppState) -> impl IntoElement {
    let language = language_of(&state);
    let layout = live_layout();
    let palette = shared(&state).palette;
    view()
        .relative()
        .z_index(4)
        .flex_shrink_0()
        .h(relative(1.0))
        .flex_col()
        .child(each(
            move || vec![(layout.get(), language.get())],
            |(layout, language)| (layout_code(*layout), language_code(*language)),
            move |row: ReadSignal<(Layout, Language)>, _| {
                let (layout, language) = row.get_untracked();
                rail::rail(state.clone(), language, layout, palette)
            },
        ))
}

pub(crate) fn stage_region(state: AppState) -> impl IntoElement {
    let language = language_of(&state);
    let status = shared(&state).status;
    stage::stage(state, language, live_layout(), status)
}

/// Settings overlaid over the still-mounted room; `AppState::open_settings`
/// blurs the editor and makes it read-only while covered.
pub(crate) fn settings_region(state: AppState) -> impl IntoElement {
    let language = language_of(&state);
    let status = shared(&state).status;
    let closed_state = state.clone();
    let open_state = state.clone();
    view()
        .absolute()
        .inset_0()
        .z_index(1)
        .flex_col()
        .style_when(
            move || !settings::is_open(&closed_state),
            |style| style.hidden(),
        )
        .child(when(
            move || settings::is_open(&open_state),
            move || settings_layer(state.clone(), language, status),
        ))
}

pub(crate) fn overlay_region(state: AppState) -> impl IntoElement {
    let language = language_of(&state);
    view()
        .absolute()
        .child(copy_region(state, language, overlay_layer))
}

fn settings_layer(
    state: AppState,
    language: Memo<Language>,
    status: notices::StatusPresence,
) -> impl IntoElement {
    view()
        .test_id("settings-layer")
        .absolute()
        .inset_0()
        .z_index(1)
        .flex_col()
        .bg(move || tokens::palette().room)
        .child(copy_region(state, language, move |state, language| {
            settings::page(state, language, status)
        }))
}

/// The shell's own width in points, as laid out (single source of truth for
/// live breakpoints).
pub fn client_width() -> Signal<f32> {
    global::<f32>()
}

/// Client width to lay out for: measured shell width, or `window().width`
/// before first layout. Reading it subscribes.
pub fn client_width_now() -> f32 {
    let measured = client_width().get();
    if measured > 0.0 {
        measured
    } else {
        window().width.0
    }
}

/// The sidebar's drawn push width in client points. Narrow always publishes
/// the strip's width because its opened panel is an overlay.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SidebarWidth(pub(super) f32);

impl Default for SidebarWidth {
    fn default() -> Self {
        Self(tokens::RAIL_W)
    }
}

pub(super) fn sidebar_width() -> Signal<SidebarWidth> {
    global::<SidebarWidth>()
}

pub(super) fn sidebar_width_now() -> f32 {
    sidebar_width().get().0
}

pub(super) fn stage_width() -> f32 {
    (client_width_now() - sidebar_width_now()).max(0.0)
}

pub(super) fn field_overlays_source(state: &AppState) -> bool {
    match state.surface() {
        FieldSurface::None => false,
        FieldSurface::Preview => state.active_view() == DocumentView::Split,
        _ => true,
    }
}

fn layout_code(layout: Layout) -> u8 {
    match layout {
        Layout::Wide => 0,
        Layout::Medium => 1,
        Layout::Narrow => 2,
    }
}

fn surface_pointer(open: bool) -> PointerEvents {
    if open {
        PointerEvents::Auto
    } else {
        PointerEvents::None
    }
}
