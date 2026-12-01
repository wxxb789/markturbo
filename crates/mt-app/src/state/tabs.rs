//! The tab list and the one per-tab session record the slices share: the
//! finished Review result and its binding, the field's open state, why a
//! Review could not be prepared, and the Revision session.

use super::*;

/// Everything one tab's Review and Revision surfaces keep between visits.
/// One record per tab, written and shown through one pair of helpers and
/// dropped by one removal, so a closed tab can never leave one of its values
/// behind.
#[derive(Clone, Default)]
pub(super) struct TabSession {
    /// The tab's finished Review result (`tab_id` is this tab's).
    pub(super) view: Option<ReviewView>,
    /// The binding that result was answered under.
    pub(super) binding: Option<ReviewOrigin>,
    /// Whether the tab left its Review field open.
    pub(super) review_open: bool,
    /// Why the tab's last Review attempt could not be prepared.
    pub(super) unavailable: Option<ReviewUnavailable>,
    /// The tab's Revision session.
    pub(super) revision: RevisionSession,
}

impl TabSession {
    /// Whether the record holds nothing worth keeping: such a record is not
    /// stored, so the map holds only tabs with live session state.
    fn is_empty(&self) -> bool {
        self.view.is_none()
            && self.binding.is_none()
            && !self.review_open
            && self.unavailable.is_none()
            && self.revision.is_empty()
    }
}

impl RevisionSession {
    /// Whether every part of the session is its default.
    fn is_empty(&self) -> bool {
        self.context.is_none()
            && self.ledger.is_none()
            && self.decisions == RevisionDecisions::default()
            && self.questions.is_empty()
            && self.hunks.is_empty()
            && self.status.is_none()
            && self.not_applied == 0
    }
}

impl AppState {
    pub fn active_tab(&self) -> Option<Tab> {
        let active = self.active.get()?;
        self.tabs
            .with(|tabs| tabs.iter().find(|tab| tab.id == active).cloned())
    }

    /// The stored record of `tab_id`, or a default one.
    pub(super) fn tab_session(&self, tab_id: u64) -> TabSession {
        self.tab_sessions
            .borrow()
            .get(&tab_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Read `tab_id`'s record through a borrow; `None` when the tab keeps no
    /// session state.
    pub(super) fn with_tab_session<R>(
        &self,
        tab_id: u64,
        read: impl FnOnce(Option<&TabSession>) -> R,
    ) -> R {
        read(self.tab_sessions.borrow().get(&tab_id))
    }

    /// Store `session` under `tab_id`; an empty record is dropped instead, so
    /// the one map never accumulates tabs that keep nothing.
    pub(super) fn put_tab_session(&self, tab_id: u64, session: TabSession) {
        if session.is_empty() {
            self.tab_sessions.borrow_mut().remove(&tab_id);
        } else {
            self.tab_sessions.borrow_mut().insert(tab_id, session);
        }
    }

    /// Read-modify-store `tab_id`'s record in place. The shown signals are
    /// untouched: a writer shows exactly the field it changed, never the
    /// whole record.
    pub(super) fn update_tab_session<R>(
        &self,
        tab_id: u64,
        update: impl FnOnce(&mut TabSession) -> R,
    ) -> R {
        let mut sessions = self.tab_sessions.borrow_mut();
        let mut session = sessions.remove(&tab_id).unwrap_or_default();
        let updated = update(&mut session);
        if !session.is_empty() {
            sessions.insert(tab_id, session);
        }
        updated
    }

    /// Forget `tab_id`'s record outright.
    pub(super) fn remove_tab_session(&self, tab_id: u64) {
        self.tab_sessions.borrow_mut().remove(&tab_id);
    }

    /// Save the shown session state under the tab it belongs to.
    pub(super) fn store_shown_tab_session(&self, tab_id: u64) {
        let mut session = self.tab_session(tab_id);
        // Only this tab's own result and binding join the record: a probe's
        // tab-less view lives on screen alone, and a shown binding cleared
        // for a waiting consent is not a tab's own.
        if let Some(view) = self
            .review_view
            .get_untracked()
            .filter(|view| view.tab_id == Some(tab_id))
        {
            session.view = Some(view);
        }
        let binding = *self.review_binding.borrow();
        if let Some(binding) = binding.filter(|binding| binding.tab_id == tab_id) {
            session.binding = Some(binding);
        }
        session.review_open = self.review_open.get_untracked();
        session.unavailable = self.review_unavailable.get_untracked();
        session.revision = self.shown_revision_session();
        self.put_tab_session(tab_id, session);
    }

    /// Load `tab_id`'s record onto the screen: the signals every Review and
    /// Revision surface reads. The Review field's open state is not part of
    /// this — the first activation of a tab never touches it (a probe may
    /// have opened the field before the document landed), and a switch sets
    /// it from the record separately ([`Self::load_review_open`]). A shown
    /// result the record does not hold — no tab (a probe's) or one already
    /// this tab's — stays, and staleness is recomputed on the way in, so an
    /// edit made while another tab was on screen shows on the result's
    /// return.
    pub(super) fn load_tab_session(&self, tab_id: u64) {
        let session = self.tab_session(tab_id);
        // A shown result with no tab (a probe's) or one already this tab's
        // stays when the record has none: a load must not clear it.
        let shown = self
            .review_view
            .get_untracked()
            .filter(|view| view.tab_id.is_none_or(|tab| tab == tab_id));
        self.show_tab_session(&session);
        if session.view.is_none()
            && let Some(view) = shown
        {
            self.review_view.set(Some(view));
        }
        self.mark_review_stale(tab_id);
    }

    /// Show `tab_id`'s stored Review-field open state (a tab switch; the
    /// first activation keeps what is on screen).
    pub(super) fn load_review_open(&self, tab_id: u64) {
        self.review_open.set(self.tab_session(tab_id).review_open);
    }

    /// Put every field of `session` on screen (a tab switch), except the
    /// Review field's open state ([`Self::load_review_open`]).
    fn show_tab_session(&self, session: &TabSession) {
        self.review_view.set(session.view.clone());
        *self.review_binding.borrow_mut() = session.binding;
        self.review_unavailable.set(session.unavailable);
        self.show_revision_session(&session.revision);
    }

    /// The Revision state the shown signals hold now, as a session.
    fn shown_revision_session(&self) -> RevisionSession {
        RevisionSession {
            context: self.revision_context.borrow().clone(),
            ledger: self.revision_ledger.borrow().clone(),
            decisions: self.revision_decisions.get_untracked(),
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
        self.revision_decisions.set(session.decisions.clone());
        self.revision_not_applied.set(session.not_applied);
        self.revision_questions.set(session.questions.clone());
        self.revision_hunks.set(session.hunks.clone());
        self.revision_status.set(session.status.clone());
        self.revision_status_error.set(session.status_error);
    }

    /// Write `tab_id`'s Revision session. Shown only while that tab is
    /// active, so a background tab's answer never replaces the screen's.
    pub(super) fn write_revision_session(&self, tab_id: u64, revision: RevisionSession) {
        self.update_tab_session(tab_id, |session| session.revision = revision.clone());
        if self.active.get_untracked() == Some(tab_id) {
            self.show_revision_session(&revision);
        }
    }

    /// Save the shown Revision state under the tab it belongs to.
    pub(super) fn store_shown_revision_session(&self, tab_id: u64) {
        let revision = self.shown_revision_session();
        self.update_tab_session(tab_id, |session| session.revision = revision);
    }

    /// Load `tab_id`'s Revision session onto the screen; an unknown tab shows
    /// nothing of the previous tab's.
    pub(super) fn load_revision_session(&self, tab_id: u64) {
        let revision = self.tab_session(tab_id).revision;
        self.show_revision_session(&revision);
    }

    /// Record why the active tab's Review could not be prepared.
    pub(super) fn set_review_unavailable(&self, reason: ReviewUnavailable) {
        self.review_unavailable.set(Some(reason));
        if let Some(tab_id) = self.active.get_untracked() {
            self.update_tab_session(tab_id, |session| session.unavailable = Some(reason));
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
        self.update_tab_session(tab_id, |session| session.unavailable = None);
        if self.active.get_untracked() == Some(tab_id) {
            self.review_unavailable.set(None);
        }
    }

    /// Put a finished Review result where it belongs: into the tab it was
    /// answered for, and on screen when that tab is the active one. A result
    /// with no tab (a probe's) only replaces what is on screen; a background
    /// tab's answer never touches this tab's display.
    pub(super) fn set_review_result(&self, view: ReviewView, binding: Option<ReviewOrigin>) {
        if let Some(tab_id) = view.tab_id {
            self.update_tab_session(tab_id, |session| {
                session.view = Some(view.clone());
                session.binding = binding;
            });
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

    pub(super) fn clear_review_wait_notice(&self) {
        if !self.review_wait_notice.replace(false) {
            return;
        }
        if self.pending_undo.borrow().is_some() {
            self.status
                .update(|message| message.text = SharedString::default());
            self.status_generation.begin();
        } else {
            self.clear_status();
        }
    }
}
