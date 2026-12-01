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
//! own holds [`lock`] for as long as its probe reads it, and writes every
//! variable through [`set_var`] or [`remove_var`], and the working directory
//! through [`set_current_dir`]. The guard remembers, once per name, what the
//! variable held before its holder first changed it, and puts every one back
//! that way — its value, or its absence — when it drops, while the lock is
//! still held, so nothing a test set outlives the test. The lock is one per
//! process, a static of this library rather than of a test module, so it also
//! serializes the tests of different modules linked into one binary — the
//! integration suite.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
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
/// test file, or a module of the suite. Dropping it restores every variable
/// its holder changed through [`set_var`], [`remove_var`] or
/// [`set_current_dir`].
pub struct EnvLock {
    _lock: MutexGuard<'static, ()>,
}

/// The one lock of this process.
static LOCK: Mutex<()> = Mutex::new(());

/// What each variable held before this lock's holder first changed it.
static SAVED: Mutex<Vec<(String, Option<OsString>)>> = Mutex::new(Vec::new());

/// The working directory this lock's holder found, before it moved the
/// process to another one.
static SAVED_CWD: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Sets one process-global variable for the rest of the lock's life; the
/// caller holds [`lock`].
pub fn set_var(name: &str, value: impl AsRef<OsStr>) {
    save(name);
    // SAFETY: the caller holds `lock`, so one test at a time reads or writes
    // the process-global variables.
    unsafe { std::env::set_var(name, value) };
}

/// Removes one process-global variable for the rest of the lock's life; the
/// caller holds [`lock`].
pub fn remove_var(name: &str) {
    save(name);
    // SAFETY: as [`set_var`].
    unsafe { std::env::remove_var(name) };
}

/// Moves the process's working directory for the rest of the lock's life;
/// the caller holds [`lock`].
pub fn set_current_dir(path: impl AsRef<Path>) -> std::io::Result<()> {
    {
        let mut saved = SAVED_CWD
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if saved.is_none() {
            *saved = Some(std::env::current_dir().unwrap_or_default());
        }
    }
    std::env::set_current_dir(path)
}

/// Remembers `name`'s value the first time this lock's holder changes it.
fn save(name: &str) {
    let mut saved = SAVED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !saved.iter().any(|(seen, _)| seen == name) {
        saved.push((name.to_owned(), std::env::var_os(name)));
    }
}

impl Drop for EnvLock {
    fn drop(&mut self) {
        let saved = std::mem::take(
            &mut *SAVED
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        for (name, value) in saved {
            // SAFETY: the lock is still held.
            unsafe {
                match value {
                    Some(value) => std::env::set_var(&name, value),
                    None => std::env::remove_var(&name),
                }
            }
        }
        let cwd = std::mem::take(
            &mut *SAVED_CWD
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        if let Some(cwd) = cwd {
            let _ = std::env::set_current_dir(cwd);
        }
    }
}

/// Takes the process lock; see the module docs.
pub fn lock() -> EnvLock {
    EnvLock {
        _lock: LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
    }
}
