//! Per-tab Review session persistence, parking/restoration, staleness, field
//! visibility, and wait-notice coordination.

use super::super::*;
use super::{ReviewUnavailable, ReviewView};

/// Everything a preparing Review parks: the result on screen, the binding it
/// was answered under, and the selection scope it was prepared with.
/// [`AppState::cancel_review`] puts it all back.
pub(crate) struct ReviewSessionSnapshot {
    pub(crate) view: Option<ReviewView>,
    pub(crate) binding: Option<ReviewOrigin>,
    pub(crate) selection: Option<(usize, usize)>,
}

impl AppState {
    /// Park the Review session a new preparation replaces, once per
    /// preparation: a superseding preparation must not park what it already
    /// replaced.
    pub(super) fn park_review_session(&self) {
        let mut slot = self.review_snapshot.borrow_mut();
        if slot.is_some() {
            return;
        }
        *slot = Some(ReviewSessionSnapshot {
            view: self.review_view.get_untracked(),
            binding: *self.review_binding.borrow(),
            selection: self.review_selection.get(),
        });
    }

    /// Put a parked session back, then recompute its staleness against the
    /// document's current revision: an edit while the new consent card was
    /// open leaves the restored result stale.
    pub(super) fn restore_review_session(&self, session: ReviewSessionSnapshot) {
        self.clear_review_unavailable();
        match (session.view, session.binding) {
            (Some(view), binding) => self.set_review_result(view, binding),
            (None, binding) => {
                self.review_view.set(None);
                *self.review_binding.borrow_mut() = binding;
                if let Some(binding) = binding {
                    self.update_tab_session(binding.tab_id, |session| {
                        session.binding = Some(binding);
                    });
                }
            }
        }
        self.review_selection.set(session.selection);
        // The Revision session was never parked: record the shown session
        // before reading the store, so the newest decisions and reading
        // position come back with the proposal. A proposal that arrived
        // while the card waited is the store's newest and comes back too.
        if let Some(tab_id) = self.active_id_untracked() {
            self.store_shown_revision_session(tab_id);
            self.load_revision_session(tab_id);
        }
        if let Some(binding) = *self.review_binding.borrow() {
            self.mark_review_stale(binding.tab_id);
        }
        if self.review_view.get_untracked().is_some() {
            self.review_open.set(true);
        } else {
            self.review_open.set(false);
            self.focus_editor();
        }
    }

    pub(in super::super) fn cancel_review_owned_by(&self, tab_id: u64) {
        let owned = self
            .review_request
            .owner()
            .is_some_and(|origin| origin.tab_id == tab_id);
        if !owned {
            return;
        }
        self.review_request.cancel();
        self.review_slot_idle();
    }

    /// Flip the tab's shown result to stale when its document moved past the
    /// revision the result was bound to.
    pub(in super::super) fn mark_review_stale(&self, id: u64) {
        let binding =
            self.with_tab_session(id, |session| session.and_then(|session| session.binding));
        let changed = binding.is_some_and(|binding| {
            binding.tab_id == id
                && self
                    .tab(id)
                    .is_none_or(|tab| tab.revision.get() != binding.snapshot.revision)
        });
        if !changed {
            return;
        }
        let stale = self.update_tab_session(id, |session| {
            let view = session.view.as_mut()?;
            view.status =
                crate::i18n::t(self.settings.get().language, crate::i18n::Key::ReviewStale)
                    .to_owned();
            view.stale = true;
            Some(view.clone())
        });
        if self.active_id() == Some(id)
            && let Some(stale) = stale
        {
            self.review_view.set(Some(stale));
        }
    }

    /// Hide the result without clearing it: the titlebar Review reopens it. A
    /// Revision on screen is a decision surface, not a reading pane, and its
    /// Close discards the proposal as before.
    pub fn close_review(&self) {
        self.review_open.set(false);
        self.clear_review_unavailable();
        if self.revision_busy() || self.revision_field_open_untracked() {
            self.reset_revision();
        }
        self.sync_undo_surface();
    }

    /// Whether the active tab's hidden Review result could be reopened:
    /// closing the field is not a discard, so the titlebar Review brings the
    /// result back before it prepares a new one.
    pub fn can_reopen_review(&self) -> bool {
        !self.review_open.get()
            && self
                .review_view
                .get()
                .is_some_and(|view| view.tab_id.is_none_or(|tab| self.active_id() == Some(tab)))
    }

    /// Reopen the hidden Review result for the active tab, if there is one.
    pub fn reopen_review(&self) -> bool {
        if !self.can_reopen_review() {
            return false;
        }
        self.review_open.set(true);
        self.sync_undo_surface();
        true
    }

    /// Whether a Review entry point must wait: a Review is in flight on
    /// another document, and this tab has no hidden result to reopen.
    pub fn review_start_waiting(&self) -> bool {
        self.review_busy_elsewhere() && !self.can_reopen_review()
    }

    pub(in super::super) fn notify_review_waiting(&self) {
        let surface = if self.review_open.get_untracked() {
            StatusSurface::Review
        } else {
            StatusSurface::Editor
        };
        self.notify_at(
            surface,
            StatusKind::Info,
            flow_copy::S::ReviewWaitingElsewhere.text(self.settings.get().language),
        );
        self.review_wait_notice.set(true);
    }

    /// Whether the Review field is showing: its result belongs to the tab on
    /// screen (or has no tab), or its preparation failed and the field
    /// explains it.
    pub(crate) fn review_field_open(&self) -> bool {
        let belongs = self
            .review_view
            .get()
            .is_none_or(|view| view.tab_id.is_none() || view.tab_id == self.active_id());
        (self.review_open.get() && belongs) || self.review_unavailable.get().is_some()
    }

    /// Whether the Review surface owns the status line: its field is open or
    /// its failure explains itself.
    pub(in super::super) fn review_surface_untracked(&self) -> bool {
        self.review_open.get_untracked() || self.review_unavailable.get_untracked().is_some()
    }

    /// Whether the Review wait notice is up.
    pub(in super::super) fn review_wait_notice_up(&self) -> bool {
        self.review_wait_notice.get()
    }

    /// A newer status line supersedes the Review wait notice.
    pub(in super::super) fn supersede_review_wait_notice(&self) {
        self.review_wait_notice.set(false);
    }

    /// Clear the Review wait notice: the slot it belongs to is idle.
    pub(in super::super) fn clear_review_wait_notice(&self) {
        if !self.review_wait_notice.replace(false) {
            return;
        }
        self.clear_status_text();
    }

    /// Clear the shown Review-unavailable state without touching any tab's
    /// record: the tab it belonged to is gone.
    pub(in super::super) fn clear_shown_review_unavailable(&self) {
        self.review_unavailable.set(None);
    }

    /// Drop the shown Review result and its binding: the tab they belonged
    /// to is gone.
    pub(in super::super) fn clear_shown_review_result(&self) {
        self.review_view.set(None);
        *self.review_binding.borrow_mut() = None;
    }

    /// The one Review request in flight, as the slot the request lifecycle
    /// drives.
    pub(in super::super) fn review_request_slot(&self) -> &RequestSlot<ReviewOrigin> {
        &self.review_request
    }

    /// Copy the shown Review state into `tab_id`'s record: only that tab's
    /// own result and binding join it, so a probe's tab-less view or a
    /// binding cleared for a waiting consent is never stored.
    pub(in super::super) fn store_shown_review(&self, tab_id: u64, session: &mut tabs::TabSession) {
        if let Some(view) = self
            .review_view
            .get_untracked()
            .filter(|view| view.tab_id == Some(tab_id))
        {
            session.view = Some(view);
        }
        if let Some(binding) = (*self.review_binding.borrow()).filter(|b| b.tab_id == tab_id) {
            session.binding = Some(binding);
        }
        session.review_open = self.review_open.get_untracked();
        session.unavailable = self.review_unavailable.get_untracked();
    }

    /// Put `session`'s Review state on screen (a tab switch).
    pub(in super::super) fn show_review(&self, session: &tabs::TabSession) {
        self.review_view.set(session.view.clone());
        *self.review_binding.borrow_mut() = session.binding;
        self.review_unavailable.set(session.unavailable);
    }

    /// Load `tab_id`'s recorded Review result onto the screen. A shown result
    /// the record does not hold — no tab (a probe's) or one already this
    /// tab's — stays.
    pub(in super::super) fn load_review_result(&self, tab_id: u64, session: &tabs::TabSession) {
        let shown = self
            .review_view
            .get_untracked()
            .filter(|view| view.tab_id.is_none_or(|tab| tab == tab_id));
        self.show_review(session);
        if session.view.is_none()
            && let Some(view) = shown
        {
            self.review_view.set(Some(view));
        }
    }

    /// Show `tab_id`'s stored Review-field open state (a tab switch; the
    /// first activation keeps what is on screen).
    pub(in super::super) fn load_review_open(&self, tab_id: u64) {
        self.review_open.set(self.tab_session(tab_id).review_open);
    }

    /// Record why the active tab's Review could not be prepared.
    pub(in super::super) fn set_review_unavailable(&self, reason: ReviewUnavailable) {
        self.review_unavailable.set(Some(reason));
        if let Some(tab_id) = self.active_id_untracked() {
            self.update_tab_session(tab_id, |session| session.unavailable = Some(reason));
        }
    }

    /// Clear the active tab's Review-unavailable state (what cancel and close
    /// do).
    pub(in super::super) fn clear_review_unavailable(&self) {
        if let Some(tab_id) = self.active_id_untracked() {
            self.clear_review_unavailable_for(tab_id);
        } else {
            self.review_unavailable.set(None);
        }
    }

    /// Clear `tab_id`'s Review-unavailable state; the shown signal only when
    /// that tab is the one on screen.
    pub(in super::super) fn clear_review_unavailable_for(&self, tab_id: u64) {
        self.update_tab_session(tab_id, |session| session.unavailable = None);
        if self.active_id_untracked() == Some(tab_id) {
            self.review_unavailable.set(None);
        }
    }

    /// Put a finished Review result where it belongs: into the tab it was
    /// answered for, and on screen when that tab is the active one. A result
    /// with no tab (a probe's) only replaces what is on screen; a background
    /// tab's answer never touches this tab's display.
    pub(in super::super) fn set_review_result(
        &self,
        view: ReviewView,
        binding: Option<ReviewOrigin>,
    ) {
        if let Some(tab_id) = view.tab_id {
            self.update_tab_session(tab_id, |session| {
                session.view = Some(view.clone());
                session.binding = binding;
            });
        }
        if view
            .tab_id
            .is_none_or(|tab_id| self.active_id() == Some(tab_id))
        {
            self.review_view.set(Some(view));
            if binding.is_some() {
                *self.review_binding.borrow_mut() = binding;
            }
        }
    }
}
