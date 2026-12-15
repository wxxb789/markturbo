use std::collections::HashMap;
use std::sync::Arc;

use tempfile::TempDir;

use mt_core::{
    Document,
    credentials::CredentialVault,
    model::{EndpointIdentity, Provider},
    test_support::credentials::FakeCredentialStore,
    translate::{
        bilingual::BilingualDocument,
        cache::{CacheBudget, CacheEntry, TranslationCache},
        provider::TranslationIdentity,
    },
};

use super::*;

const SOURCE: &str = "# Deployment\n\nRead the runbook before shipping.\n\n```rust\nlet kept = 1;\n```\n\nA final paragraph.\n";

fn configure_translation(state: &AppState) {
    state.settings.update(|settings| {
        settings.model_provider = Provider::OpenAiChat.key().to_owned();
        settings.model_name = "translation-model".to_owned();
        settings.model_base_url = "http://127.0.0.1:8000/v1".to_owned();
        settings.translate_to = "zh".to_owned();
        settings.translation_cache_enabled = true;
    });
}

fn setup(fail_read: bool) -> (AppState, Arc<FakeCredentialStore>, Tab, TempDir) {
    let store = Arc::new(FakeCredentialStore::new());
    if fail_read {
        store.set_fail_read(true);
    } else {
        let endpoint =
            EndpointIdentity::parse(Provider::OpenAiChat, Some("http://127.0.0.1:8000/v1"))
                .expect("the endpoint");
        store.insert(endpoint.credential_target().as_str(), "placeholder");
    }
    let state = AppState::with_vault(CredentialVault::with_test_store(store.clone()));
    let dir = tempfile::tempdir().expect("a temp cache directory");
    let cache = TranslationCache::open_in(dir.path(), CacheBudget::default(), true);
    state.install_translation_cache_for_test(cache);
    configure_translation(&state);
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    tab.text.set(SharedString::from(SOURCE));
    tab.dirty.set(false);
    (state, store, tab, dir)
}

fn document(text: &str) -> Document {
    Document::new(Some("plan.md".into()), text.to_owned())
}

fn seed(
    state: &AppState,
    source: &str,
    translated: impl Fn(usize) -> String,
) -> (BilingualDocument, Vec<[u8; 32]>) {
    let settings = state.settings.get_untracked();
    let identity = TranslationIdentity::from_settings(&settings)
        .expect("a configured identity")
        .expect("an explicit provider");
    let cache_identity = identity.cache_identity("zh");
    let bilingual = BilingualDocument::new(&document(source));
    let pending = bilingual.translatable_blocks();
    let cache = state.translation_cache();
    let mut keys = Vec::new();
    let mut entries = Vec::new();
    for index in &pending {
        let block = bilingual.block(*index).expect("a block");
        let key = cache_identity.block_key(block.source.as_bytes());
        keys.push(key);
        entries.push(CacheEntry::new(
            key,
            block.source.len() as u64,
            translated(*index),
        ));
    }
    assert_eq!(cache.store(cache.epoch(), &entries), pending.len());
    (bilingual, keys)
}

fn a_full_cache_hit_opens_without_consent_or_a_credential() {
    let (state, store, tab, _dir) = setup(true);
    seed(&state, SOURCE, |index| format!("缓存块 {index}\n\n"));

    state.translate_active();
    assert_eq!(state.pending_consent_kind(), None, "a consent card opened");
    let view = state.bilingual.get().expect("the bilingual view");
    assert!(!view.awaiting);
    assert!(!view.model_output, "a cache hit emitted heat");
    assert!(view.translated_markdown.contains("缓存块"));
    assert_eq!(store.reads(), 0, "a cache hit read the credential store");
    assert_eq!(super::read_text(&tab), SOURCE);
    assert!(!tab.dirty.get(), "the source was dirtied");
}

fn a_partial_cache_hit_is_readable_before_credentials() {
    let (state, _store, _tab, _dir) = setup(true);
    let bilingual = BilingualDocument::new(&document(SOURCE));
    let identity = TranslationIdentity::from_settings(&state.settings.get_untracked())
        .expect("identity")
        .expect("provider");
    let cache_identity = identity.cache_identity("zh");
    let index = bilingual.translatable_blocks()[0];
    let block = bilingual.block(index).expect("a block");
    let cache = state.translation_cache();
    assert_eq!(
        cache.store(
            cache.epoch(),
            &[CacheEntry::new(
                cache_identity.block_key(block.source.as_bytes()),
                block.source.len() as u64,
                "缓存块\n\n",
            )]
        ),
        1
    );

    state.translate_active();
    let view = state
        .bilingual
        .get()
        .expect("a partial hit was hidden by the missing credential");
    assert!(view.awaiting);
    assert!(!view.model_output);
    assert_eq!(view.arrival, 0);
    assert!(view.translated_markdown.contains("缓存块"));
    assert_eq!(state.pending_consent_kind(), None);
}

fn a_partial_cache_hit_survives_cancelled_consent() {
    let (state, _store, _tab, _dir) = setup(false);
    let bilingual = BilingualDocument::new(&document(SOURCE));
    let identity = TranslationIdentity::from_settings(&state.settings.get_untracked())
        .expect("identity")
        .expect("provider");
    let cache_identity = identity.cache_identity("zh");
    let index = bilingual.translatable_blocks()[0];
    let block = bilingual.block(index).expect("a block");
    let cache = state.translation_cache();
    assert_eq!(
        cache.store(
            cache.epoch(),
            &[CacheEntry::new(
                cache_identity.block_key(block.source.as_bytes()),
                block.source.len() as u64,
                "缓存块\n\n",
            )]
        ),
        1
    );

    state.translate_active();
    assert_eq!(state.pending_consent_kind(), Some(RequestKind::Translation));
    assert!(
        state
            .bilingual
            .get()
            .is_some_and(|view| view.translated_markdown.contains("缓存块")),
        "the cached block was hidden by the consent card"
    );
    state.cancel_translation();
    assert_eq!(state.pending_consent_kind(), None);
    assert!(
        state
            .bilingual
            .get()
            .is_some_and(|view| view.translated_markdown.contains("缓存块")),
        "cancelling consent hid the cached block"
    );
}

fn changing_target_updates_the_reused_bilingual_view() {
    let (state, _store, tab, _dir) = setup(true);
    seed(&state, SOURCE, |index| format!("中文块 {index}\n\n"));
    state.translate_active();
    let before = state.bilingual.get().expect("the cache-hit view");
    assert_eq!(before.target, "zh");

    let target = "ja";
    let bilingual = BilingualDocument::new(&document(SOURCE));
    let translated = bilingual
        .translatable_blocks()
        .into_iter()
        .map(|index| (index, format!("日本語の塊 {index}\n\n")))
        .collect::<HashMap<_, _>>();
    assert!(state.apply_bilingual_output(
        tab.id,
        tab.revision.get(),
        target,
        &translated,
        &bilingual,
    ));
    let after = state.bilingual.get().expect("the updated view");
    assert_eq!(after.target, target);
    assert!(after.translated_markdown.contains("日本語の塊"));
}

fn uncached_blocks_disclose_exactly_their_prose_bytes() {
    let (state, _store, tab, _dir) = setup(false);

    state.translate_active();
    assert_eq!(state.pending_consent_kind(), Some(RequestKind::Translation));
    assert!(
        state.bilingual.get().is_none(),
        "the pane opened before consent"
    );
    let manifest = state.pending_consent_manifest().expect("the manifest");
    let bilingual = BilingualDocument::new(&document(SOURCE));
    let pending = bilingual.translatable_blocks();
    assert_eq!(manifest.items.len(), pending.len(), "one row per block");
    let expected = pending
        .iter()
        .map(|index| bilingual.block(*index).expect("a block").input_bytes() as u64)
        .sum::<u64>();
    assert_eq!(
        manifest.items.iter().map(|item| item.bytes).sum::<u64>(),
        expected
    );
    assert_eq!(
        manifest.disclosure.scope().primary_content_byte_size(),
        expected
    );
    assert_eq!(
        manifest
            .items
            .iter()
            .filter(|item| item.origin == OutboundOrigin::TranslationBlock)
            .count(),
        pending.len()
    );
    state.cancel_translation();
    assert_eq!(state.pending_consent_kind(), None);
    assert_eq!(super::read_text(&tab), SOURCE);
    assert!(!tab.dirty.get());
}

fn a_model_or_endpoint_switch_misses_the_old_cache() {
    let (state, _store, _tab, _dir) = setup(false);
    seed(&state, SOURCE, |index| format!("旧缓存 {index}\n\n"));

    state.settings.update(|settings| {
        settings.model_name = "another-model".to_owned();
    });
    state.translate_active();
    assert_eq!(state.pending_consent_kind(), Some(RequestKind::Translation));
    let manifest = state.pending_consent_manifest().expect("the manifest");
    let bilingual = BilingualDocument::new(&document(SOURCE));
    assert_eq!(
        manifest.items.len(),
        bilingual.translatable_blocks().len(),
        "the new identity reused the old model's rows"
    );
}

fn editing_one_paragraph_discloses_only_that_block() {
    let (state, _store, tab, _dir) = setup(false);
    let original = BilingualDocument::new(&document(SOURCE));
    let changed_source = SOURCE.replace("A final paragraph.", "A final paragraph, edited.");
    let edited = BilingualDocument::new(&document(&changed_source));
    let cache_identity = TranslationIdentity::from_settings(&state.settings.get_untracked())
        .expect("identity")
        .expect("provider")
        .cache_identity("zh");
    let cache = state.translation_cache();
    let (unchanged, changed): (Vec<_>, Vec<_>) = original
        .translatable_blocks()
        .into_iter()
        .partition(|index| {
            cache_identity.block_key(original.block(*index).expect("block").source.as_bytes())
                == cache_identity.block_key(edited.block(*index).expect("block").source.as_bytes())
        });
    assert_eq!(changed.len(), 1, "the edit changed one block");
    let seeded = unchanged
        .into_iter()
        .map(|index| {
            let block = original.block(index).expect("block");
            CacheEntry::new(
                cache_identity.block_key(block.source.as_bytes()),
                block.source.len() as u64,
                format!("缓存 {index}\n\n"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(cache.store(cache.epoch(), &seeded), seeded.len());

    tab.text.set(SharedString::from(changed_source.clone()));
    state.translate_active();
    assert_eq!(state.pending_consent_kind(), Some(RequestKind::Translation));
    let manifest = state.pending_consent_manifest().expect("the manifest");
    assert_eq!(manifest.items.len(), 1, "an unchanged block was resent");
    let expected = edited.block(changed[0]).expect("block").input_bytes() as u64;
    assert_eq!(manifest.items[0].bytes, expected);
}

fn copy_never_dirties_or_mutates_the_source() {
    let (state, _store, tab, _dir) = setup(true);
    seed(&state, SOURCE, |index| format!("复制块 {index}\n\n"));
    state.translate_active();
    let before = state.bilingual_text().expect("the view");
    assert!(state.copy_bilingual());
    assert_eq!(
        state.bilingual_text().as_deref(),
        Some(before.as_str()),
        "copy changed the view"
    );
    assert_eq!(super::read_text(&tab), SOURCE);
    assert!(!tab.dirty.get(), "copy dirtied the source");
}

fn manual_edits_mark_only_touched_bilingual_blocks_stale() {
    let (state, store, tab, _dir) = setup(true);
    seed(&state, SOURCE, |index| format!("缓存块 {index}\n\n"));
    state.translate_active();
    let before = state.bilingual.get().expect("the cache-hit view");
    let untouched = before
        .blocks
        .iter()
        .find(|block| block.translatable && !block.source.contains("A final paragraph"))
        .expect("a second translatable block");
    let untouched_source = untouched.source.clone();
    let untouched_translation = untouched.translated.clone();
    let untouched_range = untouched.range.clone();

    let changed = SOURCE.replace("A final paragraph.", "A final paragraph, edited.");
    state.write_model_text(&tab, changed.clone());
    let after = state.bilingual.get().expect("the edited view");
    let stale = after
        .blocks
        .iter()
        .filter(|block| block.stale)
        .collect::<Vec<_>>();
    assert_eq!(stale.len(), 1, "only the edited block is stale");
    assert!(
        stale[0].source.contains("A final paragraph"),
        "a block the edit did not touch was marked stale"
    );
    let kept = after
        .blocks
        .iter()
        .find(|block| block.source == untouched_source)
        .expect("the untouched block");
    assert!(!kept.stale, "the untouched block went stale");
    assert_eq!(
        kept.translated, untouched_translation,
        "the untouched block lost its translation"
    );
    assert_eq!(
        kept.range, untouched_range,
        "an edit after a block moved it"
    );
    assert_eq!(store.reads(), 0, "marking stale read a credential");
    assert!(
        !state.translation_request.in_flight(),
        "marking stale started a request"
    );
}

fn disabling_and_clearing_the_cache_leave_the_pane_alone() {
    let (state, _store, tab, _dir) = setup(true);
    seed(&state, SOURCE, |index| format!("块 {index}\n\n"));
    state.translate_active();
    let before = state.bilingual_text();
    state.set_translation_cache_enabled(false);
    assert!(!state.settings.get_untracked().translation_cache_enabled);
    assert_eq!(state.bilingual_text(), before);
    assert!(state.clear_translation_cache());
    assert_eq!(state.bilingual_text(), before, "Clear changed the view");
    assert_eq!(super::read_text(&tab), SOURCE);
    assert!(!tab.dirty.get());
}

#[component]
fn BilingualStateProbe() -> impl IntoElement {
    a_full_cache_hit_opens_without_consent_or_a_credential();
    a_partial_cache_hit_is_readable_before_credentials();
    a_partial_cache_hit_survives_cancelled_consent();
    changing_target_updates_the_reused_bilingual_view();
    uncached_blocks_disclose_exactly_their_prose_bytes();
    a_model_or_endpoint_switch_misses_the_old_cache();
    editing_one_paragraph_discloses_only_that_block();
    copy_never_dirties_or_mutates_the_source();
    manual_edits_mark_only_touched_bilingual_blocks_stale();
    disabling_and_clearing_the_cache_leave_the_pane_alone();
    view()
}

#[test]
fn the_bilingual_state_scenarios_hold() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            BilingualStateProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
}
