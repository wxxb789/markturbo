//! Content-addressed local block cache for bilingual translation.
//!
//! The cache lives in the per-user application-data directory as plaintext
//! SQLite in WAL mode. A cache key binds the wire format, normalized endpoint,
//! model, target language and exact source block bytes, so switching either
//! endpoint or model cannot cross-hit. Credential resolution happens only for
//! the uncached blocks a caller actually sends.
//!
//! Refused roots (Git worktrees, redirected symlinks or junctions, hard
//! links), an oversized value, an exhausted budget, lock contention, a corrupt
//! database or a disabled cache all degrade to cache misses; none affects the
//! document.

mod key;
mod paths;
mod store;

pub use self::key::CacheIdentity;
pub use self::paths::Refusal;
pub use self::store::{
    CACHE_TTL_SECONDS, CacheBudget, CacheEntry, DEFAULT_CACHE_CAP_BYTES, TranslationCache,
};

#[cfg(test)]
mod tests;
