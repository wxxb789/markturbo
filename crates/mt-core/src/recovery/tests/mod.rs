use std::{
    sync::{Arc, atomic::AtomicUsize},
    time::{Duration, Instant, SystemTime},
};

use crate::review::provider::REVISION_MAX_ANSWER_BYTES;

use super::*;

// The items the production split moved behind a private child module. The
// tests used to see them through the single `recovery` module.
use crate::document::io::LoadedFile;
use crate::recovery::codec::{DiskFileStamp, DiskRevisionAnswer, DiskRevisionAnswerState};
use crate::recovery::retirement::{RetirementMarker, is_retired_path};
#[cfg(windows)]
use crate::recovery::root::{
    is_local_recovery_drive_type, nearest_existing_production_ancestor,
    production_root_path_exists, production_volume_root,
};
use crate::recovery::transaction::recovery_filename;
use crate::recovery::waves::{recovery_worker_limit, recovery_worker_limit_for};

const TEST_SYNC_DEADLOCK_GUARD: Duration = Duration::from_secs(5);

enum PreparedCheckpointEvent {
    Protected(Vec<u8>),
    Failed,
}

struct ThreadExitCompletion {
    sender: std::sync::mpsc::Sender<PreparedCheckpointEvent>,
    event: Option<PreparedCheckpointEvent>,
}

impl Drop for ThreadExitCompletion {
    fn drop(&mut self) {
        if let Some(event) = self.event.take() {
            let _ = self.sender.send(event);
        }
    }
}

thread_local! {
    // Thread-local destruction runs after the scoped worker stores its result.
    static PREPARED_CHECKPOINT_ON_THREAD_EXIT: std::cell::RefCell<Option<ThreadExitCompletion>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Default)]
struct TestProtector;

impl RecoveryProtector for TestProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(plaintext.iter().rev().copied().collect())
    }

    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(ciphertext.iter().rev().copied().collect())
    }
}

#[derive(Default)]
struct NonLeakingProtector;

impl RecoveryProtector for NonLeakingProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(plaintext.iter().map(|byte| byte ^ 0xA5).collect())
    }

    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(ciphertext.iter().map(|byte| byte ^ 0xA5).collect())
    }
}

struct UnreadableProtector;

impl RecoveryProtector for UnreadableProtector {
    fn protect(&self, _plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Err(RecoveryError::Protection)
    }

    fn unprotect(&self, _ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Err(RecoveryError::Unprotection)
    }
}

struct WriteOnlyProtector;

impl RecoveryProtector for WriteOnlyProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(plaintext.iter().rev().copied().collect())
    }

    fn unprotect(&self, _ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Err(RecoveryError::Unprotection)
    }
}

#[derive(Default)]
struct TrackingProtector {
    protect_active: AtomicUsize,
    protect_peak: AtomicUsize,
    protect_calls: AtomicUsize,
    protect_gate: BlockingWaveGate,
    unprotect_active: AtomicUsize,
    unprotect_peak: AtomicUsize,
    unprotect_calls: AtomicUsize,
    unprotect_gate: BlockingWaveGate,
    combined_peak: AtomicUsize,
    stages_overlapped: AtomicBool,
}

impl TrackingProtector {
    fn reset(&self) {
        self.protect_active.store(0, Ordering::SeqCst);
        self.protect_peak.store(0, Ordering::SeqCst);
        self.protect_calls.store(0, Ordering::SeqCst);
        self.unprotect_active.store(0, Ordering::SeqCst);
        self.unprotect_peak.store(0, Ordering::SeqCst);
        self.unprotect_calls.store(0, Ordering::SeqCst);
        self.protect_gate.reset_calls();
        self.unprotect_gate.reset_calls();
        self.combined_peak.store(0, Ordering::SeqCst);
        self.stages_overlapped.store(false, Ordering::SeqCst);
    }

    fn track(
        active: &AtomicUsize,
        other_active: &AtomicUsize,
        peak: &AtomicUsize,
        calls: &AtomicUsize,
        combined_peak: &AtomicUsize,
        stages_overlapped: &AtomicBool,
        gate: &BlockingWaveGate,
    ) {
        calls.fetch_add(1, Ordering::SeqCst);
        let current = active.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(current, Ordering::SeqCst);
        combined_peak.fetch_max(
            current + other_active.load(Ordering::SeqCst),
            Ordering::SeqCst,
        );
        stages_overlapped.fetch_or(other_active.load(Ordering::SeqCst) != 0, Ordering::SeqCst);
        if !gate.observe() {
            std::thread::sleep(Duration::from_millis(25));
        }
        combined_peak.fetch_max(
            active.load(Ordering::SeqCst) + other_active.load(Ordering::SeqCst),
            Ordering::SeqCst,
        );
        stages_overlapped.fetch_or(other_active.load(Ordering::SeqCst) != 0, Ordering::SeqCst);
        active.fetch_sub(1, Ordering::SeqCst);
    }
}

impl RecoveryProtector for TrackingProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Self::track(
            &self.protect_active,
            &self.unprotect_active,
            &self.protect_peak,
            &self.protect_calls,
            &self.combined_peak,
            &self.stages_overlapped,
            &self.protect_gate,
        );
        Ok(plaintext.iter().rev().copied().collect())
    }

    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Self::track(
            &self.unprotect_active,
            &self.protect_active,
            &self.unprotect_peak,
            &self.unprotect_calls,
            &self.combined_peak,
            &self.stages_overlapped,
            &self.unprotect_gate,
        );
        Ok(ciphertext.iter().rev().copied().collect())
    }
}

#[derive(Default)]
struct BlockingWaveGate {
    enabled: AtomicBool,
    entered: AtomicBool,
    calls: AtomicUsize,
    started: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl BlockingWaveGate {
    fn block_next_wave(&self) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (started_sender, started_receiver) = std::sync::mpsc::channel();
        let (release_sender, release_receiver) = std::sync::mpsc::channel();
        self.entered.store(false, Ordering::Release);
        self.enabled.store(true, Ordering::Release);
        *self.started.lock().unwrap() = Some(started_sender);
        *self.release.lock().unwrap() = Some(release_receiver);
        (started_receiver, release_sender)
    }

    fn observe(&self) -> bool {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let enabled = self.enabled.load(Ordering::Acquire);
        if enabled && !self.entered.swap(true, Ordering::AcqRel) {
            self.started
                .lock()
                .unwrap()
                .as_ref()
                .expect("blocking wave gate must have a start sender")
                .send(())
                .unwrap();
            self.release
                .lock()
                .unwrap()
                .as_ref()
                .expect("blocking wave gate must have a release receiver")
                .recv()
                .unwrap();
        }
        enabled
    }

    fn reset_calls(&self) {
        self.calls.store(0, Ordering::Release);
    }
}

#[derive(Default)]
struct BlockingProtector {
    protect_gate: BlockingWaveGate,
    unprotect_gate: BlockingWaveGate,
}

impl RecoveryProtector for BlockingProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        self.protect_gate.observe();
        Ok(plaintext.iter().rev().copied().collect())
    }

    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        self.unprotect_gate.observe();
        Ok(ciphertext.iter().rev().copied().collect())
    }
}

struct OutOfOrderProtector {
    completed: std::sync::mpsc::Sender<PreparedCheckpointEvent>,
    slow_release: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl RecoveryProtector for OutOfOrderProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        let slow_first = plaintext
            .windows(b"slow-first".len())
            .any(|window| window == b"slow-first");
        let fail_third = plaintext
            .windows(b"fail-third".len())
            .any(|window| window == b"fail-third");
        let ciphertext: Vec<_> = plaintext.iter().rev().copied().collect();

        if slow_first {
            self.slow_release
                .lock()
                .unwrap()
                .recv_timeout(TEST_SYNC_DEADLOCK_GUARD)
                .expect("slow checkpoint must remain blocked until fast completion is observed");
        }

        let event = if fail_third {
            Some(PreparedCheckpointEvent::Failed)
        } else if !slow_first {
            Some(PreparedCheckpointEvent::Protected(ciphertext.clone()))
        } else {
            None
        };
        if let Some(event) = event {
            PREPARED_CHECKPOINT_ON_THREAD_EXIT.with(|slot| {
                let mut slot = slot.borrow_mut();
                assert!(
                    slot.is_none(),
                    "one completion event is expected per worker"
                );
                *slot = Some(ThreadExitCompletion {
                    sender: self.completed.clone(),
                    event: Some(event),
                });
            });
        }

        if fail_third {
            return Err(RecoveryError::Protection);
        }
        Ok(ciphertext)
    }

    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(ciphertext.iter().rev().copied().collect())
    }
}

struct PayloadFailingProtector;

impl RecoveryProtector for PayloadFailingProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        if plaintext
            .windows(b"would-fail".len())
            .any(|window| window == b"would-fail")
        {
            return Err(RecoveryError::Protection);
        }
        Ok(plaintext.iter().rev().copied().collect())
    }

    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(ciphertext.iter().rev().copied().collect())
    }
}

fn test_store() -> (tempfile::TempDir, RecoveryStore) {
    let dir = tempfile::tempdir().unwrap();
    let store =
        RecoveryStore::new_at(dir.path().join("recovery"), Arc::new(TestProtector)).unwrap();
    (dir, store)
}

fn test_store_with_limits(limits: RecoveryLimits) -> (tempfile::TempDir, RecoveryStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = RecoveryStore::new_at_with_limits(
        dir.path().join("recovery"),
        Arc::new(TestProtector),
        limits,
    )
    .unwrap();
    (dir, store)
}

fn metadata() -> RecoveryMetadata {
    RecoveryMetadata {
        source_path: None,
        encoding_name: "GBK".to_owned(),
        had_bom: true,
        newline: Newline::Crlf,
        original_stamp: FileStamp {
            modified: Some(UNIX_EPOCH + Duration::from_secs(42)),
            len: 9,
            digest: [7; 32],
            object_id: None,
        },
        source_identity: SourceIdentity::SymbolicLink {
            link_target: PathBuf::from("CLAUDE.md"),
            resolved_target: PathBuf::from("AGENTS.md"),
        },
        decode_had_errors: true,
    }
}

fn checkpoint(name: &str, text: &str) -> RecoveryCheckpoint {
    RecoveryCheckpoint {
        key: RecoveryKey::for_document_id(name),
        text: text.to_owned(),
        metadata: metadata(),
        revision: None,
    }
}

fn revision_binding() -> RevisionRequestBinding {
    RevisionRequestBinding::new([1; 32], 7, 11, [2; 32], [3; 32], [4; 32])
}

fn revision_answers() -> RevisionAnswers {
    RevisionAnswers::new(vec![
        RevisionAnswer::unanswered(),
        RevisionAnswer::intentionally_unspecified(),
        RevisionAnswer::answered("保留原意，加入中文说明 🚀"),
    ])
    .unwrap()
}

fn revision_checkpoint(name: &str, text: &str) -> RecoveryCheckpoint {
    RecoveryCheckpoint {
        key: RecoveryKey::for_document_id(name),
        text: text.to_owned(),
        metadata: metadata(),
        revision: Some(RevisionRecovery::new(
            revision_binding(),
            revision_answers(),
        )),
    }
}

fn rewrite_record_json(
    store: &RecoveryStore,
    key: &RecoveryKey,
    mutate: impl FnOnce(&mut serde_json::Value),
) {
    let ciphertext = fs::read(store.record_path(key)).unwrap();
    let plaintext = store.protector.unprotect(&ciphertext).unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&plaintext).unwrap();
    mutate(&mut value);
    let plaintext = serde_json::to_vec(&value).unwrap();
    let ciphertext = store.protector.protect(&plaintext).unwrap();
    fs::write(store.record_path(key), ciphertext).unwrap();
}

/// Whether any object in `value` carries a key satisfying `predicate`, however
/// deep. Record checks walk the parsed document instead of scanning its
/// serialized text, so user text that spells a field name cannot decide the
/// answer.
fn contains_key_where(value: &serde_json::Value, predicate: &impl Fn(&str) -> bool) -> bool {
    match value {
        serde_json::Value::Object(object) => object
            .iter()
            .any(|(key, value)| predicate(key) || contains_key_where(value, predicate)),
        serde_json::Value::Array(items) => items
            .iter()
            .any(|value| contains_key_where(value, predicate)),
        _ => false,
    }
}

fn write_record_at(store: &RecoveryStore, checkpoint: &RecoveryCheckpoint, at: SystemTime) {
    let disk = DiskRecord::from_checkpoint(checkpoint, at).unwrap();
    let plaintext = serde_json::to_vec(&disk).unwrap();
    let ciphertext = store.protector.protect(&plaintext).unwrap();
    store
        .atomic_write(&store.record_path(&checkpoint.key), &ciphertext)
        .unwrap();
}

mod batch;
mod cancellation;
mod dpapi;
mod eviction;
mod identity;
mod records;
mod retirement;
mod revision;
mod root;
mod schedule;
mod transactions;
