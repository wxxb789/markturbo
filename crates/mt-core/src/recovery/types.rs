//! Public recovery types, opaque keys, errors, and platform protection adapters.

use std::{
    fmt, io,
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

use crate::document::io::{FileStamp, LoadedFile, Newline, SourceIdentity};
use crate::model::RevisionRequestBinding;
use crate::review::provider::RevisionAnswers;

use super::NEXT_MEMORY_RECOVERY_KEY;
use super::waves::record_key_from_path;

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
pub struct RecoveryKey(pub(super) String);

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

    pub(super) fn is_valid(&self) -> bool {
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
    pub(super) key: RecoveryKey,
    pub(super) generation: u64,
}

/// A one-shot capability to finish retiring a recovery record.
///
/// `begin_retirement` invalidates checkpoint tokens synchronously, then the
/// caller may complete the filesystem work without holding the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRetirement {
    pub(super) batch: RecoveryRetirementBatch,
}

/// A one-shot capability to finish an atomic group of recovery retirements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRetirementBatch {
    pub(super) keys: Vec<RecoveryKey>,
    pub(super) id: u64,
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

/// Per-attempt outcome from [`super::RecoveryStore::checkpoint_batch_if_current_cancellable`].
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
