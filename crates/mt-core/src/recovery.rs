//! Local, encrypted recovery checkpoints for dirty editor buffers.
//!
//! This module never writes a workspace file. Its only durable output is an
//! encrypted record under the per-user application-data directory, so a failed
//! checkpoint cannot damage the source document it is protecting.

use std::{
    collections::{HashMap, HashSet},
    fmt, fs, io,
    path::{Path, PathBuf},
    process,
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
use crate::document::io::{FileObjectId, FileStamp, LoadedFile, Newline, SourceIdentity};
use crate::model::RevisionRequestBinding;
use crate::review::provider::{RevisionAnswer, RevisionAnswerError, RevisionAnswers};

mod codec;
mod root;
mod schedule;
mod waves;

use codec::{DiskRecord, RecoveryTransaction, RecoveryTransactionEntry};
#[cfg(windows)]
use root::{ProductionRootGuard, ensure_local_production_root};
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

/// Production retention limits for encrypted recovery records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryLimits {
    pub max_records: usize,
    pub max_record_bytes: u64,
    pub max_total_bytes: u64,
    pub max_age: Duration,
}

impl Default for RecoveryLimits {
    fn default() -> Self {
        Self {
            max_records: 50,
            max_record_bytes: 32 * 1024 * 1024,
            max_total_bytes: 128 * 1024 * 1024,
            max_age: Duration::from_secs(7 * 24 * 60 * 60),
        }
    }
}

/// Stable opaque identifier for one recovery record.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecoveryKey(String);

impl RecoveryKey {
    /// Derive an opaque key from the path without exposing it in the filename.
    pub fn for_path(path: &Path) -> Self {
        let mut hasher = Sha256::new();
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt as _;

            hasher.update(b"markturbo-recovery-path-v2\0windows-osstr-wide-le\0");
            for unit in path.as_os_str().encode_wide() {
                hasher.update(unit.to_le_bytes());
            }
        }
        #[cfg(not(windows))]
        {
            hasher.update(b"markturbo-recovery-path-v2\0native-osstr-encoded\0");
            hasher.update(path.as_os_str().as_encoded_bytes());
        }
        Self(format!("{:x}", hasher.finalize()))
    }

    /// Use a caller-owned stable ID for a dirty buffer with no source path.
    pub fn for_document_id(document_id: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"markturbo-recovery-document-v1\0");
        hasher.update(document_id.as_bytes());
        Self(format!("{:x}", hasher.finalize()))
    }

    /// Generate a process-crossing opaque key for a buffer with no source
    /// path. The sequence makes calls unique inside one process; process ID and
    /// wall-clock nanoseconds distinguish separately started application
    /// processes without introducing a random-number dependency.
    pub fn new_memory() -> Self {
        let sequence = NEXT_MEMORY_RECOVERY_KEY.fetch_add(1, Ordering::Relaxed);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let mut hasher = Sha256::new();
        hasher.update(b"markturbo-recovery-memory-v1\0");
        hasher.update(process::id().to_le_bytes());
        hasher.update(timestamp.to_le_bytes());
        hasher.update(sequence.to_le_bytes());
        Self(format!("{:x}", hasher.finalize()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn is_valid(&self) -> bool {
        self.0.len() == 64
            && self
                .0
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    }
}

/// A generation-scoped capability for committing a recovery checkpoint.
///
/// Callers capture this when scheduling background work. Intentional Save or
/// Discard invalidates the key before removing its record, so a worker holding
/// an older token cannot recreate recovery data after that decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryToken {
    key: RecoveryKey,
    generation: u64,
}

/// A one-shot capability to finish retiring a recovery record.
///
/// `begin_retirement` invalidates checkpoint tokens synchronously, then the
/// caller may complete the filesystem work without holding the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRetirement {
    batch: RecoveryRetirementBatch,
}

/// A one-shot capability to finish an atomic group of recovery retirements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRetirementBatch {
    keys: Vec<RecoveryKey>,
    id: u64,
}

/// The durable result of finishing a recovery retirement.
#[derive(Debug)]
pub enum RetirementCompletion {
    /// The canonical record was absent or has been removed.
    Retired { removed: bool },
    /// The canonical record was already renamed out of recovery visibility,
    /// but deleting that retired artifact needs later maintenance.
    CleanupPending { error: RecoveryError },
}

/// The file metadata required to make a recovered buffer safe to save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryMetadata {
    pub source_path: Option<PathBuf>,
    pub encoding_name: String,
    pub had_bom: bool,
    pub newline: Newline,
    pub original_stamp: FileStamp,
    pub source_identity: SourceIdentity,
    pub decode_had_errors: bool,
}

impl RecoveryMetadata {
    pub fn from_loaded_file(file: &LoadedFile) -> Self {
        Self {
            source_path: Some(file.path.clone()),
            encoding_name: file.encoding.name().to_owned(),
            had_bom: file.had_bom,
            newline: file.newline,
            original_stamp: file.stamp.clone(),
            source_identity: file.source_identity.clone(),
            decode_had_errors: file.decode_had_errors,
        }
    }

    /// Metadata for a dirty buffer that has no saved source yet.
    ///
    /// Same identity as [`Self::from_loaded_file`], but no source path is
    /// recorded: recovery must never invent a file that was never saved.
    pub fn for_untitled_buffer(file: &LoadedFile) -> Self {
        let mut metadata = Self::from_loaded_file(file);
        metadata.source_path = None;
        metadata
    }
}

/// User-authored clarification answers retained with the exact Revision
/// request binding that produced them.
///
/// Recovery intentionally stores no provider proposal, response body, or raw
/// transport payload.  The binding's source digest remains the complete
/// reviewed scope, including every file in an Agent Skill package.
#[derive(Clone, PartialEq, Eq)]
pub struct RevisionRecovery {
    binding: RevisionRequestBinding,
    answers: RevisionAnswers,
    source_dirty: bool,
}

impl RevisionRecovery {
    pub fn new(binding: RevisionRequestBinding, answers: RevisionAnswers) -> Self {
        Self {
            binding,
            answers,
            source_dirty: true,
        }
    }

    pub fn with_source_dirty(mut self, source_dirty: bool) -> Self {
        self.source_dirty = source_dirty;
        self
    }

    pub fn binding(&self) -> &RevisionRequestBinding {
        &self.binding
    }

    pub fn answers(&self) -> &RevisionAnswers {
        &self.answers
    }

    pub const fn source_dirty(&self) -> bool {
        self.source_dirty
    }
}

impl fmt::Debug for RevisionRecovery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RevisionRecovery")
            .field("binding", &self.binding)
            .field("answers", &"<redacted>")
            .finish()
    }
}

/// Exact text and metadata to persist for one dirty buffer.
#[derive(Clone, PartialEq, Eq)]
pub struct RecoveryCheckpoint {
    pub key: RecoveryKey,
    pub text: String,
    pub metadata: RecoveryMetadata,
    pub revision: Option<RevisionRecovery>,
}

impl fmt::Debug for RecoveryCheckpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecoveryCheckpoint")
            .field("key", &self.key)
            .field("text_bytes", &self.text.len())
            .field("metadata", &self.metadata)
            .field("revision", &self.revision)
            .finish()
    }
}

/// A decoded recovery record.
#[derive(Clone, PartialEq, Eq)]
pub struct RecoveryRecord {
    pub key: RecoveryKey,
    pub text: String,
    pub metadata: RecoveryMetadata,
    pub checkpointed_at: SystemTime,
    pub revision: Option<RevisionRecovery>,
}

impl fmt::Debug for RecoveryRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecoveryRecord")
            .field("key", &self.key)
            .field("text_bytes", &self.text.len())
            .field("metadata", &self.metadata)
            .field("checkpointed_at", &self.checkpointed_at)
            .field("revision", &self.revision)
            .finish()
    }
}

impl RecoveryRecord {
    /// Rebuild the editor buffer this record was checkpointed from.
    ///
    /// The inverse of [`RecoveryMetadata::from_loaded_file`]. `untitled_path`
    /// names a record whose buffer has no source path; it is caller-owned
    /// display identity and is never read from or written to disk.
    pub fn to_loaded_file(&self, untitled_path: &Path) -> LoadedFile {
        let metadata = &self.metadata;
        LoadedFile {
            path: metadata
                .source_path
                .clone()
                .unwrap_or_else(|| untitled_path.to_path_buf()),
            text: self.text.clone(),
            stamp: metadata.original_stamp.clone(),
            skill_origin: None,
            newline: metadata.newline,
            had_bom: metadata.had_bom,
            encoding: encoding_rs::Encoding::for_label(metadata.encoding_name.as_bytes())
                .unwrap_or(encoding_rs::UTF_8),
            decode_had_errors: metadata.decode_had_errors,
            source_identity: metadata.source_identity.clone(),
        }
    }
}

/// A record that can be offered for recovery, with its source safety state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredRecord {
    pub record: RecoveryRecord,
    /// True when the file changed, disappeared, or cannot be read since the
    /// checkpoint. The caller must surface this as a conflict before Save.
    pub source_conflicted: bool,
}

/// A recoverable record was skipped. These values contain no document text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryIssue {
    Malformed { path: PathBuf },
    Oversized { path: PathBuf, bytes: u64 },
    Expired { path: PathBuf },
    Unreadable { path: PathBuf },
    CleanupPending { path: PathBuf },
}

impl RecoveryIssue {
    /// The record this issue names, when its file name carries a valid key.
    /// A caller holding a captured [`RecoveryKey`] can then tell whether an
    /// unreadable record may be the one it captured.
    pub fn key(&self) -> Option<RecoveryKey> {
        let path = match self {
            Self::Malformed { path }
            | Self::Oversized { path, .. }
            | Self::Expired { path }
            | Self::Unreadable { path }
            | Self::CleanupPending { path } => path,
        };
        record_key_from_path(path)
    }
}

/// Results of a non-mutating recovery scan.
#[derive(Debug, Default)]
pub struct RecoveryScan {
    pub records: Vec<RecoveredRecord>,
    pub issues: Vec<RecoveryIssue>,
}

/// Result of a successful checkpoint write.
#[derive(Debug, Default)]
pub struct CheckpointReceipt {
    pub maintenance: RecoveryMaintenance,
}

/// Result of a token-guarded checkpoint attempt.
#[derive(Debug)]
pub enum CheckpointOutcome {
    Written(CheckpointReceipt),
    /// A newer lifecycle decision invalidated this worker's captured token.
    Superseded,
}

/// One scheduled checkpoint in an ordered recovery batch.
///
/// The caller retains document identity and scheduling metadata alongside this
/// borrowed input, then maps the ordered outcomes back to its own work items.
pub(crate) struct RecoveryCheckpointAttempt<'a> {
    pub checkpoint: &'a RecoveryCheckpoint,
    pub token: &'a RecoveryToken,
}

/// One scheduled checkpoint with cancellation scoped to this attempt.
///
/// A cancelled attempt never suppresses other current attempts in its batch.
pub struct CancellableRecoveryCheckpointAttempt<'a> {
    pub checkpoint: &'a RecoveryCheckpoint,
    pub token: &'a RecoveryToken,
    pub cancelled: &'a AtomicBool,
}

struct CurrentRecoveryCheckpointAttempt<'a> {
    index: usize,
    checkpoint: &'a RecoveryCheckpoint,
    token: &'a RecoveryToken,
    cancelled: &'a AtomicBool,
}

enum CheckpointCapability {
    Current { active_keys: HashSet<RecoveryKey> },
    Superseded,
    Deferred,
}

/// Per-attempt outcome from [`RecoveryStore::checkpoint_batch_if_current_cancellable`].
#[derive(Debug)]
pub enum CheckpointBatchOutcome {
    Written,
    Superseded,
    /// This attempt failed before a later batch item could safely reuse the
    /// retention scan. The scheduler should surface and retry it.
    Failed(RecoveryError),
    /// A preceding write or transaction failure made the cached scan unsafe to
    /// reuse. The scheduler should retry this attempt in a later batch.
    Deferred,
}

/// Ordered checkpoint outcomes plus maintenance performed once for the batch.
#[derive(Debug, Default)]
pub struct CheckpointBatchReceipt {
    pub outcomes: Vec<CheckpointBatchOutcome>,
    pub maintenance: RecoveryMaintenance,
}

/// Result of startup or post-checkpoint maintenance.
#[derive(Debug, Default)]
pub struct RecoveryMaintenance {
    pub removed_expired: usize,
    pub issues: Vec<RecoveryIssue>,
}

/// Recovery errors do not contain source text or encrypted payloads.
#[derive(Debug)]
pub enum RecoveryError {
    Unavailable(&'static str),
    Protection,
    Unprotection,
    OversizedCheckpoint {
        bytes: u64,
        limit: u64,
    },
    QuotaExceeded {
        required_records: usize,
        max_records: usize,
        required_bytes: u64,
        max_total_bytes: u64,
    },
    InvalidTimestamp,
    Io(io::Error),
    Serialization(serde_json::Error),
}

impl fmt::Display for RecoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(reason) => write!(f, "recovery is unavailable: {reason}"),
            Self::Protection => f.write_str("recovery encryption failed"),
            Self::Unprotection => f.write_str("recovery decryption failed"),
            Self::OversizedCheckpoint { bytes, limit } => {
                write!(
                    f,
                    "recovery checkpoint is {bytes} bytes; limit is {limit} bytes"
                )
            }
            Self::QuotaExceeded {
                required_records,
                max_records,
                required_bytes,
                max_total_bytes,
            } => {
                write!(
                    f,
                    "recovery retention quota would require {required_records} records / {required_bytes} bytes; limits are {max_records} records / {max_total_bytes} bytes"
                )
            }
            Self::InvalidTimestamp => f.write_str("recovery record has an invalid timestamp"),
            Self::Io(error) => write!(f, "recovery storage failed: {error}"),
            Self::Serialization(error) => {
                write!(f, "recovery record serialization failed: {error}")
            }
        }
    }
}

impl std::error::Error for RecoveryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Serialization(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for RecoveryError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for RecoveryError {
    fn from(error: serde_json::Error) -> Self {
        Self::Serialization(error)
    }
}

/// Platform encryption boundary. Implementations must never return plaintext.
pub trait RecoveryProtector: Send + Sync {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError>;
    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError>;
}

/// Current-user Windows DPAPI protection for production recovery data.
#[cfg(windows)]
#[derive(Debug, Default)]
pub struct DpapiProtector;

/// In-memory protection for test-support builds on every platform.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct MemoryProtector;

#[cfg(any(test, feature = "test-support"))]
impl RecoveryProtector for MemoryProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(plaintext.iter().map(|byte| byte ^ 0xA5).collect())
    }

    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(ciphertext.iter().map(|byte| byte ^ 0xA5).collect())
    }
}

#[cfg(windows)]
impl RecoveryProtector for DpapiProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        dpapi(plaintext, true)
    }

    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        dpapi(ciphertext, false)
    }
}

#[cfg(windows)]
fn dpapi(input: &[u8], protect: bool) -> Result<Vec<u8>, RecoveryError> {
    use windows::Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };

    let length = u32::try_from(input.len()).map_err(|_| RecoveryError::Protection)?;
    let input = CRYPT_INTEGER_BLOB {
        cbData: length,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let result = unsafe {
        if protect {
            CryptProtectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    result.map_err(|_| {
        if protect {
            RecoveryError::Protection
        } else {
            RecoveryError::Unprotection
        }
    })?;

    // DPAPI allocates this buffer with LocalAlloc. Copy before LocalFree so
    // the protected bytes never outlive the operating-system allocation.
    let output_bytes = unsafe {
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(output.pbData.cast())));
        bytes
    };
    Ok(output_bytes)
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum RetirementState {
    Persisting(u64),
    Pending(u64),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetirementMarker {
    version: u8,
    keys: Vec<String>,
}

struct ReconciledRetirements {
    issues: Vec<RecoveryIssue>,
    marked_keys: HashSet<RecoveryKey>,
}

#[derive(Default)]
struct PendingCleanup {
    issues: Vec<RecoveryIssue>,
    quota_artifacts: Vec<PendingCleanupArtifact>,
    blocks_mutation: bool,
}

struct PendingCleanupArtifact {
    path: PathBuf,
    bytes: Option<u64>,
}

impl PendingCleanup {
    fn extend(&mut self, other: Self) {
        self.issues.extend(other.issues);
        self.quota_artifacts.extend(other.quota_artifacts);
        self.blocks_mutation |= other.blocks_mutation;
    }

    fn record(&mut self, path: &Path, reserves_quota: bool) {
        self.issues.push(RecoveryIssue::CleanupPending {
            path: path.to_path_buf(),
        });
        if reserves_quota {
            self.reserve_quota(path);
        }
    }

    fn reserve_quota(&mut self, path: &Path) {
        let bytes = match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_file() => Some(metadata.len()),
            Ok(_) => None,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(_) => None,
        };
        self.quota_artifacts.push(PendingCleanupArtifact {
            path: path.to_path_buf(),
            bytes,
        });
    }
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
    #[cfg(all(not(windows), not(feature = "test-support")))]
    pub fn open() -> Result<(Self, RecoveryMaintenance), RecoveryError> {
        Err(RecoveryError::Unavailable(
            "current-user DPAPI is only available on Windows",
        ))
    }

    #[cfg(all(not(windows), feature = "test-support"))]
    pub fn open() -> Result<(Self, RecoveryMaintenance), RecoveryError> {
        let root = crate::runtime_paths::recovery_dir().ok_or(RecoveryError::Unavailable(
            "no per-user application-data directory is available",
        ))?;
        let store = Self::new_at(root, Arc::new(MemoryProtector))?;
        let maintenance = store.prune()?;
        Ok((store, maintenance))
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

    /// Persist a completed encrypted checkpoint, then evict oldest inactive
    /// records if retention requires it. `active_keys` must contain every
    /// currently open dirty buffer; active records are never evicted.
    pub fn checkpoint(
        &self,
        checkpoint: &RecoveryCheckpoint,
        active_keys: &HashSet<RecoveryKey>,
    ) -> Result<CheckpointReceipt, RecoveryError> {
        self.verify_production_root()?;
        self.checkpoint_at(checkpoint, active_keys, SystemTime::now())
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

    /// Persist a checkpoint only when its scheduling token is still current.
    pub fn checkpoint_if_current(
        &self,
        checkpoint: &RecoveryCheckpoint,
        active_keys: &HashSet<RecoveryKey>,
        token: RecoveryToken,
    ) -> Result<CheckpointOutcome, RecoveryError> {
        let mut batch = self.checkpoint_batch_if_current(
            [RecoveryCheckpointAttempt {
                checkpoint,
                token: &token,
            }],
            active_keys,
        );
        match batch
            .outcomes
            .pop()
            .expect("one recovery checkpoint attempt must produce one outcome")
        {
            CheckpointBatchOutcome::Written => Ok(CheckpointOutcome::Written(CheckpointReceipt {
                maintenance: batch.maintenance,
            })),
            CheckpointBatchOutcome::Superseded => Ok(CheckpointOutcome::Superseded),
            CheckpointBatchOutcome::Failed(error) => Err(error),
            CheckpointBatchOutcome::Deferred => Err(RecoveryError::Unavailable(
                "single recovery checkpoint was unexpectedly deferred",
            )),
        }
    }

    /// Persist current scheduled checkpoints under one root verification,
    /// mutation lock, and retention scan. Writes that evict a record retain
    /// their own transaction; an in-place same-key replacement is atomic.
    pub(crate) fn checkpoint_batch_if_current<'a>(
        &self,
        attempts: impl IntoIterator<Item = RecoveryCheckpointAttempt<'a>>,
        active_keys: &HashSet<RecoveryKey>,
    ) -> CheckpointBatchReceipt {
        let never_cancelled = AtomicBool::new(false);
        self.checkpoint_batch_if_current_cancellable(
            attempts
                .into_iter()
                .map(|attempt| CancellableRecoveryCheckpointAttempt {
                    checkpoint: attempt.checkpoint,
                    token: attempt.token,
                    cancelled: &never_cancelled,
                }),
            active_keys,
        )
    }

    /// Persist current scheduled checkpoints with cancellation scoped to each
    /// attempt. A cancelled item is superseded without interrupting current
    /// siblings. Retention work stops only after its bounded wave when every
    /// remaining current item has been cancelled.
    pub fn checkpoint_batch_if_current_cancellable<'a>(
        &self,
        attempts: impl IntoIterator<Item = CancellableRecoveryCheckpointAttempt<'a>>,
        active_keys: &HashSet<RecoveryKey>,
    ) -> CheckpointBatchReceipt {
        let attempts: Vec<_> = attempts.into_iter().collect();
        if attempts.is_empty() {
            return CheckpointBatchReceipt::default();
        }
        if attempts
            .iter()
            .all(|attempt| recovery_cancelled(attempt.cancelled))
        {
            return checkpoint_batch_superseded(attempts.len());
        }
        if let Err(error) = self.verify_production_root() {
            return checkpoint_batch_failure_for_cancellable_attempts(&attempts, error);
        }

        let mut state = self.lock_mutations();
        let capabilities = self.lock_capabilities();
        let mut outcomes: Vec<Option<CheckpointBatchOutcome>> =
            (0..attempts.len()).map(|_| None).collect();
        let mut current = Vec::with_capacity(attempts.len());
        for (index, attempt) in attempts.iter().enumerate() {
            if recovery_cancelled(attempt.cancelled) {
                outcomes[index] = Some(CheckpointBatchOutcome::Superseded);
                continue;
            }
            if !attempt.checkpoint.key.is_valid() {
                outcomes[index] = Some(CheckpointBatchOutcome::Failed(RecoveryError::Unavailable(
                    "recovery key is invalid",
                )));
                continue;
            }
            let generation = capabilities
                .generations
                .get(&attempt.checkpoint.key)
                .copied()
                .unwrap_or_default();
            if attempt.token.key != attempt.checkpoint.key || attempt.token.generation != generation
            {
                outcomes[index] = Some(CheckpointBatchOutcome::Superseded);
                continue;
            }
            if capabilities.retiring.contains_key(&attempt.checkpoint.key) {
                outcomes[index] = Some(CheckpointBatchOutcome::Deferred);
                continue;
            }
            current.push(CurrentRecoveryCheckpointAttempt {
                index,
                checkpoint: attempt.checkpoint,
                token: attempt.token,
                cancelled: attempt.cancelled,
            });
        }
        drop(capabilities);
        if current.is_empty() {
            return checkpoint_batch_receipt(outcomes, RecoveryMaintenance::default());
        }
        let current_keys: HashSet<_> = current
            .iter()
            .map(|attempt| attempt.checkpoint.key.clone())
            .collect();
        let mut batch_active_keys = active_keys.clone();
        let now = SystemTime::now();
        let input_bytes: Vec<_> = current
            .iter()
            .map(|attempt| checkpoint_wave_input_bytes(attempt.checkpoint, now))
            .collect();
        #[cfg(test)]
        let ranges = match self.test_worker_limit {
            Some(worker_limit) => recovery_wave_ranges_with_worker_limit(
                &input_bytes,
                self.limits.max_total_bytes,
                worker_limit,
            ),
            None => recovery_wave_ranges(&input_bytes, self.limits.max_total_bytes),
        };
        #[cfg(not(test))]
        let ranges = recovery_wave_ranges(&input_bytes, self.limits.max_total_bytes);
        let (sender, receiver) = std::sync::mpsc::sync_channel(0);

        let mut receipt = std::thread::scope(|scope| {
            let current_for_producer = &current;
            let ranges_for_producer = &ranges;
            let producer = scope.spawn(move || {
                for range in ranges_for_producer {
                    if current_attempts_cancelled(current_for_producer) {
                        return;
                    }
                    let wave = &current_for_producer[range.clone()];
                    let prepared = run_recovery_wave(wave, |attempt| {
                        if recovery_cancelled(attempt.cancelled) {
                            return None;
                        }
                        let prepared = self.prepare_checkpoint(attempt.checkpoint, now);
                        (!recovery_cancelled(attempt.cancelled)).then_some(prepared)
                    });
                    if sender.send(prepared).is_err() {
                        return;
                    }
                }
            });
            let mut producer = BatchWaveProducer::new(producer, receiver);

            let PrunedRetention {
                mut maintenance,
                mut scan,
                mut transaction_cleanup_pending,
            } = match self.prune_for_batch_locked_cancellable(now, &current_keys, &|| {
                current_attempts_cancelled(&current)
            }) {
                Ok(CancellablePrunedRetention::Completed(pruned)) => *pruned,
                Ok(CancellablePrunedRetention::Cancelled) => {
                    checkpoint_batch_supersede_pending(&mut outcomes);
                    producer.stop();
                    return checkpoint_batch_receipt(outcomes, RecoveryMaintenance::default());
                }
                Err(error) => {
                    producer.stop();
                    checkpoint_batch_fail_pending(&mut outcomes, &current, error);
                    return checkpoint_batch_receipt(outcomes, RecoveryMaintenance::default());
                }
            };
            if transaction_cleanup_pending {
                producer.stop();
                checkpoint_batch_fail_pending(
                    &mut outcomes,
                    &current,
                    RecoveryError::Unavailable("recovery transaction cleanup is pending"),
                );
                return checkpoint_batch_receipt(outcomes, maintenance);
            }
            batch_active_keys.extend(
                scan.skipped_replacements
                    .iter()
                    .map(|descriptor| descriptor.key.clone()),
            );

            for range in &ranges {
                if current_attempts_cancelled(&current) {
                    checkpoint_batch_supersede_pending(&mut outcomes);
                    producer.stop();
                    return checkpoint_batch_receipt(outcomes, maintenance);
                }
                let wave = &current[range.clone()];
                let prepared = match producer.next_wave() {
                    Ok(prepared) => prepared,
                    Err(_) if current_attempts_cancelled(&current) => {
                        checkpoint_batch_supersede_pending(&mut outcomes);
                        producer.stop();
                        return checkpoint_batch_receipt(outcomes, maintenance);
                    }
                    Err(_) => {
                        producer.stop();
                        panic!("recovery preparation producer stopped before completing a wave");
                    }
                };
                for (attempt, prepared) in wave.iter().zip(prepared) {
                    if recovery_cancelled(attempt.cancelled) {
                        outcomes[attempt.index] = Some(CheckpointBatchOutcome::Superseded);
                        continue;
                    }
                    let outcome = match prepared {
                        Some(Ok(ciphertext)) => match self.checkpoint_into_scan_locked_cancellable(
                            attempt.checkpoint,
                            &ciphertext,
                            CheckpointWriteContext {
                                active_keys: &batch_active_keys,
                                now,
                                state: &mut state,
                                scan: &mut scan,
                                maintenance: &mut maintenance,
                                transaction_cleanup_pending: &mut transaction_cleanup_pending,
                                token: Some(attempt.token),
                                cancelled: attempt.cancelled,
                            },
                        ) {
                            Ok(CheckpointWriteResult::Written) => CheckpointBatchOutcome::Written,
                            Ok(CheckpointWriteResult::Superseded) => {
                                CheckpointBatchOutcome::Superseded
                            }
                            Ok(CheckpointWriteResult::Deferred) => CheckpointBatchOutcome::Deferred,
                            Err(CheckpointWriteError::Certain(error)) => {
                                CheckpointBatchOutcome::Failed(error)
                            }
                            Err(CheckpointWriteError::Uncertain(error)) => {
                                outcomes[attempt.index] =
                                    Some(CheckpointBatchOutcome::Failed(error));
                                checkpoint_batch_defer_pending(&mut outcomes, &current);
                                producer.stop();
                                return checkpoint_batch_receipt(outcomes, maintenance);
                            }
                        },
                        Some(Err(error)) => CheckpointBatchOutcome::Failed(error),
                        None => CheckpointBatchOutcome::Superseded,
                    };
                    outcomes[attempt.index] = Some(outcome);
                    if transaction_cleanup_pending {
                        checkpoint_batch_defer_pending(&mut outcomes, &current);
                        producer.stop();
                        return checkpoint_batch_receipt(outcomes, maintenance);
                    }
                }
            }
            producer.stop();
            checkpoint_batch_receipt(outcomes, maintenance)
        });

        if receipt.outcomes.iter().any(|outcome| {
            matches!(
                outcome,
                CheckpointBatchOutcome::Failed(_) | CheckpointBatchOutcome::Deferred
            )
        }) {
            match self.prune_locked(now) {
                Ok(fallback) => {
                    receipt.maintenance.removed_expired += fallback.maintenance.removed_expired;
                    receipt
                        .maintenance
                        .issues
                        .extend(fallback.maintenance.issues);
                }
                Err(error) => {
                    if let Some(outcome) = receipt
                        .outcomes
                        .iter_mut()
                        .find(|outcome| matches!(outcome, CheckpointBatchOutcome::Deferred))
                    {
                        *outcome = CheckpointBatchOutcome::Failed(error);
                    }
                }
            }
        }
        receipt
    }

    /// Durably invalidate captured checkpoint work for one key without waiting
    /// for the recovery-root mutation lock.
    pub fn begin_retirement(&self, key: &RecoveryKey) -> Result<RecoveryRetirement, RecoveryError> {
        self.begin_retirements([key.clone()])
            .map(|batch| RecoveryRetirement { batch })
    }

    /// Durably invalidate captured checkpoint work for an all-or-nothing key
    /// set. One atomic, synced marker makes every listed record non-restorable
    /// before this method returns.
    pub fn begin_retirements(
        &self,
        keys: impl IntoIterator<Item = RecoveryKey>,
    ) -> Result<RecoveryRetirementBatch, RecoveryError> {
        self.verify_production_root()?;
        let keys = normalized_retirement_keys(keys)?;
        let id = {
            let mut state = self.lock_capabilities();
            if keys.iter().any(|key| state.retiring.contains_key(key)) {
                return Err(RecoveryError::Unavailable(
                    "recovery retirement is already pending",
                ));
            }
            let id = state.next_retirement;
            state.next_retirement = state.next_retirement.wrapping_add(1);
            for key in &keys {
                state.active_keys.remove(key);
                let generation = state.generations.entry(key.clone()).or_default();
                *generation = generation.wrapping_add(1);
                state
                    .retiring
                    .insert(key.clone(), RetirementState::Persisting(id));
            }
            id
        };

        let batch = RecoveryRetirementBatch { keys, id };
        let marker = self.retirement_marker_path(&batch.keys);
        let result = {
            let _marker_guard = self.lock_retirement_markers();
            self.write_retirement_marker(&marker, &batch.keys)
        };
        if let Err(error) = result {
            self.clear_persisting_retirements(&batch);
            return Err(error);
        }

        #[cfg(test)]
        self.pause_once_for_test(&self.failures.after_retirement_marker);

        let mut state = self.lock_capabilities();
        if !batch
            .keys
            .iter()
            .all(|key| state.retiring.get(key) == Some(&RetirementState::Persisting(batch.id)))
        {
            return Err(RecoveryError::Unavailable(
                "recovery retirement state changed while its marker was written",
            ));
        }
        for key in &batch.keys {
            state
                .retiring
                .insert(key.clone(), RetirementState::Pending(batch.id));
        }
        Ok(batch)
    }

    /// Release the in-memory gate after a caller abandons background cleanup.
    ///
    /// This only clears the matching in-memory state. It deliberately keeps
    /// the incremented generation, so checkpoint work captured before
    /// retirement remains invalid. A new checkpoint still reconciles the
    /// durable marker before it can publish.
    pub fn abandon_retirement(&self, ticket: &RecoveryRetirement) -> bool {
        self.abandon_retirements(&ticket.batch)
    }

    /// Release the in-memory gate for a retirement batch without restoring any
    /// old checkpoint generation.
    pub fn abandon_retirements(&self, batch: &RecoveryRetirementBatch) -> bool {
        self.finish_retirements(batch)
    }

    /// Finish a retirement under the recovery-root I/O lock.
    ///
    /// The marker already makes the canonical record non-restorable. Any
    /// cleanup failure is returned as `CleanupPending` so callers retain the
    /// pending gate until it can be reconciled safely.
    pub fn complete_retirement(
        &self,
        ticket: RecoveryRetirement,
    ) -> Result<RetirementCompletion, RecoveryError> {
        self.complete_retirements(ticket.batch)
    }

    /// Finish a retirement batch under the recovery-root I/O lock.
    pub fn complete_retirements(
        &self,
        batch: RecoveryRetirementBatch,
    ) -> Result<RetirementCompletion, RecoveryError> {
        if let Err(error) = self.verify_production_root() {
            return Ok(RetirementCompletion::CleanupPending { error });
        }
        let mut state = self.lock_mutations();
        match self.reconcile_transaction_locked() {
            Ok(cleanup) if cleanup.blocks_mutation => {
                return Ok(RetirementCompletion::CleanupPending {
                    error: RecoveryError::Unavailable("recovery transaction cleanup is pending"),
                });
            }
            Ok(_) => {}
            Err(error) => return Ok(RetirementCompletion::CleanupPending { error }),
        }
        if !self.retirements_are_current(&batch) {
            return Ok(RetirementCompletion::CleanupPending {
                error: RecoveryError::Unavailable(
                    "recovery retirement ticket is no longer current",
                ),
            });
        }

        let marker = self.retirement_marker_path(&batch.keys);
        let _marker_guard = self.lock_retirement_markers();
        let mut removed = false;
        for key in &batch.keys {
            let path = self.record_path(key);
            let retired = match self.next_artifact_path("retired", &mut state) {
                Ok(path) => path,
                Err(error) => return Ok(RetirementCompletion::CleanupPending { error }),
            };
            match self.rename_path(&path, &retired) {
                Ok(()) => {
                    if let Err(error) = remove_if_exists(self, &retired) {
                        return Ok(RetirementCompletion::CleanupPending { error });
                    }
                    removed = true;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Ok(RetirementCompletion::CleanupPending {
                        error: error.into(),
                    });
                }
            }
        }
        if let Err(error) = remove_if_exists(self, &marker) {
            return Ok(RetirementCompletion::CleanupPending { error });
        }
        let _ = self.finish_retirements(&batch);
        Ok(RetirementCompletion::Retired { removed })
    }

    /// Invalidate and synchronously retire a record after an intentional Save
    /// or Discard. Callers that cannot wait for I/O should use the two phases.
    pub fn invalidate_and_delete(&self, key: &RecoveryKey) -> Result<bool, RecoveryError> {
        let ticket = self.begin_retirement(key)?;
        match self.complete_retirement(ticket)? {
            RetirementCompletion::Retired { removed } => Ok(removed),
            RetirementCompletion::CleanupPending { error } => Err(error),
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

    fn checkpoint_at(
        &self,
        checkpoint: &RecoveryCheckpoint,
        active_keys: &HashSet<RecoveryKey>,
        now: SystemTime,
    ) -> Result<CheckpointReceipt, RecoveryError> {
        if !checkpoint.key.is_valid() {
            return Err(RecoveryError::Unavailable("recovery key is invalid"));
        }
        let mut state = self.lock_mutations();
        self.checkpoint_at_locked(checkpoint, active_keys, now, &mut state)
    }

    fn checkpoint_at_locked(
        &self,
        checkpoint: &RecoveryCheckpoint,
        active_keys: &HashSet<RecoveryKey>,
        now: SystemTime,
        state: &mut MutationState,
    ) -> Result<CheckpointReceipt, RecoveryError> {
        let PrunedRetention {
            mut maintenance,
            mut scan,
            transaction_cleanup_pending,
        } = self.prune_locked(now)?;
        if transaction_cleanup_pending {
            return Err(RecoveryError::Unavailable(
                "recovery transaction cleanup is pending",
            ));
        }
        let mut transaction_cleanup_pending = false;
        let ciphertext = self.prepare_checkpoint(checkpoint, now)?;
        let never_cancelled = AtomicBool::new(false);
        match self
            .checkpoint_into_scan_locked_cancellable(
                checkpoint,
                &ciphertext,
                CheckpointWriteContext {
                    active_keys,
                    now,
                    state,
                    scan: &mut scan,
                    maintenance: &mut maintenance,
                    transaction_cleanup_pending: &mut transaction_cleanup_pending,
                    token: None,
                    cancelled: &never_cancelled,
                },
            )
            .map_err(CheckpointWriteError::into_error)?
        {
            CheckpointWriteResult::Written => {}
            CheckpointWriteResult::Superseded => {
                unreachable!("an uncancellable checkpoint cannot be superseded")
            }
            CheckpointWriteResult::Deferred => {
                unreachable!("an uncancellable checkpoint cannot be deferred")
            }
        }
        Ok(CheckpointReceipt { maintenance })
    }

    fn checkpoint_into_scan_locked_cancellable(
        &self,
        checkpoint: &RecoveryCheckpoint,
        ciphertext: &[u8],
        context: CheckpointWriteContext<'_>,
    ) -> Result<CheckpointWriteResult, CheckpointWriteError> {
        let CheckpointWriteContext {
            active_keys,
            now,
            state,
            scan,
            maintenance,
            transaction_cleanup_pending,
            token,
            cancelled,
        } = context;
        let capability = match self.checkpoint_capability(&checkpoint.key, token) {
            CheckpointCapability::Current { active_keys } => active_keys,
            CheckpointCapability::Superseded => return Ok(CheckpointWriteResult::Superseded),
            CheckpointCapability::Deferred if token.is_some() => {
                return Ok(CheckpointWriteResult::Deferred);
            }
            CheckpointCapability::Deferred => {
                return Err(CheckpointWriteError::Certain(RecoveryError::Unavailable(
                    "recovery retirement is pending",
                )));
            }
        };
        let new_size = ciphertext.len() as u64;
        if new_size > self.limits.max_record_bytes {
            return Err(CheckpointWriteError::Certain(
                RecoveryError::OversizedCheckpoint {
                    bytes: new_size,
                    limit: self.limits.max_record_bytes,
                },
            ));
        }
        if scan.has_metadata_unknown {
            return Err(CheckpointWriteError::Certain(RecoveryError::Unavailable(
                "a recovery record cannot be inspected for retention",
            )));
        }
        let target_path = self.record_path(&checkpoint.key);
        let replaced_bytes = scan
            .known_record_sizes
            .get(&target_path)
            .copied()
            .unwrap_or(0);
        let replacing = usize::from(scan.known_record_sizes.contains_key(&target_path));
        let mut retained: Vec<_> = scan
            .records
            .iter()
            .filter(|entry| entry.key != checkpoint.key && entry.path != target_path)
            .collect();
        let mut record_count = scan.known_record_count.saturating_sub(replacing);
        let mut total = scan.known_bytes.saturating_sub(replaced_bytes);
        let mut evictions = Vec::new();
        let mut eviction_keys = Vec::new();

        let active_keys: HashSet<_> = active_keys
            .iter()
            .chain(capability.iter())
            .cloned()
            .collect();
        while record_count + 1 > self.limits.max_records
            || total.saturating_add(new_size) > self.limits.max_total_bytes
        {
            let candidate = oldest_inactive_index(&retained, &active_keys).ok_or(
                RecoveryError::QuotaExceeded {
                    required_records: record_count.saturating_add(1),
                    max_records: self.limits.max_records,
                    required_bytes: total.saturating_add(new_size),
                    max_total_bytes: self.limits.max_total_bytes,
                },
            )?;
            let evicted = retained.remove(candidate);
            eviction_keys.push(evicted.key.clone());
            evictions.push(evicted.path.clone());
            record_count -= 1;
            total = total.saturating_sub(evicted.bytes);
        }

        let requires_transaction = !evictions.is_empty();
        let mut staged_paths = evictions;
        if replacing != 0 {
            staged_paths.push(target_path.clone());
        }
        staged_paths.sort();
        staged_paths.dedup();

        match self.checkpoint_capability(&checkpoint.key, token) {
            CheckpointCapability::Superseded => return Ok(CheckpointWriteResult::Superseded),
            CheckpointCapability::Deferred => return Ok(CheckpointWriteResult::Deferred),
            CheckpointCapability::Current { .. } => {}
        }
        if scan.marked_keys.contains(&checkpoint.key) {
            return match self.checkpoint_capability(&checkpoint.key, token) {
                CheckpointCapability::Superseded => Ok(CheckpointWriteResult::Superseded),
                CheckpointCapability::Deferred => Ok(CheckpointWriteResult::Deferred),
                CheckpointCapability::Current { .. } => Err(CheckpointWriteError::Certain(
                    RecoveryError::Unavailable("recovery retirement marker cleanup is pending"),
                )),
            };
        }
        if recovery_cancelled(cancelled) {
            return Ok(CheckpointWriteResult::Superseded);
        }
        if !requires_transaction {
            let prepared = self.prepare_atomic_write(&target_path, ciphertext)?;
            #[cfg(test)]
            self.pause_checkpoint_write_for_test(&self.failures.after_checkpoint_prepare);
            if recovery_cancelled(cancelled) {
                return Ok(CheckpointWriteResult::Superseded);
            }
            #[cfg(test)]
            self.pause_once_for_test(&self.failures.after_checkpoint_final_check);
            self.persist_prepared_write(prepared, &target_path)
                .map_err(CheckpointWriteError::Uncertain)?;
        } else {
            match self.commit_checkpoint_transaction_cancellable(
                CheckpointTransactionPlan {
                    target_path: &target_path,
                    ciphertext,
                    paths_to_stage: &staged_paths,
                    eviction_keys: &eviction_keys,
                },
                state,
                cancelled,
                scan,
                maintenance,
                transaction_cleanup_pending,
            ) {
                Ok(CheckpointWriteResult::Written) => {}
                Ok(CheckpointWriteResult::Superseded) => {
                    return Ok(CheckpointWriteResult::Superseded);
                }
                Ok(CheckpointWriteResult::Deferred) => {
                    return Ok(CheckpointWriteResult::Deferred);
                }
                Err(error) => return Err(CheckpointWriteError::Uncertain(error)),
            }
        }
        scan.forget_paths_and_records(&staged_paths);
        scan.insert_checkpoint(StoredRecord {
            path: target_path,
            bytes: new_size,
            key: checkpoint.key.clone(),
            checkpointed_at: now,
            recovered: None,
        });
        Ok(CheckpointWriteResult::Written)
    }

    fn prepare_checkpoint(
        &self,
        checkpoint: &RecoveryCheckpoint,
        now: SystemTime,
    ) -> Result<Vec<u8>, RecoveryError> {
        let disk = DiskRecord::from_checkpoint(checkpoint, now)?;
        let plaintext = serde_json::to_vec(&disk)?;
        self.protector.protect(&plaintext)
    }

    fn prune_locked(&self, now: SystemTime) -> Result<PrunedRetention, RecoveryError> {
        let mut cleanup = self.reconcile_transaction_locked()?;
        let transaction_cleanup_pending = cleanup.blocks_mutation;
        let retirements = self.reconcile_retirement_markers_locked(!transaction_cleanup_pending)?;
        cleanup.extend(self.cleanup_retired_locked(!transaction_cleanup_pending)?);
        let mut scan =
            self.scan_retention_locked_excluding_marked(now, &retirements.marked_keys)?;
        let cleanup_issues = scan.apply_pending_cleanup(cleanup);
        scan.issues.extend(cleanup_issues);
        let mut pruned = self.prune_scan_locked(scan, !transaction_cleanup_pending)?;
        pruned.maintenance.issues.extend(retirements.issues);
        Ok(pruned)
    }

    fn prune_for_batch_locked_cancellable(
        &self,
        now: SystemTime,
        replacement_keys: &HashSet<RecoveryKey>,
        all_current_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<CancellablePrunedRetention, RecoveryError> {
        if all_current_cancelled() {
            return Ok(CancellablePrunedRetention::Cancelled);
        }
        let mut cleanup = self.reconcile_transaction_locked()?;
        let transaction_cleanup_pending = cleanup.blocks_mutation;
        let retirements = self.reconcile_retirement_markers_locked(!transaction_cleanup_pending)?;
        cleanup.extend(self.cleanup_retired_locked(!transaction_cleanup_pending)?);
        if all_current_cancelled() {
            return Ok(CancellablePrunedRetention::Cancelled);
        }
        let mut scan = match self.scan_retention_locked_excluding_cancellable(
            now,
            replacement_keys,
            &retirements.marked_keys,
            all_current_cancelled,
        )? {
            CancellableScan::Completed(scan) => *scan,
            CancellableScan::Cancelled => return Ok(CancellablePrunedRetention::Cancelled),
        };
        let cleanup_issues = scan.apply_pending_cleanup(cleanup);
        scan.issues.extend(cleanup_issues);
        if all_current_cancelled() {
            return Ok(CancellablePrunedRetention::Cancelled);
        }
        let mut pruned = self.prune_scan_locked(scan, !transaction_cleanup_pending)?;
        pruned.maintenance.issues.extend(retirements.issues);
        Ok(CancellablePrunedRetention::Completed(Box::new(pruned)))
    }

    fn prune_scan_locked(
        &self,
        mut scan: ScanState,
        cleanup_allowed: bool,
    ) -> Result<PrunedRetention, RecoveryError> {
        if !cleanup_allowed {
            let issues = std::mem::take(&mut scan.issues);
            return Ok(PrunedRetention {
                maintenance: RecoveryMaintenance {
                    removed_expired: 0,
                    issues,
                },
                scan,
                transaction_cleanup_pending: true,
            });
        }
        let mut removed_expired = 0;
        let expired_paths = std::mem::take(&mut scan.expired_paths);
        let mut removed_paths = Vec::new();
        for path in &expired_paths {
            match self.remove_path(path) {
                Ok(()) => {
                    removed_expired += 1;
                    removed_paths.push(path.clone());
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    removed_paths.push(path.clone());
                }
                Err(_) => scan
                    .issues
                    .push(RecoveryIssue::CleanupPending { path: path.clone() }),
            }
        }
        let invalid_paths = std::mem::take(&mut scan.invalid_paths);
        for path in &invalid_paths {
            match self.remove_path(path) {
                Ok(()) => removed_paths.push(path.clone()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    removed_paths.push(path.clone());
                }
                Err(_) => scan
                    .issues
                    .push(RecoveryIssue::CleanupPending { path: path.clone() }),
            }
        }
        scan.forget_paths(&removed_paths);
        let issues = std::mem::take(&mut scan.issues);
        Ok(PrunedRetention {
            maintenance: RecoveryMaintenance {
                removed_expired,
                issues,
            },
            scan,
            transaction_cleanup_pending: false,
        })
    }

    fn commit_checkpoint_transaction_cancellable(
        &self,
        plan: CheckpointTransactionPlan<'_>,
        state: &mut MutationState,
        cancelled: &AtomicBool,
        scan: &mut ScanState,
        maintenance: &mut RecoveryMaintenance,
        transaction_cleanup_pending: &mut bool,
    ) -> Result<CheckpointWriteResult, RecoveryError> {
        let CheckpointTransactionPlan {
            target_path,
            ciphertext,
            paths_to_stage,
            eviction_keys,
        } = plan;
        let target_name = recovery_filename(target_path)?;
        let new_staged_path = self.next_artifact_path("new", state)?;
        let transaction = RecoveryTransaction {
            version: TRANSACTION_VERSION,
            target_name,
            new_staged_name: recovery_filename(&new_staged_path)?,
            staged: paths_to_stage
                .iter()
                .map(|path| {
                    Ok(RecoveryTransactionEntry {
                        original_name: recovery_filename(path)?,
                        staged_name: recovery_filename(&self.next_artifact_path("stage", state)?)?,
                    })
                })
                .collect::<Result<Vec<_>, RecoveryError>>()?,
        };
        transaction.validate()?;
        if !self.write_transaction_journal_cancellable(&transaction, cancelled)? {
            return Ok(CheckpointWriteResult::Superseded);
        }

        let reserved = {
            let mut capabilities = self.lock_capabilities();
            if eviction_keys.iter().any(|key| {
                capabilities.active_keys.contains(key) || capabilities.evicting_keys.contains(key)
            }) {
                false
            } else {
                capabilities
                    .evicting_keys
                    .extend(eviction_keys.iter().cloned());
                true
            }
        };
        if !reserved {
            let cleanup = self.rollback_transaction_locked(&transaction)?;
            *transaction_cleanup_pending |= cleanup.blocks_mutation;
            maintenance
                .issues
                .extend(scan.apply_pending_cleanup(cleanup));
            return Ok(CheckpointWriteResult::Deferred);
        }
        #[cfg(test)]
        self.pause_once_for_test(&self.failures.after_eviction_reservation);

        for entry in &transaction.staged {
            if let Err(error) = self.rename_path(
                &self.root.join(&entry.original_name),
                &self.root.join(&entry.staged_name),
            ) {
                if self.rollback_transaction_locked(&transaction).is_ok() {
                    self.clear_eviction_reservations(eviction_keys);
                }
                return Err(error.into());
            }
        }

        let prepared = match self
            .prepare_atomic_write(&self.root.join(&transaction.new_staged_name), ciphertext)
        {
            Ok(prepared) => prepared,
            Err(error) => {
                if self.rollback_transaction_locked(&transaction).is_ok() {
                    self.clear_eviction_reservations(eviction_keys);
                }
                return Err(error);
            }
        };
        if let Err(error) =
            self.persist_prepared_write(prepared, &self.root.join(&transaction.new_staged_name))
        {
            if self.rollback_transaction_locked(&transaction).is_ok() {
                self.clear_eviction_reservations(eviction_keys);
            }
            return Err(error);
        }
        if let Err(error) =
            self.rename_path(&self.root.join(&transaction.new_staged_name), target_path)
        {
            if self.rollback_transaction_locked(&transaction).is_ok() {
                self.clear_eviction_reservations(eviction_keys);
            }
            return Err(error.into());
        }

        // The marker is the durable commit point. If writing it fails, leave the
        // staged records and journal intact so the next open can infer a fully
        // published transaction without exposing an over-quota record set.
        self.write_transaction_commit_marker()?;
        self.clear_eviction_reservations(eviction_keys);
        let cleanup = self.finish_committed_transaction_locked(&transaction);
        *transaction_cleanup_pending |= cleanup.blocks_mutation;
        maintenance
            .issues
            .extend(scan.apply_pending_cleanup(cleanup));
        Ok(CheckpointWriteResult::Written)
    }

    fn reconcile_transaction_locked(&self) -> Result<PendingCleanup, RecoveryError> {
        let journal_path = self.transaction_journal_path();
        if !self.path_is_present(&journal_path)? {
            self.validate_transaction_artifacts_locked(None)?;
            let mut cleanup = PendingCleanup::default();
            if !self.cleanup_protocol_path(&self.transaction_commit_path(), false, &mut cleanup) {
                cleanup.blocks_mutation = true;
            }
            self.clear_all_eviction_reservations();
            return Ok(cleanup);
        }
        let bytes = fs::read(&journal_path)?;
        let transaction: RecoveryTransaction = serde_json::from_slice(&bytes)
            .map_err(|_| RecoveryError::Unavailable("recovery transaction journal is invalid"))?;
        transaction.validate()?;
        self.validate_transaction_artifacts_locked(Some(&transaction))?;

        let cleanup = match self.transaction_disposition(&transaction)? {
            TransactionDisposition::Commit { inferred } => {
                if inferred {
                    self.write_transaction_commit_marker()?;
                }
                self.finish_committed_transaction_locked(&transaction)
            }
            TransactionDisposition::Rollback => self.rollback_transaction_locked(&transaction)?,
        };
        self.clear_all_eviction_reservations();
        Ok(cleanup)
    }

    fn validate_transaction_artifacts_locked(
        &self,
        transaction: Option<&RecoveryTransaction>,
    ) -> Result<(), RecoveryError> {
        let mut expected = HashSet::new();
        if let Some(transaction) = transaction {
            expected.insert(transaction.new_staged_name.as_str());
            expected.extend(
                transaction
                    .staged
                    .iter()
                    .map(|entry| entry.staged_name.as_str()),
            );
        }
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if (is_transaction_artifact_name(name, "new")
                || is_transaction_artifact_name(name, "stage"))
                && !expected.contains(name)
            {
                return Err(RecoveryError::Unavailable(
                    "recovery transaction artifacts do not match the journal",
                ));
            }
        }
        Ok(())
    }

    fn transaction_disposition(
        &self,
        transaction: &RecoveryTransaction,
    ) -> Result<TransactionDisposition, RecoveryError> {
        let target_present = self.path_is_present(&self.root.join(&transaction.target_name))?;
        let commit_present = self.path_is_present(&self.transaction_commit_path())?;
        let new_present = self.path_is_present(&self.root.join(&transaction.new_staged_name))?;
        let mut states = Vec::with_capacity(transaction.staged.len());
        for entry in &transaction.staged {
            states.push((
                entry.original_name == transaction.target_name,
                self.path_is_present(&self.root.join(&entry.original_name))?,
                self.path_is_present(&self.root.join(&entry.staged_name))?,
            ));
        }

        let originals_hidden = states
            .iter()
            .all(|(is_target, original, _)| *is_target || !*original);
        if commit_present {
            if target_present && !new_present && originals_hidden {
                return Ok(TransactionDisposition::Commit { inferred: false });
            }
            return Err(RecoveryError::Unavailable(
                "recovery transaction state is uncertain",
            ));
        }

        let fully_published = target_present
            && !new_present
            && originals_hidden
            && states.iter().all(|(_, _, staged)| *staged);
        if fully_published {
            return Ok(TransactionDisposition::Commit { inferred: true });
        }

        let target_is_original = states.iter().any(|(is_target, _, _)| *is_target);
        let target_is_unpublished = target_is_original || !target_present;
        let rollback_is_reversible = states
            .iter()
            .all(|(_, original, staged)| *original != *staged);
        if target_is_unpublished && rollback_is_reversible {
            Ok(TransactionDisposition::Rollback)
        } else {
            Err(RecoveryError::Unavailable(
                "recovery transaction state is uncertain",
            ))
        }
    }

    fn finish_committed_transaction_locked(
        &self,
        transaction: &RecoveryTransaction,
    ) -> PendingCleanup {
        let mut cleanup = PendingCleanup::default();
        let mut data_removed = true;
        for entry in &transaction.staged {
            data_removed &=
                self.cleanup_protocol_path(&self.root.join(&entry.staged_name), true, &mut cleanup);
        }
        data_removed &= self.cleanup_protocol_path(
            &self.root.join(&transaction.new_staged_name),
            true,
            &mut cleanup,
        );
        if !data_removed {
            cleanup.blocks_mutation = true;
            return cleanup;
        }
        if !self.cleanup_protocol_path(&self.transaction_journal_path(), false, &mut cleanup) {
            cleanup.blocks_mutation = true;
            return cleanup;
        }
        if !self.cleanup_protocol_path(&self.transaction_commit_path(), false, &mut cleanup) {
            cleanup.blocks_mutation = true;
        }
        cleanup
    }

    fn rollback_transaction_locked(
        &self,
        transaction: &RecoveryTransaction,
    ) -> Result<PendingCleanup, RecoveryError> {
        let mut cleanup = PendingCleanup::default();
        let new_removed = self.cleanup_protocol_path(
            &self.root.join(&transaction.new_staged_name),
            true,
            &mut cleanup,
        );
        for entry in &transaction.staged {
            let original = self.root.join(&entry.original_name);
            let staged = self.root.join(&entry.staged_name);
            match (
                self.path_is_present(&original)?,
                self.path_is_present(&staged)?,
            ) {
                (false, true) => self.rename_path(&staged, &original)?,
                (true, false) => {}
                _ => {
                    return Err(RecoveryError::Unavailable(
                        "recovery transaction rollback found conflicting records",
                    ));
                }
            }
        }
        if !new_removed {
            cleanup.blocks_mutation = true;
            return Ok(cleanup);
        }
        if !self.cleanup_protocol_path(&self.transaction_journal_path(), false, &mut cleanup) {
            cleanup.blocks_mutation = true;
            return Ok(cleanup);
        }
        if !self.cleanup_protocol_path(&self.transaction_commit_path(), false, &mut cleanup) {
            cleanup.blocks_mutation = true;
        }
        Ok(cleanup)
    }

    fn cleanup_protocol_path(
        &self,
        path: &Path,
        reserves_quota: bool,
        cleanup: &mut PendingCleanup,
    ) -> bool {
        match remove_if_exists(self, path) {
            Ok(()) => true,
            Err(_) => {
                cleanup.record(path, reserves_quota);
                false
            }
        }
    }

    #[cfg(test)]
    fn write_transaction_journal(
        &self,
        transaction: &RecoveryTransaction,
    ) -> Result<(), RecoveryError> {
        let never_cancelled = AtomicBool::new(false);
        let wrote = self.write_transaction_journal_cancellable(transaction, &never_cancelled)?;
        debug_assert!(
            wrote,
            "an uncancellable transaction journal must be written"
        );
        Ok(())
    }

    fn write_transaction_journal_cancellable(
        &self,
        transaction: &RecoveryTransaction,
        cancelled: &AtomicBool,
    ) -> Result<bool, RecoveryError> {
        let bytes = serde_json::to_vec(transaction)?;
        let temp = self.prepare_atomic_write(&self.transaction_journal_path(), &bytes)?;
        #[cfg(test)]
        self.pause_checkpoint_write_for_test(&self.failures.before_transaction_journal);
        if recovery_cancelled(cancelled) {
            return Ok(false);
        }
        if self.path_is_present(&self.transaction_commit_path())? {
            return Err(RecoveryError::Unavailable(
                "recovery transaction commit marker cleanup is pending",
            ));
        }
        self.persist_prepared_write_noclobber(temp, &self.transaction_journal_path())?;
        #[cfg(test)]
        self.pause_checkpoint_write_for_test(&self.failures.after_transaction_journal);
        Ok(true)
    }

    fn write_transaction_commit_marker(&self) -> Result<(), RecoveryError> {
        let temp = self.prepare_atomic_write(&self.transaction_commit_path(), b"committed")?;
        self.persist_prepared_write(temp, &self.transaction_commit_path())
    }

    fn cleanup_retired_locked(
        &self,
        cleanup_allowed: bool,
    ) -> Result<PendingCleanup, RecoveryError> {
        let mut cleanup = PendingCleanup::default();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            if is_retired_path(&path) {
                if cleanup_allowed {
                    self.cleanup_protocol_path(&path, true, &mut cleanup);
                } else {
                    cleanup.reserve_quota(&path);
                }
            }
        }
        Ok(cleanup)
    }

    fn reconcile_retirement_markers_locked(
        &self,
        cleanup_allowed: bool,
    ) -> Result<ReconciledRetirements, RecoveryError> {
        let mut marker_paths = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            let is_marker_prefix = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(RETIREMENT_MARKER_PREFIX));
            if is_marker_prefix && !is_retirement_marker_path(&path) {
                return Err(RecoveryError::Unavailable(
                    "recovery retirement marker filename is invalid",
                ));
            }
            if is_marker_prefix {
                marker_paths.push(path);
            }
        }
        let markers = marker_paths
            .into_iter()
            .map(|path| {
                let mut file = fs::File::open(&path)?;
                let keys = decode_retirement_marker(&mut file)?;
                if path != self.retirement_marker_path(&keys) {
                    return Err(RecoveryError::Unavailable(
                        "recovery retirement marker keys do not match",
                    ));
                }
                Ok((path, keys))
            })
            .collect::<Result<Vec<_>, RecoveryError>>()?;
        let mut reconciled = ReconciledRetirements {
            issues: Vec::new(),
            marked_keys: HashSet::new(),
        };
        for (marker, keys) in markers {
            if !cleanup_allowed {
                reconciled.marked_keys.extend(keys);
                continue;
            }
            let issues = self.reconcile_retirement_marker_locked(&marker, &keys)?;
            if !issues.is_empty() {
                reconciled.marked_keys.extend(keys);
                reconciled.issues.extend(issues);
            }
        }
        Ok(reconciled)
    }

    fn reconcile_retirement_marker_locked(
        &self,
        marker: &Path,
        keys: &[RecoveryKey],
    ) -> Result<Vec<RecoveryIssue>, RecoveryError> {
        let _marker_guard = self.lock_retirement_markers();
        if !self.path_is_present(marker)? {
            return Ok(Vec::new());
        }
        let mut issues = Vec::new();
        for key in keys {
            let path = self.record_path(key);
            if remove_if_exists(self, &path).is_err() {
                issues.push(RecoveryIssue::CleanupPending { path });
            }
        }
        if issues.is_empty() && remove_if_exists(self, marker).is_err() {
            issues.push(RecoveryIssue::CleanupPending {
                path: marker.to_path_buf(),
            });
        }
        Ok(issues)
    }

    fn scan_recovery_locked_excluding_marked(
        &self,
        now: SystemTime,
        marked_keys: &HashSet<RecoveryKey>,
    ) -> Result<ScanState, RecoveryError> {
        self.scan_locked(now, ScanPurpose::Recovery, None, marked_keys)
    }

    #[cfg(test)]
    fn scan_retention_locked(&self, now: SystemTime) -> Result<ScanState, RecoveryError> {
        self.scan_retention_locked_excluding_marked(now, &HashSet::new())
    }

    fn scan_retention_locked_excluding_marked(
        &self,
        now: SystemTime,
        marked_keys: &HashSet<RecoveryKey>,
    ) -> Result<ScanState, RecoveryError> {
        self.scan_retention_locked_excluding_and_marked(now, &HashSet::new(), marked_keys)
    }

    #[cfg(test)]
    fn scan_retention_locked_excluding(
        &self,
        now: SystemTime,
        replacement_keys: &HashSet<RecoveryKey>,
    ) -> Result<ScanState, RecoveryError> {
        self.scan_retention_locked_excluding_and_marked(now, replacement_keys, &HashSet::new())
    }

    fn scan_retention_locked_excluding_and_marked(
        &self,
        now: SystemTime,
        replacement_keys: &HashSet<RecoveryKey>,
        marked_keys: &HashSet<RecoveryKey>,
    ) -> Result<ScanState, RecoveryError> {
        #[cfg(test)]
        self.failures.retention_scans.fetch_add(1, Ordering::SeqCst);
        self.scan_locked(
            now,
            ScanPurpose::Retention,
            Some(replacement_keys),
            marked_keys,
        )
    }

    fn scan_retention_locked_excluding_cancellable(
        &self,
        now: SystemTime,
        replacement_keys: &HashSet<RecoveryKey>,
        marked_keys: &HashSet<RecoveryKey>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<CancellableScan, RecoveryError> {
        #[cfg(test)]
        self.failures.retention_scans.fetch_add(1, Ordering::SeqCst);
        self.scan_locked_cancellable(
            now,
            ScanPurpose::Retention,
            Some(replacement_keys),
            marked_keys,
            cancelled,
        )
    }

    fn scan_locked(
        &self,
        now: SystemTime,
        purpose: ScanPurpose,
        replacement_keys: Option<&HashSet<RecoveryKey>>,
        marked_keys: &HashSet<RecoveryKey>,
    ) -> Result<ScanState, RecoveryError> {
        let never_cancelled = || false;
        match self.scan_locked_cancellable(
            now,
            purpose,
            replacement_keys,
            marked_keys,
            &never_cancelled,
        )? {
            CancellableScan::Completed(scan) => Ok(*scan),
            CancellableScan::Cancelled => unreachable!("an uncancellable scan cannot be cancelled"),
        }
    }

    fn scan_locked_cancellable(
        &self,
        now: SystemTime,
        purpose: ScanPurpose,
        replacement_keys: Option<&HashSet<RecoveryKey>>,
        marked_keys: &HashSet<RecoveryKey>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<CancellableScan, RecoveryError> {
        if cancelled() {
            return Ok(CancellableScan::Cancelled);
        }
        let mut scan = ScanState {
            marked_keys: marked_keys.clone(),
            ..ScanState::default()
        };
        let mut candidates = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            if cancelled() {
                return Ok(CancellableScan::Cancelled);
            }
            let entry = entry?;
            let path = entry.path();
            let Some(filename_key) = record_key_from_path(&path) else {
                continue;
            };
            let metadata = match entry.metadata() {
                Ok(metadata) if metadata.is_file() => metadata,
                Ok(_) => continue,
                Err(_) => {
                    scan.has_metadata_unknown = true;
                    scan.issues.push(RecoveryIssue::Unreadable { path });
                    continue;
                }
            };
            let bytes = metadata.len();
            scan.known_record_count += 1;
            scan.known_bytes = scan.known_bytes.saturating_add(bytes);
            scan.known_record_sizes.insert(path.clone(), bytes);
            if marked_keys.contains(&filename_key) {
                continue;
            }
            if bytes > self.limits.max_record_bytes {
                scan.issues.push(RecoveryIssue::Oversized {
                    path: path.clone(),
                    bytes,
                });
                scan.invalid_paths.push(path);
                continue;
            }
            if matches!(purpose, ScanPurpose::Retention)
                && replacement_keys.is_some_and(|keys| keys.contains(&filename_key))
            {
                scan.skipped_replacements.push(SkippedRetentionDescriptor {
                    path,
                    bytes,
                    key: filename_key,
                });
                continue;
            }
            candidates.push(RecordCandidate {
                path,
                bytes,
                filename_key,
            });
        }
        let input_bytes: Vec<_> = candidates.iter().map(|candidate| candidate.bytes).collect();
        for range in recovery_wave_ranges(&input_bytes, self.limits.max_total_bytes) {
            if cancelled() {
                return Ok(CancellableScan::Cancelled);
            }
            let decoded = run_recovery_wave(&candidates[range], |candidate| {
                self.decode_record_candidate(candidate, now, purpose)
            });
            if cancelled() {
                return Ok(CancellableScan::Cancelled);
            }
            for decoded in decoded {
                match decoded {
                    DecodedRecord::Unreadable { path } => {
                        scan.issues.push(RecoveryIssue::Unreadable { path });
                    }
                    DecodedRecord::Malformed { path } => {
                        scan.issues
                            .push(RecoveryIssue::Malformed { path: path.clone() });
                        scan.invalid_paths.push(path);
                    }
                    DecodedRecord::Expired { path } => {
                        scan.issues
                            .push(RecoveryIssue::Expired { path: path.clone() });
                        scan.expired_paths.push(path);
                    }
                    DecodedRecord::Stored(record) => scan.records.push(*record),
                }
            }
        }
        Ok(CancellableScan::Completed(Box::new(scan)))
    }

    fn decode_record_candidate(
        &self,
        candidate: &RecordCandidate,
        now: SystemTime,
        purpose: ScanPurpose,
    ) -> DecodedRecord {
        let ciphertext = match fs::read(&candidate.path) {
            Ok(ciphertext) => ciphertext,
            Err(_) => {
                return DecodedRecord::Unreadable {
                    path: candidate.path.clone(),
                };
            }
        };
        let plaintext = match self.protector.unprotect(&ciphertext) {
            Ok(plaintext) => plaintext,
            Err(_) => {
                return DecodedRecord::Unreadable {
                    path: candidate.path.clone(),
                };
            }
        };
        let disk: DiskRecord = match serde_json::from_slice(&plaintext) {
            Ok(record) => record,
            Err(_) => {
                return DecodedRecord::Malformed {
                    path: candidate.path.clone(),
                };
            }
        };
        let record = match disk.into_record() {
            Ok(record) if record.key == candidate.filename_key => record,
            _ => {
                return DecodedRecord::Malformed {
                    path: candidate.path.clone(),
                };
            }
        };
        if is_expired(record.checkpointed_at, now, self.limits.max_age) {
            return DecodedRecord::Expired {
                path: candidate.path.clone(),
            };
        }
        let key = record.key.clone();
        let checkpointed_at = record.checkpointed_at;
        let recovered = matches!(purpose, ScanPurpose::Recovery).then(|| RecoveredRecord {
            source_conflicted: record.metadata.source_path.as_ref().is_some_and(|path| {
                crate::document::io::recovery_source_matches(
                    path,
                    &record.metadata.original_stamp,
                    &record.metadata.source_identity,
                )
                .map_or(true, |matches| !matches)
            }),
            record,
        });
        DecodedRecord::Stored(Box::new(StoredRecord {
            path: candidate.path.clone(),
            bytes: candidate.bytes,
            key,
            checkpointed_at,
            recovered,
        }))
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

    fn write_retirement_marker(
        &self,
        marker: &Path,
        keys: &[RecoveryKey],
    ) -> Result<(), RecoveryError> {
        let contents = RetirementMarker {
            version: RETIREMENT_MARKER_VERSION,
            keys: keys.iter().map(|key| key.0.clone()).collect(),
        };
        let bytes = serde_json::to_vec(&contents)?;
        let temp = self.prepare_atomic_write(marker, &bytes)?;
        match self.persist_prepared_write_noclobber(temp, marker) {
            Ok(()) => Ok(()),
            Err(RecoveryError::Io(error)) if error.kind() == io::ErrorKind::AlreadyExists => {
                let mut file = fs::OpenOptions::new().read(true).write(true).open(marker)?;
                let existing_keys = decode_retirement_marker(&mut file)?;
                if existing_keys.as_slice() != keys {
                    return Err(RecoveryError::Unavailable(
                        "recovery retirement marker keys do not match",
                    ));
                }
                file.sync_all()?;
                Ok(())
            }
            Err(error) => Err(error),
        }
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

    fn retirement_marker_path(&self, keys: &[RecoveryKey]) -> PathBuf {
        let mut hasher = Sha256::new();
        hasher.update(b"markturbo-recovery-retirement-marker-v1\0");
        for key in keys {
            hasher.update(key.as_str().as_bytes());
            hasher.update([0]);
        }
        self.root
            .join(format!("{RETIREMENT_MARKER_PREFIX}{:x}", hasher.finalize()))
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

    fn retirements_are_current(&self, batch: &RecoveryRetirementBatch) -> bool {
        let state = self.lock_capabilities();
        batch
            .keys
            .iter()
            .all(|key| state.retiring.get(key) == Some(&RetirementState::Pending(batch.id)))
    }

    fn clear_persisting_retirements(&self, batch: &RecoveryRetirementBatch) {
        let mut state = self.lock_capabilities();
        for key in &batch.keys {
            if state.retiring.get(key) == Some(&RetirementState::Persisting(batch.id)) {
                state.retiring.remove(key);
            }
        }
    }

    fn finish_retirements(&self, batch: &RecoveryRetirementBatch) -> bool {
        let mut state = self.lock_capabilities();
        if !batch
            .keys
            .iter()
            .all(|key| state.retiring.get(key) == Some(&RetirementState::Pending(batch.id)))
        {
            return false;
        }
        for key in &batch.keys {
            state.retiring.remove(key);
        }
        true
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

fn recovery_filename(path: &Path) -> Result<String, RecoveryError> {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty() && !name.contains(['/', '\\']))
        .map(str::to_owned)
        .ok_or(RecoveryError::Unavailable(
            "recovery transaction filename is invalid",
        ))
}

fn is_transaction_artifact_name(name: &str, role: &str) -> bool {
    let Some(suffix) = name
        .strip_prefix(ARTIFACT_PREFIX)
        .and_then(|name| name.strip_prefix(role))
        .and_then(|name| name.strip_prefix('-'))
    else {
        return false;
    };
    suffix.len() == 16
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn is_record_filename(name: &str) -> bool {
    record_key_from_path(Path::new(name)).is_some()
}

fn is_retired_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| is_transaction_artifact_name(name, "retired"))
}

fn is_retirement_marker_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(RETIREMENT_MARKER_PREFIX))
        .is_some_and(|suffix| {
            suffix.len() == 64
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        })
}

fn decode_retirement_marker(reader: impl io::Read) -> Result<Vec<RecoveryKey>, RecoveryError> {
    let marker: RetirementMarker = serde_json::from_reader(reader)?;
    if marker.version != RETIREMENT_MARKER_VERSION {
        return Err(RecoveryError::Unavailable(
            "recovery retirement marker is unsupported",
        ));
    }
    normalized_retirement_keys(marker.keys.into_iter().map(RecoveryKey))
}

fn normalized_retirement_keys(
    keys: impl IntoIterator<Item = RecoveryKey>,
) -> Result<Vec<RecoveryKey>, RecoveryError> {
    let mut keys: Vec<_> = keys.into_iter().collect();
    keys.sort();
    keys.dedup();
    if keys.is_empty() || keys.iter().any(|key| !key.is_valid()) {
        return Err(RecoveryError::Unavailable(
            "recovery retirement keys are invalid",
        ));
    }
    Ok(keys)
}

enum TransactionDisposition {
    Commit { inferred: bool },
    Rollback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanPurpose {
    Recovery,
    Retention,
}

#[derive(Default)]
struct ScanState {
    records: Vec<StoredRecord>,
    marked_keys: HashSet<RecoveryKey>,
    // A current batch can replace these canonical records atomically, so it
    // accounts for their quota without decrypting stale ciphertext first.
    // They are deliberately non-evictable until the batch either replaces
    // them or falls back to a full validation scan.
    skipped_replacements: Vec<SkippedRetentionDescriptor>,
    expired_paths: Vec<PathBuf>,
    invalid_paths: Vec<PathBuf>,
    // Every regular record and undeleted data artifact with readable metadata
    // reserves quota. This prevents failed cleanup or unreadable records from
    // making capacity appear free.
    known_record_count: usize,
    known_bytes: u64,
    known_record_sizes: HashMap<PathBuf, u64>,
    // An entry whose metadata cannot be read has an unknown size, so proceeding
    // would risk crossing the on-disk quota.
    has_metadata_unknown: bool,
    issues: Vec<RecoveryIssue>,
}

struct RecordCandidate {
    path: PathBuf,
    bytes: u64,
    filename_key: RecoveryKey,
}

struct SkippedRetentionDescriptor {
    path: PathBuf,
    bytes: u64,
    key: RecoveryKey,
}

enum DecodedRecord {
    Unreadable { path: PathBuf },
    Malformed { path: PathBuf },
    Expired { path: PathBuf },
    Stored(Box<StoredRecord>),
}

enum CancellableScan {
    Completed(Box<ScanState>),
    Cancelled,
}

impl ScanState {
    fn apply_pending_cleanup(&mut self, cleanup: PendingCleanup) -> Vec<RecoveryIssue> {
        for artifact in cleanup.quota_artifacts {
            let Some(bytes) = artifact.bytes else {
                self.has_metadata_unknown = true;
                continue;
            };
            if self
                .known_record_sizes
                .insert(artifact.path, bytes)
                .is_none()
            {
                self.known_record_count += 1;
                self.known_bytes = self.known_bytes.saturating_add(bytes);
            }
        }
        cleanup.issues
    }

    fn forget_paths(&mut self, paths: &[PathBuf]) {
        for path in paths {
            if let Some(bytes) = self.known_record_sizes.remove(path) {
                self.known_record_count = self.known_record_count.saturating_sub(1);
                self.known_bytes = self.known_bytes.saturating_sub(bytes);
            }
        }
    }

    fn forget_paths_and_records(&mut self, paths: &[PathBuf]) {
        self.forget_paths(paths);
        self.records
            .retain(|record| !paths.iter().any(|path| path == &record.path));
        self.skipped_replacements
            .retain(|record| !paths.iter().any(|path| path == &record.path));
        self.expired_paths
            .retain(|record_path| !paths.iter().any(|path| path == record_path));
        self.invalid_paths
            .retain(|record_path| !paths.iter().any(|path| path == record_path));
    }

    fn insert_checkpoint(&mut self, record: StoredRecord) {
        let path = record.path.clone();
        self.forget_paths_and_records(std::slice::from_ref(&path));
        self.known_record_count += 1;
        self.known_bytes = self.known_bytes.saturating_add(record.bytes);
        self.known_record_sizes.insert(path, record.bytes);
        self.records.push(record);
        debug_assert!(self.skipped_replacements.iter().all(|record| {
            record.key.is_valid()
                && self.known_record_sizes.get(&record.path).copied() == Some(record.bytes)
        }));
    }
}

struct PrunedRetention {
    maintenance: RecoveryMaintenance,
    scan: ScanState,
    transaction_cleanup_pending: bool,
}

enum CancellablePrunedRetention {
    Completed(Box<PrunedRetention>),
    Cancelled,
}

enum CheckpointWriteResult {
    Written,
    Superseded,
    Deferred,
}

struct CheckpointWriteContext<'a> {
    active_keys: &'a HashSet<RecoveryKey>,
    now: SystemTime,
    state: &'a mut MutationState,
    scan: &'a mut ScanState,
    maintenance: &'a mut RecoveryMaintenance,
    transaction_cleanup_pending: &'a mut bool,
    token: Option<&'a RecoveryToken>,
    cancelled: &'a AtomicBool,
}

struct CheckpointTransactionPlan<'a> {
    target_path: &'a Path,
    ciphertext: &'a [u8],
    paths_to_stage: &'a [PathBuf],
    eviction_keys: &'a [RecoveryKey],
}

enum CheckpointWriteError {
    Certain(RecoveryError),
    Uncertain(RecoveryError),
}

impl CheckpointWriteError {
    fn into_error(self) -> RecoveryError {
        match self {
            Self::Certain(error) | Self::Uncertain(error) => error,
        }
    }
}

impl From<RecoveryError> for CheckpointWriteError {
    fn from(error: RecoveryError) -> Self {
        Self::Certain(error)
    }
}

struct StoredRecord {
    path: PathBuf,
    bytes: u64,
    key: RecoveryKey,
    checkpointed_at: SystemTime,
    // Retention only needs the descriptor. Recovery scans retain the payload
    // after validating it so callers can restore exact user text and metadata.
    recovered: Option<RecoveredRecord>,
}

/// Fault injection for the recovery tests.
///
/// Only a child module may name the store's private fields, and the whole
/// surface is compiled only for `cfg(test)`; a production build has neither
/// the failure points nor the branches that consult them.
#[cfg(test)]
mod faults {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[derive(Default)]
    pub(super) struct TestFailurePoints {
        pub(super) persist: AtomicBool,
        pub(super) retirement_marker_sync: AtomicBool,
        pub(super) rename: AtomicBool,
        pub(super) delete: AtomicBool,
        pub(super) presence: Mutex<Option<PathBuf>>,
        pub(super) retention_scans: AtomicUsize,
        pub(super) after_checkpoint_prepare: Mutex<Option<TestPause>>,
        pub(super) after_checkpoint_final_check: Mutex<Option<TestPause>>,
        pub(super) after_retirement_marker: Mutex<Option<TestPause>>,
        pub(super) before_transaction_journal: Mutex<Option<TestPause>>,
        pub(super) after_transaction_journal: Mutex<Option<TestPause>>,
        pub(super) after_eviction_reservation: Mutex<Option<TestPause>>,
    }

    pub(super) struct TestPause {
        pub(super) started: std::sync::mpsc::Sender<()>,
        pub(super) release: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl RecoveryStore {
        pub(super) fn atomic_write(
            &self,
            path: &Path,
            ciphertext: &[u8],
        ) -> Result<(), RecoveryError> {
            let temp = self.prepare_atomic_write(path, ciphertext)?;
            self.persist_prepared_write(temp, path)
        }

        pub(super) fn fail_next_retirement_marker_sync_for_test(&self) {
            self.failures
                .retirement_marker_sync
                .store(true, Ordering::SeqCst);
        }

        pub(super) fn fail_next_persist_for_test(&self) {
            self.failures.persist.store(true, Ordering::SeqCst);
        }

        pub(super) fn fail_next_rename_for_test(&self) {
            self.failures.rename.store(true, Ordering::SeqCst);
        }

        pub(super) fn fail_next_delete_for_test(&self) {
            self.failures.delete.store(true, Ordering::SeqCst);
        }

        pub(super) fn fail_next_presence_for_test(&self, path: PathBuf) {
            *self.failures.presence.lock().unwrap() = Some(path);
        }

        pub(super) fn pause_after_checkpoint_prepare_for_test(
            &self,
        ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
            self.install_test_pause(&self.failures.after_checkpoint_prepare)
        }

        pub(super) fn pause_after_checkpoint_final_check_for_test(
            &self,
        ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
            self.install_test_pause(&self.failures.after_checkpoint_final_check)
        }

        pub(super) fn pause_after_retirement_marker_for_test(
            &self,
        ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
            self.install_test_pause(&self.failures.after_retirement_marker)
        }

        pub(super) fn pause_before_transaction_journal_for_test(
            &self,
        ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
            self.install_test_pause(&self.failures.before_transaction_journal)
        }

        pub(super) fn pause_after_transaction_journal_for_test(
            &self,
        ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
            self.install_test_pause(&self.failures.after_transaction_journal)
        }

        pub(super) fn pause_after_eviction_reservation_for_test(
            &self,
        ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
            self.install_test_pause(&self.failures.after_eviction_reservation)
        }

        pub(super) fn install_test_pause(
            &self,
            slot: &Mutex<Option<TestPause>>,
        ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
            let (started_sender, started_receiver) = std::sync::mpsc::channel();
            let (release_sender, release_receiver) = std::sync::mpsc::channel();
            let mut slot = slot.lock().unwrap();
            assert!(slot.is_none(), "a recovery test pause is already installed");
            *slot = Some(TestPause {
                started: started_sender,
                release: Mutex::new(release_receiver),
            });
            (started_receiver, release_sender)
        }

        pub(super) fn pause_checkpoint_write_for_test(&self, slot: &Mutex<Option<TestPause>>) {
            let slot = slot.lock().unwrap();
            let Some(pause) = slot.as_ref() else {
                return;
            };
            pause.started.send(()).unwrap();
            pause.release.lock().unwrap().recv().unwrap();
        }

        pub(super) fn pause_once_for_test(&self, slot: &Mutex<Option<TestPause>>) {
            let Some(pause) = slot.lock().unwrap().take() else {
                return;
            };
            pause.started.send(()).unwrap();
            pause.release.lock().unwrap().recv().unwrap();
        }

        pub(super) fn retention_scan_count_for_test(&self) -> usize {
            self.failures.retention_scans.load(Ordering::SeqCst)
        }

        pub(super) fn retirement_marker_path_for_key(&self, key: &RecoveryKey) -> PathBuf {
            self.retirement_marker_path(std::slice::from_ref(key))
        }
    }
}

#[cfg(test)]
mod tests;
