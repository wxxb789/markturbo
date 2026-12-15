use super::*;
use crate::translate::cache::CACHE_TTL_SECONDS;

#[test]
fn plaintext_values_round_trip_and_never_name_a_path_or_credential() {
    assert_default_cap();
    let dir = dir();
    let workspace = "workspace-secret-directory";
    let credential = "sk-live-secret-value";
    let cache = cache(dir.path(), 256 * 1024, true);
    let key = key(1);
    assert_eq!(
        cache.store(0, &[entry(key, "你好，世界。")]),
        1,
        "the first write"
    );
    assert_eq!(cache.lookup(&[key]), vec![Some("你好，世界。".to_owned())]);
    let file = db(dir.path());
    assert!(file.is_file(), "the cache lives in the data directory");
    // The value can still be in the WAL before a checkpoint; both files are
    // the cache's plaintext storage.
    let mut raw = bytes(&file);
    raw.extend(bytes(&sidecar(dir.path(), "-wal")));
    assert!(
        raw.windows("你好，世界。".len())
            .any(|window| window == "你好，世界。".as_bytes()),
        "the value is stored as plaintext UTF-8"
    );
    for forbidden in [workspace, credential, "workspace.md", "C:\\"] {
        assert!(
            !raw.windows(forbidden.len())
                .any(|window| window == forbidden.as_bytes()),
            "the database contains {forbidden:?}"
        );
    }
}

#[test]
fn a_hit_refreshes_last_used_and_expiry_is_exactly_thirty_days() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    let first = key(2);
    assert_eq!(cache.store_at(0, &[entry(first, "old")], 1_000), 1);
    assert_eq!(
        cache.lookup_at(&[first], 1_000 + CACHE_TTL_SECONDS),
        vec![Some("old".to_owned())],
        "exactly 30 days is still a hit"
    );
    // The hit moved last_used_at forward.
    assert_eq!(
        cache.lookup_at(&[first], 1_000 + 2 * CACHE_TTL_SECONDS),
        vec![Some("old".to_owned())]
    );
    assert_eq!(
        cache.lookup_at(&[first], 1_000 + 3 * CACHE_TTL_SECONDS + 1),
        vec![None],
        "older than 30 days is a miss"
    );
    assert_eq!(
        cache.store_at(
            cache.epoch(),
            &[entry(key(2), "fresh")],
            1_000 + 4 * CACHE_TTL_SECONDS
        ),
        1
    );
    assert_eq!(rows(&cache), 1, "the expired row was pruned on write");
}

#[test]
fn a_disabled_cache_creates_no_files_and_returns_misses() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, false);
    assert!(!cache.enabled());
    assert_eq!(cache.lookup(&[key(3)]), vec![None]);
    assert_eq!(cache.store(0, &[entry(key(3), "value")]), 0);
    assert!(!db(dir.path()).exists(), "a disabled cache created the DB");
    assert!(!sidecar(dir.path(), "-wal").exists());
    assert!(!sidecar(dir.path(), "-shm").exists());
}

#[test]
fn clear_removes_the_database_and_sidecars_and_fences_the_old_epoch() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    let epoch = cache.epoch();
    assert_eq!(cache.store(epoch, &[entry(key(4), "value")]), 1);
    assert!(db(dir.path()).is_file());
    assert!(cache.clear(), "clear succeeded");
    assert!(!db(dir.path()).exists(), "the database was removed");
    assert!(!sidecar(dir.path(), "-wal").exists());
    assert!(!sidecar(dir.path(), "-shm").exists());
    assert_ne!(cache.epoch(), epoch, "clear advanced the epoch");
    assert_eq!(
        cache.store(epoch, &[entry(key(4), "late")]),
        0,
        "a pre-clear backfill is refused"
    );
    assert_eq!(cache.lookup(&[key(4)]), vec![None]);
}

#[test]
fn disabling_fences_backfills_and_reenabling_resumes() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    let epoch = cache.epoch();
    assert_eq!(cache.store(epoch, &[entry(key(5), "kept")]), 1);
    cache.set_enabled(false);
    assert!(!cache.enabled());
    assert_eq!(cache.store(epoch, &[entry(key(6), "late")]), 0);
    assert_eq!(
        cache.lookup(&[key(5)]),
        vec![None],
        "disabled means no reads"
    );
    cache.set_enabled(true);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(6), "new")]), 1);
    assert_eq!(cache.lookup(&[key(6)]), vec![Some("new".to_owned())]);
}

#[test]
fn an_explicit_data_directory_is_used_and_a_missing_one_is_created_on_write() {
    let dir = dir();
    let nested = dir.path().join("nested/data");
    let cache = cache(&nested, 256 * 1024, true);
    assert!(!nested.exists(), "opening created the directory");
    assert_eq!(cache.lookup(&[key(7)]), vec![None]);
    assert!(!nested.exists(), "a read-only miss created the directory");
    assert_eq!(cache.store(cache.epoch(), &[entry(key(7), "value")]), 1);
    assert!(nested.join(FILE).is_file());
}

#[test]
fn a_different_endpoint_or_model_misses_the_stored_value() {
    use crate::model::{ModelConfig, Provider};
    use crate::translate::cache::CacheIdentity;

    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    let first = CacheIdentity::new(
        &ModelConfig::new(
            Provider::OpenAiChat,
            Some("model-a"),
            Some("http://127.0.0.1:8000/v1"),
        )
        .expect("config"),
        "zh",
    );
    let block = b"# Deployment\n";
    let key = first.block_key(block);
    assert_eq!(cache.store(cache.epoch(), &[entry(key, "你好")]), 1);
    assert_eq!(cache.lookup(&[key]), vec![Some("你好".to_owned())]);
    for other in [
        CacheIdentity::new(
            &ModelConfig::new(
                Provider::OpenAiChat,
                Some("model-a"),
                Some("http://127.0.0.1:8001/v1"),
            )
            .expect("config"),
            "zh",
        ),
        CacheIdentity::new(
            &ModelConfig::new(
                Provider::OpenAiChat,
                Some("model-b"),
                Some("http://127.0.0.1:8000/v1"),
            )
            .expect("config"),
            "zh",
        ),
    ] {
        assert_eq!(
            cache.lookup(&[other.block_key(block)]),
            vec![None],
            "a different identity hit the old value"
        );
    }
}
