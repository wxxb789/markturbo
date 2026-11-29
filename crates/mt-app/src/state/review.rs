//! Preparing, disclosing, sending, cancelling and reopening a Review, and the
//! manifest projection the consent card reads.

use super::*;

impl AppState {
    /// Prepare one Review: bind the frozen document request, resolve the
    /// configured endpoint and credential, and show the exact disclosure.
    /// Nothing leaves the machine until [`send_review`](Self::send_review).
    /// A Review in flight on another document waits its turn, and says so.
    pub fn start_review(&self) {
        if self.review_busy_elsewhere.get_untracked() {
            self.notify_review_waiting();
            return;
        }
        self.prepare_review(false);
    }

    /// Prepare one Review of exactly the active source editor's selection:
    /// the request, the disclosure and the bytes are the selected text's
    /// alone. Without a non-empty selection nothing is prepared.
    pub fn start_review_selection(&self) {
        if self.review_busy_elsewhere.get_untracked() {
            self.notify_review_waiting();
            return;
        }
        self.prepare_review(true);
    }

    /// The non-empty primary selection the mounted source editor of `tab`
    /// shows now, as byte offsets into `text`. A hidden editor's selection is
    /// not reviewable, and an editor for other text selects nothing.
    fn selection_in(&self, tab: &Tab, text: &str) -> Option<(usize, usize)> {
        if crate::ui::shell::shows_full_preview(self) {
            return None;
        }
        let (owner, editor) = self.source_editor.get()?;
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
        let active = self.active.get_untracked();
        let owner = self
            .review_in_flight
            .borrow()
            .as_ref()
            .map(|origin| origin.tab_id);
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
        let settings = self.settings.get();
        let review_language = match settings.language {
            Language::Chinese => ReviewLanguage::SimplifiedChinese,
            Language::English => ReviewLanguage::English,
        };
        let prepared = match PreparedReview::from_settings(&settings, &self.vault) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_review_failure(&error);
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
                "An Agent Skill is reviewed as one package: use Review.",
            ));
            return;
        }
        let text = tab.text.get().to_string();
        let captured = self.selection_in(&tab, &text);
        if selection && captured.is_none() {
            self.notify_held(SharedString::from(
                "Select text in the source to review a selection.",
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
        if let Some(context) = self.context_resolved.get().filter(|_| !selection) {
            let selected = self.context_selected.get();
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
        let manifest = self.review_manifest_of(
            &bound,
            &tab.path,
            self.excluded_sources(&tab.path, context_included),
        );
        // The selection is offered only where a selection can be bound: an
        // Agent Skill package is reviewed whole.
        let selectable = matches!(bound.request().source, ReviewSource::Document { .. });
        // Nothing past the validation can fail: park the session this
        // preparation replaces, then commit it.
        self.park_review_session();
        self.context_open.set(false);
        self.review_consent.set(None);
        self.review_manifest.set(None);
        *self.review_origin.borrow_mut() = None;
        *self.review_binding.borrow_mut() = None;
        self.review_selection.set(None);
        *self.pending_review.borrow_mut() = Some(bound);
        *self.review_origin.borrow_mut() = Some(origin);
        self.review_selection.set(captured.filter(|_| selectable));
        self.review_consent
            .set(Some(SharedString::from(disclosure)));
        self.review_manifest.set(Some(manifest));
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
        let origin = self.review_origin.borrow().as_ref().copied()?;
        self.tabs
            .get()
            .iter()
            .find(|tab| tab.id == origin.tab_id)
            .map(|tab| tab.path.clone())
    }

    /// The selected Effective Agent Context a binding for `target` may carry,
    /// when one is resolved and selected for that exact file. `Err` is the
    /// selection the request boundary rejects: the caller says so.
    fn context_selection(&self, target: &Path) -> Result<Option<SelectedContext>, String> {
        let Some(context) = self.context_resolved.get() else {
            return Ok(None);
        };
        if context.input.target != target {
            return Ok(None);
        }
        let selected = self.context_selected.get();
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
        let (mut request, language) = {
            let bound = self.pending_review.borrow();
            let bound = bound.as_ref()?;
            (bound.request().clone(), bound.language())
        };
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
        let settings = self.settings.get();
        let prepared = match PreparedReview::from_settings(&settings, &self.vault) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_review_failure(&error);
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
        let manifest = self.review_manifest_of(
            &bound,
            &target,
            self.excluded_sources(&target, context_included),
        );
        *self.pending_review.borrow_mut() = Some(bound);
        self.review_consent
            .set(Some(SharedString::from(disclosure)));
        self.review_manifest.set(Some(manifest));
    }

    /// The resolved Effective Agent Context sources that are not in the
    /// scope: what stays behind, for the consent card's `Stays here`. With the
    /// context left out of the binding, every resolved source stays, the
    /// selected ones included.
    fn excluded_sources(&self, target: &Path, context_included: bool) -> Vec<OutboundItem> {
        let Some(context) = self.context_resolved.get() else {
            return Vec::new();
        };
        if context.input.target != target {
            return Vec::new();
        }
        let selected = self.context_selected.get();
        context
            .sources
            .iter()
            .enumerate()
            .filter(|(index, _)| !context_included || !selected.contains(index))
            .map(|(_, source)| OutboundItem {
                origin: OutboundOrigin::ExcludedSource,
                path: Some(self.display_path(&source.path)),
                reason: None,
                bytes: u64::try_from(source.included_bytes).unwrap_or(u64::MAX),
                content_leaves: false,
            })
            .collect()
    }

    /// The manifest one bound Review discloses: the document and its named
    /// sources, or every file of the Agent Skill package.
    fn review_manifest_of(
        &self,
        bound: &PreparedDocumentReviewRequest,
        path: &Path,
        excluded: Vec<OutboundItem>,
    ) -> OutboundConsent {
        let disclosure = bound.disclosure().clone();
        let (items, mut stays) = self.scope_items(bound.request(), disclosure.scope(), Some(path));
        stays.extend(excluded);
        OutboundConsent {
            disclosure,
            items,
            stays,
        }
    }

    /// What one bound scope discloses: the document and its named sources, or
    /// every file of an Agent Skill package — plus the items that stay.
    fn scope_items(
        &self,
        request: &ReviewRequest,
        scope: &OutboundScope,
        path: Option<&Path>,
    ) -> (Vec<OutboundItem>, Vec<OutboundItem>) {
        let mut items = Vec::new();
        let mut stays = Vec::new();
        if scope.kind() == OutboundScopeKind::AgentSkillPackage {
            let inventory = scope
                .agent_skill_inventory()
                .expect("an Agent Skill scope owns an inventory");
            let package = request.source.package();
            for file in inventory.files() {
                // A binary entry whose raw bytes were not explicitly selected
                // leaves as path, size and hash only.
                let content_leaves = package
                    .and_then(|package| {
                        package
                            .files()
                            .iter()
                            .find(|entry| entry.path == file.normalized_relative_path())
                    })
                    .is_none_or(|entry| {
                        matches!(
                            entry.payload,
                            SkillFilePayload::Utf8 { .. } | SkillFilePayload::RawBinary { .. }
                        )
                    });
                items.push(OutboundItem {
                    origin: OutboundOrigin::PackageFile,
                    path: Some(file.normalized_relative_path().to_owned()),
                    reason: Some(file.inclusion_reason().to_owned()),
                    bytes: file.byte_size(),
                    content_leaves,
                });
            }
            if let Some(package) = package {
                stays.extend(package.omissions().iter().map(|omission| OutboundItem {
                    origin: OutboundOrigin::Omission,
                    path: Some(omission.path.clone()),
                    reason: Some(omission.reason.clone()),
                    bytes: 0,
                    content_leaves: false,
                }));
            }
            // A package reviewed with Effective Agent Context leaves those
            // sources too: they are named beside its files.
            items.extend(self.context_items(request.effective_agent_context.as_ref()));
        } else {
            if let Some(path) = path {
                items.push(OutboundItem {
                    origin: if scope.kind() == OutboundScopeKind::Selection {
                        OutboundOrigin::Selection
                    } else {
                        OutboundOrigin::Document
                    },
                    path: Some(self.display_path(path)),
                    reason: None,
                    bytes: scope.primary_content_byte_size(),
                    content_leaves: true,
                });
            }
            items.extend(self.context_items(request.effective_agent_context.as_ref()));
        }
        (items, stays)
    }

    /// The named Effective Agent Context sources of a binding, in order.
    /// Aliases of one content are counted once, on the first occurrence that
    /// carries it.
    fn context_items(&self, context: Option<&SelectedContext>) -> Vec<OutboundItem> {
        let Some(context) = context else {
            return Vec::new();
        };
        let mut counted: Vec<usize> = Vec::new();
        context
            .sources()
            .iter()
            .map(|source| {
                let occurrence = source.occurrence();
                let first = occurrence.content_index.is_some_and(|index| {
                    if counted.contains(&index) {
                        false
                    } else {
                        counted.push(index);
                        true
                    }
                });
                OutboundItem {
                    origin: OutboundOrigin::NamedSource,
                    path: Some(self.display_path(&occurrence.path)),
                    reason: None,
                    bytes: if first {
                        u64::try_from(occurrence.included_bytes).unwrap_or(u64::MAX)
                    } else {
                        0
                    },
                    content_leaves: true,
                }
            })
            .collect()
    }

    /// The manifest one bound Revision discloses: the reviewed document, the
    /// Review it builds on and the answers it carries.
    pub(super) fn revision_manifest_of(
        &self,
        bound: &PreparedRevisionRequest,
        tab_id: u64,
    ) -> OutboundConsent {
        let disclosure = bound.disclosure().clone();
        let path = self
            .tabs
            .get()
            .iter()
            .find(|tab| tab.id == tab_id)
            .map(|tab| tab.path.clone());
        // A Revision of an Agent Skill package resends the whole package; an
        // ordinary one resends the document the Review covered.
        let mut items = match disclosure.scope().kind() {
            OutboundScopeKind::AgentSkillPackage => {
                self.scope_items(bound.request(), disclosure.scope(), path.as_deref())
                    .0
            }
            _ => vec![OutboundItem {
                origin: OutboundOrigin::Document,
                path: path.as_deref().map(|path| self.display_path(path)),
                reason: None,
                bytes: disclosure.scope().primary_content_byte_size(),
                content_leaves: true,
            }],
        };
        if let Some(details) = disclosure.revision_details() {
            items.push(OutboundItem {
                origin: OutboundOrigin::ReviewContext,
                path: None,
                reason: None,
                bytes: details.review_context_bytes(),
                content_leaves: true,
            });
            items.push(OutboundItem {
                origin: OutboundOrigin::Answers,
                path: None,
                reason: None,
                bytes: details.answers_bytes(),
                content_leaves: true,
            });
        }
        OutboundConsent {
            disclosure,
            items,
            stays: Vec::new(),
        }
    }

    /// A path as a manifest row shows it: relative to the workspace root when
    /// it is inside it, shortened under the home directory, else itself.
    pub(super) fn display_path(&self, path: &Path) -> String {
        let slash = |path: &Path| path.to_string_lossy().replace('\\', "/");
        if let Some(root) = self.root.get()
            && let Ok(relative) = path.strip_prefix(&root)
        {
            return slash(relative);
        }
        if let Some(home) = dirs::home_dir()
            && let Ok(relative) = path.strip_prefix(&home)
        {
            return format!("~/{}", slash(relative));
        }
        slash(path)
    }

    /// Send the prepared request. Consent is one-shot and bound to the
    /// disclosure the user just saw.
    pub fn send_review(&self) {
        let Some(bound) = self.pending_review.borrow_mut().take() else {
            return;
        };
        let Some(origin) = self.review_origin.borrow_mut().take() else {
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
        self.review_consent.set(None);
        self.review_manifest.set(None);
        self.review_snapshot.borrow_mut().take();
        // The sent Review replaces this tab's old result, its binding and the
        // Revision built from it: the in-flight Revision transport ends here,
        // when the new Review is sent, not while its consent card waits.
        self.review_views.borrow_mut().remove(&origin.tab_id);
        self.review_bindings.borrow_mut().remove(&origin.tab_id);
        *self.review_binding.borrow_mut() = None;
        self.reset_revision_for(origin.tab_id);
        *self.review_in_flight.borrow_mut() = Some(origin);
        self.refresh_review_busy();
        self.record_usage(UsageEvent::review_started(&revision_request));
        let started = Instant::now();
        let state = self.clone();
        let generation = self.review_generation.get_untracked();
        let revision = self
            .tabs
            .get()
            .iter()
            .find(|tab| tab.id == origin.tab_id)
            .map(|tab| tab.revision)
            .unwrap_or_else(|| signal(0));
        self.spawn_task(async move {
            let result = blocking(move || bound.execute(authorization)).await;
            let stale = state.review_generation.get_untracked() != generation;
            #[cfg(any(test, feature = "test-vault"))]
            crate::test_vault::review_generation_checked();
            if stale {
                // Withdrawn (or replaced) while the request was out: its
                // answer is not this surface's to show, and it must not touch
                // the view, the revision context or the busy flag.
                return;
            }
            *state.review_in_flight.borrow_mut() = None;
            state.refresh_review_busy();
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
                    state.record_review_failure(&error);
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

    /// Arm `tab_id`'s Review as in flight for a probe, as a sent request
    /// would, with no provider.
    #[cfg(test)]
    pub(crate) fn arm_review_in_flight(&self, tab_id: u64) {
        *self.review_in_flight.borrow_mut() = Some(ReviewOrigin {
            tab_id,
            snapshot: SourceSnapshot::new(0, 0),
        });
        self.refresh_review_busy();
    }

    /// Withdraw the prepared request before it is sent. A parked Review
    /// session comes back unchanged — result, binding, selection scope and
    /// Revision state — and its staleness is recomputed against the
    /// document; a cancel with nothing parked keeps the shown result, or
    /// closes the field cleanly.
    pub fn cancel_review(&self) {
        self.pending_review.borrow_mut().take();
        self.review_origin.borrow_mut().take();
        self.review_consent.set(None);
        self.review_manifest.set(None);
        self.refresh_review_busy();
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
                    self.review_bindings
                        .borrow_mut()
                        .insert(binding.tab_id, binding);
                }
            }
        }
        self.review_selection.set(session.selection);
        // The Revision session was never parked: record the shown session
        // before reading the store, so the newest decisions and reading
        // position come back with the proposal. A proposal that arrived
        // while the card waited is the store's newest and comes back too.
        if let Some(tab_id) = self.active.get_untracked() {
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
            .review_in_flight
            .borrow()
            .as_ref()
            .is_some_and(|origin| origin.tab_id == tab_id);
        if !owned {
            return;
        }
        self.review_generation.update(|generation| *generation += 1);
        self.review_in_flight.borrow_mut().take();
        self.refresh_review_busy();
    }

    /// Withdraw the Review request the tab on screen owns: the task's
    /// generation becomes stale, so when the model answers it writes nothing
    /// — no view, no revision context, no busy flag. What the user cancelled
    /// stays cancelled, and the notice says so without claiming a recall.
    pub fn cancel_review_in_flight(&self) {
        let Some(tab_id) = self
            .review_in_flight
            .borrow()
            .as_ref()
            .filter(|origin| self.active.get_untracked() == Some(origin.tab_id))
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
        if self.revision_busy.get_untracked()
            || !self.revision_hunks.get_untracked().is_empty()
            || self.revision_status.get_untracked().is_some()
        {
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
                .is_some_and(|view| view.tab_id.is_none_or(|tab| self.active.get() == Some(tab)))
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
        self.review_busy_elsewhere.get() && !self.can_reopen_review()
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
                ReviewError::Timeout { .. } => ReviewFailure::Timeout,
                ReviewError::MalformedResponse { .. }
                | ReviewError::MissingResponseText { .. }
                | ReviewError::ResponseTooLarge { .. } => ReviewFailure::Malformed,
                ReviewError::Cancelled { .. } => ReviewFailure::Cancelled,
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
