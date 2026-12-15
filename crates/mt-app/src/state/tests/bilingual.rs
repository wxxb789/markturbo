use std::sync::Arc;

use mt_core::{
    Document,
    credentials::CredentialVault,
    model::{EndpointIdentity, Provider},
    test_support::credentials::FakeCredentialStore,
    translate::{bilingual::BilingualDocument, cache::CacheEntry, provider::TranslationIdentity},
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

fn state_with_store(store: Arc<FakeCredentialStore>) -> AppState {
    AppState::with_vault(CredentialVault::with_test_store(store))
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
    let store = Arc::new(FakeCredentialStore::new());
    store.set_fail_read(true);
    let state = state_with_store(Arc::clone(&store));
    configure_translation(&state);
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    tab.text.set(SharedString::from(SOURCE));
    tab.dirty.set(false);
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

fn uncached_blocks_disclose_exactly_their_prose_bytes() {
    let store = Arc::new(FakeCredentialStore::new());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some("http://127.0.0.1:8000/v1"))
        .expect("the endpoint");
    store.insert(endpoint.credential_target().as_str(), "placeholder");
    let state = state_with_store(store);
    configure_translation(&state);
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    tab.text.set(SharedString::from(SOURCE));
    tab.dirty.set(false);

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
    let store = Arc::new(FakeCredentialStore::new());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some("http://127.0.0.1:8000/v1"))
        .expect("the endpoint");
    store.insert(endpoint.credential_target().as_str(), "placeholder");
    let state = state_with_store(store);
    configure_translation(&state);
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    tab.text.set(SharedString::from(SOURCE));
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
    let store = Arc::new(FakeCredentialStore::new());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some("http://127.0.0.1:8000/v1"))
        .expect("the endpoint");
    store.insert(endpoint.credential_target().as_str(), "placeholder");
    let state = state_with_store(store);
    configure_translation(&state);
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    tab.text.set(SharedString::from(SOURCE));
    let original = BilingualDocument::new(&document(SOURCE));
    let changed_source = SOURCE.replace("A final paragraph.", "A final paragraph, edited.");
    let edited = BilingualDocument::new(&document(&changed_source));
    let cache_identity = TranslationIdentity::from_settings(&state.settings.get_untracked())
        .expect("identity")
        .expect("provider")
        .cache_identity("zh");
    let cache = state.translation_cache();
    let entries = original
        .translatable_blocks()
        .into_iter()
        .filter(|index| {
            cache_identity.block_key(original.block(*index).expect("block").source.as_bytes())
                != cache_identity.block_key(edited.block(*index).expect("block").source.as_bytes())
        })
        .count();
    assert_eq!(entries, 1, "the edit changed one block");
    let seeded = original
        .translatable_blocks()
        .into_iter()
        .filter(|index| {
            cache_identity.block_key(original.block(*index).expect("block").source.as_bytes())
                == cache_identity.block_key(edited.block(*index).expect("block").source.as_bytes())
        })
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
    let changed_index = edited
        .translatable_blocks()
        .into_iter()
        .find(|index| {
            cache_identity.block_key(edited.block(*index).expect("block").source.as_bytes())
                != cache_identity
                    .block_key(original.block(*index).expect("block").source.as_bytes())
        })
        .expect("the changed block");
    let expected = edited.block(changed_index).expect("block").input_bytes() as u64;
    assert_eq!(manifest.items[0].bytes, expected);
}

fn copy_never_dirties_or_mutates_the_source() {
    let store = Arc::new(FakeCredentialStore::new());
    store.set_fail_read(true);
    let state = state_with_store(store);
    configure_translation(&state);
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    tab.text.set(SharedString::from(SOURCE));
    tab.dirty.set(false);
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

fn disabling_and_clearing_the_cache_leave_the_pane_alone() {
    let store = Arc::new(FakeCredentialStore::new());
    store.set_fail_read(true);
    let state = state_with_store(store);
    configure_translation(&state);
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    tab.text.set(SharedString::from(SOURCE));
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
    uncached_blocks_disclose_exactly_their_prose_bytes();
    a_model_or_endpoint_switch_misses_the_old_cache();
    editing_one_paragraph_discloses_only_that_block();
    copy_never_dirties_or_mutates_the_source();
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
