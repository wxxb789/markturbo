//! The credential store of every test build.
//!
//! A unit test (`cfg(test)`) or an integration test (which turns on the
//! `test-vault` feature through the crate's dev-dependency on itself) gets
//! this in-memory store from [`AppState::new`](crate::state::AppState::new)
//! instead of the platform's secure store: no test reads, writes or deletes a
//! credential of the person running it. A release build compiles none of it.
//!
//! The store is one per process, as the platform's is: every state a test
//! binary builds sees the keys another stored.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use mt_core::credentials::CredentialVault;
#[cfg(test)]
use mt_core::credentials::{CredentialError, Secret, SecureCredentialStore};
use mt_core::test_support::credentials::FakeCredentialStore;

static STORE: LazyLock<Arc<FakeCredentialStore>> = LazyLock::new(Arc::default);

/// A credential store with nothing in it: the test never reaches the
/// platform's secure store.
#[cfg(test)]
pub(crate) struct NoStore;

#[cfg(test)]
impl SecureCredentialStore for NoStore {
    fn is_supported(&self) -> bool {
        false
    }
    fn read(&self, _: &str) -> Result<Option<Secret>, CredentialError> {
        Ok(None)
    }
    fn write(&self, _: &str, _: &Secret) -> Result<(), CredentialError> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), CredentialError> {
        Ok(())
    }
}

/// Whether two paths name the one entry: the same spelling, or the file
/// system's long spelling of both. A test names the path it asked the app to
/// open; the app stores the long spelling, so the two still meet.
fn same_path(left: &Path, right: &Path) -> bool {
    left == right || mt_core::workspace::long_path(left) == mt_core::workspace::long_path(right)
}

type ReviewGenerationHook = Box<dyn Fn() + Send + 'static>;

// One hook, run when a sent Review's task reaches its generation check. A
// later install replaces it.
static REVIEW_GENERATION_CHECKED: LazyLock<Mutex<Option<ReviewGenerationHook>>> =
    LazyLock::new(|| Mutex::new(None));

// Runs `hook` when a sent Review's task reaches its generation check: a
// test waits on that instead of on the transport, so a late answer's
// handling is observed where it is decided.
pub fn on_review_generation_checked(hook: impl Fn() + Send + 'static) {
    *REVIEW_GENERATION_CHECKED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Box::new(hook));
}

pub(crate) fn review_generation_checked() {
    let hook = REVIEW_GENERATION_CHECKED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(hook) = hook.as_ref() {
        hook();
    }
}

type KeepMineProbeHook = Box<dyn Fn(&Path) + Send + 'static>;

static KEEP_MINE_PROBES: LazyLock<Mutex<Vec<(PathBuf, KeepMineProbeHook)>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// Run `hook` between Keep mine's probe of a readable regular file at `path`
/// and the overwrite fingerprint's read: a test stages that race. Answers
/// once, for that path only.
pub fn on_keep_mine_probe(path: impl Into<PathBuf>, hook: impl Fn(&Path) + Send + 'static) {
    KEEP_MINE_PROBES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push((path.into(), Box::new(hook)));
}

pub(crate) fn keep_mine_probe_readable(path: &Path) {
    let hook = {
        let mut probes = KEEP_MINE_PROBES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        probes
            .iter()
            .position(|(registered, _)| same_path(registered, path))
            .map(|index| probes.remove(index).1)
    };
    if let Some(hook) = hook {
        hook(path);
    }
}

static TRANSLATION_START_GATES: LazyLock<Mutex<Vec<PathBuf>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));
static TRANSLATION_STARTS_REACHED: AtomicUsize = AtomicUsize::new(0);
static TRANSLATION_TASKS_FINISHED: AtomicUsize = AtomicUsize::new(0);

pub fn gate_translation_start(release: impl Into<PathBuf>) {
    TRANSLATION_START_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(release.into());
}

pub fn translation_starts_reached() -> usize {
    TRANSLATION_STARTS_REACHED.load(Ordering::Acquire)
}

pub fn translation_tasks_finished() -> usize {
    TRANSLATION_TASKS_FINISHED.load(Ordering::Acquire)
}

pub(crate) fn wait_for_translation_start() {
    let release = {
        let mut gates = TRANSLATION_START_GATES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if gates.is_empty() {
            return;
        }
        let release = gates.remove(0);
        TRANSLATION_STARTS_REACHED.fetch_add(1, Ordering::Release);
        release
    };
    while !release.exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn note_translation_finished() {
    TRANSLATION_TASKS_FINISHED.fetch_add(1, Ordering::Release);
}

/// How many stepped-clock repaints the glow clock has run, for a test that
/// must observe the clock's liveness rather than its drawing: a frozen clock
/// draws no difference on a static screen.
pub fn glow_ticks() -> u64 {
    crate::ui::glow::tick_count()
}

static CHECKPOINT_TICKS: AtomicUsize = AtomicUsize::new(0);

/// How many checkpoint ticks the app has run: a test that must observe the
/// ticker's work waits on this instead of elapsing real time.
pub fn checkpoint_ticks() -> usize {
    CHECKPOINT_TICKS.load(Ordering::Acquire)
}

pub(crate) fn note_checkpoint_tick() {
    CHECKPOINT_TICKS.fetch_add(1, Ordering::Release);
}

/// The vault [`AppState::new`](crate::state::AppState::new) uses in a test
/// build.
pub(crate) fn vault() -> CredentialVault {
    CredentialVault::with_test_store(STORE.clone())
}

/// The secret this process's store holds for `target`, for a test's own
/// assertions.
pub fn stored(target: &str) -> Option<String> {
    STORE.stored(target)
}

struct PathGate {
    path: PathBuf,
    releases: Vec<PathBuf>,
    next: usize,
    completed: usize,
}

static PATH_GATES: LazyLock<Mutex<Vec<PathGate>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Hold every blocking read of `path` until `release` exists, so a test can
/// order a scan or a load against the work the UI thread does meanwhile.
pub fn gate_read(path: impl Into<PathBuf>, release: impl Into<PathBuf>) {
    gate_reads(path, [release])
}

/// Hold the Nth blocking read of `path` until the Nth of `releases` exists,
/// so a test can order two reads of one file; reads past the list wait for
/// its last path, as [`gate_read`] holds every read.
pub fn gate_reads(
    path: impl Into<PathBuf>,
    releases: impl IntoIterator<Item = impl Into<PathBuf>>,
) {
    PATH_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(PathGate {
            path: path.into(),
            releases: releases.into_iter().map(Into::into).collect(),
            next: 0,
            completed: 0,
        });
}

/// How many blocking reads of `path` have taken a release slot: each of them
/// has reached its gate.
pub fn gate_reads_started(path: &Path) -> usize {
    PATH_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|gate| same_path(&gate.path, path))
        .map_or(0, |gate| gate.next)
}

/// How many blocking reads of `path` have passed their gate: each of them
/// left the gate with its release seen, so the read itself has run.
pub fn gate_reads_completed(path: &Path) -> usize {
    PATH_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|gate| same_path(&gate.path, path))
        .map_or(0, |gate| gate.completed)
}

static COMMIT_GATES: LazyLock<Mutex<Vec<PathGate>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Hold the next blocking read of `path` — a reload or a workspace scan —
/// after its content was read and before its answer is committed, until the
/// release path exists, so a test can let the disk change at the moment the
/// answer is about to be applied.
pub fn gate_commit(path: impl Into<PathBuf>, release: impl Into<PathBuf>) {
    COMMIT_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(PathGate {
            path: path.into(),
            releases: vec![release.into()],
            next: 0,
            completed: 0,
        });
}

/// Whether a commit gate for `path` has been reached.
pub fn commit_gate_reached(path: &Path) -> bool {
    COMMIT_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|gate| same_path(&gate.path, path))
        .is_some_and(|gate| gate.next > 0)
}

pub(crate) fn wait_for_commit(path: &Path) {
    let release = {
        let mut gates = COMMIT_GATES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(gate) = gates.iter_mut().find(|gate| same_path(&gate.path, path)) else {
            return;
        };
        let release = gate
            .releases
            .get(gate.next)
            .or_else(|| gate.releases.last())
            .cloned();
        gate.next += 1;
        release
    };
    if let Some(release) = release {
        while !release.exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

static PICKER_FOCUS_RETURNS: AtomicUsize = AtomicUsize::new(0);

/// How many platform pickers have returned the keyboard to the app's own
/// window. The Win32 foreground cannot be seen headless, so this is how a
/// test tells that a picker's answer ran the return path.
pub fn picker_focus_returns() -> usize {
    PICKER_FOCUS_RETURNS.load(Ordering::Acquire)
}

pub(crate) fn note_picker_focus_return() {
    PICKER_FOCUS_RETURNS.fetch_add(1, Ordering::Release);
}

static SAVE_GATE_REACHED: AtomicBool = AtomicBool::new(false);

/// Whether the Save As test gate has been reached: the save is waiting for
/// its answer and has not read one yet ([`wait_for_save_gate`]).
pub fn save_gate_reached() -> bool {
    SAVE_GATE_REACHED.load(Ordering::Acquire)
}

/// Hold the next Save As after its picker was asked and before its answer is
/// read, until the path named by `MARKTURBO_TEST_SAVE_GATE` exists, so a test
/// can dirty another tab while the save is pending.
pub(crate) fn wait_for_save_gate() {
    let Some(release) = std::env::var_os("MARKTURBO_TEST_SAVE_GATE") else {
        return;
    };
    SAVE_GATE_REACHED.store(true, Ordering::Release);
    let release = PathBuf::from(release);
    while !release.exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
}

static PICKER_GATE_REACHED: AtomicBool = AtomicBool::new(false);

pub fn picker_gate_reached() -> bool {
    PICKER_GATE_REACHED.load(Ordering::Acquire)
}

/// Clears the Save As and picker gates, so a wait for this test's own gate
/// cannot pass on one a test before it in this process reached.
pub fn reset_gates() {
    SAVE_GATE_REACHED.store(false, Ordering::Release);
    PICKER_GATE_REACHED.store(false, Ordering::Release);
}

/// Makes the next app's opted-in first-launch check run again
/// ([`crate::state::reset_first_launch_check`]).
pub fn reset_first_launch_check() {
    crate::state::reset_first_launch_check();
}

pub(crate) fn wait_for_picker_gate() {
    let Some(release) = std::env::var_os("MARKTURBO_TEST_PICKER_GATE") else {
        return;
    };
    PICKER_GATE_REACHED.store(true, Ordering::Release);
    let release = PathBuf::from(release);
    while !release.exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
}

static SUPERSEDED_OPENS: LazyLock<Mutex<Vec<PathBuf>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Whether the folder open for `path` returned after a newer request took
/// its slot. A superseded open writes nothing, so only this tells a test
/// that the stale scan actually came back.
pub fn open_superseded(path: &Path) -> bool {
    SUPERSEDED_OPENS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|seen| same_path(seen, path))
}

pub(crate) fn note_superseded_open(path: &Path) {
    SUPERSEDED_OPENS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(path.to_path_buf());
}

static DUPLICATE_OPENS: LazyLock<Mutex<Vec<PathBuf>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Whether a late read of `path` found its tab already open and focused it
/// instead of inserting a duplicate.
pub fn duplicate_open_focused(path: &Path) -> bool {
    DUPLICATE_OPENS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|seen| same_path(seen, path))
}

pub(crate) fn note_duplicate_open(path: &Path) {
    DUPLICATE_OPENS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(path.to_path_buf());
}

static SUPERSEDED_RELOADS: LazyLock<Mutex<Vec<PathBuf>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Whether a reload of `path` was dropped after a newer request took its
/// slot. A superseded answer writes nothing, so only this tells a test that
/// the stale answer was handled.
pub fn reload_superseded(path: &Path) -> bool {
    SUPERSEDED_RELOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|seen| same_path(seen, path))
}

pub(crate) fn note_superseded_reload(path: &Path) {
    SUPERSEDED_RELOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(path.to_path_buf());
}

static MANUAL_RELOAD_GATES: LazyLock<Mutex<Vec<PathGate>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// Hold the next manual Reload's blocking read until `release` exists: the
/// gate belongs to the confirmed Reload, never to an automatic read of the
/// path.
pub fn gate_manual_reload(path: impl Into<PathBuf>, release: impl Into<PathBuf>) {
    gate_manual_reloads(path, [release])
}

/// [`gate_manual_reload`] with one release per manual Reload of `path`.
pub fn gate_manual_reloads(
    path: impl Into<PathBuf>,
    releases: impl IntoIterator<Item = impl Into<PathBuf>>,
) {
    MANUAL_RELOAD_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(PathGate {
            path: path.into(),
            releases: releases.into_iter().map(Into::into).collect(),
            next: 0,
            completed: 0,
        });
}

/// How many manual Reloads of `path` have reached their gate.
pub fn manual_reload_gate_started(path: &Path) -> usize {
    MANUAL_RELOAD_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|gate| same_path(&gate.path, path))
        .map_or(0, |gate| gate.next)
}

/// Wait on this path's manual-reload gate, if a test set one. Runs inside the
/// blocking read's thread, so the UI thread never waits.
pub(crate) fn wait_for_manual_reload(path: &Path) {
    let release = {
        let mut gates = MANUAL_RELOAD_GATES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(gate) = gates.iter_mut().find(|gate| same_path(&gate.path, path)) else {
            return;
        };
        let release = gate
            .releases
            .get(gate.next)
            .or_else(|| gate.releases.last())
            .cloned();
        gate.next += 1;
        release
    };
    if let Some(release) = release {
        while !release.exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// What decided a manual Reload's read: the answer kind a test waits on, so
/// a failed read can never stand in for the applied or kept-conflict one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualReloadAnswer {
    /// The disk version was adopted.
    Applied,
    /// The revision moved while the disk was read: the buffer, its dirty
    /// mark and the conflict stay.
    KeptConflict,
    /// A newer Reload took the tab's slot before this answer landed.
    Superseded,
    /// The disk read failed.
    Failed,
    /// The tab was gone by the time the answer landed.
    Closed,
    /// A disk event moved the tab on while the read was in flight.
    DiskMoved,
}

static MANUAL_RELOAD_ANSWERS: LazyLock<Mutex<Vec<(PathBuf, ManualReloadAnswer)>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// The answers the manual Reloads of `path` have decided, oldest first. A
/// test waits on this instead of on the transport.
pub fn manual_reload_answers(path: &Path) -> Vec<ManualReloadAnswer> {
    MANUAL_RELOAD_ANSWERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter(|(seen, _)| same_path(seen, path))
        .map(|(_, kind)| *kind)
        .collect()
}

pub(crate) fn note_manual_reload_answer(path: &Path, kind: ManualReloadAnswer) {
    MANUAL_RELOAD_ANSWERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push((path.to_path_buf(), kind));
}

static BLOCKED_DRAGS: AtomicUsize = AtomicUsize::new(0);
static BLOCKED_DROPS: AtomicUsize = AtomicUsize::new(0);
static DROPS_DECIDED: AtomicUsize = AtomicUsize::new(0);

/// How many drags were refused because a card, Settings or another surface
/// owned the interaction.
pub fn blocked_drags() -> usize {
    BLOCKED_DRAGS.load(Ordering::Acquire)
}

/// How many drops (or their commits) were refused because a card, Settings
/// or another surface owned the interaction.
pub fn blocked_drops() -> usize {
    BLOCKED_DROPS.load(Ordering::Acquire)
}

pub(crate) fn note_blocked_drag() {
    BLOCKED_DRAGS.fetch_add(1, Ordering::Release);
}

pub(crate) fn note_blocked_drop() {
    BLOCKED_DROPS.fetch_add(1, Ordering::Release);
}

/// How many drops ran their task to its decision: every document was read or
/// refused and every folder was committed or superseded, so a test asserting
/// a notice's absence knows the drop can no longer publish one.
pub fn drops_decided() -> usize {
    DROPS_DECIDED.load(Ordering::Acquire)
}

pub(crate) fn note_drop_decided() {
    DROPS_DECIDED.fetch_add(1, Ordering::Release);
}

/// Wait on this path's gate, if a test set one. Runs inside the blocking
/// read's thread, so the UI thread never waits.
pub(crate) fn wait_for_read(path: &Path) {
    let release = {
        let mut gates = PATH_GATES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(gate) = gates.iter_mut().find(|gate| same_path(&gate.path, path)) else {
            return;
        };
        let release = gate
            .releases
            .get(gate.next)
            .or_else(|| gate.releases.last())
            .cloned();
        gate.next += 1;
        release
    };
    if let Some(release) = release {
        while !release.exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut gates = PATH_GATES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(gate) = gates.iter_mut().find(|gate| same_path(&gate.path, path)) {
            gate.completed += 1;
        }
    }
}

static ARTIFACT_GATES: LazyLock<Mutex<Vec<PathGate>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Hold artifact discovery for `path` until `release` exists. Separate from
/// [`gate_reads`] so artifact scans never consume a folder-open or search gate.
pub fn gate_artifact_scan(path: impl Into<PathBuf>, release: impl Into<PathBuf>) {
    ARTIFACT_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(PathGate {
            path: path.into(),
            releases: vec![release.into()],
            next: 0,
            completed: 0,
        });
}

/// How many artifact scans of `path` reached their gate.
pub fn artifact_gate_started(path: &Path) -> usize {
    ARTIFACT_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|gate| same_path(&gate.path, path))
        .map_or(0, |gate| gate.next)
}

/// How many artifact scans of `path` passed their gate.
pub fn artifact_gate_completed(path: &Path) -> usize {
    ARTIFACT_GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|gate| same_path(&gate.path, path))
        .map_or(0, |gate| gate.completed)
}

pub(crate) fn wait_for_artifact_scan(path: &Path) {
    let release = {
        let mut gates = ARTIFACT_GATES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(gate) = gates.iter_mut().find(|gate| same_path(&gate.path, path)) else {
            return;
        };
        let release = gate.releases.last().cloned();
        gate.next += 1;
        release
    };
    if let Some(release) = release {
        while !release.exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut gates = ARTIFACT_GATES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(gate) = gates.iter_mut().find(|gate| same_path(&gate.path, path)) {
            gate.completed += 1;
        }
    }
}

static DROPPED_ARTIFACT_SCANS: LazyLock<Mutex<Vec<PathBuf>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// Whether a superseded artifact scan for `path` returned and wrote nothing.
pub fn artifact_scan_dropped(path: &Path) -> bool {
    DROPPED_ARTIFACT_SCANS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|seen| same_path(seen, path))
}

pub(crate) fn note_artifact_scan_dropped(path: &Path) {
    DROPPED_ARTIFACT_SCANS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(path.to_path_buf());
}
