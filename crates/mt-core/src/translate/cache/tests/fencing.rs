use std::sync::{Mutex, mpsc};
use std::time::Duration;

use super::*;

#[test]
fn a_clear_between_the_epoch_check_and_commit_waits_for_the_store() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    let epoch = cache.epoch();
    let (entered, entered_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    cache.set_before_commit_hook(move || {
        let _ = entered.send(());
        let _ = release_rx
            .lock()
            .expect("the release receiver")
            .recv_timeout(Duration::from_secs(5));
    });

    let storing = cache.clone();
    let store = std::thread::spawn(move || storing.store(epoch, &[entry(key(1), "backfilled")]));
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the store reached its commit window");

    let clearing = cache.clone();
    let (cleared, cleared_rx) = mpsc::channel();
    let clear = std::thread::spawn(move || {
        let result = clearing.clear();
        let _ = cleared.send(result);
    });
    assert!(
        cleared_rx.recv_timeout(Duration::from_millis(150)).is_err(),
        "Clear interleaved between the epoch check and the commit"
    );

    release.send(()).expect("release the store");
    assert_eq!(store.join().expect("the store thread"), 1);
    assert!(
        cleared_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("Clear ran")
    );
    clear.join().expect("the clear thread");

    assert!(!db(dir.path()).exists(), "a row survived Clear");
    assert_eq!(cache.epoch(), epoch.wrapping_add(1));
}

#[test]
fn a_disabled_cache_refuses_a_backfill_captured_before_disable() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    let epoch = cache.epoch();
    cache.set_enabled(false);
    assert_eq!(cache.store(epoch, &[entry(key(2), "late")]), 0);
    cache.set_enabled(true);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(2), "fresh")]), 1);
}

#[test]
fn clear_after_a_committed_backfill_leaves_no_rows() {
    let dir = dir();
    let cache = cache(dir.path(), 256 * 1024, true);
    let epoch = cache.epoch();
    assert_eq!(cache.store(epoch, &[entry(key(3), "committed")]), 1);
    assert!(cache.clear());
    assert_eq!(cache.lookup(&[key(3)]), vec![None]);
    assert!(!db(dir.path()).exists());
}
