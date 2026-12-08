//! Local, encrypted recovery checkpoints for dirty editor buffers.
//!
//! This module never writes a workspace file. Its only durable output is an
//! encrypted record under the per-user application-data directory, so a failed
//! checkpoint cannot damage the source document it is protecting.

use std::{
    collections::{HashMap, HashSet},
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(windows)]
use crate::document::io::file_object_id;
use crate::document::io::{FileObjectId, FileStamp, Newline, SourceIdentity};
use crate::model::RevisionRequestBinding;
use crate::review::provider::{RevisionAnswer, RevisionAnswerError, RevisionAnswers};

mod checkpoint;
mod codec;
#[cfg(test)]
mod faults;
mod retirement;
#[cfg(windows)]
mod root;
mod scan;
mod schedule;
mod transaction;
mod types;
mod waves;

use checkpoint::{CheckpointWriteResult, CurrentRecoveryCheckpointAttempt};
use codec::{DiskRecord, RecoveryTransaction, RecoveryTransactionEntry};
use retirement::RetirementState;
#[cfg(windows)]
use root::{ProductionRootGuard, ensure_local_production_root};
use scan::{CancellablePrunedRetention, PrunedRetention, ScanState, StoredRecord};
use transaction::{
    CheckpointTransactionPlan, PendingCleanup, is_record_filename, is_transaction_artifact_name,
};
#[cfg(test)]
use waves::recovery_wave_ranges_with_worker_limit;
use waves::{
    BatchWaveProducer, checkpoint_batch_defer_pending, checkpoint_batch_fail_pending,
    checkpoint_batch_failure_for_cancellable_attempts, checkpoint_batch_receipt,
    checkpoint_batch_supersede_pending, checkpoint_batch_superseded, checkpoint_wave_input_bytes,
    current_attempts_cancelled, is_expired, oldest_inactive_index, record_key_from_path,
    recovery_cancelled, recovery_wave_ranges, run_recovery_wave,
};

pub use schedule::{CheckpointAttemptTiming, CheckpointSchedule};
#[cfg(windows)]
pub use types::DpapiProtector;
#[cfg(any(test, feature = "test-support"))]
pub use types::MemoryProtector;
pub(crate) use types::RecoveryCheckpointAttempt;
pub use types::{
    CancellableRecoveryCheckpointAttempt, CheckpointBatchOutcome, CheckpointBatchReceipt,
    CheckpointOutcome, CheckpointReceipt, RecoveredRecord, RecoveryCheckpoint, RecoveryError,
    RecoveryIssue, RecoveryKey, RecoveryLimits, RecoveryMaintenance, RecoveryMetadata,
    RecoveryProtector, RecoveryRecord, RecoveryRetirement, RecoveryRetirementBatch, RecoveryScan,
    RecoveryToken, RetirementCompletion, RevisionRecovery,
};

/// The maximum loss window acknowledged by the recovery contract.
pub const MAX_LOSS_WINDOW: Duration = Duration::from_secs(10);
/// The maximum time a dispatched recovery checkpoint may take to become durable.
pub const CHECKPOINT_COMMIT_BUDGET: Duration = Duration::from_secs(8);
const IDLE_CHECKPOINT_DELAY: Duration = Duration::from_secs(2);
const CHECKPOINT_RETRY_DELAY: Duration = Duration::from_secs(1);
const RECORD_EXTENSION: &str = "mtrecovery";
const RECORD_VERSION: u8 = 1;
const RECORD_VERSION_WITH_REVISION: u8 = 2;
const REVISION_ENVELOPE_VERSION: u8 = 1;
const TRANSACTION_VERSION: u8 = 1;
const TRANSACTION_JOURNAL_NAME: &str = ".markturbo-recovery-transaction.json";
const TRANSACTION_COMMIT_NAME: &str = ".markturbo-recovery-transaction.commit";
const ARTIFACT_PREFIX: &str = ".markturbo-recovery-";
const RETIREMENT_MARKER_PREFIX: &str = ".markturbo-recovery-retiring-";
const RETIREMENT_MARKER_VERSION: u8 = 1;
const MAX_PARALLEL_RECOVERY_WORKERS: usize = 4;
const CHECKPOINT_WAVE_PROTECTION_OVERHEAD_BYTES: u64 = 4 * 1024;
static NEXT_MEMORY_RECOVERY_KEY: AtomicU64 = AtomicU64::new(0);
#[cfg(windows)]
const LOCAL_RECOVERY_ROOT_REQUIRED: &str = "recovery root must be on a local volume";
#[cfg(windows)]
const VOLUME_PATH_BUFFER_LEN: usize = 32_768;

enum CheckpointCapability {
    Current { active_keys: HashSet<RecoveryKey> },
    Superseded,
    Deferred,
}

/// Thread-safe recovery storage. It serializes recovery-root mutations so
/// concurrent checkpoints cannot race retention, while lifecycle capabilities
/// remain available to the UI without waiting for filesystem I/O.
#[derive(Clone)]
pub struct RecoveryStore {
    root: PathBuf,
    protector: Arc<dyn RecoveryProtector>,
    limits: RecoveryLimits,
    capability_lock: Arc<Mutex<CapabilityState>>,
    mutation_lock: Arc<Mutex<MutationState>>,
    retirement_marker_lock: Arc<Mutex<()>>,
    #[cfg(windows)]
    root_guard: Option<Arc<ProductionRootGuard>>,
    #[cfg(test)]
    failures: Arc<faults::TestFailurePoints>,
    #[cfg(test)]
    test_worker_limit: Option<usize>,
}

#[derive(Default)]
struct MutationState {
    next_artifact: u64,
}

/// Fast in-memory state used to linearize editor lifecycle decisions.
///
/// Never hold this lock across recovery-root I/O. The I/O mutex serializes
/// transactions, scans, writes, and deletes separately.
#[derive(Default)]
struct CapabilityState {
    generations: HashMap<RecoveryKey, u64>,
    active_keys: HashSet<RecoveryKey>,
    evicting_keys: HashSet<RecoveryKey>,
    retiring: HashMap<RecoveryKey, RetirementState>,
    next_retirement: u64,
}

impl fmt::Debug for RecoveryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveryStore")
            .field("root", &self.root)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl RecoveryStore {
    /// Open the platform production store and prune expired records at startup.
    #[cfg(windows)]
    pub fn open() -> Result<(Self, RecoveryMaintenance), RecoveryError> {
        let root = crate::runtime_paths::recovery_dir().ok_or(RecoveryError::Unavailable(
            "no per-user application-data directory is available",
        ))?;
        let store = Self::new_production_at(root, Arc::new(DpapiProtector))?;
        let maintenance = store.prune()?;
        Ok((store, maintenance))
    }

    /// Non-Windows builds deliberately provide no plaintext fallback.
    #[cfg(not(windows))]
    pub fn open() -> Result<(Self, RecoveryMaintenance), RecoveryError> {
        Err(RecoveryError::Unavailable(
            "current-user DPAPI is only available on Windows",
        ))
    }

    #[cfg(all(test, windows))]
    fn open_production_at_for_test(
        root: PathBuf,
        protector: Arc<dyn RecoveryProtector>,
    ) -> Result<Self, RecoveryError> {
        Self::new_production_at(root, protector)
    }

    /// Construct a store at an explicit application-data recovery directory.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new_at(
        root: PathBuf,
        protector: Arc<dyn RecoveryProtector>,
    ) -> Result<Self, RecoveryError> {
        Self::new_at_with_limits(root, protector, RecoveryLimits::default())
    }

    /// Test and diagnostic constructor with explicit retention limits.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new_at_with_limits(
        root: PathBuf,
        protector: Arc<dyn RecoveryProtector>,
        limits: RecoveryLimits,
    ) -> Result<Self, RecoveryError> {
        fs::create_dir_all(&root)?;
        Ok(Self::from_parts(root, protector, limits))
    }

    #[cfg(windows)]
    fn new_production_at(
        root: PathBuf,
        protector: Arc<dyn RecoveryProtector>,
    ) -> Result<Self, RecoveryError> {
        ensure_local_production_root(&root)?;
        fs::create_dir_all(&root)?;
        let root_guard = Arc::new(ProductionRootGuard::acquire(&root)?);
        let mut store = Self::from_parts(
            root_guard.canonical_root.clone(),
            protector,
            RecoveryLimits::default(),
        );
        store.root_guard = Some(root_guard);
        Ok(store)
    }

    #[cfg(any(test, feature = "test-support", windows))]
    fn from_parts(
        root: PathBuf,
        protector: Arc<dyn RecoveryProtector>,
        limits: RecoveryLimits,
    ) -> Self {
        Self {
            root,
            protector,
            limits,
            capability_lock: Arc::new(Mutex::new(CapabilityState::default())),
            mutation_lock: Arc::new(Mutex::new(MutationState::default())),
            retirement_marker_lock: Arc::new(Mutex::new(())),
            #[cfg(windows)]
            root_guard: None,
            #[cfg(test)]
            failures: Arc::new(faults::TestFailurePoints::default()),
            #[cfg(test)]
            test_worker_limit: None,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Cheap plaintext admission bound before the app snapshots a dirty buffer.
    /// A payload below the bound still needs the protected-size check on write.
    pub fn plaintext_admission_ceiling(&self) -> u64 {
        self.limits.max_record_bytes
    }

    /// Mark a dirty buffer as active and capture its checkpoint generation under
    /// one capability lock. The boolean is true when an already-reserved
    /// eviction means protection must wait for a later checkpoint.
    pub fn activate_and_current_token(&self, key: &RecoveryKey) -> (RecoveryToken, bool) {
        let mut state = self.lock_capabilities();
        state.active_keys.insert(key.clone());
        let protection_deferred = state.evicting_keys.contains(key);
        (
            RecoveryToken {
                key: key.clone(),
                generation: state.generations.get(key).copied().unwrap_or_default(),
            },
            protection_deferred,
        )
    }

    /// Capture the current generation before dispatching an already-active
    /// checkpoint. New dirty buffers must use [`Self::activate_and_current_token`].
    pub fn current_token(&self, key: &RecoveryKey) -> RecoveryToken {
        let state = self.lock_capabilities();
        RecoveryToken {
            key: key.clone(),
            generation: state.generations.get(key).copied().unwrap_or_default(),
        }
    }

    /// Decode every valid non-expired record. Bad recovery data is reported and
    /// skipped; it only reconciles recovery-store transaction artifacts.
    pub fn recover(&self) -> Result<RecoveryScan, RecoveryError> {
        self.verify_production_root()?;
        let _guard = self.lock_mutations();
        let transaction_cleanup = self.reconcile_transaction_locked()?;
        let retirements =
            self.reconcile_retirement_markers_locked(!transaction_cleanup.blocks_mutation)?;
        let mut scan = self
            .scan_recovery_locked_excluding_marked(SystemTime::now(), &retirements.marked_keys)?;
        let cleanup_issues = scan.apply_pending_cleanup(transaction_cleanup);
        scan.issues.extend(cleanup_issues);
        Ok(RecoveryScan {
            records: scan
                .records
                .into_iter()
                .map(|entry| {
                    entry
                        .recovered
                        .expect("recovery scans must retain decoded record payloads")
                })
                .collect(),
            issues: retirements.issues.into_iter().chain(scan.issues).collect(),
        })
    }

    /// Remove expired or definitely invalid records, while reporting records
    /// that cannot be decoded. Unreadable records remain so a transient
    /// protection failure cannot silently discard recoverable text.
    /// Call this at startup and after every completed checkpoint.
    pub fn prune(&self) -> Result<RecoveryMaintenance, RecoveryError> {
        self.verify_production_root()?;
        let _guard = self.lock_mutations();
        self.prune_locked(SystemTime::now())
            .map(|pruned| pruned.maintenance)
    }

    fn prepare_atomic_write(
        &self,
        destination: &Path,
        ciphertext: &[u8],
    ) -> Result<crate::atomic_file::StagedFile, RecoveryError> {
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temp =
            crate::atomic_file::StagedFile::create_in(parent, ".markturbo-recovery-", "")?;
        temp.write_all(ciphertext)?;
        temp.sync_all()?;
        Ok(temp)
    }

    fn persist_prepared_write(
        &self,
        temp: crate::atomic_file::StagedFile,
        path: &Path,
    ) -> Result<(), RecoveryError> {
        #[cfg(test)]
        if self.failures.persist.swap(false, Ordering::SeqCst) {
            return Err(io::Error::other("injected recovery checkpoint persist failure").into());
        }
        temp.persist(path).map_err(RecoveryError::Io)?;
        Ok(())
    }

    fn persist_prepared_write_noclobber(
        &self,
        temp: crate::atomic_file::StagedFile,
        path: &Path,
    ) -> Result<(), RecoveryError> {
        #[cfg(test)]
        if self.failures.persist.swap(false, Ordering::SeqCst) {
            return Err(io::Error::other("injected recovery checkpoint persist failure").into());
        }
        let file = temp.persist_noclobber(path).map_err(RecoveryError::Io)?;
        #[cfg(test)]
        if self
            .failures
            .retirement_marker_sync
            .swap(false, Ordering::SeqCst)
        {
            return Err(
                io::Error::other("injected recovery retirement marker sync failure").into(),
            );
        }
        file.sync_all()?;
        Ok(())
    }

    fn rename_path(&self, from: &Path, to: &Path) -> io::Result<()> {
        #[cfg(test)]
        if self.failures.rename.swap(false, Ordering::SeqCst) {
            return Err(io::Error::other("injected recovery rename failure"));
        }
        fs::rename(from, to)
    }

    fn remove_path(&self, path: &Path) -> io::Result<()> {
        #[cfg(test)]
        if self.failures.delete.load(Ordering::SeqCst)
            && self.path_is_present(path)?
            && self.failures.delete.swap(false, Ordering::SeqCst)
        {
            return Err(io::Error::other("injected recovery delete failure"));
        }
        fs::remove_file(path)
    }

    fn path_is_present(&self, path: &Path) -> io::Result<bool> {
        #[cfg(test)]
        {
            let mut injected = self.failures.presence.lock().unwrap();
            if injected.as_ref().is_some_and(|injected| injected == path) {
                injected.take();
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected recovery presence failure",
                ));
            }
        }
        match fs::symlink_metadata(path) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn record_path(&self, key: &RecoveryKey) -> PathBuf {
        self.root
            .join(format!("{}.{}", key.as_str(), RECORD_EXTENSION))
    }

    fn transaction_journal_path(&self) -> PathBuf {
        self.root.join(TRANSACTION_JOURNAL_NAME)
    }

    fn transaction_commit_path(&self) -> PathBuf {
        self.root.join(TRANSACTION_COMMIT_NAME)
    }

    fn next_artifact_path(
        &self,
        kind: &str,
        state: &mut MutationState,
    ) -> Result<PathBuf, RecoveryError> {
        loop {
            let id = state.next_artifact;
            state.next_artifact = state.next_artifact.wrapping_add(1);
            let path = self.root.join(format!("{ARTIFACT_PREFIX}{kind}-{id:016x}"));
            if !self.path_is_present(&path)? {
                return Ok(path);
            }
        }
    }

    fn verify_production_root(&self) -> Result<(), RecoveryError> {
        #[cfg(windows)]
        if let Some(root_guard) = &self.root_guard {
            root_guard.verify()?;
        }
        Ok(())
    }

    fn checkpoint_capability(
        &self,
        key: &RecoveryKey,
        token: Option<&RecoveryToken>,
    ) -> CheckpointCapability {
        let state = self.lock_capabilities();
        if token.is_some_and(|token| {
            token.key != *key
                || token.generation != state.generations.get(key).copied().unwrap_or_default()
        }) {
            return CheckpointCapability::Superseded;
        }
        if state.retiring.contains_key(key) {
            return CheckpointCapability::Deferred;
        }
        CheckpointCapability::Current {
            active_keys: state.active_keys.clone(),
        }
    }

    fn clear_eviction_reservations(&self, keys: &[RecoveryKey]) {
        let mut state = self.lock_capabilities();
        for key in keys {
            state.evicting_keys.remove(key);
        }
    }

    fn clear_all_eviction_reservations(&self) {
        self.lock_capabilities().evicting_keys.clear();
    }

    fn lock_retirement_markers(&self) -> MutexGuard<'_, ()> {
        self.retirement_marker_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_capabilities(&self) -> MutexGuard<'_, CapabilityState> {
        self.capability_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_mutations(&self) -> MutexGuard<'_, MutationState> {
        // A failed worker must not turn future checkpoints into an editor-side
        // panic. There is no in-progress write while a poisoned guard is held.
        self.mutation_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn remove_if_exists(store: &RecoveryStore, path: &Path) -> Result<(), RecoveryError> {
    match store.remove_path(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests;
