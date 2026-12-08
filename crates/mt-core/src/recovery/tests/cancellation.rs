use super::*;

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
