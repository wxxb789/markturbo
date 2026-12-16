//! The tab list and the one per-tab session record the slices share: the
//! finished Review result and its binding, the field's open state, why a
//! Review could not be prepared, the Revision session, and the tab's own
//! undo and redo history.

use super::*;

/// Everything one tab keeps between visits: its Review and Revision
/// surfaces, and the edit history the source editor's `Mod+Z` walks. One
/// record per tab, written and shown through one pair of helpers and dropped
/// by one removal, so a closed tab can never leave one of its values behind.
#[derive(Clone, Default)]
pub(super) struct TabSession {
    /// The tab's finished Review result (`tab_id` is this tab's).
    pub(super) view: Option<ReviewView>,
    /// The binding that result was answered under.
    pub(super) binding: Option<ReviewOrigin>,
    /// Whether the tab left its Review field open.
    pub(super) review_open: bool,
    /// Whether the tab left the inline agent field open.
    pub(super) agent_edit_open: bool,
    /// The tab's own inline agent notice and whether it is an error.
    pub(super) agent_edit_status: Option<(SharedString, bool)>,
    /// Why the tab's last Review attempt could not be prepared.
    pub(super) unavailable: Option<ReviewUnavailable>,
    /// The tab's Revision session.
    pub(super) revision: RevisionSession,
    /// The tab's text edits: the history that survives tab switches, view
    /// tracks and Settings, where the mounted editor's own stack would not.
    pub(super) undo: Rc<RefCell<EditHistory>>,
}

impl TabSession {
    /// Whether the record holds nothing worth keeping: such a record is not
    /// stored, so the map holds only tabs with live session state.
    fn is_empty(&self) -> bool {
        self.view.is_none()
            && self.binding.is_none()
            && !self.review_open
            && !self.agent_edit_open
            && self.agent_edit_status.is_none()
            && self.unavailable.is_none()
            && self.revision.is_empty()
            && !self.undo.borrow().has_state()
    }
}

impl AppState {
    pub fn active_tab(&self) -> Option<Tab> {
        let active = self.active.get()?;
        self.tabs
            .with(|tabs| tabs.iter().find(|tab| tab.id == active).cloned())
    }

    /// The active tab's id.
    pub(super) fn active_id(&self) -> Option<u64> {
        self.active.get()
    }

    /// [`Self::active_id`] without subscribing: for work off the render.
    pub(super) fn active_id_untracked(&self) -> Option<u64> {
        self.active.get_untracked()
    }

    /// The tab with `id`.
    pub(super) fn tab(&self, id: u64) -> Option<Tab> {
        self.tabs
            .with(|tabs| tabs.iter().find(|tab| tab.id == id).cloned())
    }

    /// [`Self::tab`] without subscribing: for work off the render.
    pub(super) fn tab_untracked(&self, id: u64) -> Option<Tab> {
        self.tabs
            .with_untracked(|tabs| tabs.iter().find(|tab| tab.id == id).cloned())
    }

    /// Every open tab.
    pub(super) fn open_tabs(&self) -> Vec<Tab> {
        self.tabs.get()
    }

    /// [`Self::open_tabs`] without subscribing: for work off the render.
    pub(super) fn open_tabs_untracked(&self) -> Vec<Tab> {
        self.tabs.get_untracked()
    }

    /// Every dirty tab: the documents a guarded close, quit or checkpoint
    /// covers.
    pub(super) fn dirty_tabs(&self) -> Vec<Tab> {
        self.open_tabs()
            .into_iter()
            .filter(|tab| tab.dirty.get())
            .collect()
    }

    /// Append `tab` to the tab list.
    pub(super) fn push_tab(&self, tab: Tab) {
        self.tabs.update(|tabs| tabs.push(tab));
    }

    /// Drop `id` from the tab list.
    pub(super) fn remove_tab(&self, id: u64) {
        self.tabs.update(|tabs| tabs.retain(|tab| tab.id != id));
        self.fullscreen_prior_panes.borrow_mut().remove(&id);
    }

    /// Clear the active tab: the last one closed.
    pub(super) fn clear_active(&self) {
        self.active.set(None);
    }

    /// Make `id` the active tab; the caller owns the surrounding session
    /// swap.
    pub(super) fn set_active_id(&self, id: u64) {
        self.active.set(Some(id));
    }

    /// The id a closed active tab hands the screen to: the last one open.
    pub(super) fn last_tab_id(&self) -> Option<u64> {
        self.tabs.get().last().map(|tab| tab.id)
    }

    /// Rename `id`'s tab as an untitled draft under `key`: a recovered
    /// untitled buffer's original identity.
    pub(super) fn make_tab_untitled(&self, id: u64, title: SharedString, key: RecoveryKey) {
        self.tabs.update(|tabs| {
            if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) {
                tab.untitled = true;
                tab.title = title;
                tab.recovery_key = key;
            }
        });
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
        self.store_shown_review(tab_id, &mut session);
        self.store_shown_agent_edit(tab_id, &mut session);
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
        self.load_review_result(tab_id, &session);
        self.show_revision_session(&session.revision);
        self.mark_review_stale(tab_id);
    }
}
