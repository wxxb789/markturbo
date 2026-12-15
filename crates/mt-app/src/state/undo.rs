//! The per-tab edit history the source editor's Undo and Redo walk.
//!
//! `nsh`'s `Editor` keeps its undo stack inside its mounted component, so a
//! tab switch, a view-track replacement or a rebuild would take the tab's
//! history with it. The history therefore lives beside the tab: one
//! [`EditHistory`] in the tab's session record, fed by every edit the app
//! makes to the text and reset when the tab adopts a disk version. The
//! mount-free data keeps `Mod+Z` working wherever the tab is shown.

use super::*;

impl AppState {
    /// Note that the tab's text changed from `before` to `after`.
    pub(crate) fn record_edit(&self, tab_id: u64, before: &str, after: &str) {
        self.update_tab_session(tab_id, |session| {
            session.undo.borrow_mut().record(before, after);
        });
    }

    /// Mark the current text as the file's: a verified save leaves this.
    pub(crate) fn mark_history_clean(&self, tab_id: u64) {
        self.update_tab_session(tab_id, |session| {
            session.undo.borrow_mut().mark_clean();
        });
    }

    /// Mark the history position a save snapshot captured as the file's,
    /// even when newer edits have moved past it: undoing back to that
    /// snapshot must clear the dirty mark again.
    pub(crate) fn mark_history_clean_at(&self, tab_id: u64, serial: u64) {
        self.update_tab_session(tab_id, |session| {
            session.undo.borrow_mut().mark_clean_at(serial);
        });
    }

    /// Seal the tab's current history position and return it: an
    /// asynchronous save captures this snapshot, so a keystroke arriving
    /// while it is in flight starts a new step with a distinct serial
    /// instead of growing the saved step.
    pub(crate) fn snapshot_history_position(&self, tab_id: u64) -> u64 {
        self.update_tab_session(tab_id, |session| {
            session.undo.borrow_mut().snapshot_position()
        })
    }

    /// Whether the tab's current text is the one at its clean position.
    pub(crate) fn history_is_clean(&self, tab_id: u64) -> bool {
        self.with_tab_session(tab_id, |session| {
            session.is_some_and(|session| session.undo.borrow().is_clean())
        })
    }

    /// Record a Revision accept as its own history step, tagged with the
    /// change, so taking the decision back removes exactly it.
    pub(crate) fn record_revision_edit(
        &self,
        tab_id: u64,
        change_id: u32,
        before: &str,
        after: &str,
    ) {
        self.update_tab_session(tab_id, |session| {
            session
                .undo
                .borrow_mut()
                .record_revision(change_id, before, after);
        });
    }

    /// Follow a Revision revert: drop the step its accept wrote and rebase
    /// the edits made since, so undo cannot replay the reverted change.
    pub(crate) fn revert_revision_edit(
        &self,
        tab_id: u64,
        change_id: u32,
        before: &str,
        after: &str,
    ) {
        self.update_tab_session(tab_id, |session| {
            session
                .undo
                .borrow_mut()
                .revert_revision(change_id, before, after);
        });
    }

    /// Forget the tab's history. `clean` is true when the text now matches
    /// disk (an adopted version), false for a recovered buffer that never
    /// did.
    pub(crate) fn reset_history(&self, tab_id: u64, clean: bool) {
        self.update_tab_session(tab_id, |session| {
            let mut history = session.undo.borrow_mut();
            if clean {
                history.reset();
            } else {
                history.reset_dirty();
            }
        });
    }

    /// Take the active tab's newest edit back. Never touches the disk and
    /// never clears the conflict flag: the buffer is still the user's, and
    /// the file may still differ.
    pub(crate) fn undo_active(&self) -> bool {
        self.walk_history(true)
    }

    /// Put the active tab's newest undone edit back, the counterpart of
    /// [`Self::undo_active`].
    pub(crate) fn redo_active(&self) -> bool {
        self.walk_history(false)
    }

    fn walk_history(&self, undo: bool) -> bool {
        let Some(tab) = self.active_tab() else {
            return false;
        };
        let current = tab.text.get_untracked();
        let (edit, clean) = self.update_tab_session(tab.id, |session| {
            let mut history = session.undo.borrow_mut();
            let edit = if undo {
                history.undo(&current)
            } else {
                history.redo(&current)
            };
            (edit, history.is_clean())
        });
        let Some(edit) = edit else {
            return false;
        };
        let next_text = SharedString::from(edit.text);
        batch(|| {
            tab.text.set(next_text.clone());
            tab.dirty.set(!clean);
        });
        tab.revision.update(|revision| *revision += 1);
        self.note_edit(tab.id);
        self.restore_caret_after_undo(&tab, &next_text, edit.caret);
        true
    }

    /// Put the mounted editor's caret where the walked step's edit starts,
    /// once the editor has taken the new text. The editor receives the value
    /// on a later frame, so the caret is set a frame later and only while
    /// the text is still the one this walk wrote.
    fn restore_caret_after_undo(&self, tab: &Tab, text: &str, caret: usize) {
        let Some((id, editor)) = self.mounted_source_editor() else {
            return;
        };
        if id != tab.id {
            return;
        }
        let position = position_at_byte(text, caret);
        let version = tab.revision.get_untracked();
        let revision = tab.revision;
        request_animation_frame(move |_| {
            if revision.get_untracked() != version {
                return;
            }
            let Some(api) = editor.api::<EditorApi>() else {
                return;
            };
            api.set_selections(vec![EditorSelection::caret(position)]);
        });
    }
}

/// Where byte `offset` of `text` sits as an editor line and UTF-16 column.
fn position_at_byte(text: &str, offset: usize) -> EditorPosition {
    let offset = text.floor_char_boundary(offset.min(text.len()));
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let column = text[line_start..offset]
        .chars()
        .map(char::len_utf16)
        .sum::<usize>() as u32;
    EditorPosition::new(line, column)
}
