use super::*;

#[test]
fn recovery_wave_partition_caps_workers_and_input_bytes() {
    const MIB: u64 = 1024 * 1024;
    const BYTE_BUDGET: u64 = 128 * MIB;

    assert_eq!(recovery_worker_limit_for(3), 3);
    assert_eq!(recovery_worker_limit_for(16), 4);
    let expected_worker_limit = std::thread::available_parallelism()
        .map(|available| available.get().min(4))
        .unwrap_or(1);
    assert_eq!(recovery_worker_limit(), expected_worker_limit);

    let count_capped = recovery_wave_ranges_with_worker_limit(&[1; 5], BYTE_BUDGET, 4);
    assert_eq!(count_capped, [0..4, 4..5]);

    let byte_capped = recovery_wave_ranges_with_worker_limit(&[32 * MIB; 5], BYTE_BUDGET, 4);
    assert_eq!(byte_capped, [0..4, 4..5]);
    for range in &byte_capped {
        assert!([32 * MIB; 5][range.clone()].iter().sum::<u64>() <= BYTE_BUDGET);
    }

    let oversized = recovery_wave_ranges_with_worker_limit(&[BYTE_BUDGET + 1, 1], BYTE_BUDGET, 4);
    assert_eq!(oversized, [0..1, 1..2]);
}

#[test]
fn recovery_wave_size_uses_the_serialized_revision_envelope() {
    let plain = checkpoint("wave-size-plain", "source\n");
    let revision = revision_checkpoint("wave-size-revision", "source\n");
    let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let disk = DiskRecord::from_checkpoint(&revision, at).unwrap();
    let serialized = serde_json::to_vec(&disk).unwrap();
    let measured = checkpoint_wave_input_bytes(&revision, at);

    assert_eq!(
        measured,
        u64::try_from(serialized.len())
            .unwrap()
            .saturating_add(CHECKPOINT_WAVE_PROTECTION_OVERHEAD_BYTES)
    );
    assert!(
        measured > checkpoint_wave_input_bytes(&plain, at),
        "the revision envelope must account for its binding and answer bytes"
    );

    let first = checkpoint_wave_input_bytes(&plain, at);
    let second = checkpoint_wave_input_bytes(&revision, at);
    let budget = second.saturating_sub(1);
    let ranges = recovery_wave_ranges_with_worker_limit(&[first, second], budget, 4);
    assert_eq!(ranges, [0..1, 1..2]);
}

#[test]
fn batch_parallelizes_small_records_with_an_adaptive_four_worker_cap() {
    let dir = tempfile::tempdir().unwrap();
    let protector = Arc::new(TrackingProtector::default());
    let store = RecoveryStore::new_at(dir.path().join("recovery"), protector.clone()).unwrap();
    let initial: Vec<_> = (0..8)
        .map(|index| checkpoint(&format!("parallel-{index}"), "initial"))
        .collect();
    let initial_tokens: Vec<_> = initial
        .iter()
        .map(|checkpoint| store.current_token(&checkpoint.key))
        .collect();
    let initial_attempts: Vec<_> = initial
        .iter()
        .zip(&initial_tokens)
        .map(|(checkpoint, token)| RecoveryCheckpointAttempt { checkpoint, token })
        .collect();
    let initial_batch = store.checkpoint_batch_if_current(initial_attempts, &HashSet::new());
    assert!(
        initial_batch
            .outcomes
            .iter()
            .all(|outcome| matches!(outcome, CheckpointBatchOutcome::Written))
    );

    protector.reset();
    let updated: Vec<_> = (0..8)
        .map(|index| checkpoint(&format!("parallel-{index}"), "updated"))
        .collect();
    let updated_tokens: Vec<_> = updated
        .iter()
        .map(|checkpoint| store.current_token(&checkpoint.key))
        .collect();
    let updated_attempts: Vec<_> = updated
        .iter()
        .zip(&updated_tokens)
        .map(|(checkpoint, token)| RecoveryCheckpointAttempt { checkpoint, token })
        .collect();
    let batch = store.checkpoint_batch_if_current(updated_attempts, &HashSet::new());
    assert!(
        batch
            .outcomes
            .iter()
            .all(|outcome| matches!(outcome, CheckpointBatchOutcome::Written))
    );
    assert!((1..=4).contains(&protector.protect_peak.load(Ordering::SeqCst)));

    protector.reset();
    let recovered: HashMap<_, _> = store
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|entry| (entry.record.key, entry.record.text))
        .collect();
    assert_eq!(recovered.len(), 8);
    for checkpoint in &updated {
        assert_eq!(recovered.get(&checkpoint.key), Some(&checkpoint.text));
    }
    assert!((1..=4).contains(&protector.unprotect_peak.load(Ordering::SeqCst)));
}

#[test]
fn batch_prepares_current_wave_while_pruning_retained_records() {
    let dir = tempfile::tempdir().unwrap();
    let protector = Arc::new(TrackingProtector::default());
    let store = RecoveryStore::new_at(dir.path().join("recovery"), protector.clone()).unwrap();
    let initial: Vec<_> = (0..8)
        .map(|index| checkpoint(&format!("retained-overlap-{index}"), "initial"))
        .collect();
    let initial_tokens: Vec<_> = initial
        .iter()
        .map(|checkpoint| store.current_token(&checkpoint.key))
        .collect();
    let initial_attempts: Vec<_> = initial
        .iter()
        .zip(&initial_tokens)
        .map(|(checkpoint, token)| RecoveryCheckpointAttempt { checkpoint, token })
        .collect();
    let initial_batch = store.checkpoint_batch_if_current(initial_attempts, &HashSet::new());
    assert!(
        initial_batch
            .outcomes
            .iter()
            .all(|outcome| matches!(outcome, CheckpointBatchOutcome::Written))
    );

    protector.reset();
    let updated: Vec<_> = (0..8)
        .map(|index| checkpoint(&format!("overlap-{index}"), "updated"))
        .collect();
    let updated_tokens: Vec<_> = updated
        .iter()
        .map(|checkpoint| store.current_token(&checkpoint.key))
        .collect();
    let updated_attempts: Vec<_> = updated
        .iter()
        .zip(&updated_tokens)
        .map(|(checkpoint, token)| RecoveryCheckpointAttempt { checkpoint, token })
        .collect();
    let (protect_started, release_protect) = protector.protect_gate.block_next_wave();
    let (unprotect_started, release_unprotect) = protector.unprotect_gate.block_next_wave();
    let batch = std::thread::scope(|scope| {
        let worker =
            scope.spawn(|| store.checkpoint_batch_if_current(updated_attempts, &HashSet::new()));
        let deadline = Instant::now() + TEST_SYNC_DEADLOCK_GUARD;
        let protect_entered = protect_started
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_ok();
        let unprotect_entered = unprotect_started
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_ok();
        let _ = release_protect.send(());
        let _ = release_unprotect.send(());
        let batch = worker.join().unwrap();
        assert!(
            protect_entered,
            "checkpoint preparation did not reach protection while retention was blocked"
        );
        assert!(
            unprotect_entered,
            "retention decoding did not start while checkpoint protection was blocked"
        );
        batch
    });

    assert!(
        batch
            .outcomes
            .iter()
            .all(|outcome| matches!(outcome, CheckpointBatchOutcome::Written))
    );
    assert!(
        protector.stages_overlapped.load(Ordering::SeqCst),
        "checkpoint protection should overlap retention decoding"
    );
    assert!(protector.protect_peak.load(Ordering::SeqCst) <= 4);
    assert!(protector.unprotect_peak.load(Ordering::SeqCst) <= 4);
    assert!(protector.combined_peak.load(Ordering::SeqCst) <= 8);
}

#[test]
fn cancellation_during_protection_stops_after_the_current_wave() {
    let dir = tempfile::tempdir().unwrap();
    let protector = Arc::new(BlockingProtector::default());
    let store = RecoveryStore::new_at(dir.path().join("recovery"), protector.clone()).unwrap();
    let checkpoints: Vec<_> = (0..(recovery_worker_limit() + 1))
        .map(|index| checkpoint(&format!("cancel-protect-{index}"), "pending"))
        .collect();
    let tokens: Vec<_> = checkpoints
        .iter()
        .map(|checkpoint| store.current_token(&checkpoint.key))
        .collect();
    let cancellation = Arc::new(AtomicBool::new(false));
    let (started, release) = protector.protect_gate.block_next_wave();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let attempts = checkpoints.iter().zip(&tokens).map(|(checkpoint, token)| {
                CancellableRecoveryCheckpointAttempt {
                    checkpoint,
                    token,
                    cancelled: cancellation.as_ref(),
                }
            });
            store.checkpoint_batch_if_current_cancellable(attempts, &HashSet::new())
        });
        started.recv().unwrap();
        cancellation.store(true, Ordering::Release);
        release.send(()).unwrap();
        worker.join().unwrap()
    });

    assert!(
        receipt
            .outcomes
            .iter()
            .all(|outcome| matches!(outcome, CheckpointBatchOutcome::Superseded))
    );
    assert!(protector.protect_gate.calls.load(Ordering::Acquire) <= recovery_worker_limit());
    for checkpoint in checkpoints {
        assert!(!store.record_path(&checkpoint.key).exists());
    }
}

#[test]
fn cancelling_one_attempt_during_the_first_wave_keeps_other_batch_work_current() {
    let dir = tempfile::tempdir().unwrap();
    let protector = Arc::new(BlockingProtector::default());
    let store = RecoveryStore::new_at(dir.path().join("recovery"), protector.clone()).unwrap();
    let cancelled = AtomicBool::new(false);
    let still_current = AtomicBool::new(false);
    let cancelled_checkpoint = checkpoint("cancelled-first-wave", "discard this checkpoint");
    let current_checkpoint = checkpoint("current-first-wave", "retain exact 中文 text \u{1f680}");
    let cancelled_token = store.current_token(&cancelled_checkpoint.key);
    let current_token = store.current_token(&current_checkpoint.key);
    let (started, release) = protector.protect_gate.block_next_wave();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            store.checkpoint_batch_if_current_cancellable(
                [
                    CancellableRecoveryCheckpointAttempt {
                        checkpoint: &cancelled_checkpoint,
                        token: &cancelled_token,
                        cancelled: &cancelled,
                    },
                    CancellableRecoveryCheckpointAttempt {
                        checkpoint: &current_checkpoint,
                        token: &current_token,
                        cancelled: &still_current,
                    },
                ],
                &HashSet::new(),
            )
        });
        started.recv().unwrap();
        cancelled.store(true, Ordering::Release);
        release.send(()).unwrap();
        worker.join().unwrap()
    });

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Superseded,
            CheckpointBatchOutcome::Written
        ]
    ));
    assert!(!store.record_path(&cancelled_checkpoint.key).exists());
    let restored = store.recover().unwrap().records;
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].record.key, current_checkpoint.key);
    assert_eq!(restored[0].record.text, current_checkpoint.text);
}

#[test]
fn cancellation_during_retention_decode_stops_after_the_current_wave() {
    let dir = tempfile::tempdir().unwrap();
    let protector = Arc::new(BlockingProtector::default());
    let store = RecoveryStore::new_at(dir.path().join("recovery"), protector.clone()).unwrap();
    let retained: Vec<_> = (0..(recovery_worker_limit() + 1))
        .map(|index| checkpoint(&format!("cancel-retention-{index}"), "retained"))
        .collect();
    for checkpoint in &retained {
        store.checkpoint(checkpoint, &HashSet::new()).unwrap();
    }
    protector.unprotect_gate.reset_calls();

    let incoming = checkpoint("cancel-retention-incoming", "pending");
    let token = store.current_token(&incoming.key);
    let cancellation = Arc::new(AtomicBool::new(false));
    let (started, release) = protector.unprotect_gate.block_next_wave();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            store.checkpoint_batch_if_current_cancellable(
                [CancellableRecoveryCheckpointAttempt {
                    checkpoint: &incoming,
                    token: &token,
                    cancelled: cancellation.as_ref(),
                }],
                &HashSet::new(),
            )
        });
        started.recv().unwrap();
        cancellation.store(true, Ordering::Release);
        release.send(()).unwrap();
        worker.join().unwrap()
    });

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [CheckpointBatchOutcome::Superseded]
    ));
    assert!(protector.unprotect_gate.calls.load(Ordering::Acquire) <= recovery_worker_limit());
    assert!(!store.record_path(&incoming.key).exists());
}

#[test]
fn cancellation_at_the_publish_boundary_drops_the_temp_unless_the_final_check_passed() {
    let (_dir, store) = test_store();
    let cancelled = Arc::new(AtomicBool::new(false));
    let before_checkpoint = checkpoint("cancel-publish-before", "pending");
    let token = store.current_token(&before_checkpoint.key);
    let (prepared, release) = store.pause_after_checkpoint_prepare_for_test();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            store.checkpoint_batch_if_current_cancellable(
                [CancellableRecoveryCheckpointAttempt {
                    checkpoint: &before_checkpoint,
                    token: &token,
                    cancelled: cancelled.as_ref(),
                }],
                &HashSet::new(),
            )
        });
        prepared.recv().unwrap();
        cancelled.store(true, Ordering::Release);
        release.send(()).unwrap();
        worker.join().unwrap()
    });
    assert!(matches!(
        receipt.outcomes.as_slice(),
        [CheckpointBatchOutcome::Superseded]
    ));
    assert!(!store.record_path(&before_checkpoint.key).exists());

    let (_dir, store) = test_store();
    let cancelled = Arc::new(AtomicBool::new(false));
    let after_checkpoint = checkpoint("cancel-publish-after", "published");
    let token = store.current_token(&after_checkpoint.key);
    let (final_check, release) = store.pause_after_checkpoint_final_check_for_test();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            store.checkpoint_batch_if_current_cancellable(
                [CancellableRecoveryCheckpointAttempt {
                    checkpoint: &after_checkpoint,
                    token: &token,
                    cancelled: cancelled.as_ref(),
                }],
                &HashSet::new(),
            )
        });
        final_check.recv().unwrap();
        cancelled.store(true, Ordering::Release);
        release.send(()).unwrap();
        worker.join().unwrap()
    });
    assert!(matches!(
        receipt.outcomes.as_slice(),
        [CheckpointBatchOutcome::Written]
    ));
    assert!(store.record_path(&after_checkpoint.key).exists());
}

#[test]
fn cancelled_replacement_does_not_fall_back_to_full_retention_decode() {
    let dir = tempfile::tempdir().unwrap();
    let protector = Arc::new(BlockingProtector::default());
    let store = RecoveryStore::new_at(dir.path().join("recovery"), protector.clone()).unwrap();
    let initial = checkpoint("cancelled-replacement", "initial");
    store.checkpoint(&initial, &HashSet::new()).unwrap();
    protector.unprotect_gate.reset_calls();

    let replacement = checkpoint("cancelled-replacement", "replacement");
    let token = store.current_token(&replacement.key);
    let cancelled = Arc::new(AtomicBool::new(false));
    let (prepared, release) = store.pause_after_checkpoint_prepare_for_test();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            store.checkpoint_batch_if_current_cancellable(
                [CancellableRecoveryCheckpointAttempt {
                    checkpoint: &replacement,
                    token: &token,
                    cancelled: cancelled.as_ref(),
                }],
                &HashSet::new(),
            )
        });
        prepared.recv().unwrap();
        cancelled.store(true, Ordering::Release);
        release.send(()).unwrap();
        worker.join().unwrap()
    });

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [CheckpointBatchOutcome::Superseded]
    ));
    assert_eq!(protector.unprotect_gate.calls.load(Ordering::Acquire), 0);
    let restored = store.recover().unwrap().records;
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].record.text, initial.text);
}

#[test]
fn partial_cancellation_does_not_trigger_full_retention_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let protector = Arc::new(BlockingProtector::default());
    let store = RecoveryStore::new_at(dir.path().join("recovery"), protector.clone()).unwrap();
    let cancelled_initial = checkpoint("partial-shared", "initial checkpoint");
    let cancelled_initial_token = store.current_token(&cancelled_initial.key);
    store
        .checkpoint_batch_if_current(
            [RecoveryCheckpointAttempt {
                checkpoint: &cancelled_initial,
                token: &cancelled_initial_token,
            }],
            &HashSet::new(),
        )
        .outcomes
        .into_iter()
        .for_each(|outcome| assert!(matches!(outcome, CheckpointBatchOutcome::Written)));
    protector.unprotect_gate.reset_calls();

    let cancelled_replacement = checkpoint("partial-shared", "discard replacement");
    let current_replacement = checkpoint("partial-shared", "keep replacement");
    let cancelled_token = store.current_token(&cancelled_replacement.key);
    let current_token = store.current_token(&current_replacement.key);
    let cancelled = AtomicBool::new(true);
    let still_current = AtomicBool::new(false);
    let receipt = store.checkpoint_batch_if_current_cancellable(
        [
            CancellableRecoveryCheckpointAttempt {
                checkpoint: &cancelled_replacement,
                token: &cancelled_token,
                cancelled: &cancelled,
            },
            CancellableRecoveryCheckpointAttempt {
                checkpoint: &current_replacement,
                token: &current_token,
                cancelled: &still_current,
            },
        ],
        &HashSet::new(),
    );

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Superseded,
            CheckpointBatchOutcome::Written
        ]
    ));
    assert_eq!(protector.unprotect_gate.calls.load(Ordering::Acquire), 0);
    let restored: HashMap<_, _> = store
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|entry| (entry.record.key, entry.record.text))
        .collect();
    assert_eq!(
        restored.get(&current_replacement.key),
        Some(&current_replacement.text)
    );
}

#[test]
fn transaction_journal_is_the_cancellation_linearization_point() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 1,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let retained = checkpoint("journal-retained", "old checkpoint");
    store.checkpoint(&retained, &HashSet::new()).unwrap();
    let incoming = checkpoint("journal-incoming", "new checkpoint");
    let token = store.current_token(&incoming.key);
    let cancelled = AtomicBool::new(false);
    let (journal_written, release) = store.pause_after_transaction_journal_for_test();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            store.checkpoint_batch_if_current_cancellable(
                [CancellableRecoveryCheckpointAttempt {
                    checkpoint: &incoming,
                    token: &token,
                    cancelled: &cancelled,
                }],
                &HashSet::new(),
            )
        });
        journal_written.recv().unwrap();
        cancelled.store(true, Ordering::Release);
        release.send(()).unwrap();
        worker.join().unwrap()
    });

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [CheckpointBatchOutcome::Written]
    ));
    let restored = store.recover().unwrap().records;
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].record.key, incoming.key);
    assert_eq!(restored[0].record.text, incoming.text);
}

#[test]
fn activation_before_eviction_reservation_defers_without_blocking() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 1,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let victim = checkpoint("reservation-victim", "must survive");
    store.checkpoint(&victim, &HashSet::new()).unwrap();
    let incoming = checkpoint("reservation-incoming", "must defer");
    let token = store.current_token(&incoming.key);
    let cancelled = AtomicBool::new(false);
    let (journal_written, release) = store.pause_after_transaction_journal_for_test();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            store.checkpoint_batch_if_current_cancellable(
                [CancellableRecoveryCheckpointAttempt {
                    checkpoint: &incoming,
                    token: &token,
                    cancelled: &cancelled,
                }],
                &HashSet::new(),
            )
        });
        journal_written.recv().unwrap();

        let (activated_sender, activated_receiver) = std::sync::mpsc::channel();
        let store = &store;
        let victim_key = &victim.key;
        scope.spawn(move || {
            activated_sender
                .send(store.activate_and_current_token(victim_key))
                .unwrap();
        });
        activated_receiver
            .recv_timeout(Duration::from_millis(250))
            .expect("activation must not wait for recovery-root I/O");

        release.send(()).unwrap();
        worker.join().unwrap()
    });

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [CheckpointBatchOutcome::Deferred]
    ));
    assert!(!store.transaction_journal_path().exists());
    assert!(!store.transaction_commit_path().exists());
    assert!(!store.record_path(&incoming.key).exists());
    let restored = store.recover().unwrap().records;
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].record.key, victim.key);
    assert_eq!(restored[0].record.text, victim.text);
}

#[test]
fn activation_during_eviction_reservation_is_deferred_until_commit() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 1,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let victim = checkpoint("reserved-victim", "old checkpoint");
    store.checkpoint(&victim, &HashSet::new()).unwrap();
    let incoming = checkpoint("reserved-incoming", "new checkpoint");
    let token = store.current_token(&incoming.key);
    let cancelled = AtomicBool::new(false);
    let (reserved, release) = store.pause_after_eviction_reservation_for_test();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            store.checkpoint_batch_if_current_cancellable(
                [CancellableRecoveryCheckpointAttempt {
                    checkpoint: &incoming,
                    token: &token,
                    cancelled: &cancelled,
                }],
                &HashSet::new(),
            )
        });
        reserved.recv().unwrap();

        let (_, protection_deferred) = store.activate_and_current_token(&victim.key);
        assert!(protection_deferred);

        release.send(()).unwrap();
        worker.join().unwrap()
    });

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [CheckpointBatchOutcome::Written]
    ));
    let (_, protection_deferred) = store.activate_and_current_token(&victim.key);
    assert!(!protection_deferred);
    assert!(!store.transaction_journal_path().exists());
    assert!(!store.transaction_commit_path().exists());
}

#[test]
fn cancellation_before_transaction_journal_does_not_publish() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 1,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let retained = checkpoint("pre-journal-retained", "old checkpoint");
    store.checkpoint(&retained, &HashSet::new()).unwrap();
    let incoming = checkpoint("pre-journal-incoming", "must not publish");
    let token = store.current_token(&incoming.key);
    let cancelled = AtomicBool::new(false);
    let (journal_pending, release) = store.pause_before_transaction_journal_for_test();

    let receipt = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            store.checkpoint_batch_if_current_cancellable(
                [CancellableRecoveryCheckpointAttempt {
                    checkpoint: &incoming,
                    token: &token,
                    cancelled: &cancelled,
                }],
                &HashSet::new(),
            )
        });
        journal_pending.recv().unwrap();
        cancelled.store(true, Ordering::Release);
        release.send(()).unwrap();
        worker.join().unwrap()
    });

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [CheckpointBatchOutcome::Superseded]
    ));
    assert!(!store.transaction_journal_path().exists());
    let restored = store.recover().unwrap().records;
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].record.key, retained.key);
    assert_eq!(restored[0].record.text, retained.text);
}

#[test]
fn successful_same_key_replacements_skip_retention_unprotect_and_restore_exact_text() {
    let dir = tempfile::tempdir().unwrap();
    let protector = Arc::new(TrackingProtector::default());
    let store = RecoveryStore::new_at(dir.path().join("recovery"), protector.clone()).unwrap();
    let initial: Vec<_> = (0..4)
        .map(|index| checkpoint(&format!("replacement-{index}"), "initial"))
        .collect();
    let initial_tokens: Vec<_> = initial
        .iter()
        .map(|checkpoint| store.current_token(&checkpoint.key))
        .collect();
    let initial_attempts: Vec<_> = initial
        .iter()
        .zip(&initial_tokens)
        .map(|(checkpoint, token)| RecoveryCheckpointAttempt { checkpoint, token })
        .collect();
    assert!(
        store
            .checkpoint_batch_if_current(initial_attempts, &HashSet::new())
            .outcomes
            .iter()
            .all(|outcome| matches!(outcome, CheckpointBatchOutcome::Written))
    );

    let updated: Vec<_> = (0..4)
        .map(|index| checkpoint(&format!("replacement-{index}"), &format!("updated-{index}")))
        .collect();
    let updated_tokens: Vec<_> = updated
        .iter()
        .map(|checkpoint| store.current_token(&checkpoint.key))
        .collect();
    let updated_attempts: Vec<_> = updated
        .iter()
        .zip(&updated_tokens)
        .map(|(checkpoint, token)| RecoveryCheckpointAttempt { checkpoint, token })
        .collect();
    protector.reset();
    let receipt = store.checkpoint_batch_if_current(updated_attempts, &HashSet::new());

    assert!(
        receipt
            .outcomes
            .iter()
            .all(|outcome| matches!(outcome, CheckpointBatchOutcome::Written))
    );
    assert_eq!(protector.unprotect_calls.load(Ordering::SeqCst), 0);
    let restored: HashMap<_, _> = store
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|entry| (entry.record.key, entry.record.text))
        .collect();
    for checkpoint in &updated {
        assert_eq!(restored.get(&checkpoint.key), Some(&checkpoint.text));
    }
}

#[test]
fn replacement_scan_tracks_skipped_descriptor_quota() {
    let (_dir, store) = test_store();
    let retained = checkpoint("descriptor-retained", "initial");
    store.checkpoint(&retained, &HashSet::new()).unwrap();
    let replacement_keys = HashSet::from([retained.key.clone()]);

    let scan = store
        .scan_retention_locked_excluding(SystemTime::now(), &replacement_keys)
        .unwrap();

    assert!(scan.records.is_empty());
    assert_eq!(scan.skipped_replacements.len(), 1);
    let descriptor = &scan.skipped_replacements[0];
    assert_eq!(descriptor.key, retained.key);
    assert_eq!(
        scan.known_record_sizes.get(&descriptor.path),
        Some(&descriptor.bytes)
    );
}

#[test]
fn skipped_replacement_descriptor_cannot_be_evicted() {
    let dir = tempfile::tempdir().unwrap();
    let protector = Arc::new(TrackingProtector::default());
    let store = RecoveryStore::new_at_with_limits(
        dir.path().join("recovery"),
        protector,
        RecoveryLimits {
            max_records: 1,
            max_record_bytes: 10_000,
            max_total_bytes: 20_000,
            max_age: Duration::from_secs(7 * 24 * 60 * 60),
        },
    )
    .unwrap();
    let retained = checkpoint("skipped-retained", "initial");
    store.checkpoint(&retained, &HashSet::new()).unwrap();
    let updated = checkpoint("skipped-retained", "updated");
    let incoming = checkpoint("skipped-incoming", "incoming");
    let updated_token = store.current_token(&updated.key);
    let incoming_token = store.current_token(&incoming.key);

    let receipt = store.checkpoint_batch_if_current(
        [
            RecoveryCheckpointAttempt {
                checkpoint: &updated,
                token: &updated_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &incoming,
                token: &incoming_token,
            },
        ],
        &HashSet::new(),
    );

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Written,
            CheckpointBatchOutcome::Failed(RecoveryError::QuotaExceeded { .. }),
        ]
    ));
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, updated.key);
    assert_eq!(records[0].record.text, updated.text);
}

#[test]
fn failed_replacement_falls_back_to_full_retention_validation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recovery");
    let key = RecoveryKey::for_document_id("fallback-malformed");
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join(format!("{}.{}", key.as_str(), RECORD_EXTENSION)),
        b"malformed",
    )
    .unwrap();
    let store = RecoveryStore::new_at(root, Arc::new(PayloadFailingProtector)).unwrap();
    let replacement = checkpoint("fallback-malformed", "would-fail");
    let token = store.current_token(&replacement.key);

    let receipt = store.checkpoint_batch_if_current(
        [RecoveryCheckpointAttempt {
            checkpoint: &replacement,
            token: &token,
        }],
        &HashSet::new(),
    );

    assert!(matches!(
        receipt.outcomes.as_slice(),
        [CheckpointBatchOutcome::Failed(RecoveryError::Protection)]
    ));
    assert!(
        receipt
            .maintenance
            .issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Malformed { .. }))
    );
}

#[test]
fn batch_keeps_input_order_and_last_same_key_checkpoint_when_workers_finish_out_of_order() {
    let dir = tempfile::tempdir().unwrap();
    let (completed, completed_receiver) = std::sync::mpsc::channel();
    let (release_slow, slow_release) = std::sync::mpsc::channel();
    let first = checkpoint("out-of-order", "slow-first");
    let latest = checkpoint("out-of-order", "fast-last");
    let failed = checkpoint("out-of-order-failed", "fail-third");
    let protector = Arc::new(OutOfOrderProtector {
        completed,
        slow_release: Mutex::new(slow_release),
    });
    let mut store = RecoveryStore::new_at(dir.path().join("recovery"), protector.clone()).unwrap();
    store.test_worker_limit = Some(3);
    let first_token = store.current_token(&first.key);
    let latest_token = store.current_token(&latest.key);
    let failed_token = store.current_token(&failed.key);
    let completion_protector = protector.clone();
    let completion_key = latest.key.clone();
    let completion_text = latest.text.clone();
    let completion_observer = std::thread::spawn(move || {
        let mut observed_fast = false;
        let mut observed_failure = false;
        for _ in 0..2 {
            match completed_receiver
                .recv_timeout(TEST_SYNC_DEADLOCK_GUARD)
                .expect("fast and failing workers must complete before slow is released")
            {
                PreparedCheckpointEvent::Protected(ciphertext) => {
                    assert!(!observed_fast, "fast checkpoint must complete once");
                    let plaintext = completion_protector.unprotect(&ciphertext).unwrap();
                    let record: DiskRecord = serde_json::from_slice(&plaintext).unwrap();
                    assert_eq!(record.key, completion_key.as_str());
                    assert_eq!(record.text, completion_text);
                    observed_fast = true;
                }
                PreparedCheckpointEvent::Failed => {
                    assert!(!observed_failure, "failing checkpoint must complete once");
                    observed_failure = true;
                }
            }
        }
        assert!(observed_fast && observed_failure);
        release_slow
            .send(())
            .expect("slow worker must still be waiting");
    });

    let batch = store.checkpoint_batch_if_current(
        [
            RecoveryCheckpointAttempt {
                checkpoint: &first,
                token: &first_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &latest,
                token: &latest_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &failed,
                token: &failed_token,
            },
        ],
        &HashSet::new(),
    );
    completion_observer.join().unwrap();

    assert!(matches!(
        batch.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Written,
            CheckpointBatchOutcome::Written,
            CheckpointBatchOutcome::Failed(RecoveryError::Protection)
        ]
    ));
    let recovered = store.recover().unwrap().records;
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].record.text, latest.text);
    assert_eq!(recovered[0].record.metadata, latest.metadata);
}

#[test]
fn batch_preparation_failure_is_certain_and_stale_payloads_are_not_prepared() {
    let dir = tempfile::tempdir().unwrap();
    let store = RecoveryStore::new_at(
        dir.path().join("recovery"),
        Arc::new(PayloadFailingProtector),
    )
    .unwrap();
    let stale = checkpoint("stale-payload", "would-fail stale");
    let failed = checkpoint("failed-payload", "would-fail current");
    let later = checkpoint("later-payload", "writes after failure");
    let stale_token = store.current_token(&stale.key);
    assert!(!store.invalidate_and_delete(&stale.key).unwrap());
    let failed_token = store.current_token(&failed.key);
    let later_token = store.current_token(&later.key);

    let batch = store.checkpoint_batch_if_current(
        [
            RecoveryCheckpointAttempt {
                checkpoint: &stale,
                token: &stale_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &failed,
                token: &failed_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &later,
                token: &later_token,
            },
        ],
        &HashSet::new(),
    );

    assert!(matches!(
        batch.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Superseded,
            CheckpointBatchOutcome::Failed(RecoveryError::Protection),
            CheckpointBatchOutcome::Written,
        ]
    ));
    let recovered = store.recover().unwrap().records;
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].record.key, later.key);
    assert_eq!(recovered[0].record.text, later.text);
}

#[test]
fn batch_skips_a_stale_token_without_blocking_a_current_checkpoint() {
    let (_dir, store) = test_store();
    let stale = checkpoint("batch-stale", "stale text");
    let current = checkpoint("batch-current", "current text");
    let stale_token = store.current_token(&stale.key);
    assert!(!store.invalidate_and_delete(&stale.key).unwrap());
    let current_token = store.current_token(&current.key);

    let batch = store.checkpoint_batch_if_current(
        [
            RecoveryCheckpointAttempt {
                checkpoint: &stale,
                token: &stale_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &current,
                token: &current_token,
            },
        ],
        &HashSet::new(),
    );

    assert!(matches!(
        batch.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Superseded,
            CheckpointBatchOutcome::Written
        ]
    ));
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, current.key);
    assert_eq!(records[0].record.text, current.text);
}

#[test]
fn batch_updates_its_cached_scan_before_applying_later_quota_eviction() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 1,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let first = checkpoint("batch-evict-first", "first text");
    let second = checkpoint("batch-evict-second", "second text");
    let first_token = store.current_token(&first.key);
    let second_token = store.current_token(&second.key);

    let batch = store.checkpoint_batch_if_current(
        [
            RecoveryCheckpointAttempt {
                checkpoint: &first,
                token: &first_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &second,
                token: &second_token,
            },
        ],
        &HashSet::new(),
    );

    assert!(matches!(
        batch.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Written,
            CheckpointBatchOutcome::Written
        ]
    ));
    assert_eq!(store.retention_scan_count_for_test(), 1);
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, second.key);
    assert_eq!(records[0].record.text, second.text);
}

#[test]
fn batch_does_not_evict_a_store_active_record() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 1,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let protected = checkpoint("batch-protected", "must survive");
    let incoming = checkpoint("batch-incoming", "new checkpoint");
    store.checkpoint(&protected, &HashSet::new()).unwrap();
    store.activate_and_current_token(&protected.key);
    let incoming_token = store.current_token(&incoming.key);

    let batch = store.checkpoint_batch_if_current(
        [RecoveryCheckpointAttempt {
            checkpoint: &incoming,
            token: &incoming_token,
        }],
        &HashSet::new(),
    );

    assert!(matches!(
        batch.outcomes.as_slice(),
        [CheckpointBatchOutcome::Failed(
            RecoveryError::QuotaExceeded { .. }
        )]
    ));
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, protected.key);
    assert_eq!(records[0].record.text, protected.text);
}

#[test]
fn cleanup_pending_batch_defers_later_work_after_fallback_reconciles() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 2,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let base = checkpoint("batch-base", "base text");
    let first = checkpoint("batch-first", "first text");
    let second = checkpoint("batch-second", "second text");
    let deferred = checkpoint("batch-deferred", "deferred text");
    store.checkpoint(&base, &HashSet::new()).unwrap();
    let first_token = store.current_token(&first.key);
    let second_token = store.current_token(&second.key);
    let deferred_token = store.current_token(&deferred.key);
    store.fail_next_delete_for_test();

    let failed = store.checkpoint_batch_if_current(
        [
            RecoveryCheckpointAttempt {
                checkpoint: &first,
                token: &first_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &second,
                token: &second_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &deferred,
                token: &deferred_token,
            },
        ],
        &HashSet::new(),
    );

    assert!(matches!(
        failed.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Written,
            CheckpointBatchOutcome::Written,
            CheckpointBatchOutcome::Deferred,
        ]
    ));
    assert!(
        failed
            .maintenance
            .issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::CleanupPending { .. }))
    );
    assert!(!store.record_path(&deferred.key).exists());
    assert!(!store.transaction_journal_path().exists());

    let retried = store.checkpoint_batch_if_current(
        [
            RecoveryCheckpointAttempt {
                checkpoint: &second,
                token: &second_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &deferred,
                token: &deferred_token,
            },
        ],
        &HashSet::new(),
    );

    assert!(matches!(
        retried.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Written,
            CheckpointBatchOutcome::Written
        ]
    ));
    assert!(!store.transaction_journal_path().exists());
    let recovered: HashMap<_, _> = store
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|entry| (entry.record.key, entry.record.text))
        .collect();
    assert_eq!(recovered.len(), 2);
    assert_eq!(recovered.get(&second.key), Some(&second.text));
    assert_eq!(recovered.get(&deferred.key), Some(&deferred.text));
}

struct ConcurrentPanicProtector;

impl RecoveryProtector for ConcurrentPanicProtector {
    fn protect(&self, _plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        panic!("recovery producer protect panic");
    }

    fn unprotect(&self, _ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        panic!("recovery scanner unprotect panic");
    }
}

struct ProtectPanicProtector;

impl RecoveryProtector for ProtectPanicProtector {
    fn protect(&self, _plaintext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        panic!("recovery producer protect panic");
    }

    fn unprotect(&self, ciphertext: &[u8]) -> Result<Vec<u8>, RecoveryError> {
        Ok(ciphertext.iter().rev().copied().collect())
    }
}

#[test]
fn explicit_stop_propagates_a_producer_panic() {
    let dir = tempfile::tempdir().unwrap();
    let store = RecoveryStore::new_at(dir.path().join("recovery"), Arc::new(ProtectPanicProtector))
        .unwrap();
    let replacement = checkpoint("replacement", "new");
    let token = store.current_token(&replacement.key);
    let attempt = RecoveryCheckpointAttempt {
        checkpoint: &replacement,
        token: &token,
    };

    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.checkpoint_batch_if_current([attempt], &HashSet::new())
    }))
    .expect_err("the producer panic must reach the caller");

    assert_eq!(
        payload.downcast_ref::<&str>().copied(),
        Some("recovery producer protect panic")
    );
}

#[test]
fn scanner_panic_survives_a_concurrent_producer_panic() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recovery");
    {
        let store = RecoveryStore::new_at(root.clone(), Arc::new(TestProtector)).unwrap();
        store
            .checkpoint(&checkpoint("kept", "existing"), &HashSet::new())
            .unwrap();
    }
    let store = RecoveryStore::new_at(root, Arc::new(ConcurrentPanicProtector)).unwrap();
    let replacement = checkpoint("replacement", "new");
    let token = store.current_token(&replacement.key);
    let attempt = RecoveryCheckpointAttempt {
        checkpoint: &replacement,
        token: &token,
    };

    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.checkpoint_batch_if_current([attempt], &HashSet::new())
    }))
    .expect_err("the scanner panic must reach the caller");

    assert_eq!(
        payload.downcast_ref::<&str>().copied(),
        Some("recovery scanner unprotect panic")
    );
}
