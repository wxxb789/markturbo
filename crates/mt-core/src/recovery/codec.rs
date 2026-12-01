//! On-disk recovery formats: the encrypted record payload and the transaction
//! journal.
//!
//! Every field here is a persisted representation. `DiskRecord` is the exact
//! versioned envelope written under one recovery key, and `RecoveryTransaction`
//! is the journal that linearizes an eviction or replacement.

use super::*;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecoveryTransaction {
    pub(super) version: u8,
    pub(super) target_name: String,
    pub(super) new_staged_name: String,
    pub(super) staged: Vec<RecoveryTransactionEntry>,
}

impl RecoveryTransaction {
    pub(super) fn validate(&self) -> Result<(), RecoveryError> {
        if self.version != TRANSACTION_VERSION
            || !is_record_filename(&self.target_name)
            || !is_transaction_artifact_name(&self.new_staged_name, "new")
            || self.staged.is_empty()
        {
            return Err(RecoveryError::Unavailable(
                "recovery transaction journal is unsupported",
            ));
        }
        let mut original_names = HashSet::new();
        let mut staged_names = HashSet::new();
        for entry in &self.staged {
            if !is_record_filename(&entry.original_name)
                || !is_transaction_artifact_name(&entry.staged_name, "stage")
                || !original_names.insert(&entry.original_name)
                || !staged_names.insert(&entry.staged_name)
            {
                return Err(RecoveryError::Unavailable(
                    "recovery transaction journal is unsupported",
                ));
            }
        }
        if staged_names.contains(&self.new_staged_name) {
            return Err(RecoveryError::Unavailable(
                "recovery transaction journal is unsupported",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecoveryTransactionEntry {
    pub(super) original_name: String,
    pub(super) staged_name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DiskRecord {
    pub(super) version: u8,
    pub(super) key: String,
    pub(super) checkpointed_at: DiskTimestamp,
    pub(super) text: String,
    pub(super) metadata: DiskMetadata,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) revision: Option<DiskRevisionRecovery>,
}

impl fmt::Debug for DiskRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DiskRecord")
            .field("version", &self.version)
            .field("key", &self.key)
            .field("checkpointed_at", &self.checkpointed_at)
            .field("text_bytes", &self.text.len())
            .field("metadata", &self.metadata)
            .field("revision", &self.revision)
            .finish()
    }
}

impl DiskRecord {
    pub(super) fn from_checkpoint(
        checkpoint: &RecoveryCheckpoint,
        checkpointed_at: SystemTime,
    ) -> Result<Self, RecoveryError> {
        let revision = checkpoint
            .revision
            .as_ref()
            .map(DiskRevisionRecovery::from_revision);
        Ok(Self {
            version: if revision.is_some() {
                RECORD_VERSION_WITH_REVISION
            } else {
                RECORD_VERSION
            },
            key: checkpoint.key.0.clone(),
            checkpointed_at: DiskTimestamp::from_system_time(checkpointed_at)?,
            text: checkpoint.text.clone(),
            metadata: DiskMetadata::from_metadata(&checkpoint.metadata)?,
            revision,
        })
    }

    pub(super) fn into_record(self) -> Result<RecoveryRecord, RecoveryError> {
        let Self {
            version,
            key: raw_key,
            checkpointed_at,
            text,
            metadata,
            revision,
        } = self;
        let key = RecoveryKey(raw_key);
        let revision = match (version, revision) {
            (RECORD_VERSION, None) => None,
            (RECORD_VERSION, Some(_)) => {
                return Err(RecoveryError::Unavailable("unsupported recovery record"));
            }
            (RECORD_VERSION_WITH_REVISION, Some(revision)) => Some(revision.into_revision()?),
            (RECORD_VERSION_WITH_REVISION, None) => {
                return Err(RecoveryError::Unavailable("unsupported recovery record"));
            }
            _ => {
                return Err(RecoveryError::Unavailable("unsupported recovery record"));
            }
        };
        if !key.is_valid() {
            return Err(RecoveryError::Unavailable("unsupported recovery record"));
        }
        Ok(RecoveryRecord {
            key,
            text,
            metadata: metadata.into_metadata()?,
            checkpointed_at: checkpointed_at.into_system_time()?,
            revision,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DiskRevisionRecovery {
    version: u8,
    binding: DiskRevisionBinding,
    answers: Vec<DiskRevisionAnswer>,
    #[serde(default = "default_true")]
    source_dirty: bool,
}

impl fmt::Debug for DiskRevisionRecovery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DiskRevisionRecovery")
            .field("version", &self.version)
            .field("binding", &self.binding)
            .field("answer_count", &self.answers.len())
            .finish()
    }
}

impl DiskRevisionRecovery {
    fn from_revision(revision: &RevisionRecovery) -> Self {
        Self {
            version: REVISION_ENVELOPE_VERSION,
            binding: DiskRevisionBinding::from_binding(revision.binding()),
            answers: revision
                .answers()
                .as_slice()
                .iter()
                .map(DiskRevisionAnswer::from_answer)
                .collect(),
            source_dirty: revision.source_dirty(),
        }
    }

    fn into_revision(self) -> Result<RevisionRecovery, RecoveryError> {
        if self.version != REVISION_ENVELOPE_VERSION {
            return Err(RecoveryError::Unavailable(
                "unsupported recovery revision envelope",
            ));
        }
        let answers = self
            .answers
            .into_iter()
            .map(DiskRevisionAnswer::into_answer)
            .collect::<Result<Vec<_>, _>>()?;
        let answers = RevisionAnswers::for_recovery(answers).map_err(revision_answer_error)?;
        Ok(RevisionRecovery::new(self.binding.into_binding(), answers)
            .with_source_dirty(self.source_dirty))
    }
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiskRevisionBinding {
    source_sha256: [u8; 32],
    source_revision: u64,
    source_generation: u64,
    artifact_lens_digest: [u8; 32],
    review_context_digest: [u8; 32],
    answers_digest: [u8; 32],
}

impl DiskRevisionBinding {
    /// `source_sha256` is the digest of the complete reviewed outbound source
    /// scope.  For an Agent Skill Revision this is the full normalized package
    /// framing (`ReviewRequest::outbound_bytes()`), never only `SKILL.md`.
    fn from_binding(binding: &RevisionRequestBinding) -> Self {
        Self {
            source_sha256: *binding.source_sha256(),
            source_revision: binding.source_revision(),
            source_generation: binding.source_generation(),
            artifact_lens_digest: *binding.artifact_lens_digest(),
            review_context_digest: *binding.review_context_digest(),
            answers_digest: *binding.answers_digest(),
        }
    }

    fn into_binding(self) -> RevisionRequestBinding {
        RevisionRequestBinding::new(
            self.source_sha256,
            self.source_revision,
            self.source_generation,
            self.artifact_lens_digest,
            self.review_context_digest,
            self.answers_digest,
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DiskRevisionAnswer {
    pub(super) state: DiskRevisionAnswerState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) answer: Option<String>,
}

impl fmt::Debug for DiskRevisionAnswer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DiskRevisionAnswer")
            .field("state", &self.state)
            .field("answer_present", &self.answer.is_some())
            .finish()
    }
}

impl DiskRevisionAnswer {
    fn from_answer(answer: &RevisionAnswer) -> Self {
        match answer {
            RevisionAnswer::Unanswered => Self {
                state: DiskRevisionAnswerState::Unanswered,
                answer: None,
            },
            RevisionAnswer::IntentionallyUnspecified => Self {
                state: DiskRevisionAnswerState::IntentionallyUnspecified,
                answer: None,
            },
            RevisionAnswer::Answered(value) => Self {
                state: DiskRevisionAnswerState::Answered,
                answer: Some(value.clone()),
            },
        }
    }

    pub(super) fn into_answer(self) -> Result<RevisionAnswer, RecoveryError> {
        match (self.state, self.answer) {
            (DiskRevisionAnswerState::Unanswered, None) => Ok(RevisionAnswer::Unanswered),
            (DiskRevisionAnswerState::IntentionallyUnspecified, None) => {
                Ok(RevisionAnswer::IntentionallyUnspecified)
            }
            (DiskRevisionAnswerState::Answered, Some(value)) => Ok(RevisionAnswer::Answered(value)),
            _ => Err(RecoveryError::Unavailable(
                "invalid recovery revision answer",
            )),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DiskRevisionAnswerState {
    Unanswered,
    IntentionallyUnspecified,
    Answered,
}

fn revision_answer_error(error: RevisionAnswerError) -> RecoveryError {
    match error {
        RevisionAnswerError::TooManyAnswers
        | RevisionAnswerError::EmptyAnswer
        | RevisionAnswerError::AnswerTooLarge
        | RevisionAnswerError::QuestionCountMismatch { .. } => {
            RecoveryError::Unavailable("invalid recovery revision answers")
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DiskMetadata {
    source_path: Option<PathBuf>,
    encoding_name: String,
    had_bom: bool,
    newline: DiskNewline,
    original_stamp: DiskFileStamp,
    source_identity: DiskSourceIdentity,
    decode_had_errors: bool,
}

impl DiskMetadata {
    fn from_metadata(metadata: &RecoveryMetadata) -> Result<Self, RecoveryError> {
        Ok(Self {
            source_path: metadata.source_path.clone(),
            encoding_name: metadata.encoding_name.clone(),
            had_bom: metadata.had_bom,
            newline: metadata.newline.into(),
            original_stamp: DiskFileStamp::from_stamp(&metadata.original_stamp)?,
            source_identity: metadata.source_identity.clone().into(),
            decode_had_errors: metadata.decode_had_errors,
        })
    }

    fn into_metadata(self) -> Result<RecoveryMetadata, RecoveryError> {
        Ok(RecoveryMetadata {
            source_path: self.source_path,
            encoding_name: self.encoding_name,
            had_bom: self.had_bom,
            newline: self.newline.into(),
            original_stamp: self.original_stamp.into_stamp()?,
            source_identity: self.source_identity.into(),
            decode_had_errors: self.decode_had_errors,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum DiskNewline {
    Lf,
    Crlf,
}

impl From<Newline> for DiskNewline {
    fn from(value: Newline) -> Self {
        match value {
            Newline::Lf => Self::Lf,
            Newline::Crlf => Self::Crlf,
        }
    }
}

impl From<DiskNewline> for Newline {
    fn from(value: DiskNewline) -> Self {
        match value {
            DiskNewline::Lf => Self::Lf,
            DiskNewline::Crlf => Self::Crlf,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DiskFileStamp {
    modified: Option<DiskTimestamp>,
    len: u64,
    digest: [u8; 32],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    object_id: Option<FileObjectId>,
}

impl DiskFileStamp {
    pub(super) fn from_stamp(stamp: &FileStamp) -> Result<Self, RecoveryError> {
        Ok(Self {
            modified: stamp
                .modified
                .map(DiskTimestamp::from_system_time)
                .transpose()?,
            len: stamp.len,
            digest: stamp.digest,
            object_id: stamp.object_id,
        })
    }

    pub(super) fn into_stamp(self) -> Result<FileStamp, RecoveryError> {
        Ok(FileStamp {
            modified: self
                .modified
                .map(DiskTimestamp::into_system_time)
                .transpose()?,
            len: self.len,
            digest: self.digest,
            object_id: self.object_id,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum DiskSourceIdentity {
    Regular,
    SymbolicLink {
        link_target: PathBuf,
        resolved_target: PathBuf,
    },
}

impl From<SourceIdentity> for DiskSourceIdentity {
    fn from(value: SourceIdentity) -> Self {
        match value {
            SourceIdentity::Regular => Self::Regular,
            SourceIdentity::SymbolicLink {
                link_target,
                resolved_target,
            } => Self::SymbolicLink {
                link_target,
                resolved_target,
            },
        }
    }
}

impl From<DiskSourceIdentity> for SourceIdentity {
    fn from(value: DiskSourceIdentity) -> Self {
        match value {
            DiskSourceIdentity::Regular => Self::Regular,
            DiskSourceIdentity::SymbolicLink {
                link_target,
                resolved_target,
            } => Self::SymbolicLink {
                link_target,
                resolved_target,
            },
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DiskTimestamp {
    seconds: i64,
    nanos: u32,
}

impl DiskTimestamp {
    fn from_system_time(time: SystemTime) -> Result<Self, RecoveryError> {
        match time.duration_since(UNIX_EPOCH) {
            Ok(duration) => Ok(Self {
                seconds: i64::try_from(duration.as_secs())
                    .map_err(|_| RecoveryError::InvalidTimestamp)?,
                nanos: duration.subsec_nanos(),
            }),
            Err(error) => {
                let duration = error.duration();
                let seconds = i64::try_from(duration.as_secs())
                    .map_err(|_| RecoveryError::InvalidTimestamp)?;
                if duration.subsec_nanos() == 0 {
                    Ok(Self {
                        seconds: -seconds,
                        nanos: 0,
                    })
                } else {
                    Ok(Self {
                        seconds: -seconds
                            .checked_add(1)
                            .ok_or(RecoveryError::InvalidTimestamp)?,
                        nanos: 1_000_000_000 - duration.subsec_nanos(),
                    })
                }
            }
        }
    }

    fn into_system_time(self) -> Result<SystemTime, RecoveryError> {
        if self.nanos >= 1_000_000_000 {
            return Err(RecoveryError::InvalidTimestamp);
        }
        if self.seconds >= 0 {
            return UNIX_EPOCH
                .checked_add(Duration::new(self.seconds as u64, self.nanos))
                .ok_or(RecoveryError::InvalidTimestamp);
        }
        let seconds = self
            .seconds
            .checked_neg()
            .ok_or(RecoveryError::InvalidTimestamp)? as u64;
        let duration = if self.nanos == 0 {
            Duration::new(seconds, 0)
        } else {
            Duration::new(
                seconds
                    .checked_sub(1)
                    .ok_or(RecoveryError::InvalidTimestamp)?,
                1_000_000_000 - self.nanos,
            )
        };
        UNIX_EPOCH
            .checked_sub(duration)
            .ok_or(RecoveryError::InvalidTimestamp)
    }
}
