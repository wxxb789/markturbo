//! The tab list and the per-tab session records the slices share: Review results,
//! Revision sessions and Review-unavailable reasons.

use super::*;

impl AppState {
    pub fn active_tab(&self) -> Option<Tab> {
        let active = self.active.get()?;
        self.tabs
            .with(|tabs| tabs.iter().find(|tab| tab.id == active).cloned())
    }

    /// The Revision state the shown signals hold now, as a session.
    fn shown_revision_session(&self) -> RevisionSession {
        RevisionSession {
            context: self.revision_context.borrow().clone(),
            ledger: self.revision_ledger.borrow().clone(),
            session: crate::ui::revision::shown_session(),
            not_applied: self.revision_not_applied.get_untracked(),
            questions: self.revision_questions.get_untracked(),
            hunks: self.revision_hunks.get_untracked(),
            status: self.revision_status.get_untracked(),
            status_error: self.revision_status_error.get_untracked(),
        }
    }

    /// Put `session` on screen: the signals the Revision field reads.
    pub(super) fn show_revision_session(&self, session: &RevisionSession) {
        *self.revision_context.borrow_mut() = session.context.clone();
        *self.revision_ledger.borrow_mut() = session.ledger.clone();
        crate::ui::revision::show_session(session.session.clone());
        self.revision_not_applied.set(session.not_applied);
        self.revision_questions.set(session.questions.clone());
        self.revision_hunks.set(session.hunks.clone());
        self.revision_status.set(session.status.clone());
        self.revision_status_error.set(session.status_error);
    }

    /// Write `session` under `tab_id`; show it only while that tab is active,
    /// so a background tab's answer never replaces the screen's.
    pub(super) fn write_revision_session(&self, tab_id: u64, session: RevisionSession) {
        if session.context.is_none()
            && session.ledger.is_none()
            && session.session == crate::ui::revision::Session::default()
            && session.questions.is_empty()
            && session.hunks.is_empty()
            && session.status.is_none()
            && session.not_applied == 0
        {
            self.revision_sessions.borrow_mut().remove(&tab_id);
        } else {
            self.revision_sessions
                .borrow_mut()
                .insert(tab_id, session.clone());
        }
        if self.active.get_untracked() == Some(tab_id) {
            self.show_revision_session(&session);
        }
    }

    /// Save the shown Revision state under the tab it belongs to.
    pub(super) fn store_shown_revision_session(&self, tab_id: u64) {
        self.write_revision_session(tab_id, self.shown_revision_session());
    }

    /// Load `tab_id`'s Revision session onto the screen; an unknown tab shows
    /// nothing of the previous tab's.
    pub(super) fn load_revision_session(&self, tab_id: u64) {
        let session = self
            .revision_sessions
            .borrow()
            .get(&tab_id)
            .cloned()
            .unwrap_or_default();
        self.show_revision_session(&session);
    }

    /// Save the shown Review-unavailable state under the tab it belongs to.
    pub(super) fn store_shown_review_unavailable(&self, tab_id: u64) {
        match self.review_unavailable.get_untracked() {
            Some(reason) => {
                self.review_unavailable_tabs
                    .borrow_mut()
                    .insert(tab_id, reason);
            }
            None => {
                self.review_unavailable_tabs.borrow_mut().remove(&tab_id);
            }
        }
    }

    /// Show `tab_id`'s Review-unavailable state; an unknown tab shows none.
    pub(super) fn load_review_unavailable(&self, tab_id: u64) {
        let reason = self.review_unavailable_tabs.borrow().get(&tab_id).copied();
        self.review_unavailable.set(reason);
    }

    /// Record why the active tab's Review could not be prepared.
    pub(super) fn set_review_unavailable(&self, reason: ReviewUnavailable) {
        self.review_unavailable.set(Some(reason));
        if let Some(tab_id) = self.active.get_untracked() {
            self.review_unavailable_tabs
                .borrow_mut()
                .insert(tab_id, reason);
        }
    }

    /// Clear the active tab's Review-unavailable state (what cancel and close
    /// do).
    pub(super) fn clear_review_unavailable(&self) {
        if let Some(tab_id) = self.active.get_untracked() {
            self.clear_review_unavailable_for(tab_id);
        } else {
            self.review_unavailable.set(None);
        }
    }

    /// Clear `tab_id`'s Review-unavailable state; the shown signal only when
    /// that tab is the one on screen.
    pub(super) fn clear_review_unavailable_for(&self, tab_id: u64) {
        self.review_unavailable_tabs.borrow_mut().remove(&tab_id);
        if self.active.get_untracked() == Some(tab_id) {
            self.review_unavailable.set(None);
        }
    }

    /// Put a finished Review result where it belongs: under the tab it was
    /// answered for, and on screen when that tab is the active one. A result
    /// with no tab (a probe's) only replaces what is on screen; a background
    /// tab's answer never touches this tab's display.
    pub(super) fn set_review_result(&self, view: ReviewView, binding: Option<ReviewOrigin>) {
        if let Some(tab_id) = view.tab_id {
            self.review_views.borrow_mut().insert(tab_id, view.clone());
            match binding {
                Some(binding) => {
                    self.review_bindings.borrow_mut().insert(tab_id, binding);
                }
                None => {
                    self.review_bindings.borrow_mut().remove(&tab_id);
                }
            }
        }
        if view
            .tab_id
            .is_none_or(|tab_id| self.active.get() == Some(tab_id))
        {
            self.review_view.set(Some(view));
            if binding.is_some() {
                *self.review_binding.borrow_mut() = binding;
            }
        }
    }

    pub(super) fn refresh_review_busy(&self) {
        let owner = self
            .review_in_flight
            .borrow()
            .as_ref()
            .map(|origin| origin.tab_id);
        let active = self.active.get();
        self.review_busy
            .set(owner.is_some_and(|owner| active == Some(owner)));
        self.review_busy_elsewhere
            .set(owner.is_some_and(|owner| active != Some(owner)));
        if owner.is_none() {
            self.clear_review_wait_notice();
        }
    }

    pub(super) fn clear_review_wait_notice(&self) {
        if !self.review_wait_notice.replace(false) {
            return;
        }
        if self.pending_undo.borrow().is_some() {
            self.status
                .update(|message| message.text = SharedString::default());
            self.status_generation
                .set(self.status_generation.get_untracked().wrapping_add(1));
        } else {
            self.clear_status();
        }
    }

    pub(super) fn refresh_revision_busy(&self) {
        let owner = self
            .revision_cancellation
            .borrow()
            .as_ref()
            .map(|(tab_id, _)| *tab_id);
        let active = self.active.get();
        self.revision_busy
            .set(owner.is_some_and(|owner| active == Some(owner)));
        self.revision_busy_elsewhere
            .set(owner.is_some_and(|owner| active != Some(owner)));
    }

    fn review_result(&self, id: u64) -> Option<ReviewView> {
        self.review_views.borrow().get(&id).cloned()
    }

    /// Staleness is recomputed on the way in, so an edit made while another
    /// tab was on screen shows on the result's return.
    pub(super) fn load_review_result(&self, id: u64) {
        let stored = self.review_result(id);
        let shown = self
            .review_view
            .get_untracked()
            .filter(|view| view.tab_id.is_none_or(|tab| tab == id));
        self.review_view.set(stored.or(shown));
        match self.review_bindings.borrow().get(&id).copied() {
            Some(binding) => *self.review_binding.borrow_mut() = Some(binding),
            None => *self.review_binding.borrow_mut() = None,
        }
        self.mark_review_stale(id);
    }
}
