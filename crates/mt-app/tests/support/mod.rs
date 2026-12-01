//! Helpers shared by the headless integration tests.
//!
//! A headless app only advances while a step or a pump runs: `press`,
//! `answer_dialog` and `settle` can return before the task they started has
//! shown its dialog or written its file, and a `thread::sleep` in the test
//! thread never advances the app at all. These waits pump frames until the
//! observable outcome lands, bounded, and report the on-screen texts when it
//! never does.
#![allow(dead_code)] // Each test binary uses a subset of these helpers.

mod fixture;
#[allow(unused_imports)]
pub use fixture::*;

use std::path::Path;
use std::time::{Duration, Instant};

use nsh_testing::{DragOptions, Headless, Screen};

/// How long one pumped frame waits for the app before the loop looks again.
const STEP: Duration = Duration::from_millis(25);

/// How long one wait's closing engine round-trip may take.
const ROUND_TRIP: Duration = Duration::from_secs(5);

fn pump(app: &mut Headless) {
    app.next_change(STEP).expect("settle while waiting");
}

/// Waits until `path` exists, then leaves what the write produced applied.
pub fn wait_for_path(app: &mut Headless, path: &Path, what: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "{what}: {:?} on screen",
            app.screen().texts()
        );
        pump(app);
    }
    round_trip(app, what);
}

/// Waits until the text at `path` satisfies `holds`, then leaves what the
/// write produced applied.
pub fn wait_for_file(
    app: &mut Headless,
    path: &Path,
    holds: impl Fn(&str) -> bool,
    what: &str,
    timeout: Duration,
) {
    let deadline = Instant::now() + timeout;
    loop {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if holds(&text) {
            round_trip(app, what);
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: {path:?} holds {text:?} with {:?} on screen",
            app.screen().texts()
        );
        pump(app);
    }
}

/// Waits until the app shows a dialog.
pub fn wait_for_pending_dialog(app: &mut Headless, what: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while app.pending_dialog().is_none() {
        assert!(
            Instant::now() < deadline,
            "{what}: {:?} on screen",
            app.screen().texts()
        );
        pump(app);
    }
}

/// Waits until `done` holds for what the app shows, advancing it between
/// looks: `Headless::wait_until()` only looks again after a batch, so on the
/// system clock a marker a background thread sets without scheduling UI work
/// can time out while the condition already holds. The wait ends with one
/// engine round-trip first (`Headless::catch_up` alone only drains the
/// batches already queued), so the UI that follows the marker is applied
/// before the caller's assertions read the screen.
pub fn wait_for_marker(
    app: &mut Headless,
    what: &str,
    timeout: Duration,
    done: impl Fn(&Screen) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        if done(app.screen()) {
            round_trip(app, what);
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: {:?} on screen",
            app.screen().texts()
        );
        pump(app);
    }
}

/// One engine round-trip: the engine queues the batches for everything it had
/// run, and the screen applies them once it answers. A gone engine applies
/// nothing more.
fn round_trip(app: &mut Headless, what: &str) {
    use std::sync::mpsc::RecvTimeoutError;

    let engine = app.engine().control();
    let (sent, received) = std::sync::mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    match received.recv_timeout(ROUND_TRIP) {
        Ok(()) | Err(RecvTimeoutError::Disconnected) => app.catch_up(),
        Err(RecvTimeoutError::Timeout) => {
            panic!("{what}: the engine never finished its round-trip")
        }
    }
}

/// A full hold-to-send: the production control declares no long-press delay,
/// so the harness holds until the card closes on the send, then releases.
pub fn hold_send(app: &mut Headless) {
    use nsh_core::geometry::{point, px};

    app.drag_and_hold(
        "id:consent-send",
        point(px(0.0), px(0.0)),
        DragOptions::default(),
    )
    .expect("hold the send control");
    let deadline = Instant::now() + Duration::from_secs(10);
    while app
        .screen()
        .matches("id:consent-card")
        .expect("the consent card selector")
    {
        assert!(
            Instant::now() < deadline,
            "the consent hold never authorized: {:?}",
            app.screen().texts()
        );
        app.next_frame(Duration::from_millis(16))
            .expect("advance the hold's charge");
    }
    app.drop_held().expect("release the send control");
}

/// Moves a manual clock by `time`, a display frame at a time, without
/// settling: it is the injected advance a test needs to stop mid-animation,
/// which [`Headless::run_for`] would finish.
pub fn advance(app: &mut Headless, time: Duration) -> Result<(), String> {
    assert!(
        app.clock().is_manual(),
        "advance() moves the injected clock only"
    );
    let mut moved = Duration::ZERO;
    while moved < time {
        let by = Duration::from_millis(16).min(time - moved);
        moved += app.next_frame(by)?;
    }
    Ok(())
}
