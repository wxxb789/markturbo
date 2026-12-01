//! The inline UI tests' shared probes: the press that does not settle, and the
//! fixture files the probes open.
//!
//! `Headless::press` settles (it runs frames until the app is idle). A test
//! that owns the manual clock dispatches one raw `Press` on a control's press
//! target and flushes the engine instead, so it chooses exactly when the next
//! frame runs. The helpers live here so every UI module presses the same way.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{LazyLock, Mutex, mpsc},
    time::Duration,
};

use nsh_core::{EventKind, EventPayload};
use nsh_testing::Headless;

/// One `Press` on the control `selector` names, flushed to the engine but not
/// settled: no frame runs. The event goes to the view a press reaches (its
/// press target, not merely the matched view), as `Headless::press` picks it.
pub(crate) fn press_without_settling(app: &Headless, selector: &str) {
    let target = app
        .screen()
        .press_target(selector)
        .unwrap_or_else(|why| panic!("press `{selector}`: {why}"))
        .unwrap_or_else(|| panic!("`{selector}` is not a control a press reaches"));
    let engine = app.engine().control();
    engine.dispatch_event(
        target,
        EventKind::Press,
        EventPayload::Press(Default::default()),
    );
    let (sent, received) = mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|why| panic!("the press on `{selector}` did not flush: {why}"));
}

/// [`press_without_settling`], then the batches that arrived: the screen shows
/// what the press did, without a frame running. A test whose next assertion
/// reads the layout the press produced uses this one.
pub(crate) fn press_and_catch_up(app: &mut Headless, selector: &str) {
    press_without_settling(app, selector);
    app.catch_up();
}

/// The fixture file `file` holds `text`, once per process: it outlives every
/// app that opens it, and its directory with it.
///
/// `key` identifies the fixture (two fixtures must not share one); `file` is
/// the name the app shows in its title and its notices.
pub(crate) fn probe_file(
    key: &'static str,
    file: &'static str,
    text: impl FnOnce() -> String,
) -> PathBuf {
    static FILES: LazyLock<Mutex<HashMap<&'static str, (tempfile::TempDir, PathBuf)>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    // One fixture's failed setup must not take the others down with it, so a
    // poisoned map is taken back rather than panicked on.
    let mut files = FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    files
        .entry(key)
        .or_insert_with(|| {
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join(file);
            std::fs::write(&path, text()).expect("write the fixture");
            (dir, path)
        })
        .1
        .clone()
}
