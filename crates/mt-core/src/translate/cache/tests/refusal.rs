use std::path::Path;
use std::sync::Mutex;

use super::*;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn git_worktree() -> TempDir {
    let dir = dir();
    fs::create_dir_all(dir.path().join(".git/objects")).expect("a git directory");
    dir
}

fn with_data_dir<T>(path: &Path, f: impl FnOnce() -> T) -> T {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let previous = std::env::var_os("MARKTURBO_DATA_DIR");
    // SAFETY: this module serializes every environment write with ENV_LOCK,
    // and no other test in this process reads the variable concurrently.
    unsafe { std::env::set_var("MARKTURBO_DATA_DIR", path) };
    let result = f();
    match previous {
        Some(value) => unsafe { std::env::set_var("MARKTURBO_DATA_DIR", value) },
        None => unsafe { std::env::remove_var("MARKTURBO_DATA_DIR") },
    }
    result
}

#[test]
fn a_data_directory_inside_a_git_worktree_creates_no_database() {
    let repo = git_worktree();
    let data = repo.path().join("data");
    let cache = with_data_dir(&data, || TranslationCache::open(true));
    assert_eq!(cache.refusal(), Some(Refusal::GitWorktree));
    assert_eq!(cache.lookup(&[key(1)]), vec![None]);
    assert_eq!(cache.store(0, &[entry(key(1), "value")]), 0);
    assert!(!data.join(FILE).exists(), "a DB was created in the repo");
    assert!(!data.exists(), "the repo gained a data directory");
}

#[test]
fn a_directory_redirect_into_a_git_worktree_is_refused() {
    let repo = git_worktree();
    let root = dir();
    let link = root.path().join("redirected-data");
    assert!(redirect(&link, repo.path()), "the host needs a redirect");
    let cache = cache(&link, 256 * 1024, true);
    assert!(
        matches!(
            cache.refusal(),
            Some(Refusal::Symlink | Refusal::GitWorktree)
        ),
        "a redirected data directory was accepted: {:?}",
        cache.refusal()
    );
    assert_eq!(cache.store(0, &[entry(key(2), "value")]), 0);
    assert!(!repo.path().join(FILE).exists(), "the target was written");
    assert!(!repo.path().join(format!("{FILE}-wal")).exists());
}

#[test]
fn a_file_redirect_at_the_database_or_a_sidecar_is_refused() {
    let root = dir();
    let target_dir = root.path().join("outside");
    fs::create_dir_all(&target_dir).expect("the outside directory");
    let target = target_dir.join("translated.txt");
    fs::write(&target, b"do not touch").expect("the outside file");
    let data = root.path().join("data");
    fs::create_dir_all(&data).expect("the data directory");
    let database = db(&data);
    if !file_redirect(&database, &target) && !file_redirect(&database, &target_dir) {
        panic!("the host cannot create a file redirect");
    }
    let before = bytes(&target);
    let cache = cache(&data, 256 * 1024, true);
    assert!(cache.refusal().is_some(), "the redirect was accepted");
    assert_eq!(cache.store(0, &[entry(key(3), "value")]), 0);
    assert_eq!(cache.lookup(&[key(3)]), vec![None]);
    assert!(!cache.clear(), "Clear followed the redirect");
    assert_eq!(bytes(&target), before, "the target was modified");
    assert!(
        std::fs::symlink_metadata(&database).is_ok(),
        "the redirect was deleted"
    );
}

#[test]
fn a_hard_link_at_the_database_is_refused_without_deleting_it() {
    let root = dir();
    let target_dir = root.path().join("outside");
    fs::create_dir_all(&target_dir).expect("the outside directory");
    let target = target_dir.join("outside.db");
    fs::write(&target, b"do not touch").expect("the outside file");
    let data = root.path().join("data");
    fs::create_dir_all(&data).expect("the data directory");
    let database = db(&data);
    fs::hard_link(&target, &database).expect("a hard link");
    let before = bytes(&target);

    let cache = cache(&data, 256 * 1024, true);
    assert_eq!(cache.refusal(), Some(Refusal::HardLink));
    assert_eq!(cache.store(0, &[entry(key(4), "value")]), 0);
    assert_eq!(cache.lookup(&[key(4)]), vec![None]);
    assert!(!cache.clear(), "Clear deleted the hard-linked database");
    assert_eq!(bytes(&target), before, "the linked file was modified");
    assert!(database.is_file(), "the hard link was deleted");
}

#[test]
fn a_hard_link_at_a_sidecar_is_refused_without_deleting_the_database() {
    let root = dir();
    let target = root.path().join("outside-shm");
    fs::write(&target, b"do not touch").expect("the outside file");
    let data = root.path().join("data");
    let cache = cache(&data, 256 * 1024, true);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(5), "kept")]), 1);
    cache.close_for_test();
    let shm = sidecar(&data, "-shm");
    let _ = fs::remove_file(&shm);
    fs::hard_link(&target, &shm).expect("a hard link");
    let database = db(&data);
    let database_before = bytes(&database);

    assert_eq!(cache.store(cache.epoch(), &[entry(key(6), "late")]), 0);
    assert!(!cache.clear(), "Clear followed the sidecar hard link");
    assert_eq!(bytes(&target), b"do not touch");
    assert_eq!(
        bytes(&database),
        database_before,
        "the database was modified"
    );
    assert!(database.is_file(), "the database was deleted");
}

#[test]
fn a_file_redirect_at_a_sidecar_is_refused() {
    for suffix in ["-wal", "-shm"] {
        let root = dir();
        let target = root.path().join(format!("outside{suffix}"));
        fs::write(&target, b"do not touch").expect("the outside file");
        let data = root.path().join("data");
        let opened = cache(&data, 256 * 1024, true);
        assert_eq!(opened.store(opened.epoch(), &[entry(key(9), "kept")]), 1);
        opened.close_for_test();
        let sidecar_path = sidecar(&data, suffix);
        let _ = fs::remove_file(&sidecar_path);
        if !file_redirect(&sidecar_path, &target)
            && !file_redirect(&sidecar_path, &root.path().join("outside"))
        {
            panic!("the host cannot create a redirect");
        }
        let before = bytes(&target);
        let reopened = cache(&data, 256 * 1024, true);
        assert!(reopened.refusal().is_some(), "{suffix} was accepted");
        assert_eq!(
            reopened.store(reopened.epoch(), &[entry(key(10), "late")]),
            0
        );
        assert!(!reopened.clear(), "Clear followed the {suffix} redirect");
        assert_eq!(bytes(&target), before, "the target was modified");
        assert!(std::fs::symlink_metadata(&sidecar_path).is_ok());
    }
}

#[cfg(windows)]
fn short_path(path: &Path) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut buffer = vec![0u16; wide.len()];
    loop {
        // SAFETY: `wide` is NUL-terminated and `buffer` is live and sized.
        let written = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer)) };
        if written == 0 {
            return None;
        }
        if (written as usize) < buffer.len() {
            buffer.truncate(written as usize);
            return Some(std::ffi::OsString::from_wide(&buffer).into());
        }
        buffer.resize(written as usize + 1, 0);
    }
}

#[cfg(windows)]
#[test]
fn a_short_path_spelling_resolves_to_the_same_cache_path() {
    use crate::translate::cache::paths::cache_path_in;

    let root = dir();
    let data = root.path().join("data");
    fs::create_dir(&data).expect("the data directory");
    let Some(short) = short_path(&data) else {
        return;
    };
    assert_eq!(
        cache_path_in(&short).expect("the short spelling"),
        cache_path_in(&data).expect("the long spelling"),
        "an 8.3 short path named a different cache file"
    );
    let cache = cache(&short, 256 * 1024, true);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(11), "value")]), 1);
    assert!(db(&data).is_file());
}

#[cfg(unix)]
#[test]
fn a_sidecar_redirect_after_open_refuses_every_operation() {
    let dir = dir();
    let root = dir.path().join("redirected");
    fs::create_dir(&root).expect("the redirect target");
    let cache = cache(dir.path(), 256 * 1024, true);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(15), "kept")]), 1);
    let target = root.join("outside");
    fs::write(&target, b"do not touch").expect("the target file");
    let shm = sidecar(dir.path(), "-shm");
    let _ = fs::remove_file(&shm);
    if !file_redirect(&shm, &target) {
        panic!("the host cannot create a sidecar redirect");
    }
    assert_eq!(cache.lookup(&[key(15)]), vec![None]);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(16), "late")]), 0);
    assert!(!cache.clear(), "Clear followed the after-open redirect");
    assert_eq!(bytes(&target), b"do not touch");
}

#[test]
fn a_data_directory_redirect_after_construction_refuses_clear_and_writes() {
    let root = dir();
    let data = root.path().join("data");
    fs::create_dir(&data).expect("the data directory");
    let cache = cache(&data, 256 * 1024, true);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(31), "kept")]), 1);
    cache.close_for_test();
    let outside = root.path().join("outside");
    fs::create_dir(&outside).expect("the redirect target");
    let sentinel = outside.join(FILE);
    fs::write(&sentinel, b"do not touch").expect("the target sentinel");
    let backup = root.path().join("backup");
    fs::rename(&data, &backup).expect("move the verified data directory");
    assert!(
        redirect(&data, &outside),
        "the host cannot redirect the data directory"
    );

    assert!(
        !cache.clear(),
        "Clear followed the redirected data directory"
    );
    assert_eq!(
        cache.store(cache.epoch(), &[entry(key(32), "late")]),
        0,
        "a write followed the redirected data directory"
    );
    assert_eq!(cache.lookup(&[key(31)]), vec![None]);
    assert_eq!(bytes(&sentinel), b"do not touch");
}
