use super::*;

#[test]
fn intentional_save_or_discard_deletes_the_record() {
    let (_dir, store) = test_store();
    let item = checkpoint("delete", "text");
    store.checkpoint(&item, &HashSet::new()).unwrap();

    assert!(store.invalidate_and_delete(&item.key).unwrap());
    assert!(!store.invalidate_and_delete(&item.key).unwrap());
    assert!(store.recover().unwrap().records.is_empty());
}

#[test]
fn begin_retirement_returns_while_a_checkpoint_holds_the_io_lock() {
    let (_dir, store) = test_store();
    let item = checkpoint("retirement-io-lock", "late checkpoint");
    let token = store.current_token(&item.key);
    let (checkpoint_paused, release_checkpoint) =
        store.pause_after_checkpoint_final_check_for_test();
    let (retirement_marker_persisted, release_retirement) =
        store.pause_after_retirement_marker_for_test();
    let store_ref = &store;
    let item_ref = &item;

    let ticket = std::thread::scope(|scope| {
        let worker = scope.spawn(move || {
            store_ref
                .checkpoint_if_current(item_ref, &HashSet::new(), token)
                .unwrap()
        });
        checkpoint_paused
            .recv_timeout(Duration::from_secs(1))
            .expect("checkpoint must hold the recovery I/O lock");

        let (ticket_sender, ticket_receiver) = std::sync::mpsc::channel();
        let retirement = scope.spawn(move || {
            ticket_sender
                .send(store_ref.begin_retirement(&item_ref.key).unwrap())
                .unwrap();
        });
        let marker_persisted = retirement_marker_persisted
            .recv_timeout(Duration::from_secs(5))
            .is_ok();
        let _ = release_retirement.send(());
        let ticket = marker_persisted
            .then(|| ticket_receiver.recv_timeout(Duration::from_secs(5)).ok())
            .flatten();

        release_checkpoint.send(()).unwrap();
        assert!(matches!(
            worker.join().unwrap(),
            CheckpointOutcome::Written(_)
        ));
        retirement.join().unwrap();
        assert!(
            marker_persisted,
            "retirement marker persistence must not wait for recovery I/O"
        );
        ticket.expect("begin_retirement must not wait for recovery I/O")
    });

    assert!(matches!(
        store.complete_retirement(ticket).unwrap(),
        RetirementCompletion::Retired { .. }
    ));
    assert!(!store.retirement_marker_path_for_key(&item.key).exists());
    assert!(store.recover().unwrap().records.is_empty());
}

#[test]
fn retirement_cleanup_failure_hides_the_canonical_record() {
    let (_dir, store) = test_store();
    let item = checkpoint("retirement-cleanup-failure", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let ticket = store.begin_retirement(&item.key).unwrap();
    store.fail_next_delete_for_test();

    assert!(matches!(
        store.complete_retirement(ticket),
        Ok(RetirementCompletion::CleanupPending {
            error: RecoveryError::Io(_)
        })
    ));
    assert!(store.recover().unwrap().records.is_empty());
}

#[test]
fn retirement_rename_failure_keeps_the_marker_hidden_until_cleanup_succeeds() {
    let (_dir, store) = test_store();
    let item = checkpoint("retirement-rename-failure", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let ticket = store.begin_retirement(&item.key).unwrap();
    store.fail_next_rename_for_test();

    assert!(matches!(
        store.complete_retirement(ticket.clone()),
        Ok(RetirementCompletion::CleanupPending {
            error: RecoveryError::Io(_)
        })
    ));
    assert!(store.recover().unwrap().records.is_empty());
    assert!(matches!(
        store.complete_retirement(ticket).unwrap(),
        RetirementCompletion::Retired { removed: false }
    ));
}

#[test]
fn failed_marker_cleanup_stays_hidden_and_reports_maintenance_issue() {
    let (_dir, store) = test_store();
    let item = checkpoint("retirement-marker-cleanup", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let ticket = store.begin_retirement(&item.key).unwrap();
    store.fail_next_rename_for_test();
    assert!(matches!(
        store.complete_retirement(ticket),
        Ok(RetirementCompletion::CleanupPending {
            error: RecoveryError::Io(_)
        })
    ));

    store.fail_next_delete_for_test();
    let scan = store.recover().unwrap();
    assert!(scan.records.is_empty());
    assert!(scan.issues.iter().any(|issue| matches!(
        issue,
        RecoveryIssue::CleanupPending { path }
            if path == &store.record_path(&item.key)
    )));
    assert!(store.retirement_marker_path_for_key(&item.key).exists());
}

#[test]
fn a_durable_retirement_marker_hides_a_record_across_reopen_and_allows_replacement() {
    let (_dir, store) = test_store();
    let retired = checkpoint("retirement-reopen", "retired text");
    store.checkpoint(&retired, &HashSet::new()).unwrap();
    let ticket = store.begin_retirement(&retired.key).unwrap();
    let root = store.root().to_path_buf();
    assert!(store.retirement_marker_path_for_key(&retired.key).exists());
    drop(ticket);
    drop(store);

    let reopened = RecoveryStore::new_at(root, Arc::new(TestProtector)).unwrap();
    assert!(reopened.recover().unwrap().records.is_empty());

    let replacement = checkpoint("retirement-reopen", "replacement text");
    let token = reopened.current_token(&replacement.key);
    assert!(matches!(
        reopened
            .checkpoint_if_current(&replacement, &HashSet::new(), token)
            .unwrap(),
        CheckpointOutcome::Written(_)
    ));
    let records = reopened.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, replacement.text);
}

#[test]
fn marker_write_failure_leaves_the_original_record_recoverable() {
    let (_dir, store) = test_store();
    let item = checkpoint("retirement-marker-write-failure", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    store.fail_next_persist_for_test();

    assert!(matches!(
        store.begin_retirement(&item.key),
        Err(RecoveryError::Io(_))
    ));
    assert!(!store.retirement_marker_path_for_key(&item.key).exists());
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, item.text);
}

#[test]
fn corrupt_retirement_marker_fails_recovery_closed_and_preserves_artifacts() {
    let (_dir, store) = test_store();
    let item = checkpoint("corrupt-retirement-marker", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let marker = store.retirement_marker_path_for_key(&item.key);
    fs::write(&marker, b"not a retirement marker").unwrap();

    assert!(matches!(
        store.recover(),
        Err(RecoveryError::Serialization(_))
    ));
    assert!(marker.exists());
    assert!(store.record_path(&item.key).exists());
}

#[test]
fn malformed_retirement_marker_filename_fails_recovery_closed() {
    let (_dir, store) = test_store();
    let item = checkpoint("malformed-retirement-name", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let marker = store
        .root()
        .join(format!("{RETIREMENT_MARKER_PREFIX}{}", "A".repeat(64)));
    fs::write(
        &marker,
        serde_json::to_vec(&RetirementMarker {
            version: RETIREMENT_MARKER_VERSION,
            keys: vec![item.key.0.clone()],
        })
        .unwrap(),
    )
    .unwrap();

    assert!(matches!(
        store.recover(),
        Err(RecoveryError::Unavailable(
            "recovery retirement marker filename is invalid"
        ))
    ));
    assert!(marker.exists());
    assert!(store.record_path(&item.key).exists());
}

#[test]
fn retirement_marker_path_must_match_decoded_keys_before_reconciliation() {
    let (_dir, store) = test_store();
    let first = checkpoint("retirement-marker-path-first", "first checkpoint");
    let second = checkpoint("retirement-marker-path-second", "second checkpoint");
    store.checkpoint(&first, &HashSet::new()).unwrap();
    store.checkpoint(&second, &HashSet::new()).unwrap();
    let marker = store.retirement_marker_path_for_key(&first.key);
    fs::write(
        &marker,
        serde_json::to_vec(&RetirementMarker {
            version: RETIREMENT_MARKER_VERSION,
            keys: vec![second.key.0.clone()],
        })
        .unwrap(),
    )
    .unwrap();

    assert!(matches!(
        store.recover(),
        Err(RecoveryError::Unavailable(
            "recovery retirement marker keys do not match"
        ))
    ));
    assert!(store.record_path(&first.key).exists());
    assert!(store.record_path(&second.key).exists());
    assert!(marker.exists());
}

#[test]
fn post_persist_marker_sync_failure_is_idempotent_on_exact_retry() {
    let (_dir, store) = test_store();
    let item = checkpoint("retirement-marker-resync", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let marker = store.retirement_marker_path_for_key(&item.key);
    store.fail_next_retirement_marker_sync_for_test();

    assert!(matches!(
        store.begin_retirement(&item.key),
        Err(RecoveryError::Io(_))
    ));
    assert!(marker.exists());
    assert!(store.record_path(&item.key).exists());

    let ticket = store.begin_retirement(&item.key).unwrap();
    assert!(matches!(
        store.complete_retirement(ticket).unwrap(),
        RetirementCompletion::Retired { removed: true }
    ));
    assert!(!marker.exists());
    assert!(!store.record_path(&item.key).exists());
}

#[test]
fn mismatched_existing_retirement_marker_is_rejected() {
    let (_dir, store) = test_store();
    let item = checkpoint("retirement-marker-expected", "checkpoint");
    let other = checkpoint("retirement-marker-other", "other checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let marker = store.retirement_marker_path_for_key(&item.key);
    fs::write(
        &marker,
        serde_json::to_vec(&RetirementMarker {
            version: RETIREMENT_MARKER_VERSION,
            keys: vec![other.key.0],
        })
        .unwrap(),
    )
    .unwrap();

    assert!(matches!(
        store.begin_retirement(&item.key),
        Err(RecoveryError::Unavailable(
            "recovery retirement marker keys do not match"
        ))
    ));
    assert!(marker.exists());
    assert!(store.record_path(&item.key).exists());
}

#[test]
fn batch_marker_hides_every_record_across_reopen_and_allows_new_checkpoints() {
    let (_dir, store) = test_store();
    let first = checkpoint("batch-retirement-first", "first retired text");
    let second = checkpoint("batch-retirement-second", "second retired text");
    store.checkpoint(&first, &HashSet::new()).unwrap();
    store.checkpoint(&second, &HashSet::new()).unwrap();
    let batch = store
        .begin_retirements([first.key.clone(), second.key.clone()])
        .unwrap();
    assert!(store.retirement_marker_path(&batch.keys).exists());
    let root = store.root().to_path_buf();
    drop(batch);
    drop(store);

    let reopened = RecoveryStore::new_at(root, Arc::new(TestProtector)).unwrap();
    assert!(reopened.recover().unwrap().records.is_empty());

    let first_current = checkpoint("batch-retirement-first", "first current text");
    let second_current = checkpoint("batch-retirement-second", "second current text");
    let first_token = reopened.current_token(&first_current.key);
    let second_token = reopened.current_token(&second_current.key);
    assert!(matches!(
        reopened
            .checkpoint_if_current(&first_current, &HashSet::new(), first_token)
            .unwrap(),
        CheckpointOutcome::Written(_)
    ));
    assert!(matches!(
        reopened
            .checkpoint_if_current(&second_current, &HashSet::new(), second_token)
            .unwrap(),
        CheckpointOutcome::Written(_)
    ));
    let recovered: HashMap<_, _> = reopened
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|record| (record.record.key, record.record.text))
        .collect();
    assert_eq!(recovered.len(), 2);
    assert_eq!(recovered.get(&first_current.key), Some(&first_current.text));
    assert_eq!(
        recovered.get(&second_current.key),
        Some(&second_current.text)
    );
}

#[test]
fn batch_marker_write_failure_leaves_every_record_recoverable() {
    let (_dir, store) = test_store();
    let first = checkpoint("batch-marker-write-first", "first text");
    let second = checkpoint("batch-marker-write-second", "second text");
    store.checkpoint(&first, &HashSet::new()).unwrap();
    store.checkpoint(&second, &HashSet::new()).unwrap();
    store.fail_next_persist_for_test();

    assert!(matches!(
        store.begin_retirements([first.key.clone(), second.key.clone()]),
        Err(RecoveryError::Io(_))
    ));
    let recovered: HashMap<_, _> = store
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|record| (record.record.key, record.record.text))
        .collect();
    assert_eq!(recovered.len(), 2);
    assert_eq!(recovered.get(&first.key), Some(&first.text));
    assert_eq!(recovered.get(&second.key), Some(&second.text));
}

#[test]
fn partial_batch_cleanup_keeps_every_marked_record_hidden() {
    let (_dir, store) = test_store();
    let first = checkpoint("batch-cleanup-first", "first text");
    let second = checkpoint("batch-cleanup-second", "second text");
    store.checkpoint(&first, &HashSet::new()).unwrap();
    store.checkpoint(&second, &HashSet::new()).unwrap();
    let batch = store
        .begin_retirements([first.key.clone(), second.key.clone()])
        .unwrap();
    store.fail_next_delete_for_test();
    assert!(matches!(
        store.complete_retirements(batch),
        Ok(RetirementCompletion::CleanupPending {
            error: RecoveryError::Io(_)
        })
    ));

    store.fail_next_delete_for_test();
    let scan = store.recover().unwrap();
    assert!(scan.records.is_empty());
    assert!(
        scan.issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::CleanupPending { .. }))
    );
}

#[test]
fn abandoning_a_failed_retirement_keeps_old_tokens_stale_and_allows_replacement() {
    let (_dir, store) = test_store();
    let previous = checkpoint("abandon-retirement", "previous");
    store.checkpoint(&previous, &HashSet::new()).unwrap();
    let stale_token = store.current_token(&previous.key);
    let ticket = store.begin_retirement(&previous.key).unwrap();
    let replacement = checkpoint("abandon-retirement", "replacement");
    let current_token = store.activate_and_current_token(&replacement.key).0;
    store.fail_next_rename_for_test();

    assert!(matches!(
        store.complete_retirement(ticket.clone()),
        Ok(RetirementCompletion::CleanupPending {
            error: RecoveryError::Io(_)
        })
    ));
    assert!(store.abandon_retirement(&ticket));
    assert!(!store.abandon_retirement(&ticket));
    assert!(matches!(
        store
            .checkpoint_if_current(&replacement, &HashSet::new(), current_token)
            .unwrap(),
        CheckpointOutcome::Written(_)
    ));
    assert!(matches!(
        store
            .checkpoint_if_current(&previous, &HashSet::new(), stale_token)
            .unwrap(),
        CheckpointOutcome::Superseded
    ));
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, replacement.text);
}

#[test]
fn same_key_checkpoint_waits_for_pending_retirement() {
    let (_dir, store) = test_store();
    let previous = checkpoint("retirement-replacement", "previous");
    store.checkpoint(&previous, &HashSet::new()).unwrap();

    let ticket = store.begin_retirement(&previous.key).unwrap();
    let current = checkpoint("retirement-replacement", "current");
    let current_token = store.activate_and_current_token(&current.key).0;
    let blocked = store.checkpoint_batch_if_current(
        [RecoveryCheckpointAttempt {
            checkpoint: &current,
            token: &current_token,
        }],
        &HashSet::new(),
    );
    assert!(matches!(
        blocked.outcomes.as_slice(),
        [CheckpointBatchOutcome::Deferred]
    ));

    assert!(matches!(
        store.complete_retirement(ticket).unwrap(),
        RetirementCompletion::Retired { removed: true }
    ));
    assert!(matches!(
        store
            .checkpoint_if_current(&current, &HashSet::new(), current_token)
            .unwrap(),
        CheckpointOutcome::Written(_)
    ));
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, current.text);
}

#[test]
fn stale_token_cannot_publish_after_two_phase_retirement() {
    let (_dir, store) = test_store();
    let item = checkpoint("two-phase-stale", "must not return");
    let token = store.current_token(&item.key);
    let ticket = store.begin_retirement(&item.key).unwrap();

    assert!(matches!(
        store.complete_retirement(ticket).unwrap(),
        RetirementCompletion::Retired { removed: false }
    ));
    assert!(matches!(
        store
            .checkpoint_if_current(&item, &HashSet::new(), token)
            .unwrap(),
        CheckpointOutcome::Superseded
    ));
    assert!(store.recover().unwrap().records.is_empty());
}

#[test]
fn a_stale_token_cannot_recreate_a_record_after_invalidation() {
    let (_dir, store) = test_store();
    let item = checkpoint("stale", "must not return");
    let token = store.current_token(&item.key);

    assert!(!store.invalidate_and_delete(&item.key).unwrap());
    assert!(matches!(
        store
            .checkpoint_if_current(&item, &HashSet::new(), token)
            .unwrap(),
        CheckpointOutcome::Superseded
    ));
    assert!(store.recover().unwrap().records.is_empty());
}

#[test]
fn invalidation_deletes_a_checkpoint_that_was_written_first() {
    let (_dir, store) = test_store();
    let item = checkpoint("written", "checkpoint");
    let token = store.current_token(&item.key);

    assert!(matches!(
        store
            .checkpoint_if_current(&item, &HashSet::new(), token)
            .unwrap(),
        CheckpointOutcome::Written(_)
    ));
    assert!(store.invalidate_and_delete(&item.key).unwrap());
    assert!(store.recover().unwrap().records.is_empty());
}

#[test]
fn failed_invalidation_cleanup_stays_hidden_after_restart_and_allows_new_work() {
    let (_dir, store) = test_store();
    let item = checkpoint("retire-on-delete-failure", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let token = store.current_token(&item.key);
    store.fail_next_delete_for_test();

    assert!(matches!(
        store.invalidate_and_delete(&item.key),
        Err(RecoveryError::Io(_))
    ));
    assert!(store.recover().unwrap().records.is_empty());
    assert!(matches!(
        store
            .checkpoint_if_current(&item, &HashSet::new(), token)
            .unwrap(),
        CheckpointOutcome::Superseded
    ));
    let root = store.root().to_path_buf();
    drop(store);

    let reopened = RecoveryStore::new_at(root, Arc::new(TestProtector)).unwrap();
    assert!(reopened.recover().unwrap().records.is_empty());
    let current = checkpoint("retire-on-delete-failure", "current checkpoint");
    reopened.checkpoint(&current, &HashSet::new()).unwrap();
    let records = reopened.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, current.text);
}

#[test]
fn prune_cleans_retired_artifacts_after_failed_invalidation_cleanup() {
    let (_dir, store) = test_store();
    let item = checkpoint("retired-prune", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    store.fail_next_delete_for_test();
    assert!(store.invalidate_and_delete(&item.key).is_err());

    store.prune().unwrap();
    assert!(fs::read_dir(store.root()).unwrap().next().is_none());
}

#[test]
fn invalidation_rename_failure_is_visible_but_the_marker_hides_the_record() {
    let (_dir, store) = test_store();
    let item = checkpoint("retire-rename-failure", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    store.fail_next_rename_for_test();

    assert!(matches!(
        store.invalidate_and_delete(&item.key),
        Err(RecoveryError::Io(_))
    ));
    assert!(store.recover().unwrap().records.is_empty());
}
