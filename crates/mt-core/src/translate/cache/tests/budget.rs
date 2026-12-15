use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{Connection, config::DbConfig};

use super::*;

fn payload(index: usize, bytes: usize) -> String {
    format!("{index:04}-{}", "译".repeat(bytes / 3 + 1))
}

#[test]
fn footprint_stays_below_the_cap_after_eviction_and_checkpoint() {
    assert_default_cap();
    let dir = dir();
    let cap = 160 * 1024;
    let cache = cache(dir.path(), cap, true);
    for index in 0..64_usize {
        let epoch = cache.epoch();
        let _ = cache.store_at(
            epoch,
            &[entry(
                key(u8::try_from(index).unwrap_or(0)),
                payload(index, 4096),
            )],
            i64::try_from(index).unwrap_or(0),
        );
        assert!(
            cache.footprint() <= cap,
            "the cache grew past {cap} at entry {index}: {}",
            cache.footprint()
        );
    }
    let rows = rows(&cache);
    assert!(rows > 0, "every value was evicted");
    assert!(rows < 64, "nothing was evicted");
    assert!(cache.footprint() <= cap);
}

#[test]
fn eviction_removes_the_oldest_last_used_row_first() {
    let dir = dir();
    let cap = 192 * 1024;
    let cache = cache(dir.path(), cap, true);
    for index in 1..=4_u8 {
        assert_eq!(
            cache.store_at(
                cache.epoch(),
                &[entry(key(index), "old".repeat(2000 / 3))],
                i64::from(index)
            ),
            1,
            "seed {index}"
        );
    }
    assert!(cache.evict_lru_for_test(), "the oldest row was evicted");
    let now = 5_i64;
    let keys = (1..=4).map(key).collect::<Vec<_>>();
    let rows = cache.lookup_at(&keys, now);
    assert_eq!(rows[0], None, "the oldest row survived");
    for (index, row) in rows.iter().enumerate().skip(1) {
        assert!(
            row.is_some(),
            "row {} was evicted before the oldest",
            index + 1
        );
    }
    assert!(cache.footprint() <= cap);
}

#[test]
fn a_single_oversized_entry_is_refused_before_any_growth() {
    let dir = dir();
    let cap = 128 * 1024;
    let cache = cache(dir.path(), cap, true);
    let huge = entry(key(1), "x".repeat(256 * 1024));
    assert_eq!(cache.store(cache.epoch(), &[huge]), 0);
    assert_eq!(rows(&cache), 0);
    assert!(cache.footprint() <= cap);
}

#[test]
fn the_checkpoint_peak_is_observed_and_stays_inside_the_cap() {
    let dir = dir();
    let cap = 192 * 1024;
    let cache = cache(dir.path(), cap, true);
    let observed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&observed);
    cache.set_pre_truncate_observer(move |bytes| {
        seen.lock().expect("the observations").push(bytes);
    });
    for index in 0..96_usize {
        let _ = cache.store_at(
            cache.epoch(),
            &[entry(
                key(u8::try_from(index % 255).unwrap_or(0)),
                payload(index, 8192),
            )],
            i64::try_from(index).unwrap_or(0),
        );
    }
    let observations = observed.lock().expect("the observations");
    assert!(!observations.is_empty(), "no checkpoint ran");
    for observed in observations.iter() {
        assert!(
            *observed <= cap,
            "the pre-truncation peak reached {observed} above {cap}"
        );
    }
    assert!(cache.footprint() <= cap);
}

#[test]
fn both_checkpoint_disables_are_set_on_every_connection() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(2), "value")]), 1);
    cache
        .with_connection_for_test(|connection: &mut Connection| {
            let autocheckpoint: i64 = connection
                .pragma_query_value(None, "wal_autocheckpoint", |row| row.get(0))
                .expect("wal_autocheckpoint");
            assert_eq!(autocheckpoint, 0);
            let was_disabled = connection
                .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("read back NO_CKPT_ON_CLOSE");
            assert!(was_disabled, "checkpoint-on-close was not disabled");
        })
        .expect("a live connection");
}

#[test]
fn closing_the_last_connection_does_not_checkpoint_the_wal() {
    let dir = dir();
    let cap = 64 * 1024 * 1024;
    let cache = cache(dir.path(), cap, true);
    assert_eq!(
        cache.store(
            cache.epoch(),
            &[
                entry(key(3), payload(3, 4096)),
                entry(key(4), payload(4, 4096)),
                entry(key(5), payload(5, 4096)),
            ]
        ),
        3
    );
    cache.with_connection_for_test(|_| ()).expect("open");
    let database = db(dir.path());
    let wal = sidecar(dir.path(), "-wal");
    let db_before = bytes(&database);
    let wal_before = bytes(&wal);
    assert!(!wal_before.is_empty(), "the test did not leave WAL frames");
    cache.close_for_test();
    assert_eq!(bytes(&database), db_before, "the database was backfilled");
    assert_eq!(bytes(&wal), wal_before, "the WAL was truncated on close");
}

#[test]
fn the_negative_control_checkpoints_without_the_close_disable() {
    let dir = dir();
    let cache =
        TranslationCache::open_in_without_close_disable(dir.path(), CacheBudget::default(), true);
    assert_eq!(
        cache.store(
            cache.epoch(),
            &[
                entry(key(3), payload(3, 4096)),
                entry(key(4), payload(4, 4096)),
                entry(key(5), payload(5, 4096)),
            ]
        ),
        3
    );
    let database = db(dir.path());
    let wal = sidecar(dir.path(), "-wal");
    let database_before = bytes(&database);
    let wal_before = bytes(&wal);
    assert!(!wal_before.is_empty(), "the control left no WAL frames");
    cache.close_for_test();
    assert!(
        bytes(&database) != database_before || bytes(&wal).is_empty(),
        "without NO_CKPT_ON_CLOSE the last close still checkpointed"
    );
}

#[test]
fn a_minimal_cap_refuses_the_schema_without_overrunning() {
    let dir = dir();
    let cap = 16 * 1024;
    let cache = cache(dir.path(), cap, true);
    assert!(
        cache.with_connection_for_test(|_| ()).is_none(),
        "the schema opened below its own budget"
    );
    assert!(cache.footprint() <= cap);
}

#[test]
fn an_expired_read_filters_without_deleting() {
    let dir = dir();
    let seeded = cache(dir.path(), 256 * 1024, true);
    assert_eq!(seeded.store_at(0, &[entry(key(12), "expired")], 0), 1);
    let cap = seeded.footprint().saturating_add(20 * 1024);
    drop(seeded);

    let cache = cache(dir.path(), cap, true);
    assert_eq!(
        cache.lookup_at(&[key(12)], crate::translate::cache::CACHE_TTL_SECONDS + 1),
        vec![None],
        "expired row was a hit"
    );
    assert_eq!(rows(&cache), 1, "an unbudgeted read deleted the row");
    assert!(cache.footprint() <= cap);
}

#[test]
fn a_pinned_lru_touch_is_skipped_when_headroom_is_short() {
    let dir = dir();
    let seeded = cache(dir.path(), 256 * 1024, true);
    assert_eq!(
        seeded.store_at(
            seeded.epoch(),
            &[
                entry(key(13), payload(13, 2048)),
                entry(key(14), payload(14, 2048))
            ],
            10
        ),
        2
    );
    let cap = seeded.footprint().saturating_add(20 * 1024);
    let before = seeded
        .with_connection_for_test(|connection| {
            connection
                .query_row(
                    "SELECT last_used_at FROM translation_cache WHERE cache_key = ?1",
                    [key(13).as_slice()],
                    |row| row.get::<_, i64>(0),
                )
                .expect("the stored row")
        })
        .expect("the seeded connection");
    drop(seeded);

    let reader = Connection::open(db(dir.path())).expect("a pinned reader");
    reader
        .execute_batch("BEGIN; SELECT COUNT(*) FROM translation_cache;")
        .expect("a read transaction");
    let cache = cache(dir.path(), cap, true);
    let hits = cache.lookup_at(&[key(13), key(14)], 11);
    assert_eq!(hits.len(), 2);
    assert!(
        hits.iter().all(Option::is_some),
        "the touch test lost a hit"
    );
    let after = cache
        .with_connection_for_test(|connection| {
            connection
                .query_row(
                    "SELECT last_used_at FROM translation_cache WHERE cache_key = ?1",
                    [key(13).as_slice()],
                    |row| row.get::<_, i64>(0),
                )
                .expect("the stored row")
        })
        .expect("the live connection");
    assert_eq!(after, before, "the LRU touch ignored the headroom budget");
    assert!(cache.footprint() <= cap);
    drop(reader);
}

#[test]
fn a_pinned_reader_degrades_writes_before_the_cap() {
    let dir = dir();
    let cap = 128 * 1024;
    let cache = cache(dir.path(), cap, true);
    assert_eq!(
        cache.store(cache.epoch(), &[entry(key(6), payload(6, 2048))]),
        1
    );
    let database = db(dir.path());
    let reader = Connection::open(&database).expect("a pinned reader");
    reader
        .execute_batch("BEGIN; SELECT COUNT(*) FROM translation_cache;")
        .expect("a read transaction");

    let mut refused = 0;
    for index in 0..32_usize {
        let stored = cache.store_at(
            cache.epoch(),
            &[entry(
                key(u8::try_from(index + 10).unwrap_or(0)),
                payload(index, 8192),
            )],
            i64::try_from(index).unwrap_or(0),
        );
        if stored == 0 {
            refused += 1;
        }
        assert!(
            cache.footprint() <= cap,
            "a pinned reader let the cache reach {} above {cap}",
            cache.footprint()
        );
    }
    assert!(refused > 0, "the pinned reader never forced a refusal");
    drop(reader);
    assert!(cache.footprint() <= cap);
}

#[test]
fn a_write_lock_fails_open_within_the_busy_timeout() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(7), "seed")]), 1);
    let locker = Connection::open(db(dir.path())).expect("the lock holder");
    locker
        .execute_batch("BEGIN IMMEDIATE;")
        .expect("hold the write lock");
    let started = Instant::now();
    let stored = cache.store(cache.epoch(), &[entry(key(8), "blocked")]);
    assert_eq!(stored, 0);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the blocked write took {:?}",
        started.elapsed()
    );
    let started = Instant::now();
    let _ = cache.lookup(&[key(7)]);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the blocked read took {:?}",
        started.elapsed()
    );
    drop(locker);
}

#[test]
fn a_fresh_database_uses_incremental_auto_vacuum_and_reclaims_pages() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    let entries = (0..8_usize)
        .map(|index| {
            entry(
                key(u8::try_from(index + 20).unwrap_or(0)),
                payload(index, 2048),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(cache.store(cache.epoch(), &entries), entries.len());
    let (mode, free_before, free_after) = cache
        .with_connection_for_test(|connection| {
            let mode: i64 = connection
                .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
                .expect("auto_vacuum");
            connection
                .execute("DELETE FROM translation_cache", [])
                .expect("drop the rows");
            let free_before: i64 = connection
                .pragma_query_value(None, "freelist_count", |row| row.get(0))
                .expect("freelist before");
            connection
                .execute_batch("PRAGMA incremental_vacuum;")
                .expect("incremental vacuum");
            let free_after: i64 = connection
                .pragma_query_value(None, "freelist_count", |row| row.get(0))
                .expect("freelist after");
            (mode, free_before, free_after)
        })
        .expect("a live connection");
    assert_eq!(mode, 2, "the database is not in incremental auto-vacuum");
    assert!(free_before > 0, "the deleted rows left no free pages");
    assert!(
        free_after < free_before,
        "incremental_vacuum did not reclaim pages: {free_before} -> {free_after}"
    );
}
