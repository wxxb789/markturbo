use std::collections::HashMap;
use std::sync::Arc;

use mt_core::credentials::{CredentialVault, SecureCredentialStore};
use mt_core::model::Provider;
use mt_core::settings::SettingsData;
use mt_core::test_support::credentials::FakeCredentialStore;
use mt_core::translate::bilingual::BilingualDocument;
use mt_core::translate::provider::{PreparedTranslation, TranslationIdentity};

use super::*;

#[test]
fn a_full_cache_hit_succeeds_with_a_failing_vault_and_reads_no_credential() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    let mut settings = SettingsData::default();
    settings.model_provider = Provider::OpenAiChat.key().to_owned();
    settings.model_name = "translation-model".to_owned();
    settings.model_base_url = "http://127.0.0.1:8000/v1".to_owned();
    settings.translate_to = "zh".to_owned();
    let identity = TranslationIdentity::from_settings(&settings)
        .expect("a configured identity")
        .expect("an explicit provider");
    let cache_identity = identity.cache_identity("zh");

    let document = mt_core::Document::new(
        Some("plan.md".into()),
        "# Title\n\nA paragraph that is already translated.\n\n```rust\nlet kept = 1;\n```\n"
            .to_owned(),
    );
    let bilingual = BilingualDocument::new(&document);
    let pending = bilingual.translatable_blocks();
    assert!(pending.len() >= 2);
    let lookup = pending
        .iter()
        .map(|&index| cache_identity.block_key(bilingual.blocks()[index].source.as_bytes()))
        .collect::<Vec<_>>();
    let entries = lookup
        .iter()
        .enumerate()
        .map(|(position, key)| CacheEntry::new(*key, 1, format!("已译第 {position} 块。\n\n")))
        .collect::<Vec<_>>();
    assert_eq!(cache.store(cache.epoch(), &entries), pending.len());

    let store = Arc::new(FakeCredentialStore::new());
    store.set_fail_read(true);
    let vault =
        CredentialVault::with_test_store(Arc::clone(&store) as Arc<dyn SecureCredentialStore>);

    let hits = cache.lookup(&lookup);
    assert!(hits.iter().all(Option::is_some), "a block missed the cache");
    assert_eq!(store.reads(), 0, "a cache hit read the credential store");
    assert_eq!(store.versioned_reads(), 0);
    let translated = pending
        .iter()
        .copied()
        .zip(hits)
        .map(|(index, hit)| (index, hit.expect("a hit")))
        .collect::<HashMap<_, _>>();
    let markdown = bilingual.assemble(&translated);
    assert!(markdown.contains("已译第 0 块。"), "{markdown:?}");
    assert!(
        markdown.contains("```rust\nlet kept = 1;\n```"),
        "verbatim structure survived"
    );
    assert!(
        PreparedTranslation::from_identity(identity, &vault).is_err(),
        "the control shows no usable credential"
    );
}
