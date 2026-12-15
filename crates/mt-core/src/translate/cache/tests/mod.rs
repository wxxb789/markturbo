use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use crate::translate::cache::{
    CacheBudget, CacheEntry, DEFAULT_CACHE_CAP_BYTES, Refusal, TranslationCache,
};

mod budget;
mod credentials;
mod fencing;
mod lifecycle;
mod recovery;
mod refusal;

pub(super) const FILE: &str = "translation-cache.db";

pub(super) fn dir() -> TempDir {
    tempfile::tempdir().expect("a temp data directory")
}

pub(super) fn cache(dir: &Path, cap: u64, enabled: bool) -> TranslationCache {
    TranslationCache::open_in(dir, CacheBudget::new(cap), enabled)
}

pub(super) fn key(value: u8) -> [u8; 32] {
    let mut key = [0_u8; 32];
    key[0] = value;
    key[31] = value.wrapping_mul(31);
    key
}

pub(super) fn entry(key: [u8; 32], translated: impl Into<String>) -> CacheEntry {
    let translated = translated.into();
    let source_bytes = u64::try_from(translated.len()).unwrap_or(u64::MAX);
    CacheEntry::new(key, source_bytes, translated)
}

pub(super) fn db(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub(super) fn sidecar(dir: &Path, suffix: &str) -> PathBuf {
    dir.join(format!("{FILE}{suffix}"))
}

pub(super) fn bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_default()
}

pub(super) fn rows(cache: &TranslationCache) -> i64 {
    cache.row_count_for_test()
}

pub(super) fn assert_default_cap() {
    assert_eq!(DEFAULT_CACHE_CAP_BYTES, 64 * 1024 * 1024);
}

/// A redirect at `link` to `target`: a symlink where the host allows one, else
/// a directory junction on Windows. Returns false when the host permits
/// neither.
pub(super) fn redirect(link: &Path, target: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (link, target);
        false
    }
}

pub(super) fn file_redirect(link: &Path, target: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_file(target, link).is_ok() {
            return true;
        }
        // A junction names a directory; at a database path it is still a
        // redirect the cache must refuse and must not follow.
        redirect(link, target)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (link, target);
        false
    }
}

pub(super) fn refusal_of(cache: &TranslationCache) -> Option<Refusal> {
    cache.refusal()
}
