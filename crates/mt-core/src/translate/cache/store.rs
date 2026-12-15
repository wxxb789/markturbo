//! The SQLite block store: WAL, plaintext values, strict disk budget.
//!
//! One connection is opened lazily and every path is verified before use. All
//! writes, LRU touches, evictions, checkpoints and `Clear` share one mutex, so
//! a cache epoch captured before an outbound request either commits under the
//! same serialized boundary or is refused. The 64 MiB footprint covers
//! `db + -wal + -shm`, including a checkpoint's transient pre-truncation peak.
//! Every failure degrades to a cache miss; none reaches the user or the
//! document.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use crate::translate::cache::paths::{self, Refusal};

/// Default bound for the whole on-disk cache, including both WAL sidecars.
pub const DEFAULT_CACHE_CAP_BYTES: u64 = 64 * 1024 * 1024;

/// A hit older than this is an expired miss.
pub const CACHE_TTL_SECONDS: i64 = 30 * 24 * 60 * 60;

const SCHEMA_VERSION: i64 = 1;
const BUSY_TIMEOUT: Duration = Duration::from_millis(250);
const WAL_DIVISOR: u64 = 16;
const MIN_WAL_CAP: u64 = 16 * 1024;
const MIN_DB_BYTES: u64 = 16 * 1024;
const EVICT_BATCH: i64 = 1;
/// A WAL frame header plus the page it carries.
const WAL_FRAME_HEADER: u64 = 24;
/// Pages a fresh table, its index and the schema need before the first row.
const SCHEMA_PAGES: u64 = 8;

#[cfg(test)]
type PreTruncateObserver = Arc<dyn Fn(u64) + Send + Sync>;
#[cfg(test)]
type BeforeCommitHook = Arc<dyn Fn() + Send + Sync>;

/// The disk bound for one cache instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheBudget {
    cap_bytes: u64,
}

impl CacheBudget {
    pub const fn new(cap_bytes: u64) -> Self {
        Self {
            cap_bytes: if cap_bytes < MIN_DB_BYTES {
                MIN_DB_BYTES
            } else {
                cap_bytes
            },
        }
    }

    pub const fn cap_bytes(self) -> u64 {
        self.cap_bytes
    }

    fn wal_cap(self) -> u64 {
        (self.cap_bytes / WAL_DIVISOR).max(MIN_WAL_CAP)
    }
}

impl Default for CacheBudget {
    fn default() -> Self {
        Self::new(DEFAULT_CACHE_CAP_BYTES)
    }
}

/// One block's value to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    pub key: [u8; 32],
    pub source_bytes: u64,
    pub translated: String,
}

impl CacheEntry {
    pub fn new(key: [u8; 32], source_bytes: u64, translated: impl Into<String>) -> Self {
        Self {
            key,
            source_bytes,
            translated: translated.into(),
        }
    }
}

/// A content-addressed local block cache.
#[derive(Clone)]
pub struct TranslationCache {
    shared: Arc<Shared>,
}

struct Shared {
    budget: CacheBudget,
    path: Option<PathBuf>,
    verified_parent: Option<PathBuf>,
    refusal: Option<Refusal>,
    disable_checkpoint_on_close: bool,
    state: Mutex<State>,
    #[cfg(test)]
    pre_truncate: Mutex<Option<PreTruncateObserver>>,
    #[cfg(test)]
    before_commit: Mutex<Option<BeforeCommitHook>>,
}

struct State {
    enabled: bool,
    epoch: u64,
    connection: Option<Connection>,
    page_size: u64,
    failed: bool,
}

impl TranslationCache {
    /// Open the production cache, disabled or enabled.
    ///
    /// Opening performs no directory creation, no database creation and no
    /// connection: those happen on the first enabled lookup or write.
    pub fn open(enabled: bool) -> Self {
        Self::build(
            CacheBudget::default(),
            paths::default_cache_location(),
            enabled,
            true,
        )
    }

    /// Open at an explicit data directory. Tests own this root; production
    /// uses [`Self::open`], which resolves `$MARKTURBO_DATA_DIR`.
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    pub fn open_in(dir: &Path, budget: CacheBudget, enabled: bool) -> Self {
        Self::build(budget, paths::cache_location_in(dir), enabled, true)
    }

    /// Open at an explicit directory without the production close checkpoint
    /// disable. Test-only: the negative control must exercise this cache's
    /// own open path, not a separately configured raw connection.
    #[cfg(test)]
    pub(crate) fn open_in_without_close_disable(
        dir: &Path,
        budget: CacheBudget,
        enabled: bool,
    ) -> Self {
        Self::build(budget, paths::cache_location_in(dir), enabled, false)
    }

    fn build(
        budget: CacheBudget,
        path: Result<paths::CacheLocation, Refusal>,
        enabled: bool,
        disable_checkpoint_on_close: bool,
    ) -> Self {
        let (path, verified_parent, refusal) = match path {
            Ok(location) => (Some(location.path), Some(location.parent), None),
            Err(refusal) => (None, None, Some(refusal)),
        };
        Self {
            shared: Arc::new(Shared {
                budget,
                path,
                verified_parent,
                refusal,
                disable_checkpoint_on_close,
                state: Mutex::new(State {
                    enabled,
                    epoch: 0,
                    connection: None,
                    page_size: 4096,
                    failed: false,
                }),
                #[cfg(test)]
                pre_truncate: Mutex::new(None),
                #[cfg(test)]
                before_commit: Mutex::new(None),
            }),
        }
    }

    pub fn enabled(&self) -> bool {
        self.shared.lock().enabled
    }

    /// Enable or disable the cache. Disabling closes the connection and fences
    /// every in-flight backfill by advancing the epoch.
    pub fn set_enabled(&self, enabled: bool) {
        let mut state = self.shared.lock();
        if state.enabled == enabled {
            return;
        }
        state.enabled = enabled;
        state.failed = false;
        if !enabled {
            state.epoch = state.epoch.wrapping_add(1);
            state.connection = None;
        }
    }

    /// The current cache generation. A backfill must present the value it
    /// captured before the request left.
    pub fn epoch(&self) -> u64 {
        self.shared.lock().epoch
    }

    pub fn refusal(&self) -> Option<Refusal> {
        self.shared.refusal
    }

    /// The verified database path, when the cache may use one.
    pub fn path(&self) -> Option<PathBuf> {
        self.shared.path.clone()
    }

    /// The current `db + -wal + -shm` footprint.
    pub fn footprint(&self) -> u64 {
        self.shared.path.as_deref().map(footprint_of).unwrap_or(0)
    }

    /// Read each key, treating expiry and every failure as a miss.
    pub fn lookup(&self, keys: &[[u8; 32]]) -> Vec<Option<String>> {
        self.lookup_at(keys, now_seconds())
    }

    /// [`Self::lookup`] with the caller's clock, for TTL tests.
    pub fn lookup_at(&self, keys: &[[u8; 32]], now: i64) -> Vec<Option<String>> {
        let mut state = self.shared.lock();
        if !state.enabled || keys.is_empty() {
            return vec![None; keys.len()];
        }
        let Some(path) = self.shared.path.clone() else {
            return vec![None; keys.len()];
        };
        if !self.shared.verify(&mut state, &path) {
            return vec![None; keys.len()];
        }
        match self.shared.read(&mut state, &path, keys, now) {
            Some(rows) => rows,
            None => vec![None; keys.len()],
        }
    }

    /// Store each entry whose size and budget allow it; returns the number
    /// stored. Entries are written under `epoch` and refused otherwise.
    pub fn store(&self, epoch: u64, entries: &[CacheEntry]) -> usize {
        self.store_at(epoch, entries, now_seconds())
    }

    /// [`Self::store`] with the caller's clock, for LRU and TTL tests.
    pub fn store_at(&self, epoch: u64, entries: &[CacheEntry], now: i64) -> usize {
        let mut state = self.shared.lock();
        if !state.enabled || epoch != state.epoch || entries.is_empty() {
            return 0;
        }
        if self.shared.prepare().is_err() {
            return 0;
        }
        let Some(path) = self.shared.path.clone() else {
            return 0;
        };
        if !self.shared.verify(&mut state, &path) {
            return 0;
        }
        self.shared.prune_expired(&mut state, &path, now);
        let mut stored = 0;
        for entry in entries {
            if entry.translated.is_empty() {
                continue;
            }
            let required = write_cost(state.page_size, entry.translated.len() as u64, 1, 1);
            // A single value whose transaction plus one page of database
            // cannot fit is refused before any growth.
            if MIN_DB_BYTES.saturating_add(required) > self.shared.budget.cap_bytes {
                continue;
            }
            if !self.shared.ensure_headroom(&mut state, &path, required) {
                continue;
            }
            #[cfg(test)]
            if let Some(hook) = self
                .shared
                .before_commit
                .lock()
                .expect("the commit hook")
                .clone()
            {
                hook();
            }
            if !self.shared.verify(&mut state, &path) {
                break;
            }
            let written = {
                let Some(connection) = self.shared.connection(&mut state, &path, true) else {
                    break;
                };
                write_entry(connection, entry, now)
            };
            if let Err(error) = written {
                if is_corruption(&error) && self.shared.recover(&mut state, &path) {
                    continue;
                }
                break;
            }
            stored += 1;
            self.shared.trim(&mut state, &path);
        }
        stored
    }

    /// Empty the cache and fence in-flight backfills. Refuses to touch a
    /// redirected or hard-linked target.
    pub fn clear(&self) -> bool {
        let mut state = self.shared.lock();
        state.epoch = state.epoch.wrapping_add(1);
        state.connection = None;
        let Some(path) = self.shared.path.clone() else {
            return false;
        };
        let Some(parent) = self.shared.verified_parent.clone() else {
            return false;
        };
        if paths::remove_database_files(&path, &parent).is_err() {
            return false;
        }
        state.failed = false;
        true
    }

    #[cfg(test)]
    pub(crate) fn set_pre_truncate_observer(&self, observer: impl Fn(u64) + Send + Sync + 'static) {
        *self.shared.pre_truncate.lock().expect("the observer") = Some(Arc::new(observer));
    }

    #[cfg(test)]
    pub(crate) fn set_before_commit_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.shared.before_commit.lock().expect("the hook") = Some(Arc::new(hook));
    }

    #[cfg(test)]
    pub(crate) fn close_for_test(&self) {
        self.shared.lock().connection = None;
    }

    #[cfg(test)]
    pub(crate) fn with_connection_for_test<R>(
        &self,
        f: impl FnOnce(&mut Connection) -> R,
    ) -> Option<R> {
        let mut state = self.shared.lock();
        let path = self.shared.path.clone()?;
        self.shared.connection(&mut state, &path, true).map(f)
    }

    #[cfg(test)]
    pub(crate) fn evict_lru_for_test(&self) -> bool {
        let mut state = self.shared.lock();
        let Some(path) = self.shared.path.clone() else {
            return false;
        };
        self.shared.evict_lru(&mut state, &path)
    }

    #[cfg(test)]
    pub(crate) fn row_count_for_test(&self) -> i64 {
        self.with_connection_for_test(|connection| {
            connection
                .query_row("SELECT COUNT(*) FROM translation_cache", [], |row| {
                    row.get(0)
                })
                .unwrap_or(0)
        })
        .unwrap_or(0)
    }
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn verify(&self, state: &mut State, path: &Path) -> bool {
        let Some(parent) = self.verified_parent.as_deref() else {
            state.connection = None;
            return false;
        };
        if paths::verify_database_files(path, parent).is_err() {
            state.connection = None;
            return false;
        }
        true
    }

    fn prepare(&self) -> Result<(), Refusal> {
        let path = self.path.as_deref().ok_or(Refusal::Unavailable)?;
        let parent = self
            .verified_parent
            .as_deref()
            .ok_or(Refusal::Unavailable)?;
        paths::prepare_directory(path, parent)
    }

    fn read(
        &self,
        state: &mut State,
        path: &Path,
        keys: &[[u8; 32]],
        now: i64,
    ) -> Option<Vec<Option<String>>> {
        if !self.verify(state, path) {
            return None;
        }
        let connection = self.connection(state, path, false)?;
        match read_rows(connection, keys, now) {
            Ok(rows) => {
                let hits = keys
                    .iter()
                    .zip(rows.iter())
                    .filter(|(_, row)| row.is_some())
                    .map(|(key, _)| *key)
                    .collect::<Vec<_>>();
                let _ = self.touch(state, path, &hits, now);
                Some(rows)
            }
            Err(error) if is_corruption(&error) => {
                if !self.recover(state, path) {
                    return None;
                }
                let connection = self.connection(state, path, false)?;
                read_rows(connection, keys, now).ok()
            }
            Err(_) => None,
        }
    }

    fn connection<'a>(
        &self,
        state: &'a mut State,
        path: &Path,
        create: bool,
    ) -> Option<&'a mut Connection> {
        if state.connection.is_none() {
            if state.failed {
                return None;
            }
            if !create && fs::symlink_metadata(path).is_err() {
                return None;
            }
            let Some(parent) = self.verified_parent.as_deref() else {
                state.failed = true;
                return None;
            };
            match open_connection(path, parent, self.budget, self.disable_checkpoint_on_close) {
                Ok((connection, page_size)) => {
                    state.page_size = page_size;
                    state.connection = Some(connection);
                }
                Err(error) if is_corruption(&error) => {
                    if !self.recover(state, path) {
                        return None;
                    }
                }
                Err(_) => {
                    state.failed = true;
                    return None;
                }
            }
        }
        state.connection.as_mut()
    }

    fn recover(&self, state: &mut State, path: &Path) -> bool {
        state.connection = None;
        let Some(parent) = self.verified_parent.clone() else {
            state.failed = true;
            return false;
        };
        if paths::remove_database_files(path, &parent).is_err() {
            state.failed = true;
            return false;
        }
        match open_connection(path, &parent, self.budget, self.disable_checkpoint_on_close) {
            Ok((connection, page_size)) => {
                state.page_size = page_size;
                state.connection = Some(connection);
                state.failed = false;
                true
            }
            Err(_) => {
                state.failed = true;
                false
            }
        }
    }

    fn touch(&self, state: &mut State, path: &Path, keys: &[[u8; 32]], now: i64) -> Option<()> {
        if keys.is_empty() {
            return Some(());
        }
        if !self.verify(state, path) {
            return None;
        }
        let per_key = write_cost(state.page_size, 0, 1, 1);
        let available = self.headroom(path)?;
        let fit = usize::try_from(available / per_key).unwrap_or(usize::MAX);
        let keys = &keys[..keys.len().min(fit)];
        if keys.is_empty() {
            return None;
        }
        let connection = self.connection(state, path, true)?;
        let transaction = connection.unchecked_transaction().ok()?;
        for key in keys {
            transaction
                .execute(
                    "UPDATE translation_cache SET last_used_at = ?1 WHERE cache_key = ?2",
                    params![now, key.as_slice()],
                )
                .ok()?;
        }
        transaction.commit().ok()?;
        Some(())
    }

    fn prune_expired(&self, state: &mut State, path: &Path, now: i64) {
        if !self.verify(state, path) {
            return;
        }
        let cutoff = now.saturating_sub(CACHE_TTL_SECONDS);
        let Some(connection) = self.connection(state, path, true) else {
            return;
        };
        let expired: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM translation_cache WHERE last_used_at < ?1",
                [cutoff],
                |row| row.get(0),
            )
            .unwrap_or(0);
        if expired <= 0 {
            return;
        }
        let required = write_cost(
            state.page_size,
            0,
            u64::try_from(expired).unwrap_or(u64::MAX),
            u64::try_from(expired).unwrap_or(u64::MAX),
        );
        if !self.has_headroom(path, required) {
            return;
        }
        let Some(connection) = self.connection(state, path, true) else {
            return;
        };
        let _ = connection.execute(
            "DELETE FROM translation_cache WHERE last_used_at < ?1",
            [cutoff],
        );
    }

    fn ensure_headroom(&self, state: &mut State, path: &Path, required: u64) -> bool {
        if !self.verify(state, path) {
            return false;
        }
        for _ in 0..8 {
            let (db, wal, shm) = sizes(path);
            if peak_bytes(db, wal, shm).saturating_add(required) <= self.budget.cap_bytes {
                return true;
            }
            if wal > 0 && self.checkpoint(state, path) {
                continue;
            }
            let before = peak_bytes(db, wal, shm);
            if !self.evict_lru(state, path) {
                return false;
            }
            // Return the eviction's WAL frames and the freed pages before the
            // next iteration measures the gain; a pinned reader leaves both
            // in place and the store fails open.
            let _ = self.checkpoint(state, path);
            let (after_db, after_wal, after_shm) = sizes(path);
            if peak_bytes(after_db, after_wal, after_shm) >= before {
                return false;
            }
        }
        false
    }

    fn trim(&self, state: &mut State, path: &Path) {
        if !self.verify(state, path) {
            return;
        }
        for _ in 0..8 {
            let (db, wal, shm) = sizes(path);
            let total = db.saturating_add(wal).saturating_add(shm);
            if total <= self.budget.cap_bytes && wal <= self.budget.wal_cap() {
                return;
            }
            if total <= self.budget.cap_bytes && peak_bytes(db, wal, shm) <= self.budget.cap_bytes {
                self.checkpoint(state, path);
                return;
            }
            if !self.checkpoint(state, path) && !self.evict_lru(state, path) {
                return;
            }
        }
    }

    fn checkpoint(&self, state: &mut State, path: &Path) -> bool {
        if !self.verify(state, path) {
            return false;
        }
        if !self.has_headroom(path, 0) {
            return false;
        }
        let Some(connection) = self.connection(state, path, true) else {
            return false;
        };
        if connection
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
            .is_err()
        {
            return false;
        }
        let observed = footprint_of(path);
        #[cfg(test)]
        if let Some(observer) = self.pre_truncate.lock().expect("the observer").clone() {
            observer(observed);
        }
        if observed > self.budget.cap_bytes {
            return false;
        }
        let busy = connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_or(1);
        if busy != 0 {
            return false;
        }
        let _ = connection.execute_batch("PRAGMA incremental_vacuum(512);");
        true
    }

    fn evict_lru(&self, state: &mut State, path: &Path) -> bool {
        if !self.verify(state, path) {
            return false;
        }
        if !self.has_headroom(path, eviction_cost(state.page_size)) {
            return false;
        }
        let Some(connection) = self.connection(state, path, true) else {
            return false;
        };
        let removed = connection
            .execute(
                "DELETE FROM translation_cache WHERE cache_key IN (
                    SELECT cache_key FROM translation_cache
                    ORDER BY last_used_at ASC LIMIT ?1
                )",
                [EVICT_BATCH],
            )
            .unwrap_or(0);
        if removed == 0 {
            return false;
        }
        let _ = connection.execute_batch("PRAGMA incremental_vacuum(512);");
        true
    }

    fn has_headroom(&self, path: &Path, extra: u64) -> bool {
        self.headroom(path)
            .is_some_and(|available| available >= extra)
    }

    fn headroom(&self, path: &Path) -> Option<u64> {
        let (db, wal, shm) = sizes(path);
        self.budget.cap_bytes.checked_sub(peak_bytes(db, wal, shm))
    }
}

fn read_rows(
    connection: &Connection,
    keys: &[[u8; 32]],
    now: i64,
) -> rusqlite::Result<Vec<Option<String>>> {
    let mut rows = Vec::with_capacity(keys.len());
    for key in keys {
        let found = connection
            .query_row(
                "SELECT translated, last_used_at FROM translation_cache WHERE cache_key = ?1",
                params![key.as_slice()],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()?;
        rows.push(match found {
            Some((translated, last_used_at))
                if now.saturating_sub(last_used_at) <= CACHE_TTL_SECONDS =>
            {
                Some(translated)
            }
            Some(_) => None,
            None => None,
        });
    }
    Ok(rows)
}

fn write_entry(connection: &Connection, entry: &CacheEntry, now: i64) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO translation_cache
            (cache_key, source_bytes, translated, created_at, last_used_at)
         VALUES (?1, ?2, ?3, ?4, ?4)
         ON CONFLICT(cache_key) DO UPDATE SET
            source_bytes = excluded.source_bytes,
            translated = excluded.translated,
            last_used_at = excluded.last_used_at",
        params![
            entry.key.as_slice(),
            i64::try_from(entry.source_bytes).unwrap_or(i64::MAX),
            entry.translated,
            now
        ],
    )?;
    Ok(())
}

fn open_connection(
    path: &Path,
    verified_parent: &Path,
    budget: CacheBudget,
    disable_checkpoint_on_close: bool,
) -> rusqlite::Result<(Connection, u64)> {
    paths::prepare_directory(path, verified_parent).map_err(|_| locked_error())?;
    let connection = Connection::open(path)?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    if disable_checkpoint_on_close {
        connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    }
    let page_size = connection.pragma_query_value(None, "page_size", |row| row.get::<_, i64>(0))?;
    let page_size = u64::try_from(page_size).unwrap_or(4096).max(1);
    let version =
        connection.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?;
    if version != 0 && version != SCHEMA_VERSION {
        return Err(corrupt_error());
    }
    let setup = if version == 0 {
        schema_cost(page_size)
    } else {
        page_size.saturating_mul(2)
    };
    if !headroom_of(path, budget, setup) {
        return Err(locked_error());
    }
    // `auto_vacuum` must be set before the first table or the WAL header is
    // written, or SQLite silently leaves it at 0 and `incremental_vacuum`
    // becomes a no-op.
    connection.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")?;
    let auto_vacuum =
        connection.pragma_query_value(None, "auto_vacuum", |row| row.get::<_, i64>(0))?;
    if auto_vacuum != 2 {
        if version != 0 {
            connection.execute_batch("VACUUM;")?;
        }
        let after =
            connection.pragma_query_value(None, "auto_vacuum", |row| row.get::<_, i64>(0))?;
        if after != 2 {
            return Err(locked_error());
        }
    }
    let mode = connection
        .pragma_update_and_check(None, "journal_mode", "wal", |row| row.get::<_, String>(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(locked_error());
    }
    connection.execute_batch(
        "PRAGMA wal_autocheckpoint = 0;
         PRAGMA synchronous = NORMAL;",
    )?;
    if paths::verify_database_files(path, verified_parent).is_err() {
        return Err(locked_error());
    }
    if version == 0 {
        if !headroom_of(path, budget, schema_cost(page_size)) {
            return Err(locked_error());
        }
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS translation_cache (
                cache_key BLOB PRIMARY KEY NOT NULL,
                source_bytes INTEGER NOT NULL,
                translated TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                last_used_at INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS translation_cache_last_used
                ON translation_cache(last_used_at);",
        )?;
        connection.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        // Return the first schema's WAL frames to the database before rows
        // start competing for the same budget; the transient stays inside
        // the schema gate checked above.
        let _ = connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    Ok((connection, page_size))
}

/// The conservative WAL-plus-backfill bytes one write may add.
///
/// `rows` modified rows and `index_rows` index entries are each assumed to
/// dirty their own table and index leaf plus split headroom; `payload_bytes`
/// adds its multi-page values. WAL frame headers are counted per page, then
/// doubled for the checkpoint that backfills the database before the WAL is
/// truncated.
fn write_cost(page_size: u64, payload_bytes: u64, rows: u64, index_rows: u64) -> u64 {
    let page = page_size.max(1);
    let payload_pages = payload_bytes
        .saturating_add(page.saturating_sub(1))
        .saturating_div(page);
    let table_pages = payload_pages.saturating_add(rows);
    let index_pages = index_rows.saturating_add(2);
    table_pages
        .saturating_add(index_pages)
        .saturating_mul(page.saturating_add(WAL_FRAME_HEADER))
        .saturating_mul(2)
}

fn schema_cost(page_size: u64) -> u64 {
    SCHEMA_PAGES
        .saturating_mul(page_size.max(1).saturating_add(WAL_FRAME_HEADER))
        .saturating_mul(2)
}

/// One row's table and index page, doubled for the backfill: enough to prove
/// a single eviction fits without reserving another full row's payload.
fn eviction_cost(page_size: u64) -> u64 {
    2_u64
        .saturating_mul(page_size.max(1).saturating_add(WAL_FRAME_HEADER))
        .saturating_mul(2)
}

fn headroom_of(path: &Path, budget: CacheBudget, extra: u64) -> bool {
    let (db, wal, shm) = sizes(path);
    peak_bytes(db, wal, shm).saturating_add(extra) <= budget.cap_bytes
}

fn is_corruption(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

fn corrupt_error() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_NOTADB),
        Some("translation cache schema mismatch".to_owned()),
    )
}

fn locked_error() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
        Some("translation cache unavailable".to_owned()),
    )
}

fn peak_bytes(db: u64, wal: u64, shm: u64) -> u64 {
    db.saturating_add(wal.saturating_mul(2)).saturating_add(shm)
}

fn footprint_of(path: &Path) -> u64 {
    let (db, wal, shm) = sizes(path);
    db.saturating_add(wal).saturating_add(shm)
}

fn sizes(path: &Path) -> (u64, u64, u64) {
    let [db, wal, shm] = paths::database_files(path);
    (file_len(&db), file_len(&wal), file_len(&shm))
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
