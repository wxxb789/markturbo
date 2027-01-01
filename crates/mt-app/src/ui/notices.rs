//! Owner lane: notices.
//!
//! Everything the app says when things are not calm: the recovery banner for a
//! checkpointed buffer, the external-change conflict with its disk comparison,
//! the destructive close and quit guard, and the quiet status line at the foot
//! of the column.
//!
//! The copy and drawing are TSX (`app/notices/`, `app/guard/`) over
//! `bridge/notices.rs` and `bridge/guard.rs`; these are the Rust places they
//! mount in, with the motion, key bindings and focus handles.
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

use mt_core::{recovery::RecoveredRecord, settings::Language};
use nsh_core::prelude::*;

use crate::{
    host::slot_with,
    state::AppState,
    ui::{prims, tokens::SPACE_4},
};

mod guard;
#[path = "notices_conflict.rs"]
mod notices_conflict;
#[path = "notices_status.rs"]
mod notices_status;

pub use guard::{guard, guard_is_open};
pub(crate) use notices_conflict::{
    compare_open, compared_summary, conflict_banner, conflict_decorations, disk_missing,
    has_conflict, step_difference, toggle_compare,
};
use notices_status::field_overlay_inset;
pub(crate) use notices_status::{
    StatusPresence, status_line, status_line_at, status_motion, undo_max_width,
};

/// Whether a recovered checkpoint is waiting.
pub fn has_recovery(state: &AppState) -> bool {
    !state.recovery_records.get().is_empty()
}

/// The checkpoints the banner lists: the last non-empty set, so a banner that
/// is fading out keeps its rows.
pub(crate) fn listed_recoveries() -> Signal<Listed> {
    global::<Listed>()
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Listed(pub(crate) Vec<RecoveredRecord>);

/// The recovery banner: unsaved work that survived a crash or a quick quit.
/// One row per checkpoint, each with its own Restore and Discard.
pub fn recovery_banner(state: AppState, _language: Language) -> impl IntoElement {
    let rows = listed_recoveries();
    effect({
        let state = state.clone();
        move || {
            let records = state.recovery_records.get();
            if !records.is_empty() {
                rows.set(Listed(records));
            }
        }
    });
    view()
        .test_id("recovery-banner")
        .w_full()
        .flex_col()
        .pt(px(SPACE_4))
        .pr(move || px(field_overlay_inset(&state)))
        .child(slot_with("recovery", |place| place.w_full().flex_col()))
        .child(banner_rule())
}

/// The hairline a banner uses to separate itself from the document.
pub fn banner_rule() -> impl IntoElement {
    view().w_full().pt(px(SPACE_4)).child(prims::hairline())
}
