//! Single and batched checkpoint write execution, quota eviction planning, and atomic writes.

use super::*;

pub(super) struct CurrentRecoveryCheckpointAttempt<'a> {
    pub(super) index: usize,
    pub(super) checkpoint: &'a RecoveryCheckpoint,
    pub(super) token: &'a RecoveryToken,
    pub(super) cancelled: &'a AtomicBool,
}

pub(super) enum CheckpointWriteResult {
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

impl RecoveryStore {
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

    pub(super) fn checkpoint_at(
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
}
