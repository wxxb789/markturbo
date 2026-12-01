//! The test binaries' process environment.
//!
//! Every `AppState` reads its settings, recovery records and usage counters
//! from `$MARKTURBO_CONFIG_DIR` and `$MARKTURBO_DATA_DIR`, which are
//! process-global, while the tests run in parallel threads. So the binary
//! sets them once, to one temporary directory that lives as long as the
//! process, before the first state is built, and no test changes them after:
//! no test reads another's (possibly deleted) directory, and none reads or
//! writes the person's own settings.
//!
//! A test that must point another process-global variable somewhere of its
//! own holds [`lock`] for as long as its probe reads it. The lock is one per
//! process, a static of this library rather than of a test module, so it also
//! serializes the tests of different modules linked into one binary — the
//! integration suite.

use std::sync::{Mutex, MutexGuard};

/// Points the app's config and data directories at this process's own
/// temporary directory, once.
#[cfg(test)]
pub(crate) fn hermetic() {
    use std::sync::OnceLock;

    static ROOT: OnceLock<tempfile::TempDir> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = tempfile::tempdir().expect("the test binary's config dir");
        // SAFETY: set once under the `OnceLock`, before any state reads the
        // variables; on Windows `set_var` is thread-safe, other env changes use `test_env::lock`.
        unsafe {
            std::env::set_var("MARKTURBO_CONFIG_DIR", root.path());
            std::env::set_var("MARKTURBO_DATA_DIR", root.path().join("data"));
            std::env::set_var(
                "MARKTURBO_TEST_LOCK_NAMESPACE",
                std::process::id().to_string(),
            );
        }
        root
    });
}

/// Serializes the tests that set any other process-global variable: one lock
/// per binary, whether the test module is a unit test, a single integration
/// test file, or a module of the suite.
pub fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
