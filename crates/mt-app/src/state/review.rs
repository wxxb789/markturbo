//! Preparing, disclosing, sending, cancelling and reopening a Review, and the
//! manifest projection the consent card reads.

use super::*;

/// Everything a preparing Review parks: the result on screen, the binding it
/// was answered under, the selection scope it was prepared with, and the
/// Revision built from it. [`AppState::cancel_review`] puts it all back.
pub(crate) struct ReviewSessionSnapshot {
    pub(crate) view: Option<ReviewView>,
    pub(crate) binding: Option<ReviewOrigin>,
    pub(crate) selection: Option<(usize, usize)>,
}

/// A Review result reduced to the strings the panel shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReviewView {
    pub status: String,
    pub diagnostic: Option<String>,
    pub sections: Vec<ReviewSection>,
    pub findings: Vec<String>,
    pub questions: Vec<String>,
    /// Whether the source moved on after this result: the field says so, and
    /// the column keeps only the afterimage.
    pub stale: bool,
    /// The findings with their anchors intact: the field writes their line
    /// ranges and the column lights the anchored words.
    pub findings_anchored: Vec<ReviewFindingView>,
    /// The questions with priority and impact kept apart: the field orders
    /// them and shows one at a time.
    pub questions_detail: Vec<ReviewQuestionView>,
    /// The tab this result belongs to; the column lights findings only in
    /// that tab's text.
    pub tab_id: Option<u64>,
    /// Why the review failed, when it did: the field writes the plain
    /// diagnostic line the spec asks for.
    pub failure: Option<ReviewFailure>,
    /// Whether the reviewed Agent Skill package omitted a normally in-scope
    /// supporting file: the result is labelled partial, never complete.
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewSection {
    pub title: String,
    pub items: Vec<String>,
}

/// One grounded finding as the review field and the document's light need it.
///
/// `stated` decides where the light is: a stated finding makes the anchored
/// glyphs themselves emit, an inferred one makes the air beside them. The
/// location is the model's anchor as the core resolved it, so neither surface
/// can invent a source position.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewFindingView {
    pub stated: bool,
    pub text: String,
    pub location: Option<SourceLocation>,
}

/// One clarification question with its priority and impact kept apart.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewQuestionView {
    pub priority: ClarificationPriority,
    pub question: String,
    pub impact: Option<String>,
}

/// Why Review could not be prepared, so nothing left the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewUnavailable {
    /// No model provider or credential is configured.
    NotSetUp,
    /// The document or its context cannot form a review request.
    Unpreparable,
}

/// Why a sent Review produced no result, as the field's copy names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewFailure {
    /// The provider did not answer in time.
    Timeout,
    /// The answer could not be read as a review.
    Malformed,
    /// The wait was cancelled; nothing changed.
    Cancelled,
    /// Anything else, shown with the localized status and the detail.
    Other,
}

impl AppState {
    /// Prepare one Review: bind the frozen document request, resolve the
    /// configured endpoint and credential, and show the exact disclosure.
    /// Nothing leaves the machine until [`send_review`](Self::send_review).
    /// A Review in flight on another document waits its turn, and says so.
    pub fn start_review(&self) {
        if self.review_busy_elsewhere() {
            self.notify_review_waiting();
            return;
        }
        self.prepare_review(false);
    }

    /// Prepare one Review of exactly the active source editor's selection:
    /// the request, the disclosure and the bytes are the selected text's
    /// alone. Without a non-empty selection nothing is prepared.
    pub fn start_review_selection(&self) {
        if self.review_busy_elsewhere() {
            self.notify_review_waiting();
            return;
        }
        self.prepare_review(true);
    }

    /// The non-empty primary selection the mounted source editor of `tab`
    /// shows now, as byte offsets into `text`. A hidden editor's selection is
    /// not reviewable, and an editor for other text selects nothing.
    fn selection_in(&self, tab: &Tab, text: &str) -> Option<(usize, usize)> {
        if self.shows_full_preview() {
            return None;
        }
        let (owner, editor) = self.mounted_source_editor()?;
        let api = editor.api::<EditorApi>().filter(|_| owner == tab.id)?;
        // The editor holds the text with its line breaks as `\n`.
        if api.value() != text.replace("\r\n", "\n").replace('\r', "\n") {
            return None;
        }
        let primary = api.selections().pop()?;
        SourceSelection {
            anchor: (primary.anchor.line, primary.anchor.column),
            head: (primary.head.line, primary.head.column),
        }
        .byte_range(text)
    }

    /// [`start_review`](Self::start_review) for the whole document, or for
    /// the selection with `selection`.
    pub(super) fn prepare_review(&self, selection: bool) {
        // One Review is in flight app-wide. This tab's own request is
        // replaced, so its generation goes first; another document's request
        // is not this tab's to touch (the entry points wait and say why).
        let active = self.active_id_untracked();
        let owner = self.review_request.owner().map(|origin| origin.tab_id);
        if let Some(owner) = owner {
            if Some(owner) == active {
                self.cancel_review_owned_by(owner);
            } else {
                return;
            }
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let language = self.settings.get().language;
        let origin = ReviewOrigin {
            tab_id: tab.id,
            snapshot: SourceSnapshot::new(tab.revision.get(), 0),
        };
        let settings = self.settings_snapshot();
        let review_language = match settings.language {
            Language::Chinese => ReviewLanguage::SimplifiedChinese,
            Language::English => ReviewLanguage::English,
        };
        let prepared = match PreparedReview::from_settings(&settings, self.credential_vault()) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_model_failure(&error);
                self.set_review_unavailable(match error {
                    ReviewError::UnsupportedConfiguredProvider
                    | ReviewError::InvalidEndpoint { .. }
                    | ReviewError::CredentialAccess { .. }
                    | ReviewError::MissingCredential { .. }
                    | ReviewError::NoAvailableCredential => ReviewUnavailable::NotSetUp,
                    _ => ReviewUnavailable::Unpreparable,
                });
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewUnavailable,
                    language,
                    &error,
                ));
                return;
            }
        };
        let lens = ArtifactLens::infer_from_path(&tab.path);
        if selection && lens == ArtifactLens::AgentSkill {
            self.notify_held(SharedString::from(
                flow_copy::S::ReviewSkillWhole.text(language),
            ));
            return;
        }
        let text = tab.text.get().to_string();
        let captured = self.selection_in(&tab, &text);
        if selection && captured.is_none() {
            self.notify_held(SharedString::from(
                flow_copy::S::ReviewSelectionNeeded.text(language),
            ));
            return;
        }
        let range = captured.map(|(start, end)| start..end);
        let built = build_review_request(
            ReviewRequestBuildRequest::new(
                if selection {
                    ReviewTarget::Selection
                } else {
                    ReviewTarget::Document
                },
                lens,
                Some(&tab.path),
                &text,
                range.as_ref(),
                SourceSnapshot::new(tab.revision.get(), 0),
                tab.dirty.get(),
            )
            .with_skill_origin(tab.loaded.borrow().skill_origin.as_ref()),
        );
        let mut request = match built {
            Ok(built) => built.into_parts().0,
            Err(error) => {
                self.set_review_unavailable(ReviewUnavailable::Unpreparable);
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewRequestRejected,
                    language,
                    &error,
                ));
                return;
            }
        };
        // A selection leaves alone: Effective Agent Context belongs to the
        // whole artifact.
        if let Some(context) = self.resolved_context().filter(|_| !selection) {
            let selected = self.selected_context();
            if !selected.is_empty() && context.input.target == tab.path {
                let selected = match context.select_sources(&selected) {
                    Ok(selected) => selected,
                    Err(error) => {
                        self.notify_review_error(flow_copy::failed(
                            flow_copy::S::ContextSelectionRejected,
                            language,
                            &error,
                        ));
                        return;
                    }
                };
                request = match request.with_effective_agent_context(selected) {
                    Ok(request) => request,
                    Err(error) => {
                        self.notify_review_error(flow_copy::failed(
                            flow_copy::S::ContextRequestRejected,
                            language,
                            &error,
                        ));
                        return;
                    }
                };
            }
        }
        let context_included = request.effective_agent_context.is_some();
        let bound = match prepared.bind_document_request(request, review_language) {
            Ok(bound) => bound,
            Err(error) => {
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewRequestRejected,
                    language,
                    &error,
                ));
                return;
            }
        };
        let disclosure =
            crate::i18n::model_request_disclosure(settings.language, bound.disclosure());
        let manifest = self.review_manifest_of(&bound, &tab.path, context_included);
        // The selection is offered only where a selection can be bound: an
        // Agent Skill package is reviewed whole.
        let selectable = matches!(bound.request().source, ReviewSource::Document { .. });
        // Nothing past the validation can fail: park the session this
        // preparation replaces, then commit it.
        self.park_review_session();
        self.close_context();
        *self.review_binding.borrow_mut() = None;
        self.review_selection.set(captured.filter(|_| selectable));
        self.show_pending_consent(PendingConsent::review(
            bound,
            origin,
            SharedString::from(disclosure),
            manifest,
        ));
        self.review_open.set(true);
        self.sync_undo_surface();
    }

    /// Whether the waiting Review consent may be bound to the source
    /// selection captured when it was prepared (the `Selection` scope).
    pub fn review_consent_offers_selection(&self) -> bool {
        self.review_selection.get().is_some() && self.review_consent_target().is_some()
    }

    /// Whether the waiting Review consent may also be bound with its selected
    /// Effective Agent Context (the `Document + context` scope).
    pub fn review_consent_offers_context(&self) -> bool {
        self.review_consent_target()
            .is_some_and(|target| self.context_candidate(&target).is_some())
    }

    /// The file the waiting Review consent was bound for, while its tab is
    /// still open.
    fn review_consent_target(&self) -> Option<PathBuf> {
        let origin = self.with_pending_review(|_, origin| origin)?;
        self.tab(origin.tab_id).map(|tab| tab.path.clone())
    }

    /// The selected Effective Agent Context a binding for `target` may carry,
    /// when one is resolved and selected for that exact file. `Err` is the
    /// selection the request boundary rejects: the caller says so.
    fn context_selection(&self, target: &Path) -> Result<Option<SelectedContext>, String> {
        let Some(context) = self.resolved_context() else {
            return Ok(None);
        };
        if context.input.target != target {
            return Ok(None);
        }
        let selected = self.selected_context();
        if selected.is_empty() {
            return Ok(None);
        }
        context
            .select_sources(&selected)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// [`Self::context_selection`] without the error: what the UI polls to
    /// know whether the other scope is bindable at all.
    fn context_candidate(&self, target: &Path) -> Option<SelectedContext> {
        self.context_selection(target).ok().flatten()
    }

    /// The frozen Review behind the waiting consent, stripped back to its
    /// pre-context form, with the file it was bound for and its language.
    fn review_base(&self) -> Option<(PathBuf, ReviewRequest, ReviewLanguage)> {
        let target = self.review_consent_target()?;
        let (mut request, language) =
            self.with_pending_review(|bound, _| (bound.request().clone(), bound.language()))?;
        request.effective_agent_context = None;
        Some((target, request, language))
    }

    /// Re-arm the waiting Review consent for another outbound scope: rebuild
    /// the same frozen request over the captured selection, the whole
    /// document, or the document with the selected Effective Agent Context,
    /// and disclose the new scope. Nothing is authorized; the next send needs
    /// a fresh hold.
    pub fn set_review_consent_scope(&self, choice: ReviewScopeChoice) {
        let Some((target, base, language)) = self.review_base() else {
            return;
        };
        let Some(origin) = self.with_pending_review(|_, origin| origin) else {
            return;
        };
        let copy_language = self.settings.get().language;
        let scope = match choice {
            ReviewScopeChoice::Selection => {
                let Some((start, end)) = self.review_selection.get() else {
                    return;
                };
                match ByteRange::new(start as u64, end as u64) {
                    Ok(range) => ReviewScope::selection(range),
                    Err(error) => {
                        self.notify_review_error(flow_copy::failed(
                            flow_copy::S::ReviewRequestRejected,
                            copy_language,
                            &error,
                        ));
                        return;
                    }
                }
            }
            ReviewScopeChoice::Document | ReviewScopeChoice::DocumentWithContext => {
                match base.scope {
                    ReviewScope::Selection { .. } => ReviewScope::Document,
                    whole => whole,
                }
            }
        };
        let mut request = match ReviewRequest::new(base.lens, scope, base.source, base.snapshot) {
            Ok(request) => request,
            Err(error) => {
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewRequestRejected,
                    copy_language,
                    &error,
                ));
                return;
            }
        };
        if choice == ReviewScopeChoice::DocumentWithContext {
            let context = match self.context_selection(&target) {
                Ok(Some(context)) => context,
                Ok(None) => return,
                Err(error) => {
                    self.notify_review_error(flow_copy::failed(
                        flow_copy::S::ContextSelectionRejected,
                        copy_language,
                        &error,
                    ));
                    return;
                }
            };
            request = match request.with_effective_agent_context(context) {
                Ok(request) => request,
                Err(error) => {
                    self.notify_review_error(flow_copy::failed(
                        flow_copy::S::ContextRequestRejected,
                        copy_language,
                        &error,
                    ));
                    return;
                }
            };
        }
        let settings = self.settings_snapshot();
        let prepared = match PreparedReview::from_settings(&settings, self.credential_vault()) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_model_failure(&error);
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewUnavailable,
                    copy_language,
                    &error,
                ));
                self.cancel_review();
                return;
            }
        };
        let context_included = request.effective_agent_context.is_some();
        let bound = match prepared.bind_document_request(request, language) {
            Ok(bound) => bound,
            Err(error) => {
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewRequestRejected,
                    copy_language,
                    &error,
                ));
                self.cancel_review();
                return;
            }
        };
        let disclosure =
            crate::i18n::model_request_disclosure(settings.language, bound.disclosure());
        let manifest = self.review_manifest_of(&bound, &target, context_included);
        self.show_pending_consent(PendingConsent::review(
            bound,
            origin,
            SharedString::from(disclosure),
            manifest,
        ));
    }

    /// The manifest one bound Review discloses: the document and its named
    /// sources, or every file of the Agent Skill package.
    fn review_manifest_of(
        &self,
        bound: &PreparedDocumentReviewRequest,
        path: &Path,
        context_included: bool,
    ) -> OutboundConsent {
        self.manifest_sources(|sources| {
            let excluded = sources.excluded_sources(path, context_included);
            sources.review_manifest(bound, Some(path), excluded)
        })
    }

    /// The manifest one bound Revision discloses: the reviewed document, the
    /// Review it builds on and the answers it carries.
    pub(super) fn revision_manifest_of(
        &self,
        bound: &PreparedRevisionRequest,
        tab_id: u64,
    ) -> OutboundConsent {
        let path = self
            .tabs
            .get()
            .iter()
            .find(|tab| tab.id == tab_id)
            .map(|tab| tab.path.clone());
        self.manifest_sources(|sources| sources.revision_manifest(bound, path.as_deref()))
    }

    /// Send the prepared request. Consent is one-shot and bound to the
    /// disclosure the user just saw.
    pub fn send_review(&self) {
        let Some((pending, bound, origin)) = self.take_pending_review() else {
            return;
        };
        let binding = origin;
        let revision_request = bound.request().clone();
        let partial = revision_request
            .source
            .package()
            .is_some_and(|package| package.is_partial());
        let revision_language = bound.language();
        let disclosure = bound.disclosure().clone();
        let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
        let authorization = match bound.authorize(&mut consent) {
            Ok(authorization) => authorization,
            Err(error) => {
                self.restore_pending_card(pending);
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewConsentRejected,
                    self.settings.get().language,
                    &error,
                ));
                return;
            }
        };

        self.review_view.set(None);
        self.clear_review_unavailable_for(origin.tab_id);
        self.review_snapshot.borrow_mut().take();
        // The sent Review replaces this tab's old result, its binding and the
        // Revision built from it: the in-flight Revision transport ends here,
        // when the new Review is sent, not while its consent card waits.
        self.update_tab_session(origin.tab_id, |session| {
            session.view = None;
            session.binding = None;
        });
        *self.review_binding.borrow_mut() = None;
        self.reset_revision_for(origin.tab_id);
        let ticket = self.review_request.begin(origin, None);
        self.record_usage(UsageEvent::review_started(&revision_request));
        let started = Instant::now();
        let state = self.clone();
        let revision = self
            .tabs
            .get()
            .iter()
            .find(|tab| tab.id == origin.tab_id)
            .map(|tab| tab.revision)
            .unwrap_or_else(|| signal(0));
        self.spawn_task(async move {
            let result = blocking(move || bound.execute(authorization)).await;
            let stale = !state.review_request.owns(ticket);
            #[cfg(any(test, feature = "test-vault"))]
            crate::test_vault::review_generation_checked();
            if stale {
                // Withdrawn (or replaced) while the request was out: its
                // answer is not this surface's to show, and it must not touch
                // the view, the revision context or the busy flag.
                return;
            }
            state.review_request.finish(ticket);
            state.review_slot_idle();
            let (view, binding) = match result {
                Ok(Ok(transport)) => {
                    state.record_usage(UsageEvent::ReviewCompleted(
                        ReviewDurationBucket::from_duration(started.elapsed()),
                    ));
                    let stale = transport.result.snapshot.revision != revision.get();
                    if let Some(output) = transport.result.output.clone() {
                        state.set_revision_context(
                            origin,
                            revision_request,
                            output,
                            revision_language,
                        );
                    }
                    let mut view = ReviewView::from_result(
                        &transport.result,
                        stale,
                        state.settings.get().language,
                    );
                    view.partial = partial;
                    (view, Some(binding))
                }
                Ok(Err(error)) => {
                    state.record_model_failure(&error);
                    (
                        ReviewView::from_error(&error, state.settings.get().language),
                        None,
                    )
                }
                Err(error) => (
                    ReviewView {
                        status: crate::i18n::t(
                            state.settings.get().language,
                            crate::i18n::Key::ReviewFailed,
                        )
                        .to_owned(),
                        diagnostic: Some(error.to_string()),
                        ..ReviewView::default()
                    },
                    None,
                ),
            };
            let mut view = view;
            view.tab_id = Some(origin.tab_id);
            state.set_review_result(view, binding);
        });
    }

    /// Withdraw the prepared request before it is sent. A parked Review
    /// session comes back unchanged — result, binding, selection scope and
    /// Revision state — and its staleness is recomputed against the
    /// document; a cancel with nothing parked keeps the shown result, or
    /// closes the field cleanly.
    pub fn cancel_review(&self) {
        self.cancel_pending_consent_of(RequestKind::Review);
        self.review_slot_idle();
        if let Some(session) = self.review_snapshot.borrow_mut().take() {
            self.restore_review_session(session);
            self.sync_undo_surface();
            return;
        }
        if self.review_view.get().is_some() {
            self.review_open.set(true);
        } else {
            self.clear_review_unavailable();
            self.review_open.set(false);
            self.focus_editor();
        }
        self.sync_undo_surface();
    }

    /// Park the Review session a new preparation replaces, once per
    /// preparation: a superseding preparation must not park what it already
    /// replaced.
    fn park_review_session(&self) {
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
    fn restore_review_session(&self, session: ReviewSessionSnapshot) {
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

    pub(super) fn cancel_review_owned_by(&self, tab_id: u64) {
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
    pub(super) fn mark_review_stale(&self, id: u64) {
        let binding =
            self.with_tab_session(id, |session| session.and_then(|session| session.binding));
        let changed = binding.is_some_and(|binding| {
            binding.tab_id == id
                && self
                    .tabs
                    .get()
                    .iter()
                    .find(|tab| tab.id == id)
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

    /// Withdraw the Review request the tab on screen owns: the task's
    /// generation becomes stale, so when the model answers it writes nothing
    /// — no view, no revision context, no busy flag. What the user cancelled
    /// stays cancelled, and the notice says so without claiming a recall.
    pub fn cancel_review_in_flight(&self) {
        let Some(tab_id) = self
            .review_request
            .owner()
            .filter(|origin| self.active_id_untracked() == Some(origin.tab_id))
            .map(|origin| origin.tab_id)
        else {
            return;
        };
        self.cancel_review_owned_by(tab_id);
        self.cancel_review();
        self.notify_at(
            StatusSurface::Editor,
            StatusKind::Info,
            flow_copy::S::CancelledNothingApplied.text(self.settings.get().language),
        );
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

    pub(super) fn notify_review_waiting(&self) {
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
    pub(super) fn review_surface_untracked(&self) -> bool {
        self.review_open.get_untracked() || self.review_unavailable.get_untracked().is_some()
    }

    /// Whether the Review wait notice is up.
    pub(super) fn review_wait_notice_up(&self) -> bool {
        self.review_wait_notice.get()
    }

    /// A newer status line supersedes the Review wait notice.
    pub(super) fn supersede_review_wait_notice(&self) {
        self.review_wait_notice.set(false);
    }

    /// Clear the Review wait notice: the slot it belongs to is idle.
    pub(super) fn clear_review_wait_notice(&self) {
        if !self.review_wait_notice.replace(false) {
            return;
        }
        self.clear_status_text();
    }

    /// Clear the shown Review-unavailable state without touching any tab's
    /// record: the tab it belonged to is gone.
    pub(super) fn clear_shown_review_unavailable(&self) {
        self.review_unavailable.set(None);
    }

    /// Drop the shown Review result and its binding: the tab they belonged
    /// to is gone.
    pub(super) fn clear_shown_review_result(&self) {
        self.review_view.set(None);
        *self.review_binding.borrow_mut() = None;
    }

    /// The one Review request in flight, as the slot the request lifecycle
    /// drives.
    pub(super) fn review_request_slot(&self) -> &RequestSlot<ReviewOrigin> {
        &self.review_request
    }

    /// Copy the shown Review state into `tab_id`'s record: only that tab's
    /// own result and binding join it, so a probe's tab-less view or a
    /// binding cleared for a waiting consent is never stored.
    pub(super) fn store_shown_review(&self, tab_id: u64, session: &mut tabs::TabSession) {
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
    pub(super) fn show_review(&self, session: &tabs::TabSession) {
        self.review_view.set(session.view.clone());
        *self.review_binding.borrow_mut() = session.binding;
        self.review_unavailable.set(session.unavailable);
    }

    /// Load `tab_id`'s recorded Review result onto the screen. A shown result
    /// the record does not hold — no tab (a probe's) or one already this
    /// tab's — stays.
    pub(super) fn load_review_result(&self, tab_id: u64, session: &tabs::TabSession) {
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
    pub(super) fn load_review_open(&self, tab_id: u64) {
        self.review_open.set(self.tab_session(tab_id).review_open);
    }

    /// Record why the active tab's Review could not be prepared.
    pub(super) fn set_review_unavailable(&self, reason: ReviewUnavailable) {
        self.review_unavailable.set(Some(reason));
        if let Some(tab_id) = self.active_id_untracked() {
            self.update_tab_session(tab_id, |session| session.unavailable = Some(reason));
        }
    }

    /// Clear the active tab's Review-unavailable state (what cancel and close
    /// do).
    pub(super) fn clear_review_unavailable(&self) {
        if let Some(tab_id) = self.active_id_untracked() {
            self.clear_review_unavailable_for(tab_id);
        } else {
            self.review_unavailable.set(None);
        }
    }

    /// Clear `tab_id`'s Review-unavailable state; the shown signal only when
    /// that tab is the one on screen.
    pub(super) fn clear_review_unavailable_for(&self, tab_id: u64) {
        self.update_tab_session(tab_id, |session| session.unavailable = None);
        if self.active_id_untracked() == Some(tab_id) {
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
            .is_none_or(|tab_id| self.active_id() == Some(tab_id))
        {
            self.review_view.set(Some(view));
            if binding.is_some() {
                *self.review_binding.borrow_mut() = binding;
            }
        }
    }
}

impl ReviewView {
    /// Whether `self` and `other` are the same result: the same understood
    /// sections, findings and questions. The status text and the stale flag
    /// change under one result without it becoming a new arrival.
    pub fn same_result(&self, other: &Self) -> bool {
        self.sections == other.sections
            && self.findings_anchored == other.findings_anchored
            && self.questions_detail == other.questions_detail
    }

    fn from_result(result: &ReviewResult, stale: bool, language: Language) -> Self {
        let mut view = Self {
            status: if stale {
                crate::i18n::t(language, crate::i18n::Key::ReviewStale).to_owned()
            } else {
                match result.status {
                    ReviewStatus::Ready => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewReady).to_owned()
                    }
                    ReviewStatus::Stale => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewStale).to_owned()
                    }
                    ReviewStatus::Diagnostic => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewMalformed).to_owned()
                    }
                }
            },
            diagnostic: result
                .diagnostic
                .as_ref()
                .map(|diagnostic| diagnostic.message.as_str().to_owned()),
            stale: stale || matches!(result.status, ReviewStatus::Stale),
            ..Self::default()
        };
        let Some(output) = &result.output else {
            return view;
        };
        view.sections = sections(&output.understood_intent, language);
        view.findings = output
            .findings
            .iter()
            .map(|finding| {
                let kind = match finding.kind {
                    FindingKind::Source | FindingKind::SourceStatement => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewSourceStatement)
                    }
                    FindingKind::Inference => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewInference)
                    }
                };
                format!("{kind}: {}", finding.text.as_str())
            })
            .collect();
        view.findings_anchored = output
            .findings
            .iter()
            .map(|finding| ReviewFindingView {
                stated: matches!(
                    finding.kind,
                    FindingKind::Source | FindingKind::SourceStatement
                ),
                text: finding.text.as_str().to_owned(),
                location: match &finding.anchor {
                    SourceAnchor::Document { location } => Some(*location),
                    _ => None,
                },
            })
            .collect();
        view.questions = output
            .clarification_questions
            .iter()
            .map(|question| {
                let priority = match question.priority {
                    ClarificationPriority::Critical => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewPriorityCritical)
                    }
                    ClarificationPriority::High => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewPriorityHigh)
                    }
                    ClarificationPriority::Medium => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewPriorityMedium)
                    }
                    ClarificationPriority::Low => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewPriorityLow)
                    }
                };
                match &question.impact {
                    Some(impact) => format!(
                        "[{priority}] {}\n{}",
                        question.question.as_str(),
                        impact.as_str()
                    ),
                    None => format!("[{priority}] {}", question.question.as_str()),
                }
            })
            .collect();
        view.questions_detail = output
            .clarification_questions
            .iter()
            .map(|question| ReviewQuestionView {
                priority: question.priority,
                question: question.question.as_str().to_owned(),
                impact: question
                    .impact
                    .as_ref()
                    .map(|impact| impact.as_str().to_owned()),
            })
            .collect();
        view
    }

    fn from_error(error: &ReviewError, language: Language) -> Self {
        Self {
            status: crate::i18n::t(language, crate::i18n::Key::ReviewFailed).to_owned(),
            diagnostic: Some(error.to_string()),
            failure: Some(match error {
                ReviewError::Call {
                    error: ModelCallError::Timeout,
                    ..
                } => ReviewFailure::Timeout,
                ReviewError::MalformedResponse { .. }
                | ReviewError::Call {
                    error:
                        ModelCallError::MissingResponseText | ModelCallError::ResponseTooLarge { .. },
                    ..
                } => ReviewFailure::Malformed,
                ReviewError::Call {
                    error: ModelCallError::Cancelled,
                    ..
                } => ReviewFailure::Cancelled,
                _ => ReviewFailure::Other,
            }),
            ..Self::default()
        }
    }
}

fn sections(intent: &mt_core::review::ReviewSections, language: Language) -> Vec<ReviewSection> {
    let list = |title: crate::i18n::Key, items: &[mt_core::review::StructuredText]| ReviewSection {
        title: crate::i18n::t(language, title).to_owned(),
        items: items.iter().map(|item| item.as_str().to_owned()).collect(),
    };
    [
        Some(ReviewSection {
            title: crate::i18n::t(language, crate::i18n::Key::ReviewStatedGoal).to_owned(),
            items: vec![intent.stated_goal.as_str().to_owned()],
        }),
        Some(list(
            crate::i18n::Key::ReviewContext,
            &intent.relevant_context,
        )),
        Some(list(
            crate::i18n::Key::ReviewConstraints,
            &intent.constraints,
        )),
        Some(list(crate::i18n::Key::ReviewNonGoals, &intent.non_goals)),
        Some(ReviewSection {
            title: crate::i18n::t(language, crate::i18n::Key::ReviewDeliverable).to_owned(),
            items: vec![intent.expected_deliverable.as_str().to_owned()],
        }),
        Some(list(
            crate::i18n::Key::ReviewSuccessEvidence,
            &intent.success_evidence,
        )),
        Some(list(
            crate::i18n::Key::ReviewAssumptions,
            &intent.inferred_assumptions,
        )),
        Some(list(
            crate::i18n::Key::ReviewDecisions,
            &intent.unresolved_decisions,
        )),
    ]
    .into_iter()
    .flatten()
    .filter(|section| !section.items.is_empty())
    .collect()
}
