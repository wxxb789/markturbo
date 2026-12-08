//! Eviction transaction journal commit, rollback, reconciliation, and artifact cleanup.

use super::*;

#[derive(Default)]
pub(super) struct PendingCleanup {
    pub(super) issues: Vec<RecoveryIssue>,
    pub(super) quota_artifacts: Vec<PendingCleanupArtifact>,
    pub(super) blocks_mutation: bool,
}

pub(super) struct PendingCleanupArtifact {
    pub(super) path: PathBuf,
    pub(super) bytes: Option<u64>,
}

impl PendingCleanup {
    pub(super) fn extend(&mut self, other: Self) {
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

    pub(super) fn reserve_quota(&mut self, path: &Path) {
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

pub(super) struct CheckpointTransactionPlan<'a> {
    pub(super) target_path: &'a Path,
    pub(super) ciphertext: &'a [u8],
    pub(super) paths_to_stage: &'a [PathBuf],
    pub(super) eviction_keys: &'a [RecoveryKey],
}

enum TransactionDisposition {
    Commit { inferred: bool },
    Rollback,
}

impl RecoveryStore {
    pub(super) fn commit_checkpoint_transaction_cancellable(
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

    pub(super) fn reconcile_transaction_locked(&self) -> Result<PendingCleanup, RecoveryError> {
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

    pub(super) fn cleanup_protocol_path(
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
    pub(super) fn write_transaction_journal(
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

    pub(super) fn write_transaction_commit_marker(&self) -> Result<(), RecoveryError> {
        let temp = self.prepare_atomic_write(&self.transaction_commit_path(), b"committed")?;
        self.persist_prepared_write(temp, &self.transaction_commit_path())
    }
}

pub(super) fn recovery_filename(path: &Path) -> Result<String, RecoveryError> {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty() && !name.contains(['/', '\\']))
        .map(str::to_owned)
        .ok_or(RecoveryError::Unavailable(
            "recovery transaction filename is invalid",
        ))
}

pub(super) fn is_transaction_artifact_name(name: &str, role: &str) -> bool {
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

pub(super) fn is_record_filename(name: &str) -> bool {
    record_key_from_path(Path::new(name)).is_some()
}
