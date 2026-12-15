//! Document camera: half-viewport top inset compensation and smooth line glide.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_base::editor::{Editor, EditorApi, EditorPosition};
use nsh_core::prelude::*;

use crate::{state::AppState, ui::motion};

/// The camera's glide in flight, if any. A new target, the user's own scroll
/// and the user's typing end it.
#[derive(Clone, Default)]
pub(super) struct Glide(Rc<RefCell<Option<Spawned<()>>>>);

impl Glide {
    /// Ends the glide in flight, leaving the column where it is.
    pub(super) fn stop(&self) {
        if let Some(task) = self.0.borrow_mut().take() {
            task.cancel();
        }
    }

    fn run(&self, task: Spawned<()>) {
        self.stop();
        *self.0.borrow_mut() = Some(task);
    }
}

/// Bind the camera's focus effect and half-viewport top inset compensation for
/// `tab_id` on `editor`. Returns `(glide, inset_room)`.
///
/// The camera waits one animation frame so the half-viewport inset is laid out
/// before measuring the editor's reveal target. On mount, a pre-existing camera
/// request cuts directly instead of replaying a glide.
pub(super) fn attach_camera(
    state: &AppState,
    tab_id: u64,
    editor: ComponentRef<Editor>,
    viewport: Signal<f32>,
) -> (Glide, Memo<f32>) {
    let glide = Glide::default();
    let camera_glide = glide.clone();
    let camera_state = state.clone();
    let mounting = Cell::new(true);
    let last_request = Cell::new(None);
    effect(move || {
        let mounted = mounting.replace(false);
        let focus = camera_state.document_focus.get();
        if last_request.replace(Some(focus.request)) == Some(focus.request) {
            return;
        }
        let instant = mounted || !focus.animated;
        if focus.tab != tab_id || (!camera_state.docked_surfaces() && !focus.from_reading) {
            return;
        }
        let glide = camera_glide.clone();
        request_animation_frame(move |_| level_line(editor, &glide, focus.line, instant));
    });

    let inset_state = state.clone();
    let room = computed(move || inset(&inset_state, tab_id, viewport.get()));
    // The inset is room above the text, not a jump: shift scroll offset by the
    // inset delta in the same update so text stays put before the glide starts.
    let held = Cell::new(0.0f32);
    effect(move || {
        let now = room.get();
        let before = held.replace(now);
        if now == before {
            return;
        }
        if let Some(api) = editor.api::<EditorApi>() {
            let offset = api.scroll_offset();
            api.set_scroll_offset(Point::new(offset.x, offset.y + px(now - before)));
        }
    });

    (glide, room)
}

// The editor clamps scroll at zero, so centering an early line needs space
// above the first row. Opening a field without a camera request adds no inset.
fn inset(state: &AppState, tab: u64, visible: f32) -> f32 {
    if visible > 0.0 && state.docked_surfaces() && state.document_focus.get().tab == tab {
        visible / 2.0
    } else {
        0.0
    }
}

fn level_line(editor: ComponentRef<Editor>, glide: &Glide, line: u32, instant: bool) {
    let Some(api) = editor.api::<EditorApi>() else {
        return;
    };
    glide.stop();
    let position = EditorPosition::new(line, 0);
    if instant || motion::reduced_motion() {
        api.reveal_position(position, true);
        return;
    }
    let from = api.scroll_offset();
    // Measure the editor's own reveal target, then restore the starting offset
    // so measuring or retargeting a glide does not jump to its end.
    api.reveal_position(position, true);
    let to = api.scroll_offset().y.0;
    api.set_scroll_offset(from);
    if (to - from.y.0).abs() < 0.5 {
        return;
    }
    glide.run(spawn(glide_to(editor, from.y.0, to)));
}

async fn glide_to(editor: ComponentRef<Editor>, from: f32, to: f32) {
    let start = nsh_core::time::now();
    let mut own = [from, from];
    loop {
        timer(motion::CAMERA_TICK).await;
        let Some(api) = editor.api::<EditorApi>() else {
            return;
        };
        let at = api.scroll_offset().y.0;
        // Late native scroll reports can still show the previous tick or the
        // probe reveal, so neither counts as a user scroll.
        if own
            .iter()
            .chain(std::iter::once(&to))
            .all(|set| (at - set).abs() > 1.0)
        {
            return;
        }
        let elapsed = (nsh_core::time::now() - start).as_secs_f32() * 1000.0;
        let finished = motion::reduced_motion() || elapsed >= motion::CAMERA_MS;
        let y = if finished {
            to
        } else {
            from + (to - from) * motion::camera_progress(elapsed)
        };
        api.set_scroll_offset(Point::new(px(0.0), px(y)));
        own = [own[1], y];
        if finished {
            return;
        }
    }
}
