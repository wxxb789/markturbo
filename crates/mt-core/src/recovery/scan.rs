//! Retention scanning, decoding, expiry/invalid pruning, and quota accounting.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanPurpose {
    Recovery,
    Retention,
}

#[derive(Default)]
pub(super) struct ScanState {
    pub(super) records: Vec<StoredRecord>,
    pub(super) marked_keys: HashSet<RecoveryKey>,
    // A current batch can replace these canonical records atomically, so it
    // accounts for their quota without decrypting stale ciphertext first.
    // They are deliberately non-evictable until the batch either replaces
    // them or falls back to a full validation scan.
    pub(super) skipped_replacements: Vec<SkippedRetentionDescriptor>,
    expired_paths: Vec<PathBuf>,
    invalid_paths: Vec<PathBuf>,
    // Every regular record and undeleted data artifact with readable metadata
    // reserves quota. This prevents failed cleanup or unreadable records from
    // making capacity appear free.
    pub(super) known_record_count: usize,
    pub(super) known_bytes: u64,
    pub(super) known_record_sizes: HashMap<PathBuf, u64>,
    // An entry whose metadata cannot be read has an unknown size, so proceeding
    // would risk crossing the on-disk quota.
    pub(super) has_metadata_unknown: bool,
    pub(super) issues: Vec<RecoveryIssue>,
}

struct RecordCandidate {
    path: PathBuf,
    bytes: u64,
    filename_key: RecoveryKey,
}

pub(super) struct SkippedRetentionDescriptor {
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    pub(super) key: RecoveryKey,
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

pub(super) struct PrunedRetention {
    pub(super) maintenance: RecoveryMaintenance,
    pub(super) scan: ScanState,
    pub(super) transaction_cleanup_pending: bool,
}

pub(super) enum CancellablePrunedRetention {
    Completed(Box<PrunedRetention>),
    Cancelled,
}

pub(super) struct StoredRecord {
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    pub(super) key: RecoveryKey,
    pub(super) checkpointed_at: SystemTime,
    // Retention only needs the descriptor. Recovery scans retain the payload
    // after validating it so callers can restore exact user text and metadata.
    pub(super) recovered: Option<RecoveredRecord>,
}

impl ScanState {
    pub(super) fn apply_pending_cleanup(&mut self, cleanup: PendingCleanup) -> Vec<RecoveryIssue> {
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

    pub(super) fn forget_paths_and_records(&mut self, paths: &[PathBuf]) {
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

    pub(super) fn insert_checkpoint(&mut self, record: StoredRecord) {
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

impl RecoveryStore {
    pub(super) fn prune_locked(&self, now: SystemTime) -> Result<PrunedRetention, RecoveryError> {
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

    pub(super) fn prune_for_batch_locked_cancellable(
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

    pub(super) fn scan_recovery_locked_excluding_marked(
        &self,
        now: SystemTime,
        marked_keys: &HashSet<RecoveryKey>,
    ) -> Result<ScanState, RecoveryError> {
        self.scan_locked(now, ScanPurpose::Recovery, None, marked_keys)
    }

    #[cfg(test)]
    pub(super) fn scan_retention_locked(
        &self,
        now: SystemTime,
    ) -> Result<ScanState, RecoveryError> {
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
    pub(super) fn scan_retention_locked_excluding(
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
}
