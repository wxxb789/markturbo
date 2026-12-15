//! The bilingual translation request lifecycle: cache first, one request in
//! flight app-wide, and results bound to their origin tab and source revision.
//!
//! A fully cached pass resolves no credential, reads no environment key, shows
//! no consent card and opens no socket. Only uncached prose bytes reach the
//! consent card and the configured `TranslationService`.

use std::collections::HashMap;

use mt_core::translate::{
    TranslationScopeKind,
    bilingual::{BilingualDocument, BilingualRequest},
    cache::{CacheEntry, TranslationCache},
};

use super::*;

#[cfg(any(test, feature = "test-vault"))]
static SUPERSEDED_TRANSLATIONS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// How many successful translation answers were dropped because their
/// request was withdrawn while the model worked.
#[cfg(any(test, feature = "test-vault"))]
pub fn translation_superseded() -> usize {
    SUPERSEDED_TRANSLATIONS.load(Ordering::Acquire)
}

#[cfg(any(test, feature = "test-vault"))]
pub(crate) fn note_superseded_translation() {
    SUPERSEDED_TRANSLATIONS.fetch_add(1, Ordering::Release);
}

/// A bilingual Translation prepared and disclosed, waiting for its
/// hold-to-send.
pub(crate) struct PendingTranslation {
    prepared: PreparedTranslationRequest,
    request: BilingualRequest,
    cached: HashMap<usize, String>,
    cache_keys: Vec<(usize, [u8; 32], u64)>,
    cache: TranslationCache,
    cache_epoch: u64,
    origin: ReviewOrigin,
    target: String,
    uncached_blocks: usize,
}

struct PreparedBilingual {
    request: BilingualRequest,
    cached: HashMap<usize, String>,
    cache_keys: Vec<(usize, [u8; 32], u64)>,
    cache: TranslationCache,
    cache_epoch: u64,
    pending_blocks: Vec<usize>,
}

impl AppState {
    pub(super) fn translation_request_slot(&self) -> &RequestSlot<()> {
        &self.translation_request
    }

    /// Open the non-destructive bilingual view for the active document.
    ///
    /// The source buffer is only ever read: this method never writes the tab.
    pub fn translate_active(&self) {
        if self.translation_request.in_flight() {
            return;
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let origin = ReviewOrigin {
            tab_id: tab.id,
            snapshot: SourceSnapshot::new(tab.revision.get(), 0),
        };
        let source = Document::new(Some(tab.path.clone()), tab.text.get().to_string());
        let document = BilingualDocument::new(&source);
        let language = self.settings.get().language;
        if document.translatable_blocks().is_empty() {
            self.notify_held(SharedString::from(
                flow_copy::S::TranslationNoText.text(language),
            ));
            return;
        }

        let settings = self.settings_snapshot();
        let target = if settings.translate_to.trim().is_empty() {
            "zh".to_owned()
        } else {
            settings.translate_to.trim().to_owned()
        };
        let identity = match TranslationIdentity::from_settings(&settings) {
            Ok(identity) => identity,
            Err(error) => {
                self.record_model_failure(&error);
                self.notify_error(flow_copy::translation_unavailable(language));
                return;
            }
        };
        let prepared = self.prepare_bilingual(
            document,
            identity.as_ref(),
            identity.is_some() && settings.translation_cache_enabled,
            &target,
        );
        if prepared.pending_blocks.is_empty() {
            self.present_bilingual(
                BilingualFacts {
                    tab_id: origin.tab_id,
                    revision: origin.snapshot.revision,
                    target: &target,
                    awaiting: false,
                    model_output: false,
                    uncached_blocks: 0,
                },
                prepared.request.document(),
                &prepared.cached,
            );
            self.notify(flow_copy::translation_from_cache(
                language,
                prepared.cached.len(),
            ));
            return;
        }
        if !prepared.cached.is_empty() {
            // A partial hit is readable before credentials, consent, or the
            // wire: a missing key or cancelled request must not hide the
            // blocks already on disk.
            self.present_bilingual(
                BilingualFacts {
                    tab_id: origin.tab_id,
                    revision: origin.snapshot.revision,
                    target: &target,
                    awaiting: true,
                    model_output: false,
                    uncached_blocks: prepared.pending_blocks.len(),
                },
                prepared.request.document(),
                &prepared.cached,
            );
        }
        let prepared_translation = match identity {
            Some(identity) => PreparedTranslation::from_identity(identity, self.credential_vault()),
            None => PreparedTranslation::from_settings(&settings, self.credential_vault()),
        };
        let prepared_translation = match prepared_translation {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_model_failure(&error);
                self.notify_error(flow_copy::translation_unavailable(language));
                return;
            }
        };
        let bound = prepared_translation.bind_inputs(
            prepared.request.inputs().to_vec(),
            TranslationScopeKind::Block,
        );
        let block_bytes = prepared.request.block_input_bytes();
        let manifest = self.manifest_sources(|sources| {
            sources.bilingual_translation_manifest(&bound, &block_bytes)
        });
        let disclosure = SharedString::from(crate::i18n::model_request_disclosure(
            language,
            bound.disclosure(),
        ));
        self.show_pending_consent(PendingConsent::translation(
            PendingTranslation {
                prepared: bound,
                request: prepared.request,
                cached: prepared.cached,
                cache_keys: prepared.cache_keys,
                cache: prepared.cache,
                cache_epoch: prepared.cache_epoch,
                origin,
                target,
                uncached_blocks: prepared.pending_blocks.len(),
            },
            disclosure,
            manifest,
        ));
    }

    fn prepare_bilingual(
        &self,
        document: BilingualDocument,
        identity: Option<&TranslationIdentity>,
        cache_enabled: bool,
        target: &str,
    ) -> PreparedBilingual {
        let translatable = document.translatable_blocks();
        let cache = self.translation_cache();
        let cache_epoch = cache.epoch();
        let mut cached = HashMap::new();
        let mut cache_keys = Vec::new();
        if let Some(identity) = identity {
            let cache_identity = identity.cache_identity(target);
            let mut keys = Vec::with_capacity(translatable.len());
            for index in &translatable {
                let block = document.block(*index).expect("a translatable block");
                let key = cache_identity.block_key(block.source.as_bytes());
                cache_keys.push((*index, key, block.source.len() as u64));
                keys.push(key);
            }
            if cache_enabled {
                for ((index, _, _), hit) in cache_keys.iter().zip(cache.lookup(&keys)) {
                    if let Some(markdown) = hit {
                        cached.insert(*index, markdown);
                    }
                }
            }
        }
        let pending_blocks = translatable
            .iter()
            .copied()
            .filter(|index| !cached.contains_key(index))
            .collect::<Vec<_>>();
        let request = BilingualRequest::prepare(document, &pending_blocks);
        PreparedBilingual {
            request,
            cached,
            cache_keys,
            cache,
            cache_epoch,
            pending_blocks,
        }
    }

    pub fn send_translation(&self) {
        let Some(pending) = self.take_pending_translation() else {
            return;
        };
        let language = self.settings.get().language;
        let disclosure = pending.prepared.disclosure().clone();
        let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
        let authorization = match pending.prepared.authorize(&mut consent) {
            Ok(authorization) => authorization,
            Err(error) => {
                self.notify_error(flow_copy::failed(
                    flow_copy::S::TranslationUnavailable,
                    language,
                    &error,
                ));
                return;
            }
        };
        let PendingTranslation {
            prepared,
            request,
            cached,
            cache_keys,
            cache,
            cache_epoch,
            origin,
            target,
            uncached_blocks,
        } = pending;
        self.notify_held(SharedString::from(crate::i18n::t(
            language,
            crate::i18n::Key::ModelRequestWaiting,
        )));
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel_requested = Arc::clone(&cancelled);
        let target_for_request = target.clone();
        let state = self.clone();
        let ticket = self
            .translation_request
            .begin((), Some(Arc::clone(&cancelled)));
        #[cfg(test)]
        let fake = super::bilingual::translation_service_for_test(self);
        self.spawn_task(async move {
            let result = blocking(move || {
                #[cfg(any(test, feature = "test-vault"))]
                crate::test_vault::wait_for_translation_start();
                #[cfg(test)]
                if let Some(service) = fake {
                    return request.execute_with(
                        &target_for_request,
                        service.as_ref(),
                        &cancelled,
                        TRANSLATION_REQUEST_TIMEOUT,
                    );
                }
                let service = prepared.authorize_service(authorization)?;
                request.execute_with(
                    &target_for_request,
                    service.as_ref(),
                    &cancelled,
                    TRANSLATION_REQUEST_TIMEOUT,
                )
            })
            .await;
            let withdrawn =
                cancel_requested.load(Ordering::Acquire) || !state.translation_request.owns(ticket);
            state.translation_request.finish(ticket);
            #[cfg(any(test, feature = "test-vault"))]
            crate::test_vault::note_translation_finished();
            if withdrawn {
                #[cfg(any(test, feature = "test-vault"))]
                if matches!(result, Ok(Ok(_))) {
                    note_superseded_translation();
                }
                return;
            }
            match result {
                Ok(Ok(output)) => {
                    let Some(tab) = state.tab(origin.tab_id) else {
                        state.record_usage(UsageEvent::StaleResultBlocked);
                        state.notify_held(SharedString::from(crate::i18n::t(
                            language,
                            crate::i18n::Key::ModelRequestDocumentClosed,
                        )));
                        return;
                    };
                    if state.active_id() != Some(origin.tab_id) {
                        state.record_usage(UsageEvent::StaleResultBlocked);
                        return;
                    }
                    if origin.snapshot.revision != tab.revision.get() {
                        state.record_usage(UsageEvent::StaleResultBlocked);
                        state.notify_held(SharedString::from(crate::i18n::t(
                            language,
                            crate::i18n::Key::ModelRequestDocumentChanged,
                        )));
                        return;
                    }
                    let entries = cache_keys
                        .iter()
                        .filter_map(|(index, key, source_bytes)| {
                            output.blocks.get(index).map(|markdown| {
                                CacheEntry::new(*key, *source_bytes, markdown.clone())
                            })
                        })
                        .collect::<Vec<_>>();
                    let _ = cache.store(cache_epoch, &entries);
                    let mut translated = cached;
                    translated.extend(output.blocks);
                    let segment_count = output.segment_count;
                    if !state.apply_bilingual_output(
                        origin.tab_id,
                        origin.snapshot.revision,
                        &target,
                        &translated,
                        &output.document,
                    ) {
                        state.present_bilingual(
                            BilingualFacts {
                                tab_id: origin.tab_id,
                                revision: origin.snapshot.revision,
                                target: &target,
                                awaiting: false,
                                model_output: true,
                                uncached_blocks,
                            },
                            &output.document,
                            &translated,
                        );
                    }
                    state.notify(flow_copy::translation_done(
                        language,
                        segment_count,
                        &target,
                    ));
                }
                Ok(Err(error)) => {
                    let translation_error = error.downcast_ref::<TranslationError>();
                    if let Some(error) = translation_error {
                        state.record_model_failure(error);
                    } else {
                        state.record_usage(UsageEvent::ProviderFailure);
                    }
                    let hint = translation_error.and_then(flow_copy::translation_request_hint);
                    state.notify_error(flow_copy::translation_failed(language, &error, hint));
                }
                Err(error) => {
                    state.notify_error(flow_copy::translation_failed(language, &error, None));
                }
            }
        });
    }

    pub fn cancel_translation(&self) {
        self.cancel_pending_consent_of(RequestKind::Translation);
        self.focus_editor();
    }

    /// Withdraw a Translation whose request is already in flight. False when
    /// the token was already set: this Escape did nothing.
    pub fn cancel_translation_in_flight(&self) -> bool {
        let Some(cancelled) = self.translation_request.cancel_token() else {
            return false;
        };
        if cancelled.swap(true, Ordering::AcqRel) {
            return false;
        }
        if self
            .bilingual
            .with_untracked(|view| view.as_ref().is_some_and(|view| view.awaiting))
        {
            self.clear_bilingual_surface();
        }
        self.notify_at(
            StatusSurface::Editor,
            StatusKind::Info,
            flow_copy::S::CancelledNothingApplied.text(self.settings.get().language),
        );
        self.focus_editor();
        true
    }
}
