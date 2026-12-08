//! Two-phase recovery record retirement, durable retirement markers, and cleanup.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RetirementState {
    Persisting(u64),
    Pending(u64),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RetirementMarker {
    pub(super) version: u8,
    pub(super) keys: Vec<String>,
}

pub(super) struct ReconciledRetirements {
    pub(super) issues: Vec<RecoveryIssue>,
    pub(super) marked_keys: HashSet<RecoveryKey>,
}

impl RecoveryStore {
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

    pub(super) fn cleanup_retired_locked(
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

    pub(super) fn reconcile_retirement_markers_locked(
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

    pub(super) fn retirement_marker_path(&self, keys: &[RecoveryKey]) -> PathBuf {
        let mut hasher = Sha256::new();
        hasher.update(b"markturbo-recovery-retirement-marker-v1\0");
        for key in keys {
            hasher.update(key.as_str().as_bytes());
            hasher.update([0]);
        }
        self.root
            .join(format!("{RETIREMENT_MARKER_PREFIX}{:x}", hasher.finalize()))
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
}

pub(super) fn is_retired_path(path: &Path) -> bool {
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
