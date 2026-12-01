//! Checkpoint batch bookkeeping and the bounded parallel preparation waves.
//!
//! These helpers carry the batch outcomes and the worker/byte partitioning for
//! one retention scan. The store owns the scan and the transaction; this module
//! owns how preparation work is split and joined.

use super::*;

pub(super) fn checkpoint_batch_failure_for_cancellable_attempts(
    attempts: &[CancellableRecoveryCheckpointAttempt<'_>],
    error: RecoveryError,
) -> CheckpointBatchReceipt {
    let mut error = Some(error);
    let outcomes = attempts
        .iter()
        .map(|attempt| {
            if recovery_cancelled(attempt.cancelled) {
                CheckpointBatchOutcome::Superseded
            } else if let Some(error) = error.take() {
                CheckpointBatchOutcome::Failed(error)
            } else {
                CheckpointBatchOutcome::Deferred
            }
        })
        .collect();
    CheckpointBatchReceipt {
        outcomes,
        maintenance: RecoveryMaintenance::default(),
    }
}

pub(super) fn checkpoint_batch_superseded(attempt_count: usize) -> CheckpointBatchReceipt {
    CheckpointBatchReceipt {
        outcomes: (0..attempt_count)
            .map(|_| CheckpointBatchOutcome::Superseded)
            .collect(),
        maintenance: RecoveryMaintenance::default(),
    }
}

pub(super) fn checkpoint_batch_supersede_pending(outcomes: &mut [Option<CheckpointBatchOutcome>]) {
    for outcome in outcomes {
        if outcome.is_none() {
            *outcome = Some(CheckpointBatchOutcome::Superseded);
        }
    }
}

pub(super) fn checkpoint_batch_defer_pending(
    outcomes: &mut [Option<CheckpointBatchOutcome>],
    current: &[CurrentRecoveryCheckpointAttempt<'_>],
) {
    for attempt in current {
        if outcomes[attempt.index].is_none() {
            outcomes[attempt.index] = Some(if recovery_cancelled(attempt.cancelled) {
                CheckpointBatchOutcome::Superseded
            } else {
                CheckpointBatchOutcome::Deferred
            });
        }
    }
}

pub(super) fn checkpoint_batch_fail_pending(
    outcomes: &mut [Option<CheckpointBatchOutcome>],
    current: &[CurrentRecoveryCheckpointAttempt<'_>],
    error: RecoveryError,
) {
    let mut error = Some(error);
    for attempt in current {
        if outcomes[attempt.index].is_none() {
            outcomes[attempt.index] = Some(if recovery_cancelled(attempt.cancelled) {
                CheckpointBatchOutcome::Superseded
            } else if let Some(error) = error.take() {
                CheckpointBatchOutcome::Failed(error)
            } else {
                CheckpointBatchOutcome::Deferred
            });
        }
    }
}

pub(super) fn checkpoint_batch_receipt(
    outcomes: Vec<Option<CheckpointBatchOutcome>>,
    maintenance: RecoveryMaintenance,
) -> CheckpointBatchReceipt {
    CheckpointBatchReceipt {
        outcomes: outcomes
            .into_iter()
            .map(|outcome| outcome.expect("every batch attempt must have an outcome"))
            .collect(),
        maintenance,
    }
}

pub(super) fn recovery_cancelled(cancelled: &AtomicBool) -> bool {
    cancelled.load(Ordering::Acquire)
}

pub(super) fn current_attempts_cancelled(current: &[CurrentRecoveryCheckpointAttempt<'_>]) -> bool {
    current
        .iter()
        .all(|attempt| recovery_cancelled(attempt.cancelled))
}

pub(super) fn join_recovery_worker<R>(worker: std::thread::ScopedJoinHandle<'_, R>) -> R {
    match worker.join() {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

pub(super) fn recovery_worker_limit() -> usize {
    std::thread::available_parallelism()
        .map(|available| recovery_worker_limit_for(available.get()))
        .unwrap_or(1)
}

pub(super) fn recovery_worker_limit_for(available_parallelism: usize) -> usize {
    available_parallelism.clamp(1, MAX_PARALLEL_RECOVERY_WORKERS)
}

pub(super) fn recovery_wave_ranges(
    input_bytes: &[u64],
    max_total_bytes: u64,
) -> Vec<std::ops::Range<usize>> {
    recovery_wave_ranges_with_worker_limit(input_bytes, max_total_bytes, recovery_worker_limit())
}

pub(super) fn recovery_wave_ranges_with_worker_limit(
    input_bytes: &[u64],
    max_total_bytes: u64,
    worker_limit: usize,
) -> Vec<std::ops::Range<usize>> {
    let worker_limit = worker_limit.max(1);
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut total_bytes: u64 = 0;

    for (index, bytes) in input_bytes.iter().copied().enumerate() {
        let worker_limit_reached = index - start == worker_limit;
        let byte_limit_reached = total_bytes.saturating_add(bytes) > max_total_bytes;
        if index > start && (worker_limit_reached || byte_limit_reached) {
            ranges.push(start..index);
            start = index;
            total_bytes = 0;
        }
        total_bytes = total_bytes.saturating_add(bytes);
    }
    if start < input_bytes.len() {
        ranges.push(start..input_bytes.len());
    }
    ranges
}

/// Estimate one preparation wave from the exact serialized recovery envelope.
///
/// The old estimate counted selected source fields and could undercount a
/// revision envelope (JSON field names, escaped answers, and the complete
/// binding were all omitted).  Serialization is deliberately repeated here
/// before the parallel protection work so the wave bound follows the bytes
/// that will actually cross the encryption boundary.  The fixed allowance is
/// for protector framing and per-item worker bookkeeping; a serialization
/// failure is treated as an unbounded item and therefore gets its own wave.
pub(super) fn checkpoint_wave_input_bytes(
    checkpoint: &RecoveryCheckpoint,
    checkpointed_at: SystemTime,
) -> u64 {
    let envelope_bytes = DiskRecord::from_checkpoint(checkpoint, checkpointed_at)
        .ok()
        .and_then(|record| serde_json::to_vec(&record).ok())
        .and_then(|bytes| u64::try_from(bytes.len()).ok())
        .unwrap_or(u64::MAX);
    envelope_bytes.saturating_add(CHECKPOINT_WAVE_PROTECTION_OVERHEAD_BYTES)
}

pub(super) fn run_recovery_wave<T, R>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R>
where
    T: Sync,
    R: Send,
{
    std::thread::scope(|scope| {
        let work = &work;
        let workers: Vec<_> = items
            .iter()
            .map(|item| scope.spawn(move || work(item)))
            .collect();
        workers.into_iter().map(join_recovery_worker).collect()
    })
}

pub(super) fn oldest_inactive_index(
    records: &[&StoredRecord],
    active_keys: &HashSet<RecoveryKey>,
) -> Option<usize> {
    records
        .iter()
        .enumerate()
        .filter(|(_, record)| !active_keys.contains(&record.key))
        .min_by_key(|(_, record)| (record.checkpointed_at, &record.key))
        .map(|(index, _)| index)
}

pub(super) fn record_key_from_path(path: &Path) -> Option<RecoveryKey> {
    let name = path.file_name()?.to_str()?;
    let (key, extension) = name.rsplit_once('.')?;
    (extension == RECORD_EXTENSION)
        .then_some(RecoveryKey(key.to_owned()))
        .filter(RecoveryKey::is_valid)
}

pub(super) fn is_expired(checkpointed_at: SystemTime, now: SystemTime, max_age: Duration) -> bool {
    now.duration_since(checkpointed_at)
        .is_ok_and(|age| age >= max_age)
}

/// Owns one checkpoint batch's background wave-preparation producer.
///
/// Every exit of a batch — the early cancellation and failure returns and the
/// normal end — must release the bounded channel before joining the scoped
/// worker: a producer blocked on `send` wakes only when the receiver drops,
/// and joining first would deadlock. Keeping the two steps in one owner makes
/// every exit path release-and-join in the same order.
pub(super) struct BatchWaveProducer<'scope, T> {
    receiver: Option<std::sync::mpsc::Receiver<Vec<T>>>,
    producer: Option<std::thread::ScopedJoinHandle<'scope, ()>>,
}

impl<'scope, T> BatchWaveProducer<'scope, T> {
    pub(super) fn new(
        producer: std::thread::ScopedJoinHandle<'scope, ()>,
        receiver: std::sync::mpsc::Receiver<Vec<T>>,
    ) -> Self {
        Self {
            receiver: Some(receiver),
            producer: Some(producer),
        }
    }

    /// The next fully prepared wave. A stopped producer closes the channel,
    /// which surfaces the same `RecvError` the raw receiver produced.
    pub(super) fn next_wave(&self) -> Result<Vec<T>, std::sync::mpsc::RecvError> {
        match self.receiver.as_ref() {
            Some(receiver) => receiver.recv(),
            None => Err(std::sync::mpsc::RecvError),
        }
    }

    /// Release the channel, then join the producer.
    pub(super) fn stop(&mut self) {
        self.receiver = None;
        if let Some(producer) = self.producer.take() {
            join_recovery_worker(producer);
        }
    }

    fn stop_from_drop(&mut self) {
        self.receiver = None;
        if let Some(producer) = self.producer.take() {
            // A drop that runs during another unwind must not resume the
            // producer's panic: a second panic aborts the process and hides
            // the first one. Explicit stop() still propagates.
            let _ = producer.join();
        }
    }
}

impl<T> Drop for BatchWaveProducer<'_, T> {
    fn drop(&mut self) {
        self.stop_from_drop();
    }
}
