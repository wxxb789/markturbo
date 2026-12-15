//! Keyboard focus: the layer stack's document hand-off, editor mounts and the retry.

use super::*;

impl AppState {
    /// Ask the column to align `line` in `tab_id` with its reading position.
    /// Use [`Self::focus_document_line_instant`] for frequent or keyboard navigation.
    pub fn focus_document_line(&self, tab_id: u64, line: u32) {
        self.request_document_line(tab_id, line, true);
    }

    /// Ask the source column to level `line` (from 0) of tab `tab_id` at once.
    /// Use for frequent or keyboard-driven navigation.
    pub fn focus_document_line_instant(&self, tab_id: u64, line: u32) {
        self.request_document_line(tab_id, line, false);
    }

    fn request_document_line(&self, tab_id: u64, line: u32, animated: bool) {
        let request = self.document_focus.get().request.wrapping_add(1);
        self.document_focus.set(DocumentFocus {
            tab: tab_id,
            line,
            animated,
            request,
            from_reading: false,
        });
    }

    /// Level the source editor at the line the reading surface was showing,
    /// as the hand-off into editing asks: unlike a docked surface's request,
    /// this one levels the column with no Review, Revision or comparison open.
    pub(super) fn handoff_document_line(&self, tab_id: u64, line: u32) {
        let request = self.document_focus.get().request.wrapping_add(1);
        self.document_focus.set(DocumentFocus {
            tab: tab_id,
            line,
            animated: false,
            request,
            from_reading: true,
        });
    }

    /// Record the source editor `ui::document` mounted for `tab`: the one
    /// whose live selection `Review selection` reviews.
    pub fn attach_source_editor(&self, tab: u64, editor: ComponentRef<Editor>) {
        self.source_editor.set(Some((tab, editor)));
    }

    /// The mounted source editor and the tab it edits.
    pub(super) fn mounted_source_editor(&self) -> Option<SourceEditor> {
        self.source_editor.get()
    }

    /// Clear the pending editor focus when it is `tab`'s: its tab is gone,
    /// or its document took the keyboard.
    pub(super) fn drop_pending_editor_focus(&self, tab: u64) {
        if self.pending_editor_focus.get() == Some(tab) {
            self.pending_editor_focus.set(None);
        }
    }

    /// Clear the pending editor focus outright: the active tab is about to
    /// change.
    pub(super) fn clear_pending_editor_focus(&self) {
        self.pending_editor_focus.set(None);
    }

    pub fn attach_document_view(&self, tab: u64, view: ElementRef) {
        self.document_view.set(Some((tab, view)));
    }

    pub(crate) fn attach_reading_view(&self, tab: u64, view: ElementRef) {
        self.reading_view.set(Some((tab, view)));
    }

    pub fn attach_guard_view(&self, view: ElementRef) {
        self.guard_view.set(Some(view));
    }

    pub fn attach_compare_view(&self, view: ElementRef) {
        self.compare_view.set(Some(view));
    }

    pub fn attach_palette_view(&self, view: ElementRef) {
        self.palette_view.set(Some(view));
    }

    /// Awaits a platform picker's answer, then gives the keyboard back to the
    /// app's own window: the picker is owned by the surface's hidden window,
    /// which keeps the foreground after it closes, so the visible window has
    /// to ask for it again or every key is lost.
    pub(crate) async fn pick_with_focus<T>(&self, picked: impl Future<Output = T>) -> T {
        let answer = picked.await;
        #[cfg(any(test, feature = "test-vault"))]
        let _ = blocking(crate::test_vault::wait_for_picker_gate).await;
        if let Some(window) = self.main_window.borrow().clone() {
            window.focus();
        }
        #[cfg(any(test, feature = "test-vault"))]
        crate::test_vault::note_picker_focus_return();
        self.focus_editor();
        answer
    }

    /// The topmost open layer, else the active pane's editor or document
    /// view; the pane never switches. The caret never moves.
    pub fn focus_editor(&self) {
        self.pending_editor_focus.set(None);
        let Some(active) = self.active_id() else {
            return;
        };
        if self.focus_open_layer() {
            return;
        }
        // A mount can complete before the next retry or after the last one.
        // Make it aware of the request as soon as the target is missing.
        self.pending_editor_focus.set(Some(active));
        self.retry_document_focus(active, Self::FOCUS_RETRY_FRAMES);
    }

    /// Frames for the eager retry; a late mount can still take focus.
    pub const FOCUS_RETRY_FRAMES: u8 = 6;

    pub(crate) fn focus_on_document_mount(&self, tab: u64) {
        if self.pending_editor_focus.get() == Some(tab) && self.active_id_untracked() == Some(tab) {
            self.pending_editor_focus.set(None);
            self.focus_editor();
        }
    }

    fn focus_open_layer(&self) -> bool {
        if self.title_menu_is_open() {
            return true;
        }
        if self.guard_is_open() {
            if let Some(view) = self.guard_view.get() {
                view.focus();
                #[cfg(test)]
                self.focus_last.set(Some(FocusTarget::Guard));
            }
            return true;
        }
        if self.consent_open() {
            return true;
        }
        if self.palette_is_open() {
            if let Some(view) = self.palette_view.get() {
                view.focus();
                #[cfg(test)]
                self.focus_last.set(Some(FocusTarget::Palette));
            }
            return true;
        }
        if self.settings_is_open() {
            return true;
        }
        if self.compare_is_open() {
            if let Some(view) = self.compare_view.get() {
                view.focus();
                #[cfg(test)]
                self.focus_last.set(Some(FocusTarget::Compare));
            }
            return true;
        }
        false
    }

    /// Whether an open layer above the document owns the keyboard, so
    /// [`focus_editor`](Self::focus_editor) must not put it behind that layer.
    fn editor_focus_blocked(&self) -> bool {
        self.settings_is_open() || self.guard_is_open() || self.consent_open()
    }

    fn retry_document_focus(&self, active: u64, frames_left: u8) {
        let reading = self.shows_full_preview();
        let focused = if reading {
            self.focus_mounted_document(active, &self.reading_view)
        } else {
            self.focus_mounted_editor(active)
        };
        if focused {
            self.pending_editor_focus.set(None);
            return;
        }
        if frames_left == 0 {
            if !reading {
                self.focus_mounted_document(active, &self.document_view);
            }
            return;
        }
        // A tab or a dock change mounts its replacement in a later commit.
        // Keep the retry under the app, not the closing layer's binding.
        let state = self.clone();
        self.owner.run(|| {
            request_animation_frame(move |_| {
                if state.pending_editor_focus.get() != Some(active)
                    || state.active_id() != Some(active)
                {
                    return;
                }
                if state.focus_open_layer() {
                    state.pending_editor_focus.set(None);
                    return;
                }
                state.retry_document_focus(active, frames_left - 1);
            });
        });
    }

    fn focus_mounted_document(
        &self,
        active: u64,
        target: &Cell<Option<(u64, ElementRef)>>,
    ) -> bool {
        if self.editor_focus_blocked() {
            return false;
        }
        let Some((_, view)) = target
            .get()
            .filter(|(tab, view)| *tab == active && view.node().is_some())
        else {
            return false;
        };
        view.focus();
        #[cfg(test)]
        self.focus_last.set(Some(FocusTarget::Document(active)));
        true
    }

    fn focus_mounted_editor(&self, active: u64) -> bool {
        if self.editor_focus_blocked() {
            return false;
        }
        let Some(api) = self
            .source_editor
            .get()
            .filter(|(tab, _)| *tab == active)
            .and_then(|(_, editor)| editor.api::<EditorApi>())
        else {
            return false;
        };
        api.focus();
        #[cfg(test)]
        self.focus_last.set(Some(FocusTarget::Editor));
        true
    }

    /// Take the keyboard focus from the mounted source editor, if it has it:
    /// a card that floats over the room (consent, the close guard) owns
    /// Enter, Escape and Tab, which the focused editor would otherwise take
    /// first (its keys are the newest bindings while it is focused).
    pub fn blur_source_editor(&self) {
        if let Some(api) = self
            .source_editor
            .get()
            .and_then(|(_, editor)| editor.api::<EditorApi>())
        {
            api.blur();
        }
    }
}
