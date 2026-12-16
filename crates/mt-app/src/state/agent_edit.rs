//! Inline agent edit: freeze the selected bytes, disclose and authorize one
//! built-in local adapter run, then present its single-span proposal for
//! Accept or Reject.
//!
//! The proposal is validated by [`RevisionProposal`] and placed by
//! [`RevisionLedger`], so a later edit elsewhere in the document moves the
//! span with it and an edit inside it refuses the write. Accept writes only
//! those bytes, marks the tab dirty and records one ordinary undo step; it
//! never saves. Reject touches neither the buffer nor its dirty state.

use mt_core::agent_edit::{
    AgentEditAction, AgentEditApi, AgentEditConsent, AgentEditDisclosure, AgentEditError,
    AgentEditProvider, AgentEditRequest, AgentEditRuntime, PreparedAgentEdit,
};
use mt_core::review::{
    ByteRange, SourceSnapshot,
    revision::{RevisionChange, RevisionEdit, RevisionLimits, RevisionProposal},
};

use super::tabs::TabSession;
use super::*;

/// The tab and snapshot one inline agent edit was frozen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AgentEditOrigin {
    pub(crate) tab_id: u64,
    pub(crate) snapshot: SourceSnapshot,
}

/// One prepared run waiting behind the consent card.
pub(crate) struct PendingAgentEdit {
    pub(crate) prepared: PreparedAgentEdit,
    pub(crate) consent: AgentEditConsent,
    pub(crate) origin: AgentEditOrigin,
    pub(crate) range: (usize, usize),
    pub(crate) selection: String,
    pub(crate) stamp: Option<FileStamp>,
}

/// The shown proposal: the exact bytes it would replace and the replacement.
#[derive(Clone, Debug)]
pub struct AgentEditView {
    pub tab_id: u64,
    pub before: String,
    pub after: String,
    /// The tab revision the proposal was validated against. Any edit after
    /// this refuses Accept, not only an edit inside the selected span.
    pub(crate) revision: u64,
}

impl AppState {
    /// Open the inline agent bar so a quick action or a custom instruction can
    /// be chosen. Nothing is disclosed until one is invoked.
    pub fn open_agent_edit(&self) {
        self.agent_edit_bar_open.set(true);
        self.agent_edit_status.set(None);
    }

    /// Close the bar and discard any proposal without touching the buffer.
    pub fn dismiss_agent_edit(&self) {
        if let Some(tab_id) = self.active_id_untracked() {
            self.cancel_agent_edit_owned_by(tab_id);
        } else {
            self.agent_edit_prepare.supersede();
            self.agent_edit_preparing.set(None);
        }
        self.clear_agent_edit_proposal();
        self.agent_edit_bar_open.set(false);
        self.clear_agent_edit_status();
    }

    /// Whether the docked inline agent surface belongs to the field.
    pub fn agent_edit_field_open(&self) -> bool {
        self.agent_edit_bar_open.get()
            || self.agent_edit_busy()
            || self.agent_edit_active_view().is_some()
    }

    /// The shown proposal when it belongs to the active tab.
    pub(crate) fn agent_edit_active_view(&self) -> Option<AgentEditView> {
        // Read the proposal first so a render that has no active tab yet still
        // subscribes to it: the tab arrives later, the proposal after that.
        let view = self.agent_edit_view.with(Clone::clone);
        let active = self.active_id()?;
        view.filter(|view| view.tab_id == active)
    }

    /// An inline agent edit is in flight on the active tab.
    pub fn agent_edit_busy(&self) -> bool {
        let Some(active) = self.active_id() else {
            return false;
        };
        self.agent_edit_request
            .owner_tracked()
            .is_some_and(|origin| origin.tab_id == active)
            || self
                .agent_edit_preparing
                .with(|preparing| *preparing == Some(active))
    }

    pub(crate) fn agent_edit_view_tracked(&self) -> Option<AgentEditView> {
        self.agent_edit_view.with(Clone::clone)
    }

    /// The shown proposal when it belongs to `tab_id`.
    pub(crate) fn agent_edit_view_for(&self, tab_id: u64) -> Option<AgentEditView> {
        self.agent_edit_view
            .with(|view| view.as_ref().filter(|view| view.tab_id == tab_id).cloned())
    }

    /// The exact range the proposal would still replace in `tab_id`'s current
    /// text, or `None` once an edit touched it.
    pub(crate) fn agent_edit_removed_range(&self, tab_id: u64) -> Option<(usize, usize)> {
        self.agent_edit_view_for(tab_id)?;
        let tab = self.tab_untracked(tab_id)?;
        let current = tab.text.get();
        let ledger = self.agent_edit_ledger.borrow();
        let range = ledger.as_ref()?.current_range(0, &current)?;
        Some((range.start, range.end))
    }

    /// Invoke a quick action on the active editor's non-empty selection.
    pub fn start_agent_edit(&self, action: AgentEditAction) {
        let instruction = self.agent_edit_instruction.get();
        self.start_agent_edit_with(action, &instruction);
    }

    /// Invoke `action` with `instruction` on the active editor's selection.
    pub fn start_agent_edit_with(&self, action: AgentEditAction, instruction: &str) {
        self.agent_edit_bar_open.set(true);
        let language = self.settings.get().language;
        if self.agent_edit_request.in_flight() {
            // A new request on this tab supersedes the run in flight; another
            // tab's run is not this tab's to kill.
            let active = self.active_id_untracked();
            let owned = self
                .agent_edit_request
                .owner()
                .is_some_and(|origin| Some(origin.tab_id) == active);
            if owned {
                if let Some(tab_id) = active {
                    self.cancel_agent_edit_owned_by(tab_id);
                }
            } else {
                self.set_agent_edit_status(flow_copy::S::AgentEditBusy.text(language), true);
                return;
            }
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let text = tab.text.get().to_string();
        let Some((start, end)) = self.selection_in(&tab, &text) else {
            self.set_agent_edit_status(flow_copy::S::AgentEditSelectionNeeded.text(language), true);
            return;
        };
        self.begin_agent_edit(tab, &text, (start, end), action, instruction, language);
    }

    /// Freeze `range` of `text` and prepare one adapter run. Split from
    /// [`start_agent_edit_with`](Self::start_agent_edit_with) so a headless
    /// test can drive the same path without a mounted editor. Only the
    /// allocation-light request validation runs here; image discovery,
    /// hashing, scratch creation and argv verification run on a worker thread
    /// and return through the app's async task, so no filesystem I/O blocks
    /// the UI thread.
    pub(crate) fn begin_agent_edit(
        &self,
        tab: Tab,
        text: &str,
        range: (usize, usize),
        action: AgentEditAction,
        instruction: &str,
        language: Language,
    ) {
        let (start, end) = range;
        let snapshot = SourceSnapshot::new(tab.revision.get(), 0);
        let include_context = self.agent_edit_include_context.get();
        let request = match AgentEditRequest::new(
            text,
            snapshot,
            start,
            end,
            action,
            instruction,
            include_context,
        ) {
            Ok(request) => request,
            Err(error) => {
                self.set_agent_edit_status(agent_edit_scope_text(language, error), true);
                return;
            }
        };
        let runtime = match self.agent_edit_runtime() {
            Ok(runtime) => runtime,
            Err(_) => {
                self.set_agent_edit_status(flow_copy::S::AgentEditUnavailable.text(language), true);
                return;
            }
        };
        let workspace = self.with_workspace_root(|root| root.map(Path::to_path_buf));
        let stamp = (!tab.untitled).then(|| tab.loaded.borrow().stamp.clone());
        let origin = AgentEditOrigin {
            tab_id: tab.id,
            snapshot,
        };
        let selection = request.selection().to_owned();
        let ticket = self.agent_edit_prepare.begin();
        self.agent_edit_preparing.set(Some(tab.id));
        self.set_agent_edit_status(flow_copy::S::AgentEditPreparing.text(language), false);
        let state = self.clone();
        let request = request.clone();
        let call = AgentEditPrepare {
            origin,
            range,
            selection,
            stamp,
            language,
        };
        self.spawn_task(async move {
            let prepared = blocking(move || runtime.prepare(&request, workspace.as_deref())).await;
            match prepared {
                Ok(Ok(prepared)) => state.finish_agent_edit_prepare(ticket, call, prepared),
                Ok(Err(error)) => {
                    if state.accept_agent_edit_prepare(ticket, call.origin.tab_id) {
                        state.set_agent_edit_status(
                            agent_edit_prepare_text(call.language, error),
                            true,
                        );
                    }
                }
                Err(_) => {
                    if state.accept_agent_edit_prepare(ticket, call.origin.tab_id) {
                        state.set_agent_edit_status(
                            flow_copy::S::AgentEditPrepareFailed.text(call.language),
                            true,
                        );
                    }
                }
            }
        });
    }

    /// Whether this preparation still owns the newest ticket, clearing the
    /// busy marker when it does.
    fn accept_agent_edit_prepare(&self, ticket: Ticket, tab_id: u64) -> bool {
        if !self.agent_edit_prepare.accepts(ticket) {
            return false;
        }
        if self.agent_edit_preparing.get_untracked() == Some(tab_id) {
            self.agent_edit_preparing.set(None);
        }
        true
    }

    /// Land a prepared run: only on its still-active, unedited tab, and only
    /// when no other consent card is waiting. The hash, verification and
    /// scratch creation already happened on the worker thread.
    fn finish_agent_edit_prepare(
        &self,
        ticket: Ticket,
        call: AgentEditPrepare,
        prepared: PreparedAgentEdit,
    ) {
        let AgentEditPrepare {
            origin,
            range,
            selection,
            stamp,
            language,
        } = call;
        if !self.accept_agent_edit_prepare(ticket, origin.tab_id) {
            return;
        }
        if self.active_id_untracked() != Some(origin.tab_id) {
            self.clear_agent_edit_status_for(origin.tab_id);
            return;
        }
        let Some(tab) = self.tab(origin.tab_id) else {
            return;
        };
        if tab.revision.get_untracked() != origin.snapshot.revision {
            self.set_agent_edit_status(flow_copy::S::AgentEditStale.text(language), true);
            return;
        }
        if self.pending_consent_kind().is_some() {
            self.set_agent_edit_status(flow_copy::S::AgentEditBusy.text(language), true);
            return;
        }
        let disclosure = SharedString::from(format!(
            "{} {}",
            prepared.disclosure().image().profile(),
            prepared.disclosure().image().profile_version()
        ));
        self.clear_agent_edit_status();
        self.show_pending_consent(PendingConsent::agent_edit(
            PendingAgentEdit {
                prepared,
                consent: AgentEditConsent::new(),
                origin,
                range,
                selection,
                stamp,
            },
            disclosure,
        ));
    }

    /// Withdraw the waiting inline agent consent.
    pub fn cancel_agent_edit(&self) {
        self.cancel_pending_consent_of(RequestKind::AgentEdit);
        if let Some(tab_id) = self.active_id_untracked() {
            self.cancel_agent_edit_prepare_for(tab_id);
        }
    }

    /// What the waiting inline agent consent discloses, when one waits.
    pub(crate) fn pending_agent_edit_disclosure(&self) -> Option<AgentEditDisclosure> {
        self.with_pending_agent_edit(|pending| pending.prepared.disclosure())
    }

    /// Cancel the inline agent edit the active tab owns: the consent card, the
    /// in-flight run (whose process tree is killed), and any proposal.
    pub fn cancel_active_agent_edit(&self) {
        if let Some(tab_id) = self.active_id_untracked() {
            self.cancel_agent_edit_owned_by(tab_id);
        }
    }

    pub(super) fn cancel_agent_edit_owned_by(&self, tab_id: u64) {
        let language = self.settings.get().language;
        let cancelled_prepare = self.cancel_agent_edit_prepare_for(tab_id);
        if self
            .with_pending_agent_edit(|pending| pending.origin.tab_id)
            .is_some_and(|owner| owner == tab_id)
        {
            self.take_pending_agent_edit();
        }
        let mut cancelled_run = false;
        if self
            .agent_edit_request
            .owner()
            .is_some_and(|origin| origin.tab_id == tab_id)
            && let Some(cancelled) = self.agent_edit_request.cancel()
        {
            cancelled.store(true, Ordering::Release);
            cancelled_run = true;
        }
        if self
            .agent_edit_view
            .with_untracked(|view| view.as_ref().is_some_and(|view| view.tab_id == tab_id))
        {
            self.clear_agent_edit_proposal();
        }
        if cancelled_run || cancelled_prepare {
            self.set_agent_edit_status_for(
                tab_id,
                flow_copy::S::AgentEditCancelled.text(language),
                false,
            );
        } else {
            self.clear_agent_edit_status_for(tab_id);
        }
    }

    /// Discard a preparation running for `tab_id`, returning whether one was.
    fn cancel_agent_edit_prepare_for(&self, tab_id: u64) -> bool {
        if self.agent_edit_preparing.get_untracked() != Some(tab_id) {
            return false;
        }
        self.agent_edit_prepare.supersede();
        self.agent_edit_preparing.set(None);
        true
    }

    /// Spend one-use consent and run the prepared adapter off the UI thread.
    pub fn send_agent_edit(&self) {
        let language = self.settings.get().language;
        let Some(pending) = self.take_pending_agent_edit() else {
            return;
        };
        let PendingAgentEdit {
            prepared,
            mut consent,
            origin,
            range,
            selection,
            stamp,
        } = pending;
        let authorization = match prepared.authorize(&mut consent) {
            Ok(authorization) => authorization,
            Err(error) => {
                self.set_agent_edit_status(
                    flow_copy::failed(flow_copy::S::AgentEditConsentRejected, language, &error),
                    true,
                );
                return;
            }
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let ticket = self
            .agent_edit_request
            .begin(origin, Some(Arc::clone(&cancelled)));
        let state = self.clone();
        let call = AgentEditCall {
            origin,
            range,
            selection,
            stamp,
        };
        self.spawn_task(async move {
            let result = blocking(move || prepared.execute(authorization, &cancelled)).await;
            if !state.agent_edit_request.owns(ticket) {
                return;
            }
            state.agent_edit_request.finish(ticket);
            let tab_id = call.origin.tab_id;
            match result {
                Ok(Ok(replacement)) => state.present_agent_edit(call, replacement.into_text()),
                Ok(Err(error)) => state.set_agent_edit_edit_error(tab_id, error),
                Err(error) => state.set_agent_edit_status_for(
                    tab_id,
                    flow_copy::failed(flow_copy::S::AgentEditFailed, language, &error),
                    true,
                ),
            }
        });
    }

    /// Show the validated single-span proposal, refusing a stale buffer or a
    /// file that changed on disk during the run.
    fn present_agent_edit(&self, call: AgentEditCall, replacement: String) {
        let language = self.settings.get().language;
        let Some(tab) = self.tab(call.origin.tab_id) else {
            return;
        };
        let current = tab.text.get_untracked().to_string();
        let range = call.range;
        let unchanged = tab.revision.get_untracked() == call.origin.snapshot.revision
            && current
                .get(range.0..range.1)
                .is_some_and(|bytes| bytes == call.selection);
        if !unchanged {
            self.set_agent_edit_status_for(
                call.origin.tab_id,
                flow_copy::S::AgentEditStale.text(language),
                true,
            );
            return;
        }
        if agent_edit_disk_changed(&tab, call.stamp.as_ref()) {
            self.set_agent_edit_status_for(
                call.origin.tab_id,
                flow_copy::S::AgentEditDiskChanged.text(language),
                true,
            );
            return;
        }
        if replacement == call.selection {
            self.set_agent_edit_status_for(
                call.origin.tab_id,
                flow_copy::S::AgentEditNoChange.text(language),
                true,
            );
            return;
        }
        let range = match ByteRange::new(range.0 as u64, range.1 as u64) {
            Ok(range) => range,
            Err(_) => return,
        };
        let proposal = match RevisionProposal::validate(
            &current,
            call.origin.snapshot,
            vec![RevisionChange::new(
                "Inline agent edit.",
                vec![RevisionEdit::new(
                    range,
                    call.selection,
                    replacement.clone(),
                )],
            )],
            RevisionLimits::default(),
        ) {
            Ok(proposal) => proposal,
            Err(error) => {
                let text = match error {
                    mt_core::review::revision::RevisionError::NoOpEdit { .. } => {
                        flow_copy::S::AgentEditNoChange.text(language)
                    }
                    _ => flow_copy::S::AgentEditFailed.text(language),
                };
                self.set_agent_edit_status_for(call.origin.tab_id, text, true);
                return;
            }
        };
        let view = AgentEditView {
            tab_id: call.origin.tab_id,
            before: proposal.hunks()[0].expected_source().to_owned(),
            after: replacement,
            revision: call.origin.snapshot.revision,
        };
        *self.agent_edit_ledger.borrow_mut() = Some(RevisionLedger::new(view.tab_id, &proposal));
        *self.agent_edit_stamp.borrow_mut() = call.stamp;
        self.agent_edit_view.set(Some(view));
        self.set_agent_edit_status_for(
            call.origin.tab_id,
            flow_copy::S::AgentEditReady.text(language),
            false,
        );
    }

    /// Replace exactly the proposed bytes in memory. Never saves; records one
    /// ordinary undo step so `Mod+Z` restores the reviewed text.
    pub fn accept_agent_edit(&self) -> bool {
        let language = self.settings.get().language;
        let Some(view) = self.agent_edit_view_tracked() else {
            return false;
        };
        if self.active_id_untracked() != Some(view.tab_id) {
            self.set_agent_edit_status(flow_copy::S::AgentEditOtherTab.text(language), true);
            return false;
        }
        let Some(tab) = self.tab(view.tab_id) else {
            return false;
        };
        // Any edit anywhere after the proposal was shown refuses Accept: the
        // frozen SourceSnapshot is the authority, not only the selected span.
        if tab.revision.get_untracked() != view.revision {
            self.set_agent_edit_status(flow_copy::S::AgentEditStale.text(language), true);
            return false;
        }
        if !tab.untitled && agent_edit_disk_changed(&tab, self.agent_edit_stamp.borrow().as_ref()) {
            self.set_agent_edit_status(flow_copy::S::AgentEditDiskChanged.text(language), true);
            return false;
        }
        let current = tab.text.get_untracked().to_string();
        let next = {
            let mut slot = self.agent_edit_ledger.borrow_mut();
            let Some(ledger) = slot.as_mut() else {
                drop(slot);
                self.set_agent_edit_status(flow_copy::S::AgentEditCannotApply.text(language), true);
                return false;
            };
            if ledger.tab_id() != view.tab_id {
                drop(slot);
                self.set_agent_edit_status(flow_copy::S::AgentEditCannotApply.text(language), true);
                return false;
            }
            match ledger.set_applied(ChangeId(0), true, &current) {
                Ok(next) => next,
                Err(_) => {
                    drop(slot);
                    self.set_agent_edit_status(
                        flow_copy::S::AgentEditCannotApply.text(language),
                        true,
                    );
                    return false;
                }
            }
        };
        let Some(next) = next else {
            self.clear_agent_edit_proposal();
            return true;
        };
        let text = SharedString::from(next);
        batch(|| {
            tab.text.set(text.clone());
            tab.revision.update(|revision| *revision += 1);
            tab.dirty.set(true);
        });
        self.record_edit(view.tab_id, &current, &text);
        self.note_edit(view.tab_id);
        self.clear_agent_edit_proposal();
        self.set_agent_edit_status(flow_copy::agent_edit_applied(language), false);
        true
    }

    /// Discard the proposal. The buffer and its dirty state are untouched.
    pub fn reject_agent_edit(&self) {
        self.clear_agent_edit_proposal();
        self.clear_agent_edit_status();
    }

    pub(crate) fn clear_agent_edit_proposal(&self) {
        self.agent_edit_view.set(None);
        *self.agent_edit_ledger.borrow_mut() = None;
        *self.agent_edit_stamp.borrow_mut() = None;
    }

    fn clear_agent_edit_status(&self) {
        if let Some(tab_id) = self.active_id_untracked() {
            self.clear_agent_edit_status_for(tab_id);
        } else {
            self.clear_agent_edit_status_signals();
        }
    }

    fn clear_agent_edit_status_signals(&self) {
        self.agent_edit_status.set(None);
        self.agent_edit_status_error.set(false);
    }

    fn set_agent_edit_status(&self, text: impl Into<SharedString>, error: bool) {
        let text = text.into();
        if let Some(tab_id) = self.active_id_untracked() {
            self.set_agent_edit_status_for(tab_id, text, error);
        } else {
            self.agent_edit_status.set(Some(text));
            self.agent_edit_status_error.set(error);
        }
    }

    /// Store a notice with the tab it belongs to; only that tab's shown field
    /// sees it.
    fn set_agent_edit_status_for(&self, tab_id: u64, text: impl Into<SharedString>, error: bool) {
        let text = text.into();
        self.update_tab_session(tab_id, |session| {
            session.agent_edit_status = Some((text.clone(), error));
        });
        if self.active_id_untracked() == Some(tab_id) {
            self.agent_edit_status.set(Some(text));
            self.agent_edit_status_error.set(error);
        }
    }

    fn clear_agent_edit_status_for(&self, tab_id: u64) {
        self.update_tab_session(tab_id, |session| session.agent_edit_status = None);
        if self.active_id_untracked() == Some(tab_id) {
            self.clear_agent_edit_status_signals();
        }
    }

    /// Copy the shown inline agent state into `tab_id`'s record on a switch.
    pub(super) fn store_shown_agent_edit(&self, _tab_id: u64, session: &mut TabSession) {
        session.agent_edit_open = self.agent_edit_bar_open.get_untracked();
        session.agent_edit_status = self
            .agent_edit_status
            .get_untracked()
            .map(|text| (text, self.agent_edit_status_error.get_untracked()));
    }

    /// Show `tab_id`'s recorded inline agent field state on a switch.
    pub(super) fn load_agent_edit_session(&self, tab_id: u64) {
        let session = self.tab_session(tab_id);
        self.agent_edit_bar_open.set(session.agent_edit_open);
        match session.agent_edit_status {
            Some((text, error)) => {
                self.agent_edit_status.set(Some(text));
                self.agent_edit_status_error.set(error);
            }
            None => self.clear_agent_edit_status_signals(),
        }
    }

    fn set_agent_edit_edit_error(&self, tab_id: u64, error: AgentEditError) {
        let language = self.settings.get().language;
        let text = match error {
            AgentEditError::Cancelled => flow_copy::S::AgentEditCancelled.text(language),
            _ => flow_copy::S::AgentEditFailed.text(language),
        };
        self.set_agent_edit_status_for(tab_id, text, error != AgentEditError::Cancelled);
    }

    /// The runtime a production invocation uses: the shared model settings and
    /// credential, the built-in manifest and discovery hints.
    fn agent_edit_runtime(&self) -> Result<AgentEditRuntime, AgentEditError> {
        #[cfg(test)]
        if let Some(runtime) = self.agent_edit_runtime_for_test.borrow().as_ref() {
            return Ok(runtime.clone());
        }
        let settings = self.settings_snapshot();
        let prepared = PreparedReview::from_settings(&settings, self.credential_vault())
            .map_err(|_| AgentEditError::ProviderConfigInvalid)?;
        let config = prepared.model_config();
        let api = match config.provider() {
            mt_core::model::Provider::OpenAiChat => AgentEditApi::OpenAiCompletions,
            mt_core::model::Provider::OpenAiResponses => AgentEditApi::OpenAiResponses,
            mt_core::model::Provider::AnthropicMessages => AgentEditApi::AnthropicMessages,
        };
        let provider = AgentEditProvider::new(
            api,
            config.endpoint().base_url(),
            config.model(),
            prepared.credential_secret(),
        )?;
        Ok(AgentEditRuntime::new(provider))
    }

    /// Install the deterministic stub runtime for a headless test.
    #[cfg(test)]
    pub(crate) fn install_agent_edit_runtime_for_test(&self, runtime: AgentEditRuntime) {
        *self.agent_edit_runtime_for_test.borrow_mut() = Some(runtime);
    }

    /// Freeze `start..end` of the active document without a mounted editor.
    #[cfg(test)]
    pub(crate) fn begin_agent_edit_for_test(
        &self,
        start: usize,
        end: usize,
        action: AgentEditAction,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let text = tab.text.get().to_string();
        let language = self.settings.get().language;
        self.begin_agent_edit(tab, &text, (start, end), action, "", language);
    }
}

/// What the background task needs to land its answer: the frozen origin, the
/// exact bytes it may replace, and the disk stamp captured at preparation.
#[derive(Clone, Debug)]
struct AgentEditCall {
    origin: AgentEditOrigin,
    range: (usize, usize),
    selection: String,
    stamp: Option<FileStamp>,
}

/// The frozen context a preparation returns with, carried into
/// [`AppState::finish_agent_edit_prepare`] as one value.
struct AgentEditPrepare {
    origin: AgentEditOrigin,
    range: (usize, usize),
    selection: String,
    stamp: Option<FileStamp>,
    language: Language,
}

fn agent_edit_disk_changed(tab: &Tab, stamp: Option<&FileStamp>) -> bool {
    stamp.is_some_and(|stamp| !stamp.matches(&tab.path))
}

fn agent_edit_scope_text(language: Language, error: AgentEditError) -> &'static str {
    match error {
        AgentEditError::SelectionEmpty => flow_copy::S::AgentEditSelectionNeeded.text(language),
        AgentEditError::SelectionWholeDocument => flow_copy::S::AgentEditWholeFile.text(language),
        _ => flow_copy::S::AgentEditSelectionNeeded.text(language),
    }
}

fn agent_edit_prepare_text(language: Language, error: AgentEditError) -> &'static str {
    match error {
        AgentEditError::ImageNotDiscoverable | AgentEditError::ImageNotApproved => {
            flow_copy::S::AgentEditUnavailable.text(language)
        }
        _ => flow_copy::S::AgentEditPrepareFailed.text(language),
    }
}
